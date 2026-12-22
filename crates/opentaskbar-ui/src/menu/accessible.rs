//! MSAA/UIA elements for the custom-painted popup menus.
//!
//! Menus paint every row into a Direct2D/DirectComposition surface, so assistive
//! technology would otherwise see only an empty popup window. Each visible row
//! gets a transparent child `BUTTON` window carrying its name and forwarding
//! invocation back to its pane. Children are pooled by row identity (a command
//! id for items, the occurrence ordinal for submenu parents and separators),
//! bounded per pane, and paint nothing: the menu keeps all drawing, pointer and
//! keyboard handling.

use crate::menu::*;
use opentaskbar_core::wide;
use std::sync::atomic::Ordering;
use windows_sys::Win32::Graphics::Gdi::ValidateRect;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, BM_SETCHECK, CreateWindowExW, DestroyWindow, EVENT_OBJECT_FOCUS,
    EVENT_OBJECT_SELECTION, GWLP_USERDATA, GetParent, GetWindowLongPtrW, HTTRANSPARENT,
    OBJID_CLIENT, PostMessageW, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW,
    SetWindowPos, SetWindowTextW, ShowWindow, WM_APP, WM_ERASEBKGND, WM_KEYDOWN, WM_NCHITTEST,
    WM_PAINT, WM_SETFOCUS, WM_SYSKEYDOWN, WS_CHILD, WS_EX_NOACTIVATE,
};

/// Posted to a menu pane when assistive technology invokes a row child;
/// `wparam` is the child's stable token.
pub(crate) const WM_APP_MENU_ACCESSIBLE_INVOKE: u32 = WM_APP + 0x0C;

/// Bounded pool size per pane. A pane viewport is capped at `MENU_MAX_H_DIPS`,
/// where at most 88 separator-height rows fit; pixel rounding at the 0.5 DPI
/// clamp can raise that to 96, exactly this bound. Keep the two in sync if
/// either constant moves.
const MAX_ROWS: usize = 96;

/// Whole viewport in separator rows, ignoring pixel rounding.
const MAX_ROWS_ONE_SCREEN: usize = (MENU_MAX_H_DIPS as usize).div_ceil(SEP_H_DIPS as usize) + 1;
const _: () = assert!(MAX_ROWS >= MAX_ROWS_ONE_SCREEN);

/// Stable identity of one menu row inside its pane. Item rows use their command
/// id (plus an occurrence counter for the rare duplicate id); submenu parents
/// and separators have no id, so their occurrence ordinal disambiguates them. A
/// key never changes meaning while its pane lives, so a queued invocation cannot
/// silently retarget another row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuRowKey {
    Item { id: u32, occurrence: u32 },
    Submenu { ordinal: u32 },
    Separator { ordinal: u32 },
}

/// Calls `f(index, key)` for every entry, in order, assigning the per-variant
/// ordinals used by [`MenuRowKey`].
fn for_each_row_key(entries: &[MenuEntry], mut f: impl FnMut(usize, MenuRowKey)) {
    let (mut submenus, mut separators) = (0u32, 0u32);
    for (index, entry) in entries.iter().enumerate() {
        let key = match entry {
            MenuEntry::Item { id, .. } => {
                let occurrence = entries[..index]
                    .iter()
                    .filter(
                        |prior| matches!(prior, MenuEntry::Item { id: other, .. } if other == id),
                    )
                    .count();
                MenuRowKey::Item {
                    id: *id,
                    occurrence: u32::try_from(occurrence).unwrap_or(u32::MAX),
                }
            }
            MenuEntry::Submenu { .. } => {
                let key = MenuRowKey::Submenu { ordinal: submenus };
                submenus += 1;
                key
            }
            MenuEntry::Separator => {
                let key = MenuRowKey::Separator {
                    ordinal: separators,
                };
                separators += 1;
                key
            }
        };
        f(index, key);
    }
}

