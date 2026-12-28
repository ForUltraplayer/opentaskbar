// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::menu::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSubMenu, PostMessageW};

pub fn to_app_icon(icon: MenuIcon) -> Option<AppIcon> {
    Some(match icon {
        MenuIcon::None => return None,
        MenuIcon::Search => AppIcon::Search,
        MenuIcon::Settings => AppIcon::Settings,
        MenuIcon::Activity => AppIcon::Activity,
        MenuIcon::Folder => AppIcon::Folder,
        MenuIcon::Terminal => AppIcon::Terminal,
        MenuIcon::Shield => AppIcon::Shield,
        MenuIcon::Play => AppIcon::Play,
        MenuIcon::Monitor => AppIcon::Monitor,
        MenuIcon::Refresh => AppIcon::RefreshCw,
        MenuIcon::Power => AppIcon::Power,
        MenuIcon::Plus => AppIcon::Plus,
        MenuIcon::Pin => AppIcon::Pin,
        MenuIcon::Close => AppIcon::Close,
        MenuIcon::Trash => AppIcon::Trash2,
        MenuIcon::ChevronLeft => AppIcon::ChevronLeft,
        MenuIcon::ChevronRight => AppIcon::ChevronRight,
        MenuIcon::Layers => AppIcon::Layers,
        MenuIcon::Profile => AppIcon::Profile,
        MenuIcon::Group => AppIcon::Group,
        MenuIcon::EditDock => AppIcon::NavDock,
        MenuIcon::Tray => AppIcon::TrayChevron,
        MenuIcon::Drive => AppIcon::Drive,
        MenuIcon::SignOut => AppIcon::SignOut,
        MenuIcon::Bell => AppIcon::Bell,
        MenuIcon::Focus => AppIcon::Moon,
    })
}

pub fn take_explicit_menu_origin() -> Option<MenuOrigin> {
    EXPLICIT_MENU_ORIGIN.with(|slot| slot.borrow_mut().take())
}

/// Runs `f` with popup menus anchored to an explicit screen point. Kept as a
/// scoped override because the menu-building wrappers in other modules call
/// [`show_popup_menu_with_anchor`] directly.
pub fn with_explicit_menu_origin<R>(
    point: POINT,
    anchor: Option<MenuAnchor>,
    f: impl FnOnce() -> R,
) -> R {
    EXPLICIT_MENU_ORIGIN.with(|slot| {
        let previous = slot.borrow_mut().replace(MenuOrigin { point, anchor });
        let result = f();
        *slot.borrow_mut() = previous;
        result
    })
}

/// Monitor/DPI probe point must be the *same* point used for menu alignment.
/// Historically the pill-anchor center was used here while the cursor supplied
/// the popup coordinates, which picked the wrong monitor on multi-DPI setups.
#[must_use]
pub fn menu_monitor_point(point: POINT, anchor: Option<MenuAnchor>) -> POINT {
    let _ = anchor;
    point
}

/// A pane must have either a D2D render target or a DComp glass foreground with
/// text formats before it is shown; otherwise it is an invisible blocking HWND.
#[must_use]
pub fn has_renderer(d2d_ready: bool, glass_formats_ready: bool) -> bool {
    d2d_ready || glass_formats_ready
}

/// High bit marks a command as `WM_SYSCOMMAND` (target application's system menu).
/// Consumed by `dock::tray` and the window picker through the public APIs below.
pub const NATIVE_SYS_COMMAND_FLAG: u32 = 0x8000_0000;

/// Standard Win32 `WM_SYSCOMMAND` identifiers masked with `0xFFF0` per MSDN
/// (the four low-order bits are reserved for internal system use).
const SC_SIZE: u32 = 0xF000;
const SC_MOVE: u32 = 0xF010;
const SC_MINIMIZE: u32 = 0xF020;
const SC_MAXIMIZE: u32 = 0xF030;
const SC_CLOSE: u32 = 0xF060;
const SC_RESTORE: u32 = 0xF120;

