//! Screen-reader elements for the custom-painted flyouts.
//!
//! Flyout rows, tiles, icons and actions that have a name (tray icon-grid
//! cells, header and button actions, app-group tiles and title, folder-stack
//! rows) get a real `BUTTON` child window carrying that name, so assistive
//! technology sees a named, invokable control at the right place. Tray list
//! exposes named children for `tray` (including `AppRow` entries and their
//! pin/stop/close actions), `screen_time_panel`, `power_mode_panel`,
//! `wireless_battery_panel`, `stack:*`, `AppTileGrid`, and `EditableTitle`.
//! The children paint nothing and are
//! transparent to hit-testing: the flyout keeps all drawing, pointer and
//! keyboard handling.
use super::model::{FlyoutTargetKey, flyout_target_id, flyout_target_key};
use crate::flyout::*;
use opentaskbar_core::i18n as loc;
use opentaskbar_platform::win32_helpers::set_window_long_ptr;
use std::borrow::Cow;
use windows_sys::Win32::Graphics::Gdi::ValidateRect;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, EVENT_OBJECT_FOCUS, GWLP_ID, GetDlgItem, HTTRANSPARENT, OBJID_CLIENT, SetWindowTextW,
    WM_APP, WM_NCHITTEST, WS_CHILD, WS_VISIBLE,
};

/// Posted to the flyout when assistive technology invokes an element; `wparam`
/// is the element's token. Tokens are never reused, unlike hit-target ids.
pub(crate) const WM_APP_ACCESSIBLE_INVOKE: u32 = WM_APP + 0x0B;

#[derive(Debug)]
struct Item {
    token: usize,
    key: FlyoutTargetKey<String>,
    id: u32,
    name: String,
    rect: (i32, i32, i32, i32),
    hwnd: usize,
}

#[derive(Debug, Default)]
pub(crate) struct AccessibleItems {
    items: Vec<Item>,
    last_token: usize,
}

/// Whether this flyout needs the screen-reader bridge: the tray, app group
/// and folder-stack flyouts paint every row themselves, so assistive
/// technology would otherwise see only an empty popup.
pub(crate) fn mirrors_targets(tag: &str, spec: &FlyoutSpec) -> bool {
    tag == "tray"
        || is_screen_time_panel(spec)
        || has_power_mode_panel(spec)
        || is_wireless_battery_panel(spec)
        || tag.starts_with("stack:")
        // App group flyouts carry their id as the tag; their spec is the
        // editable title plus the member tile grid.
        || spec.blocks.iter().any(|block| {
            matches!(
                block,
                FlyoutBlock::AppTileGrid(_) | FlyoutBlock::EditableTitle { .. }
            )
        })
}