/// Key of the row at `index`, if it exists.
pub(crate) fn row_key(entries: &[MenuEntry], index: usize) -> Option<MenuRowKey> {
    let mut found = None;
    for_each_row_key(entries, |i, key| {
        if i == index {
            found = Some(key);
        }
    });
    found
}

/// Index of the row carrying `key` in the current entry list.
pub(crate) fn row_index(entries: &[MenuEntry], key: MenuRowKey) -> Option<usize> {
    let mut found = None;
    for_each_row_key(entries, |i, k| {
        if k == key {
            found = Some(i);
        }
    });
    found
}

/// Accessible name of a row: its label. Separators carry no name.
fn row_name(entry: &MenuEntry) -> &str {
    match entry {
        MenuEntry::Item { label, .. } | MenuEntry::Submenu { label, .. } => label,
        MenuEntry::Separator => "",
    }
}

/// Check state encoded in the label by the menu builders (`"✓ label"`).
fn row_checked(entry: &MenuEntry) -> bool {
    matches!(entry, MenuEntry::Item { label, .. } if label.starts_with('✓'))
}

/// Separators are dead space and mirror as disabled elements; every command
/// row in this menu model is enabled.
fn row_enabled(entry: &MenuEntry) -> bool {
    !matches!(entry, MenuEntry::Separator)
}

/// Geometry snapshot of one pane, taken from its laid-out fields.
#[derive(Clone, Copy)]
pub(crate) struct RowGeometry {
    pub(crate) top_count: usize,
    pub(crate) scroll_y: i32,
    pub(crate) top_viewport_h: i32,
    pub(crate) viewport_h: i32,
    /// Pane-local Y where the fixed footer starts, when one exists. Carried
    /// from the layout instead of re-deriving it from the divider.
    pub(crate) footer_start: Option<i32>,
    pub(crate) dpi: f32,
    pub(crate) menu_w: i32,
}

/// Visits every row that is currently visible, with its stable key, entry and
/// clipped pane-local rect `(x, y, width, height)`.
///
/// Scrollable top rows are shifted by `scroll_y` and clipped to the top
/// viewport; fixed footer rows use their viewport-space rects and are clipped
/// to the whole pane. Separator rects are reconstructed exactly as
/// `measure_entries` lays them out, because the layout snapshot only stores
/// interactive row rects.
fn for_each_visible_row<'a>(
    entries: &'a [MenuEntry],
    row_rects: &[Option<RECT>],
    geometry: RowGeometry,
    mut f: impl FnMut(usize, MenuRowKey, &'a MenuEntry, (i32, i32, i32, i32)),
) {
    let dpi = geometry.dpi.max(0.5);
    let (pad_x, pad_y, _row_h, sep_h) = snapped_metrics_px(dpi);
    let split = geometry.top_count.min(entries.len());
    let mut y = pad_y;
    for_each_row_key(entries, |index, key| {
        let entry = &entries[index];
        let is_footer = index >= split;
        if is_footer
            && index == split
            && let Some(start) = geometry.footer_start
        {
            y = start;
        }
        let rect = if let Some(rc) = row_rects.get(index).copied().flatten() {
            y = rc.bottom;
            rc
        } else {
            let rc = RECT {
                left: pad_x,
                top: y,
                right: geometry.menu_w - pad_x,
                bottom: y + sep_h,
            };
            y += sep_h;
            rc
        };
        let Some(rc) =
            visible_row_local_rect(rect, is_footer, geometry.scroll_y, geometry.top_viewport_h)
        else {
            return;
        };
        let top = rc.top.max(if is_footer {
            geometry.top_viewport_h
        } else {
            0
        });
        // Same clip as `draw_menu_entries_rt`: the scrollable top section ends
        // at the top viewport, the fixed footer at the pane bottom.
        let bottom = rc.bottom.min(if is_footer {
            geometry.viewport_h
        } else {
            geometry.top_viewport_h
        });
        let left = rc.left.max(0);
        let right = rc.right.min(geometry.menu_w);
        if bottom <= top || right <= left {
            return;
        }
        f(index, key, entry, (left, top, right - left, bottom - top));
    });
}