pub fn encode_native_command(id: u32, system: bool) -> u32 {
    if system {
        id | NATIVE_SYS_COMMAND_FLAG
    } else {
        id & !NATIVE_SYS_COMMAND_FLAG
    }
}

/// Returns `true` when `encoded_id` is a standard Windows system menu window
/// management command (`SC_SIZE`, `SC_MOVE`, `SC_MINIMIZE`, `SC_MAXIMIZE`,
/// `SC_CLOSE`, `SC_RESTORE`) originating from `GetSystemMenu`.
///
/// Filtering uses stable Win32 command IDs and the `NATIVE_SYS_COMMAND_FLAG`
/// source bit (never localized labels), so it works across all Windows locales
/// while preserving custom app-added system commands (`< 0xF000`) and all
/// application menu bar items (`GetMenu`).
#[must_use]
pub fn is_standard_window_syscommand(encoded_id: u32) -> bool {
    if encoded_id & NATIVE_SYS_COMMAND_FLAG == 0 {
        return false;
    }
    let raw = (encoded_id & !NATIVE_SYS_COMMAND_FLAG) & 0xFFF0;
    matches!(
        raw,
        SC_SIZE | SC_MOVE | SC_MINIMIZE | SC_MAXIMIZE | SC_CLOSE | SC_RESTORE
    )
}

/// Removes standard Windows system menu window commands (`SC_SIZE`..`SC_RESTORE`,
/// `SC_CLOSE`) from a native menu tree, drops submenus that become empty, and
/// collapses leading, trailing, and consecutive duplicate separators.
#[must_use]
pub fn filter_standard_system_commands(entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            MenuEntry::Item { id, .. } if is_standard_window_syscommand(id) => {}
            MenuEntry::Submenu { icon, label, items } => {
                let filtered = filter_standard_system_commands(items);
                if !filtered.is_empty() {
                    out.push(MenuEntry::Submenu {
                        icon,
                        label,
                        items: filtered,
                    });
                }
            }
            MenuEntry::Separator => {
                if !out.is_empty() && !matches!(out.last(), Some(MenuEntry::Separator)) {
                    out.push(MenuEntry::Separator);
                }
            }
            item @ MenuEntry::Item { .. } => out.push(item),
        }
    }
    while matches!(out.last(), Some(MenuEntry::Separator)) {
        out.pop();
    }
    out
}

/// A raw item read from a Win32 menu tree, before it becomes a `MenuEntry`.
/// Keeping this layer pure makes nested parsing testable without real HWNDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NativeMenuNode {
    Command {
        id: u32,
        label: String,
        system: bool,
    },
    Popup {
        label: String,
        children: Vec<NativeMenuNode>,
    },
    Separator,
}

/// Maximum recursion depth for native menus (top level is 0). Deep Windows
/// menus are truncated instead of risking unbounded recursion on malformed data.
pub(crate) const NATIVE_MENU_MAX_DEPTH: usize = 3;
/// Hard cap on the number of emitted menu rows across the whole native tree.
pub(crate) const NATIVE_MENU_MAX_ITEMS: usize = 128;

fn clean_native_label(raw: &[u16]) -> Option<String> {
    let text = String::from_utf16_lossy(raw)
        .replace('&', "")
        .trim()
        .to_owned();
    (!text.is_empty()).then_some(text)
}

/// Pure tree → menu conversion: preserves command ids (including the
/// `NATIVE_SYS_COMMAND_FLAG` system bit) and builds nested submenu entries.
pub(crate) fn build_native_entries(nodes: Vec<NativeMenuNode>) -> Vec<MenuEntry> {
    let mut budget = NATIVE_MENU_MAX_ITEMS;
    build_native_entries_inner(nodes, 0, &mut budget)
}