/// Accessible name of the target `id`, or `None` when it gets no element.
pub(crate) fn accessible_name(spec: &FlyoutSpec, id: u32) -> Option<&str> {
    spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::ScreenTimePanel(panel) => {
            if id >= SCREEN_TIME_ROW_BASE {
                panel
                    .apps
                    .get((id - SCREEN_TIME_ROW_BASE) as usize)
                    .map(|row| row.accessible_name.as_str())
            } else {
                panel
                    .days
                    .get(id.checked_sub(SCREEN_TIME_DAY_BASE)? as usize)
                    .map(|day| day.accessible_name.as_str())
            }
        }
        FlyoutBlock::WirelessBatteryPanel(panel) => match id {
            WIRELESS_BATTERY_BT_SETTINGS_ID => Some(panel.bt_settings_accessible_name.as_str()),
            WIRELESS_BATTERY_BACK_ID => Some(panel.back_label.as_str()),
            WIRELESS_BATTERY_REFRESH_ID => Some(panel.refresh_accessible_name.as_str()),
            WIRELESS_BATTERY_SETTINGS_ID => Some(panel.settings_accessible_name.as_str()),
            WIRELESS_BATTERY_DETAIL_HIDE_ID => Some(panel.hide_accessible_name.as_str()),
            WIRELESS_BATTERY_EMPTY_ACTION_ID => Some(panel.empty_action_label.as_str()),
            WIRELESS_BATTERY_EMPTY_BT_SETTINGS_ID => Some(panel.empty_bt_settings_label.as_str()),
            WIRELESS_BATTERY_UNDO_HIDE_ID => panel.toast.as_ref().map(|t| t.undo_label.as_str()),
            WIRELESS_BATTERY_CHART_ID => Some(panel.chart_labels.chart_accessible_name.as_str()),
            id if (WIRELESS_BATTERY_BUD_TAB_BASE..WIRELESS_BATTERY_BUD_TAB_BASE + 3)
                .contains(&id) =>
            {
                let WirelessFlyoutView::Detail(dev_idx) = panel.view else {
                    return None;
                };
                panel
                    .devices
                    .get(dev_idx)
                    .and_then(|d| d.earbuds.as_ref())
                    .and_then(|parts| parts.get((id - WIRELESS_BATTERY_BUD_TAB_BASE) as usize))
                    .map(|part| part.accessible_name.as_str())
            }
            id if (WIRELESS_BATTERY_HIDE_BASE..WIRELESS_BATTERY_HIDE_BASE + 32).contains(&id) => {
                panel
                    .devices
                    .get((id - WIRELESS_BATTERY_HIDE_BASE) as usize)
                    .map(|dev| dev.hide_accessible_name.as_str())
            }
            id if (WIRELESS_BATTERY_CARD_BASE..WIRELESS_BATTERY_CARD_BASE + 32).contains(&id) => {
                panel
                    .devices
                    .get((id - WIRELESS_BATTERY_CARD_BASE) as usize)
                    .map(|dev| dev.accessible_name.as_str())
            }
            _ => None,
        },
        FlyoutBlock::TrayIconGrid(cells) => cells
            .iter()
            .find(|cell| cell.id == id)
            .map(|cell| cell.name.as_str()),
        FlyoutBlock::HeaderAction {
            id: action, label, ..
        } if *action == id => Some(label),
        FlyoutBlock::ButtonBar(buttons) => buttons
            .iter()
            .find(|button| button.id == id)
            .map(|button| button.label.as_ref()),
        FlyoutBlock::ActionRow { id: row, title, .. } if *row == id => Some(title),
        FlyoutBlock::AppTileGrid(tiles) => tiles
            .iter()
            .find(|tile| tile.id == id)
            .map(|tile| tile.title.as_str()),
        FlyoutBlock::EditableTitle {
            id: title_id,
            title,
            ..
        } if *title_id == id => Some(title),
        FlyoutBlock::TextInput {
            id: field, label, ..
        } if *field == id => Some(label),
        FlyoutBlock::PowerModePanel(panel) => panel.accessible_name_for(id),
        _ => None,
    })
}

/// Name of target `id` for the screen-reader bridge: the borrowed block name,
/// plus owned names whose label comes from the catalog. `accessible_name`
/// stays borrowed for its callers; the edit glyph is the only owned case.
fn element_name(spec: &FlyoutSpec, id: u32) -> Option<Cow<'_, str>> {
    if let Some(name) = accessible_name(spec, id) {
        return Some(Cow::Borrowed(name));
    }
    spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::EditableTitle { edit_id, .. } if *edit_id == id => {
            Some(Cow::Borrowed(loc::t(loc::Key::Edit)))
        }
        _ => None,
    })
}

/// Tray-host-only name for a Background Apps list row or one of its trailing
/// actions. `accessible_name` deliberately leaves list rows alone because its
/// borrowed contract is shared with other flyouts and pinned by tests.
fn tray_row_accessible_name(spec: &FlyoutSpec, id: u32) -> Option<Cow<'_, str>> {
    for block in &spec.blocks {
        let FlyoutBlock::AppRow {
            id: row,
            title,
            pin_id,
            pinned,
            stop_id,
            close_id,
            ..
        } = block
        else {
            continue;
        };
        if *row == id {
            return Some(Cow::Borrowed(title.as_str()));
        }
        let key = if *pin_id == id {
            Some(if *pinned {
                loc::Key::UnpinTrayIcon
            } else {
                loc::Key::PinTrayIcon
            })
        } else if *stop_id == Some(id) {
            Some(loc::Key::Terminate)
        } else if *close_id == Some(id) {
            Some(loc::Key::CloseWindow)
        } else {
            None
        };
        if let Some(key) = key {
            return Some(Cow::Borrowed(loc::t(key)));
        }
    }
    None
}

fn element_key(spec: &FlyoutSpec, id: u32) -> Option<FlyoutTargetKey<&str>> {
    if let Some(panel) = power_mode_panel(spec) {
        return panel
            .accessible_name_for(id)
            .map(|_| FlyoutTargetKey::action(id));
    }
    flyout_target_key(spec, id)
}

fn element_id(spec: &FlyoutSpec, key: FlyoutTargetKey<&str>) -> Option<u32> {
    if let Some(panel) = power_mode_panel(spec) {
        let id = key.action_id()?;
        return panel.accessible_name_for(id).is_some().then_some(id);
    }
    flyout_target_id(spec, key)
}

impl AccessibleItems {
    /// Hit-target id an invocation carrying `token` activates in `spec`, or
    /// `None` when its icon or button is no longer there.
    pub(crate) fn invocation_target(&self, token: usize, spec: &FlyoutSpec) -> Option<u32> {
        let item = self.items.iter().find(|item| item.token == token)?;
        element_id(spec, item.key.as_key())
    }