/// One accessible child window mirroring a single menu row.
#[derive(Debug)]
struct Item {
    token: usize,
    key: MenuRowKey,
    name: String,
    rect: (i32, i32, i32, i32),
    enabled: bool,
    checked: bool,
    hwnd: HWND,
    /// Part of the currently visible row set.
    wanted: bool,
    /// Last `ShowWindow` state applied to the child.
    visible: bool,
}

impl Item {
    fn create(
        hwnd: HWND,
        token: usize,
        key: MenuRowKey,
        name: &str,
        rect: (i32, i32, i32, i32),
    ) -> Option<Self> {
        let class = wide("BUTTON");
        let text = wide(name);
        // SAFETY: standard child-window creation under this thread's popup pane;
        // both strings are NUL-terminated and outlive the call.
        let child = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                class.as_ptr(),
                text.as_ptr(),
                WS_CHILD,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                hwnd,
                token as _,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        if child.is_null() {
            return None;
        }
        // SAFETY: `child` is a live child of this thread's popup pane.
        if unsafe { SetWindowSubclass(child, Some(row_proc), 1, token) } == 0 {
            // SAFETY: `child` was created above and is not referenced anywhere.
            unsafe { DestroyWindow(child) };
            return None;
        }
        Some(Self {
            token,
            key,
            name: name.to_owned(),
            rect,
            // A fresh button is enabled and unchecked.
            enabled: true,
            checked: false,
            hwnd: child,
            wanted: true,
            visible: false,
        })
    }

    /// Applies only the properties that changed since the last sync.
    fn update(&mut self, name: &str, rect: (i32, i32, i32, i32), enabled: bool, checked: bool) {
        if self.name != name {
            self.name.clear();
            self.name.push_str(name);
            let text = wide(&self.name);
            // SAFETY: `self.hwnd` is a live child of this thread's popup pane and
            // `text` is NUL-terminated for the duration of the call.
            unsafe { SetWindowTextW(self.hwnd, text.as_ptr()) };
        }
        if self.rect != rect {
            self.rect = rect;
            // SAFETY: `self.hwnd` is a live child of this thread's popup pane.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    std::ptr::null_mut(),
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        if self.enabled != enabled {
            self.enabled = enabled;
            // SAFETY: `self.hwnd` is a live child of this thread's popup pane.
            unsafe { EnableWindow(self.hwnd, enabled as i32) };
        }
        if self.checked != checked {
            self.checked = checked;
            let state = if checked { BST_CHECKED } else { BST_UNCHECKED };
            // SAFETY: `self.hwnd` is a live child of this thread's popup pane;
            // `BM_SETCHECK` only stores the state on the button.
            unsafe { SendMessageW(self.hwnd, BM_SETCHECK, state as usize, 0) };
        }
    }

    /// Shows the child when its row is visible, hides it otherwise. An
    /// unchanged state touches no window.
    fn apply_visible(&mut self) {
        if self.wanted == self.visible {
            return;
        }
        self.visible = self.wanted;
        // SAFETY: `self.hwnd` is a live child of this thread's popup pane;
        // `SW_SHOWNA` never activates the menu.
        unsafe {
            ShowWindow(self.hwnd, if self.visible { SW_SHOWNA } else { SW_HIDE });
        }
    }
}

/// Pool of child BUTTON windows mirroring one pane's visible rows.
///
/// Reused children keep their creation z-order, so a row that scrolls back
/// into view can sit at a different position in the MSAA sibling order than
/// in the painted order. The children are invisible, so this only affects AT
/// navigation order and is covered by manual screen-reader verification.
#[derive(Debug, Default)]
pub(crate) struct AccessibleRows {
    items: Vec<Item>,
    last_token: usize,
}

impl AccessibleRows {
    /// Brings the pool in line with the pane's currently visible rows. Does
    /// nothing, and allocates nothing, while names, positions, states and
    /// visibility are unchanged.
    pub(crate) fn sync(
        &mut self,
        hwnd: HWND,
        entries: &[MenuEntry],
        row_rects: &[Option<RECT>],
        geometry: RowGeometry,
    ) {
        if hwnd.is_null() {
            return;
        }
        // Child creation/destruction notifies the parent synchronously; the
        // guard keeps the pane procedure from re-entering while its state is
        // borrowed. It is already held when syncing from WM_PAINT.
        let guard = MenuWndProcGuard::try_enter(hwnd as usize);
        for item in &mut self.items {
            item.wanted = false;
        }
        // First pass: mark and update every visible row that is already
        // pooled. Nothing is created or destroyed here, so a saturated pool
        // still sees the complete visible set before anything can be evicted.
        for_each_visible_row(entries, row_rects, geometry, |_, key, entry, rect| {
            if matches!(entry, MenuEntry::Separator) {
                return;
            }
            if let Some(item) = self.items.iter_mut().find(|item| item.key == key) {
                item.wanted = true;
                item.update(
                    row_name(entry),
                    rect,
                    row_enabled(entry),
                    row_checked(entry),
                );
            }
        });
        // Second pass: create children only for visible rows without a pooled
        // item. `wanted` is now complete, so `reserve` evicts genuinely
        // off-screen rows and never a row that is on screen.
        for_each_visible_row(entries, row_rects, geometry, |_, key, entry, rect| {
            if matches!(entry, MenuEntry::Separator)
                || self.items.iter().any(|item| item.key == key)
                || !self.reserve()
            {
                return;
            }
            self.last_token += 1;
            if let Some(mut item) = Item::create(hwnd, self.last_token, key, row_name(entry), rect)
            {
                item.update(
                    row_name(entry),
                    rect,
                    row_enabled(entry),
                    row_checked(entry),
                );
                self.items.push(item);
            }
        });
        for item in &mut self.items {
            item.apply_visible();
        }
        drop(guard);
    }