fn build_native_entries_inner(
    nodes: Vec<NativeMenuNode>,
    depth: usize,
    budget: &mut usize,
) -> Vec<MenuEntry> {
    let mut out = Vec::new();
    for node in nodes {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        match node {
            NativeMenuNode::Command { id, label, system } => {
                // App-provided entries have no icon of their own by default.
                out.push(MenuEntry::item(
                    encode_native_command(id, system),
                    MenuIcon::None,
                    label,
                ));
            }
            NativeMenuNode::Popup { label, children } => {
                if depth + 1 >= NATIVE_MENU_MAX_DEPTH {
                    // At the depth limit, hoist the children in place so their
                    // commands stay reachable instead of vanishing entirely.
                    let flat = build_native_entries_inner(children, depth + 1, budget);
                    out.extend(flat);
                } else {
                    let items = build_native_entries_inner(children, depth + 1, budget);
                    if !items.is_empty() {
                        out.push(MenuEntry::submenu(MenuIcon::None, label, items));
                    }
                }
            }
            NativeMenuNode::Separator => out.push(MenuEntry::Separator),
        }
    }
    out
}

/// Reads the target window's own `GetMenu` / `GetSystemMenu` commands (reference
/// `ApplicationWindowMenu.cs`), recursing into popup submenus.
///
/// Public entry point used by `dock::tray`, the window picker and their tests.
pub fn native_app_menu_entries(target_hwnd: usize) -> Vec<MenuEntry> {
    if target_hwnd == 0 {
        return Vec::new();
    }
    let hwnd = target_hwnd as HWND;
    let mut nodes = Vec::new();
    let mut budget = NATIVE_MENU_MAX_ITEMS;
    // SAFETY: `hwnd` is a caller-supplied live window; menu handles belong to it.
    // Menu handles are only used synchronously while the window is alive.
    unsafe {
        for (menu, system) in [(GetMenu(hwnd), false), (GetSystemMenu(hwnd, 0), true)] {
            if menu.is_null() || budget == 0 {
                continue;
            }
            nodes.extend(read_native_menu_nodes(menu, system, 0, &mut budget));
        }
    }
    build_native_entries(nodes)
}

/// Reads one Win32 menu (and its popups) into the pure node tree while sharing
/// `budget` across the entire traversal so deep/wide trees stop before extra
/// Win32 queries or allocations.
///
/// # Safety
/// `menu` must be a live HMENU (or popup) belonging to the target window.
unsafe fn read_native_menu_nodes(
    menu: HWND,
    system: bool,
    depth: usize,
    budget: &mut usize,
) -> Vec<NativeMenuNode> {
    if menu.is_null() || depth > NATIVE_MENU_MAX_DEPTH || *budget == 0 {
        return Vec::new();
    }
    // SAFETY: all calls below operate on `menu` (or a popup obtained from it),
    // which the caller guarantees is a live menu handle for this window.
    unsafe {
        let mut out = Vec::new();
        let count = GetMenuItemCount(menu).max(0) as usize;
        for pos in 0..count.min(64) {
            if *budget == 0 {
                break;
            }
            let mut label = vec![0u16; 128];
            let len = GetMenuStringW(
                menu,
                pos as u32,
                label.as_mut_ptr(),
                label.len() as i32,
                MF_BYPOSITION,
            );
            let id = GetMenuItemID(menu, pos as i32);
            if id == u32::MAX {
                // SAFETY: `pos` was validated by GetMenuItemCount on the same menu.
                let submenu = GetSubMenu(menu, pos as i32);
                if !submenu.is_null() {
                    if let Some(label) = clean_native_label(&label[..len.max(0) as usize]) {
                        *budget -= 1;
                        // SAFETY: popup handles returned by GetSubMenu belong to the same live menu tree.
                        let children = read_native_menu_nodes(submenu, system, depth + 1, budget);
                        out.push(NativeMenuNode::Popup { label, children });
                    } else {
                        // SAFETY: popup handles returned by GetSubMenu belong to the same live menu tree.
                        let children = read_native_menu_nodes(submenu, system, depth + 1, budget);
                        out.extend(children);
                    }
                } else if len == 0 {
                    *budget -= 1;
                    out.push(NativeMenuNode::Separator);
                }
                continue;
            }
            let Some(label) = clean_native_label(&label[..len.max(0) as usize]) else {
                continue;
            };
            *budget -= 1;
            out.push(NativeMenuNode::Command { id, label, system });
        }
        out
    }
}