    /// Brings the child windows in line with the painted targets. Does nothing,
    /// and allocates nothing, while names and positions are unchanged.
    pub(crate) fn sync(
        &mut self,
        hwnd: HWND,
        spec: &FlyoutSpec,
        targets: &[HitTarget],
        scroll: i32,
    ) {
        let wanted = || {
            targets.iter().filter_map(|target| {
                let name = element_name(spec, target.id)
                    .or_else(|| tray_row_accessible_name(spec, target.id))?;
                let key = element_key(spec, target.id)?;
                let scroll = if target.in_header() { 0 } else { scroll };
                let rc = target.rect;
                Some((
                    target.id,
                    key,
                    name,
                    (
                        rc.left,
                        rc.top - scroll,
                        rc.right - rc.left,
                        rc.bottom - rc.top,
                    ),
                ))
            })
        };
        let unchanged = wanted().count() == self.items.len()
            && wanted()
                .zip(&self.items)
                .all(|((id, key, name, rect), item)| {
                    id == item.id
                        && key == item.key.as_key()
                        && name.as_ref() == item.name.as_str()
                        && rect == item.rect
                });
        if unchanged {
            return;
        }
        let mut previous = std::mem::take(&mut self.items);
        for (id, key, name, rect) in wanted() {
            let reused = previous
                .iter()
                .position(|item| item.key.as_key() == key)
                .map(|index| previous.swap_remove(index));
            let text = wide(name.as_ref());
            let (child, token) = if let Some(item) = reused {
                let child = item.hwnd as HWND;
                // SAFETY: `child` is a live child of this thread's flyout window and
                // `text` is NUL-terminated for the duration of the calls.
                unsafe {
                    if item.name.as_str() != name.as_ref() {
                        SetWindowTextW(child, text.as_ptr());
                    }
                    if item.id != id {
                        set_window_long_ptr(child, GWLP_ID, id as isize);
                    }
                    SetWindowPos(
                        child,
                        std::ptr::null_mut(),
                        rect.0,
                        rect.1,
                        rect.2,
                        rect.3,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                (child, item.token)
            } else {
                self.last_token += 1;
                let token = self.last_token;
                let class = wide(
                    if is_screen_time_panel(spec) && id >= SCREEN_TIME_ROW_BASE {
                        "STATIC"
                    } else {
                        "BUTTON"
                    },
                );
                // SAFETY: standard child-window creation under this thread's flyout
                // window; both strings are NUL-terminated and outlive the call.
                unsafe {
                    let child = CreateWindowExW(
                        0,
                        class.as_ptr(),
                        text.as_ptr(),
                        WS_CHILD | WS_VISIBLE,
                        rect.0,
                        rect.1,
                        rect.2,
                        rect.3,
                        hwnd,
                        id as usize as _,
                        GetModuleHandleW(std::ptr::null()),
                        std::ptr::null(),
                    );
                    if child.is_null() {
                        continue;
                    }
                    if SetWindowSubclass(child, Some(element_proc), 1, token) == 0 {
                        DestroyWindow(child);
                        continue;
                    }
                    (child, token)
                }
            };
            self.items.push(Item {
                token,
                key: key.to_owned_key(),
                id,
                name: name.into_owned(),
                rect,
                hwnd: child as usize,
            });
        }
        for item in previous {
            // SAFETY: the child belongs to this thread and is no longer referenced.
            unsafe {
                DestroyWindow(item.hwnd as HWND);
            }
        }
    }
}

/// Tells assistive technology that keyboard focus moved to target `id`. The
/// flyout keeps the real keyboard focus.
pub(crate) fn announce_focus(hwnd: HWND, id: u32) {
    if hwnd.is_null() {
        return;
    }
    // SAFETY: looks up a child of this thread's flyout window by control id and
    // raises a notification for it; neither call retains pointers.
    unsafe {
        let child = GetDlgItem(hwnd, id as i32);
        if !child.is_null() {
            NotifyWinEvent(EVENT_OBJECT_FOCUS, child, OBJID_CLIENT, 0);
        }
    }
}

unsafe extern "system" fn element_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    token: usize,
) -> LRESULT {
    // SAFETY: called by the system for a live child window of the flyout.
    unsafe {
        match msg {
            WM_PAINT => {
                ValidateRect(hwnd, std::ptr::null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            BM_CLICK => {
                let parent = windows_sys::Win32::UI::WindowsAndMessaging::GetParent(hwnd);
                PostMessageW(parent, WM_APP_ACCESSIBLE_INVOKE, token, 0);
                0
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}