    /// Key of a live row child, used to re-verify an invocation. Keys are
    /// immutable for a child's lifetime; the caller re-checks the row against
    /// the current entry list and viewport.
    pub(crate) fn key(&self, token: usize) -> Option<MenuRowKey> {
        self.items
            .iter()
            .find(|item| item.token == token)
            .map(|item| item.key)
    }

    /// Raises `EVENT_OBJECT_FOCUS` for `key` when its element is on screen.
    pub(crate) fn announce_focus(&self, key: MenuRowKey) {
        self.announce(key, EVENT_OBJECT_FOCUS);
    }

    /// Raises `EVENT_OBJECT_SELECTION` for `key` when its element is on screen.
    pub(crate) fn announce_selection(&self, key: MenuRowKey) {
        self.announce(key, EVENT_OBJECT_SELECTION);
    }

    fn announce(&self, key: MenuRowKey, event: u32) {
        let Some(item) = self
            .items
            .iter()
            .find(|item| item.key == key && item.visible)
        else {
            return;
        };
        // SAFETY: `item.hwnd` is a live child of this thread's popup pane;
        // the notification retains no pointers.
        unsafe { NotifyWinEvent(event, item.hwnd, OBJID_CLIENT, 0) };
    }

    /// Destroys every child window (pane teardown).
    pub(crate) fn clear(&mut self, parent: HWND) {
        if self.items.is_empty() {
            return;
        }
        let guard = MenuWndProcGuard::try_enter(parent as usize);
        for item in self.items.drain(..) {
            // SAFETY: the child belongs to this thread and is no longer referenced.
            unsafe { DestroyWindow(item.hwnd) };
        }
        self.last_token = 0;
        drop(guard);
    }