/// Executes a native menu command on the target window via `WM_COMMAND` / `WM_SYSCOMMAND`.
/// Used by the same dock/window-picker call sites as [`native_app_menu_entries`].
///
/// The command is posted, as Explorer does: a synchronous send would freeze the dock for as
/// long as the app runs the command, e.g. while its "close?" confirmation dialog stays open.
/// Returns whether the command was queued.
pub fn invoke_native_app_command(target_hwnd: usize, command_id: u32) -> bool {
    if target_hwnd == 0 {
        return false;
    }
    let system = command_id & NATIVE_SYS_COMMAND_FLAG != 0;
    let command = command_id & !NATIVE_SYS_COMMAND_FLAG;
    let message = if system { WM_SYSCOMMAND } else { WM_COMMAND };
    // SAFETY: posting a standard command message; a destroyed window only makes it fail.
    unsafe { PostMessageW(target_hwnd as HWND, message, command as usize, 0) != 0 }
}

/// Translates a pane-local row rect into screen coordinates using the pane's
/// own stored rect, no `GetWindowRect`/`WindowFromPoint` round trip needed.
pub fn screen_row_rect(pane_rect: &RECT, row_rect: &RECT) -> RECT {
    RECT {
        left: pane_rect.left + row_rect.left,
        top: pane_rect.top + row_rect.top,
        right: pane_rect.left + row_rect.right,
        bottom: pane_rect.top + row_rect.bottom,
    }
}

/// Pure lifetime policy for a hover submenu. Returns `true` when the submenu
/// must be closed for the current pointer position.
///
/// The pointer is kept alive while it is over the parent submenu row, the
/// horizontal bridge to the submenu, or the submenu pane itself. During grace,
/// the whole parent pane is also considered "in transit", this covers the
/// padding strip between the row rect and the submenu's left edge, where the
/// parent receives `WM_MOUSEMOVE` with no hovered row before the pointer ever
/// reaches the submenu HWND. Outside those rects the submenu closes promptly.
pub fn should_close_submenu(
    submenu_open: bool,
    elapsed_ms_since_open: Option<u64>,
    pointer_screen: Option<(i32, i32)>,
    parent_rect: Option<RECT>,
    parent_row_rect: Option<RECT>,
    submenu_rect: Option<RECT>,
    grace_ms: u64,
) -> bool {
    if !submenu_open {
        return false;
    }
    let Some((x, y)) = pointer_screen else {
        // Pointer position is unavailable (e.g. `GetCursorPos` failed): do not
        // keep an orphaned submenu alive without any hit-test information.
        return true;
    };
    if submenu_rect.is_some_and(|r| pt_in_rect(&r, x, y)) {
        return false;
    }
    if parent_row_rect.is_some_and(|r| pt_in_rect(&r, x, y)) {
        return false;
    }
    // The horizontal bridge is safe for as long as the submenu is open, not
    // just during the first 200 ms. This also handles a submenu flipped left.
    if let (Some(row), Some(sub)) = (parent_row_rect, submenu_rect) {
        let bridge_left = row.left.min(sub.right);
        let bridge_right = row.right.max(sub.left);
        if x >= bridge_left && x < bridge_right && y >= row.top && y < row.bottom {
            return false;
        }
    }
    !(elapsed_ms_since_open.is_some_and(|ms| ms <= grace_ms)
        && parent_rect.is_some_and(|r| pt_in_rect(&r, x, y)))
}