    /// Ensures the pool has room for one more row, destroying a hidden child
    /// when it is full. Returns `false` only when every pooled child is wanted.
    fn reserve(&mut self) -> bool {
        if self.items.len() < MAX_ROWS {
            return true;
        }
        let Some(index) = self.items.iter().position(|item| !item.wanted) else {
            return false;
        };
        let item = self.items.swap_remove(index);
        // SAFETY: the child belongs to this thread and is no longer referenced.
        unsafe { DestroyWindow(item.hwnd) };
        true
    }
}

/// Runs an invocation posted by a row child of the pane at `pane`.
///
/// Takes a raw pointer instead of `&mut MenuPane`: opening a submenu borrows
/// the parent pane again through the session, so no `&mut` to it may be alive
/// across the dispatch.
pub(crate) fn invoke_row(pane: *mut MenuPane, token: usize) {
    if pane.is_null() {
        return;
    }
    // Snapshot from the pane with short-lived borrows only.
    let (session_ptr, hwnd, depth, key, index) = unsafe {
        let view = &*pane;
        let Some(key) = view.accessible.key(token) else {
            return;
        };
        let Some(index) = row_index(&view.entries, key) else {
            return;
        };
        // The row must still be on screen under the current scroll offset.
        if view.visible_row_local_rect(index).is_none() {
            return;
        }
        (view.session, view.hwnd, view.depth, key, index)
    };
    if session_ptr.is_null() {
        return;
    }
    enum RowAction {
        Command(u32),
        Submenu(Vec<MenuEntry>),
    }
    let action = unsafe {
        let entries: &[MenuEntry] = &(*pane).entries;
        match entries.get(index) {
            Some(MenuEntry::Item { id, .. }) => Some(RowAction::Command(*id)),
            Some(MenuEntry::Submenu { items, .. }) => Some(RowAction::Submenu(items.clone())),
            _ => None,
        }
    };
    let Some(action) = action else {
        return;
    };
    // SAFETY: the modal loop keeps the session alive while its panes exist;
    // `pane` is one of that session's panes and is not borrowed above.
    unsafe {
        let session = &mut *session_ptr;
        if session.done.load(Ordering::Acquire) || !session.is_own_pane(hwnd) {
            return;
        }
        match action {
            RowAction::Command(id) => {
                session.selected_id = Some(id);
                session.done.store(true, Ordering::Release);
                // Announce the invoked row; submenu opening announces the
                // destination row itself.
                (&*pane).accessible.announce_focus(key);
            }
            RowAction::Submenu(items) => session.open_submenu_from(depth, index, items, true),
        }
    }
}

/// Subclass procedure of a row child: paints nothing, is transparent to
/// hit-testing, keeps keyboard focus on the owning pane, and turns a
/// programmatic click into an invocation posted to that pane.
unsafe extern "system" fn row_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    token: usize,
) -> LRESULT {
    // SAFETY: called by the system for a live child window of a popup pane.
    unsafe {
        match msg {
            WM_PAINT => {
                ValidateRect(hwnd, std::ptr::null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_SETFOCUS => {
                // The pane owns keyboard handling. Prefer the session root:
                // this row's submenu may be destroyed while the focus change
                // is in flight, and the root outlives every submenu.
                let parent = GetParent(hwnd);
                let mut target = parent;
                if !parent.is_null() {
                    let pane = GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut MenuPane;
                    if !pane.is_null() {
                        let session = (*pane).session;
                        if !session.is_null() && !(*session).root.is_null() {
                            target = (*(*session).root).hwnd;
                        }
                    }
                }
                if !target.is_null() {
                    SetFocus(target);
                }
                0
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                // Focus was redirected above, but forward a key that raced the
                // redirect so the menu never loses it.
                let parent = GetParent(hwnd);
                if !parent.is_null() {
                    SendMessageW(parent, msg, wparam, lparam);
                }
                0
            }
            BM_CLICK => {
                let parent = GetParent(hwnd);
                if !parent.is_null() {
                    PostMessageW(parent, WM_APP_MENU_ACCESSIBLE_INVOKE, token, 0);
                }
                0
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}