/// Row indices that can receive keyboard selection. Separators are skipped so
/// arrow keys never park the highlight on dead space.
#[must_use]
pub fn selectable_indices(entries: &[MenuEntry]) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| match entry {
            MenuEntry::Separator => None,
            MenuEntry::Item { .. } | MenuEntry::Submenu { .. } => Some(index),
        })
        .collect()
}

/// Moves the keyboard cursor over selectable rows, wrapping at both ends.
/// `None` starts at the first row going down, or the last row going up.
#[must_use]
pub fn keyboard_step(entries: &[MenuEntry], current: Option<usize>, delta: isize) -> Option<usize> {
    let rows = selectable_indices(entries);
    if rows.is_empty() {
        return None;
    }
    let len = rows.len();
    let Some(current) = current else {
        // No cursor yet: down starts at the first row, up at the last one.
        return Some(if delta < 0 { rows[len - 1] } else { rows[0] });
    };
    let Some(position) = rows.iter().position(|&row| row == current) else {
        // Stale cursor on a separator: resume at the nearest selectable row in
        // the requested direction (no second step is applied).
        let insertion = rows.partition_point(|&row| row <= current);
        return Some(if delta < 0 {
            rows[insertion.saturating_sub(1)]
        } else {
            rows[insertion.min(len - 1)]
        });
    };
    Some(rows[step_index(position, len, delta, StepMode::Wrap)])
}

/// Keyboard target for page/Home/End navigation. Up/Down keep the wrapping
/// single-step behaviour; PageUp/PageDown move by `page_rows` (clamped to the
/// ends, never wrapping past them); Home/End jump to the first/last selectable
/// row so the final item (e.g. Exit) is always reachable.
#[must_use]
pub fn menu_keyboard_target(
    entries: &[MenuEntry],
    current: Option<usize>,
    action: MenuKeyAction,
    page_rows: usize,
) -> Option<usize> {
    if !matches!(
        action,
        MenuKeyAction::Up
            | MenuKeyAction::Down
            | MenuKeyAction::PageUp
            | MenuKeyAction::PageDown
            | MenuKeyAction::Home
            | MenuKeyAction::End
    ) {
        return current;
    }
    let rows = selectable_indices(entries);
    if rows.is_empty() {
        return None;
    }
    let len = rows.len();
    let page = page_rows.max(1);
    match action {
        MenuKeyAction::Home => Some(rows[0]),
        MenuKeyAction::End => Some(rows[len - 1]),
        MenuKeyAction::Up | MenuKeyAction::Down => {
            keyboard_step(entries, current, delta_for(action))
        }
        MenuKeyAction::PageUp | MenuKeyAction::PageDown => {
            let delta = delta_for(action) * page as isize;
            let Some(current) = current else {
                return Some(if action == MenuKeyAction::PageUp {
                    rows[len - 1]
                } else {
                    rows[0]
                });
            };
            // A stale cursor on a separator resumes at the nearest row, then
            // the page delta is applied from that position.
            let position = rows
                .iter()
                .position(|&row| row == current)
                .unwrap_or_else(|| rows.partition_point(|&row| row <= current));
            let next = (position as isize + delta).clamp(0, len as isize - 1) as usize;
            Some(rows[next])
        }
        _ => current,
    }
}

fn delta_for(action: MenuKeyAction) -> isize {
    match action {
        MenuKeyAction::Up | MenuKeyAction::PageUp => -1,
        _ => 1,
    }
}

/// `WM_CLOSE` must never reach `DefWindowProcW` while the modal loop still owns
/// pane pointers; it ends the session so cleanup destroys every pane exactly once.
#[must_use]
pub fn menu_close_action(msg: u32) -> MenuCloseAction {
    if msg == WM_CLOSE {
        MenuCloseAction::EndSession
    } else {
        MenuCloseAction::None
    }
}
