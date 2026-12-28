//! Native popup context menus for the dock, tray, folder stacks, widgets,
//! and jump lists, rendered with the shared design tokens.
//!
//! Extracted from the app crate's `platform::win32` glue so the flyout/menu
//! popup layer owns its context menus. Widget-label localization is injected
//! by the caller (`widget_settings_label`) to keep the app widget registry
//! out of this crate.
// Legacy Win32 FFI glue; new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::borrow_as_ptr, clippy::ref_as_ptr)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::fn_params_excessive_bools)]

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use opentaskbar_platform::win32_helpers::dpi_scale;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MF_DISABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    PostMessageW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenuEx,
};

use opentaskbar_core::dynamic_island::{self, WidgetPlacementTarget};
use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, IconStyle};
use opentaskbar_platform::jumplist::broker::{
    JUMPLIST_ICON_WORKER_ACTIVE, JUMPLIST_SYNC_WAIT_BUDGET, jump_list_key,
    resolve_jump_list_bounded,
};
use opentaskbar_platform::monitors::MonitorInfo;

use crate::menu::{self, BorderStyle, MenuEntry, MenuIcon};

const MENU_SEARCH: u32 = 999;
const MENU_FOCUS_MODE: u32 = 998;
const MENU_SETTINGS: u32 = 1000;
const MENU_TASKMGR: u32 = 1001;
const MENU_EXPLORER: u32 = 1002;
const MENU_TERMINAL: u32 = 1003;
const MENU_TERMINAL_ADMIN: u32 = 1004;
const MENU_RUN: u32 = 1005;
const MENU_SHOW_DESKTOP: u32 = 1006;
const MENU_RESTORE: u32 = 1007;
const MENU_EXIT: u32 = 1008;
const MENU_DEV_MGMT: u32 = 1009;
const MENU_DISK_MGMT: u32 = 1010;
const MENU_COMP_MGMT: u32 = 1011;
const MENU_EVENT_VWR: u32 = 1012;
const MENU_NET_CONN: u32 = 1013;
const MENU_LOCK_PC: u32 = 1014;
const MENU_SIGN_OUT: u32 = 1015;
const MENU_RESTART_PC: u32 = 1016;
const MENU_SHUTDOWN_PC: u32 = 1017;
const MENU_SLEEP_PC: u32 = 1018;
const MENU_NOTIFICATION_CENTER: u32 = 1019;
const MENU_CONTROL_CENTER: u32 = 1020;
const MENU_SCHEDULE_SHUTDOWN_PC: u32 = 1021;
const MENU_TRAY_OVERFLOW: u32 = 1022;
const MENU_EDIT_DOCK: u32 = 1023;
const MENU_NEW_GROUP: u32 = 1024;
const MENU_GROUP_EDIT_BASE: u32 = 1040;
const MENU_GROUP_EDIT_MAX: u32 = 5999;

const MENU_PROFILE_APPLY_BASE: u32 = 6000;
const MENU_PROFILE_APPLY_MAX: u32 = 6199;
const MENU_PROFILE_SAVE_NEW: u32 = 6201;
const MENU_PROFILE_DELETE_BASE: u32 = 6500;
const MENU_PROFILE_DELETE_MAX: u32 = 6699;
/// Profiles listed per submenu: one slot per id in the apply range. Longer lists keep the
/// first 200 profiles; the rest stay stored but are not shown.
const MENU_PROFILE_LIMIT: usize = (MENU_PROFILE_APPLY_MAX - MENU_PROFILE_APPLY_BASE + 1) as usize;
const MENU_STACK_ADD_DOWNLOADS: u32 = 6301;
const MENU_STACK_ADD_DESKTOP: u32 = 6302;
const MENU_STACK_ADD_DOCUMENTS: u32 = 6303;
pub const MENU_STACK_ADD_CUSTOM: u32 = 6304;
const MENU_STACK_REMOVE_BASE: u32 = 6400;
const MENU_STACK_REMOVE_MAX: u32 = 6499;

const APP_MENU_NEW_WINDOW: u32 = 2002;
const APP_MENU_ADMIN: u32 = 2003;
const APP_MENU_TOGGLE_PIN: u32 = 2004;
const APP_MENU_CLOSE: u32 = 2005;
const APP_MENU_TERMINATE: u32 = 2006;
const APP_MENU_CREATE_GROUP: u32 = 2007;
const APP_MENU_RENAME_GROUP: u32 = 2008;
const APP_MENU_MINIMIZE: u32 = 2009;
const APP_MENU_RESTORE: u32 = 2010;
const APP_MENU_EDIT_GROUP: u32 = 2011;
const APP_MENU_UNGROUP: u32 = 2012;
const APP_MENU_ICON_STYLE_GLOBAL: u32 = 2100;
const APP_MENU_ICON_STYLE_BASE: u32 = 2101;
const APP_MENU_ADD_GROUP_BASE: u32 = 2600;
const APP_MENU_ADD_GROUP_MAX: u32 = 5999;
const JUMPLIST_ID_BASE: u32 = 2300;
const JUMPLIST_ID_MAX: u32 = 2399;
/// The clicked app's own `GetMenu` / `GetSystemMenu` commands are remapped into
/// this range so they cannot collide with dock/jumplist ids.
const APP_NATIVE_MENU_ID_BASE: u32 = 2400;
const APP_NATIVE_MENU_ID_MAX: u32 = 2599;
struct JumpListIconWorkerGuard;

impl Drop for JumpListIconWorkerGuard {
    fn drop(&mut self) {
        JUMPLIST_ICON_WORKER_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
    }
}

thread_local! {
    static APP_NATIVE_MENU_COMMANDS: RefCell<HashMap<u32, u32>> = RefCell::new(HashMap::new());
}

const TV_MENU_PREV: u32 = 3001;
const TV_MENU_NEXT: u32 = 3002;
const TV_MENU_NEW: u32 = 3003;
const TV_MENU_VIEW: u32 = 3004;

const BIN_MENU_OPEN: u32 = 4001;
const BIN_MENU_EMPTY: u32 = 4002;

const STACK_MENU_OPEN: u32 = 4101;
const STACK_MENU_ADD: u32 = 4102;
const STACK_MENU_MANAGE: u32 = 4103;
const STACK_MENU_REMOVE: u32 = 4104;
const STACK_MENU_CONTENTS: u32 = 4105;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]

pub enum RecycleBinAction {
    None,
    Open,
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderStackAction {
    OpenInExplorer,
    ShowContents,
    AddFolder,
    RemoveFromDock,
    ManageInSettings,
    None,
}

const MENU_WIDGET_SETTINGS: u32 = 5000;
const MENU_WIDGET_SECONDARY: u32 = 5001;
const MENU_WIDGET_REMOVE: u32 = 5002;
const MENU_SCREENSHOT_INSTANT: u32 = 5003;
const MENU_SCREENSHOT_RECORD: u32 = 5004;
const MENU_SCREENSHOT_SNIP: u32 = 5005;
const MENU_ISLAND_ALL: u32 = 5100;
const MENU_ISLAND_TASKBAR: u32 = 5101;
const MENU_ISLAND_MOVE_EARLIER: u32 = 5102;
const MENU_ISLAND_MOVE_LATER: u32 = 5103;
const MENU_ISLAND_TOGGLE_DETAILS: u32 = 5104;
const MENU_ISLAND_TOGGLE_PIN: u32 = 5105;
const MENU_ISLAND_DISPLAY_BASE: u32 = 5200;
const MENU_ISLAND_DISPLAY_MAX: u32 = 5299;

/// Group member tile right-click menu (group flyout).
const GROUP_MEMBER_MENU_REMOVE: u32 = 4200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WidgetContextAction {
    None,
    OpenSettings,
    Secondary,
    Remove,
    ScreenshotInstant,
    ScreenshotRecord,
    ScreenshotSnip,
    PlaceAllDisplays,
    PlaceOnDisplay(usize),
    MoveToTaskbar,
    MoveEarlier,
    MoveLater,
    ToggleIslandDetails,
    ToggleIslandPin,
    Dock(ContextAction),
}

#[allow(clippy::too_many_arguments)]
fn widget_menu_entries(
    widget_id: &str,
    secondary_label: Option<&str>,
    monitors: &[MonitorInfo],
    island_expanded: Option<bool>,
    can_move_earlier: bool,
    can_move_later: bool,
    settings: &DockSettings,
    widget_settings_label: &str,
) -> Vec<MenuEntry> {
    let in_island = island_expanded.is_some();
    let current_target = settings
        .dynamic_island_placements
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(widget_id))
        .map(|(_, v)| v.as_str());
    let current_targets =
        current_target.map(|target| dynamic_island::widget_placement_targets(Some(target)));

    let mut placement_items = Vec::new();
    if !monitors.is_empty() {
        let all_checked = current_targets
            .as_ref()
            .is_some_and(|targets| targets.island == WidgetPlacementTarget::All);
        let all_label = if all_checked {
            Cow::Owned(format!("✓ {}", loc::t(loc::Key::DynamicIslandAllDisplays)))
        } else {
            Cow::Borrowed(loc::t(loc::Key::DynamicIslandAllDisplays))
        };
        placement_items.push(MenuEntry::item(
            MENU_ISLAND_ALL,
            MenuIcon::Monitor,
            all_label,
        ));
        placement_items.push(MenuEntry::Separator);
        for (idx, mon) in monitors.iter().enumerate().take(100) {
            let checked = current_targets
                .as_ref()
                .is_some_and(|targets| match &targets.island {
                    WidgetPlacementTarget::Display(display) => {
                        display.eq_ignore_ascii_case(mon.settings_id())
                    }
                    WidgetPlacementTarget::Displays(displays) => displays
                        .iter()
                        .any(|display| display.eq_ignore_ascii_case(mon.settings_id())),
                    WidgetPlacementTarget::AllExcept(displays) => !displays
                        .iter()
                        .any(|display| display.eq_ignore_ascii_case(mon.settings_id())),
                    WidgetPlacementTarget::Disabled | WidgetPlacementTarget::All => false,
                });
            let label = if checked {
                format!("✓ {}", mon.display_label())
            } else {
                mon.display_label()
            };
            placement_items.push(MenuEntry::item(
                MENU_ISLAND_DISPLAY_BASE + idx as u32,
                MenuIcon::Monitor,
                label,
            ));
        }
    }
    if current_target.is_some() {
        if !placement_items.is_empty() {
            placement_items.push(MenuEntry::Separator);
        }
        placement_items.push(MenuEntry::item(
            MENU_ISLAND_TASKBAR,
            MenuIcon::Layers,
            loc::t(loc::Key::DynamicIslandMoveToTaskbar),
        ));
    }

    let mut entries = Vec::new();
    if widget_id.eq_ignore_ascii_case("screenshot") {
        entries.push(MenuEntry::item(
            MENU_SCREENSHOT_INSTANT,
            MenuIcon::Monitor,
            loc::t(loc::Key::ScreenshotInstantTitle),
        ));
        entries.push(MenuEntry::with_shortcut(
            MENU_SCREENSHOT_RECORD,
            MenuIcon::Play,
            loc::t(loc::Key::ScreenshotRecordTitle),
            "Win+Shift+R",
        ));
        entries.push(MenuEntry::with_shortcut(
            MENU_SCREENSHOT_SNIP,
            MenuIcon::Layers,
            loc::t(loc::Key::ScreenshotSnipTitle),
            "Win+Shift+S",
        ));
        entries.push(MenuEntry::Separator);
    }
    entries.push(MenuEntry::item(
        MENU_WIDGET_SETTINGS,
        MenuIcon::Settings,
        widget_settings_label.to_owned(),
    ));
    if let Some(expanded) = island_expanded {
        entries.push(MenuEntry::item(
            MENU_ISLAND_TOGGLE_DETAILS,
            MenuIcon::Layers,
            loc::t(if expanded {
                "DynamicIslandCollapse"
            } else {
                "DynamicIslandExpand"
            }),
        ));
        let pin_label = loc::t(loc::Key::DynamicIslandPin);
        entries.push(MenuEntry::item(
            MENU_ISLAND_TOGGLE_PIN,
            MenuIcon::Pin,
            if settings.dynamic_island_pinned() {
                Cow::Owned(format!("✓ {pin_label}"))
            } else {
                Cow::Borrowed(pin_label)
            },
        ));
    }
    if !placement_items.is_empty() {
        entries.push(MenuEntry::submenu(
            MenuIcon::Monitor,
            loc::t(loc::Key::DynamicIslandShowOn),
            placement_items,
        ));
    }
    if in_island && (can_move_earlier || can_move_later) {
        if can_move_earlier {
            entries.push(MenuEntry::item(
                MENU_ISLAND_MOVE_EARLIER,
                MenuIcon::ChevronLeft,
                loc::t(loc::Key::DynamicIslandMoveEarlier),
            ));
        }
        if can_move_later {
            entries.push(MenuEntry::item(
                MENU_ISLAND_MOVE_LATER,
                MenuIcon::ChevronRight,
                loc::t(loc::Key::DynamicIslandMoveLater),
            ));
        }
    }
    if let Some(label) = secondary_label {
        entries.push(MenuEntry::item(
            MENU_WIDGET_SECONDARY,
            MenuIcon::Refresh,
            label.to_owned(),
        ));
    }
    entries.push(MenuEntry::destructive(
        MENU_WIDGET_REMOVE,
        MenuIcon::Trash,
        loc::t(loc::Key::RemoveWidget),
    ));
    entries
}

fn map_widget_context_action(id: u32) -> WidgetContextAction {
    match id {
        MENU_WIDGET_SETTINGS => WidgetContextAction::OpenSettings,
        MENU_WIDGET_SECONDARY => WidgetContextAction::Secondary,
        MENU_WIDGET_REMOVE => WidgetContextAction::Remove,
        MENU_SCREENSHOT_INSTANT => WidgetContextAction::ScreenshotInstant,
        MENU_SCREENSHOT_RECORD => WidgetContextAction::ScreenshotRecord,
        MENU_SCREENSHOT_SNIP => WidgetContextAction::ScreenshotSnip,
        MENU_ISLAND_ALL => WidgetContextAction::PlaceAllDisplays,
        MENU_ISLAND_TASKBAR => WidgetContextAction::MoveToTaskbar,
        MENU_ISLAND_MOVE_EARLIER => WidgetContextAction::MoveEarlier,
        MENU_ISLAND_MOVE_LATER => WidgetContextAction::MoveLater,
        MENU_ISLAND_TOGGLE_DETAILS => WidgetContextAction::ToggleIslandDetails,
        MENU_ISLAND_TOGGLE_PIN => WidgetContextAction::ToggleIslandPin,
        id @ MENU_ISLAND_DISPLAY_BASE..=MENU_ISLAND_DISPLAY_MAX => {
            WidgetContextAction::PlaceOnDisplay((id - MENU_ISLAND_DISPLAY_BASE) as usize)
        }
        id => match map_context_action(id) {
            ContextAction::None => WidgetContextAction::None,
            act => WidgetContextAction::Dock(act),
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub fn show_widget_context_menu(
    hwnd: usize,
    is_dark: bool,
    widget_id: &str,
    secondary_label: Option<&str>,
    monitors: &[MonitorInfo],
    island_expanded: Option<bool>,
    can_move_earlier: bool,
    can_move_later: bool,
    settings: &DockSettings,
    anchor: Option<crate::menu::MenuAnchor>,
    widget_settings_label: &str,
) -> WidgetContextAction {
    let entries = widget_menu_entries(
        widget_id,
        secondary_label,
        monitors,
        island_expanded,
        can_move_earlier,
        can_move_later,
        settings,
        widget_settings_label,
    );
    let chosen = menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0);
    map_widget_context_action(chosen)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextAction {
    None,
    Search,
    /// Applies the profile named `name`; `index` is only the menu-time position.
    ApplyProfile {
        index: usize,
        name: String,
    },
    SaveNewProfile,
    /// Deletes the profile named `name`; `index` is only the menu-time position and is
    /// re-verified against the name before anything is removed.
    DeleteProfile {
        index: usize,
        name: String,
    },
    AddStack(&'static str),
    AddCustomFolderStack,
    /// Removes the stack folder matching `path`; `index` is only the menu-time position.
    RemoveStack {
        index: usize,
        path: String,
    },
    ToggleFocusMode,
    /// Opens the app-group editor to create a new group.
    NewGroup,
    /// Opens the app-group editor for the group with `id`.
    EditAppGroup {
        index: usize,
        id: String,
    },
    /// Enters dock edit mode on the dock that opened the menu.
    EditDock,
    Settings,
    TaskManager,
    FileExplorer,
    Terminal,
    TerminalAdmin,
    RunDialog,
    Notifications,
    ControlCenter,
    /// Opens (or closes) the Windows notification-area overflow of hidden icons.
    TrayOverflow,
    DeviceManager,
    DiskManagement,
    ComputerManagement,
    EventViewer,
    NetworkConnections,
    LockWorkstation,
    SignOut,
    RestartComputer,
    ShutDownComputer,
    ScheduleShutdown,
    SleepComputer,
    ShowDesktop,
    RestoreTaskbar,
    Exit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppContextAction {
    None,
    Open,
    NewWindow,
    RunAsAdmin,
    TogglePin,
    CreateGroup,
    /// Adds the clicked app to the existing group with `id`.
    AddToGroup {
        index: usize,
        id: String,
    },
    /// Opens the app-group editor in edit mode for the clicked group tile.
    EditGroup,
    RenameGroup,
    /// Dissolves the clicked group while keeping its apps on the dock.
    Ungroup,
    /// Sets or clears a per-app icon appearance override (`None` = use shared look).
    SetIconStyle(Option<IconStyle>),
    Minimize,
    Restore,
    Close,
    Terminate,
    /// Invoke a command from the clicked application's own menu on its window.
    NativeAppCommand(usize, u32),
    Dock(ContextAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskViewAction {
    None,
    PreviousDesktop,
    NextDesktop,
    NewDesktop,
    TaskView,
}

fn app_menu_add_group_action(id: u32, group_ids: &[String]) -> Option<AppContextAction> {
    let index = id.checked_sub(APP_MENU_ADD_GROUP_BASE)? as usize;
    if index > (APP_MENU_ADD_GROUP_MAX - APP_MENU_ADD_GROUP_BASE) as usize {
        return None;
    }
    group_ids
        .get(index)
        .map(|group_id| AppContextAction::AddToGroup {
            index,
            id: group_id.clone(),
        })
}

fn map_icon_style_action(id: u32) -> Option<AppContextAction> {
    if id == APP_MENU_ICON_STYLE_GLOBAL {
        return Some(AppContextAction::SetIconStyle(None));
    }
    let idx = id.checked_sub(APP_MENU_ICON_STYLE_BASE)? as usize;
    IconStyle::ALL
        .get(idx)
        .copied()
        .map(|style| AppContextAction::SetIconStyle(Some(style)))
}

fn map_context_action(id: u32) -> ContextAction {
    match id {
        MENU_SEARCH => ContextAction::Search,
        // Positional ranges carry menu-time identities resolved in
        // `show_dock_context_menu_with_entries` against the displayed snapshot.
        MENU_PROFILE_APPLY_BASE..=MENU_PROFILE_APPLY_MAX
        | MENU_PROFILE_DELETE_BASE..=MENU_PROFILE_DELETE_MAX
        | MENU_STACK_REMOVE_BASE..=MENU_STACK_REMOVE_MAX
        | MENU_GROUP_EDIT_BASE..=MENU_GROUP_EDIT_MAX => ContextAction::None,
        MENU_PROFILE_SAVE_NEW => ContextAction::SaveNewProfile,
        MENU_STACK_ADD_DOWNLOADS => ContextAction::AddStack("Downloads"),
        MENU_STACK_ADD_DESKTOP => ContextAction::AddStack("Desktop"),
        MENU_STACK_ADD_DOCUMENTS => ContextAction::AddStack("Documents"),
        MENU_STACK_ADD_CUSTOM => ContextAction::AddCustomFolderStack,
        MENU_FOCUS_MODE => ContextAction::ToggleFocusMode,
        MENU_NEW_GROUP => ContextAction::NewGroup,
        MENU_EDIT_DOCK => ContextAction::EditDock,
        MENU_SETTINGS => ContextAction::Settings,
        MENU_TASKMGR => ContextAction::TaskManager,
        MENU_EXPLORER => ContextAction::FileExplorer,
        MENU_TERMINAL => ContextAction::Terminal,
        MENU_TERMINAL_ADMIN => ContextAction::TerminalAdmin,
        MENU_RUN => ContextAction::RunDialog,
        MENU_NOTIFICATION_CENTER => ContextAction::Notifications,
        MENU_CONTROL_CENTER => ContextAction::ControlCenter,
        MENU_TRAY_OVERFLOW => ContextAction::TrayOverflow,
        MENU_DEV_MGMT => ContextAction::DeviceManager,
        MENU_DISK_MGMT => ContextAction::DiskManagement,
        MENU_COMP_MGMT => ContextAction::ComputerManagement,
        MENU_EVENT_VWR => ContextAction::EventViewer,
        MENU_NET_CONN => ContextAction::NetworkConnections,
        MENU_LOCK_PC => ContextAction::LockWorkstation,
        MENU_SIGN_OUT => ContextAction::SignOut,
        MENU_RESTART_PC => ContextAction::RestartComputer,
        MENU_SHUTDOWN_PC => ContextAction::ShutDownComputer,
        MENU_SCHEDULE_SHUTDOWN_PC => ContextAction::ScheduleShutdown,
        MENU_SLEEP_PC => ContextAction::SleepComputer,
        MENU_SHOW_DESKTOP => ContextAction::ShowDesktop,
        MENU_RESTORE => ContextAction::RestoreTaskbar,
        MENU_EXIT => ContextAction::Exit,
        _ => ContextAction::None,
    }
}

opentaskbar_core::translation_bundle! {
    struct DockMenuStrings {
        profile_new: loc::Key::ProfileNew,
        add_stack: loc::Key::AddStack,
        downloads: loc::Key::Downloads,
        desktop: loc::Key::Desktop,
        documents: loc::Key::Documents,
        profiles: loc::Key::Profiles,
        folder_stacks: loc::Key::FolderStacks,
        focus_mode: loc::Key::FocusMode,
        app_groups: loc::Key::AppGroups,
        new_group: loc::Key::NewGroup,
        dock_edit_enter: loc::Key::DockEditEnter,
        settings: loc::Key::Settings,
        search_apps: loc::Key::SearchApps,
        quick_settings_panel: loc::Key::QuickSettingsPanel,
        notification_center: loc::Key::NotificationCenter,
        windows_tray: loc::Key::WindowsTray,
        task_manager: loc::Key::TaskManager,
        show_desktop: loc::Key::ShowDesktop,
        restore_windows_taskbar: loc::Key::RestoreWindowsTaskbar,
        exit: loc::Key::Exit,
    }
}

opentaskbar_core::translation_bundle! {
    struct StartMenuStrings {
        task_manager: loc::Key::TaskManager,
        open_file_explorer: loc::Key::OpenFileExplorer,
        open_run_dialog: loc::Key::OpenRunDialog,
        quick_settings_panel: loc::Key::QuickSettingsPanel,
        notification_center: loc::Key::NotificationCenter,
        open_terminal: loc::Key::OpenTerminal,
        open_terminal_admin: loc::Key::OpenTerminalAdmin,
        open_device_manager: loc::Key::OpenDeviceManager,
        open_disk_management: loc::Key::OpenDiskManagement,
        open_computer_management: loc::Key::OpenComputerManagement,
        open_event_viewer: loc::Key::OpenEventViewer,
        open_network_connections: loc::Key::OpenNetworkConnections,
        show_desktop: loc::Key::ShowDesktop,
        lock_workstation: loc::Key::LockWorkstation,
        sign_out: loc::Key::SignOut,
        sleep_computer: loc::Key::SleepComputer,
        restart_computer: loc::Key::RestartComputer,
        shut_down_computer: loc::Key::ShutDownComputer,
    }
}

fn build_dock_menu_entries(settings: &DockSettings, extra: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let s = loc::t(DockMenuStrings::BUNDLE);
    let mut profile_items: Vec<MenuEntry> = settings
        .profiles
        .iter()
        .take(MENU_PROFILE_LIMIT)
        .enumerate()
        .map(|(i, p)| {
            let active = settings
                .active_profile
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(&p.name));
            if active {
                MenuEntry::with_shortcut(
                    MENU_PROFILE_APPLY_BASE + i as u32,
                    MenuIcon::Profile,
                    p.name.clone(),
                    loc::t(loc::Key::Active),
                )
            } else {
                MenuEntry::item(
                    MENU_PROFILE_APPLY_BASE + i as u32,
                    MenuIcon::Profile,
                    p.name.clone(),
                )
            }
        })
        .collect();
    if !profile_items.is_empty() {
        profile_items.push(MenuEntry::Separator);
    }
    profile_items.push(MenuEntry::item(
        MENU_PROFILE_SAVE_NEW,
        MenuIcon::Plus,
        s.profile_new,
    ));
    let mut removable = settings
        .profiles
        .iter()
        .take(MENU_PROFILE_LIMIT)
        .enumerate()
        .filter(|(_, profile)| {
            !settings
                .active_profile
                .as_deref()
                .is_some_and(|name| name.eq_ignore_ascii_case(&profile.name))
        })
        .peekable();
    if removable.peek().is_some() {
        profile_items.push(MenuEntry::Separator);
        for (index, profile) in removable {
            profile_items.push(MenuEntry::Item {
                id: MENU_PROFILE_DELETE_BASE + index as u32,
                icon: MenuIcon::Trash,
                image: None,
                label: Cow::Owned(profile.name.clone()),
                shortcut: Some(Cow::Borrowed(loc::t(loc::Key::ProfileDelete))),
                destructive: true,
            });
        }
    }

    let mut stack_items: Vec<MenuEntry> = settings
        .stack_folders
        .iter()
        .enumerate()
        .take(20)
        .map(|(i, path)| {
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(path);
            MenuEntry::destructive(
                MENU_STACK_REMOVE_BASE + i as u32,
                MenuIcon::Trash,
                format!("{} {name}", loc::t(loc::Key::WidgetRemove)),
            )
        })
        .collect();
    if !stack_items.is_empty() {
        stack_items.push(MenuEntry::Separator);
    }
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_CUSTOM,
        MenuIcon::Plus,
        s.add_stack,
    ));
    stack_items.push(MenuEntry::Separator);
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DOWNLOADS,
        MenuIcon::Folder,
        s.downloads,
    ));
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DESKTOP,
        MenuIcon::Folder,
        s.desktop,
    ));
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DOCUMENTS,
        MenuIcon::Folder,
        s.documents,
    ));

    // Group 1: Dock & Workspace (extra contextual entries first, when present)
    let mut entries = Vec::new();
    if !extra.is_empty() {
        entries.extend(extra);
        entries.push(MenuEntry::Separator);
    }
    entries.extend([
        MenuEntry::submenu(MenuIcon::Profile, s.profiles, profile_items),
        MenuEntry::submenu(MenuIcon::Folder, s.folder_stacks, stack_items),
        MenuEntry::item(
            MENU_FOCUS_MODE,
            MenuIcon::Focus,
            if settings.focus_mode {
                Cow::Owned(format!("{} ({})", s.focus_mode, loc::t(loc::Key::QuickOn)))
            } else {
                Cow::Borrowed(s.focus_mode)
            },
        ),
        if settings.app_groups.is_empty() {
            MenuEntry::item(MENU_NEW_GROUP, MenuIcon::Plus, s.new_group)
        } else {
            MenuEntry::submenu(MenuIcon::Group, s.app_groups, {
                let group_capacity = (MENU_GROUP_EDIT_MAX - MENU_GROUP_EDIT_BASE + 1) as usize;
                let mut items: Vec<_> = settings
                    .app_groups
                    .iter()
                    .take(group_capacity)
                    .enumerate()
                    .map(|(index, group)| {
                        MenuEntry::item(
                            MENU_GROUP_EDIT_BASE + index as u32,
                            MenuIcon::Group,
                            group.name.clone(),
                        )
                    })
                    .collect();
                if !items.is_empty() {
                    items.push(MenuEntry::Separator);
                }
                items.push(MenuEntry::item(MENU_NEW_GROUP, MenuIcon::Plus, s.new_group));
                items
            })
        },
        MenuEntry::item(MENU_EDIT_DOCK, MenuIcon::EditDock, s.dock_edit_enter),
        MenuEntry::item(MENU_SETTINGS, MenuIcon::Settings, s.settings),
    ]);

    // Group 2: Quick System Access
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::item(MENU_SEARCH, MenuIcon::Search, s.search_apps),
        MenuEntry::with_shortcut(
            MENU_CONTROL_CENTER,
            MenuIcon::Settings,
            s.quick_settings_panel,
            "Win+A",
        ),
        MenuEntry::with_shortcut(
            MENU_NOTIFICATION_CENTER,
            MenuIcon::Bell,
            s.notification_center,
            "Win+N",
        ),
        MenuEntry::item(MENU_TRAY_OVERFLOW, MenuIcon::Tray, s.windows_tray),
    ]);

    // Group 3: Windows Tools
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::with_shortcut(
            MENU_TASKMGR,
            MenuIcon::Activity,
            s.task_manager,
            "Ctrl+Shift+Esc",
        ),
        MenuEntry::with_shortcut(
            MENU_SHOW_DESKTOP,
            MenuIcon::Monitor,
            s.show_desktop,
            "Win+D",
        ),
        MenuEntry::item(MENU_RESTORE, MenuIcon::Refresh, s.restore_windows_taskbar),
    ]);

    // Group 4: Exit (always last, isolated by a separator)
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::destructive(MENU_EXIT, MenuIcon::Power, s.exit),
    ]);

    entries
}

/// Power-user / system menu opened only on right-clicking the Windows Start logo.
/// `scheduled_shutdown` is the pending scheduled-shutdown label (e.g.
/// `ShutdownAt 23:30`), shown in place of the plain schedule entry.
pub fn show_start_context_menu(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    scheduled_shutdown: Option<String>,
    anchor: Option<crate::menu::MenuAnchor>,
) -> ContextAction {
    let s = loc::t(StartMenuStrings::BUNDLE);
    let mut entries = vec![
        MenuEntry::with_shortcut(
            MENU_TASKMGR,
            MenuIcon::Activity,
            s.task_manager,
            "Ctrl+Shift+Esc",
        ),
        MenuEntry::with_shortcut(
            MENU_EXPLORER,
            MenuIcon::Folder,
            s.open_file_explorer,
            "Win+E",
        ),
        MenuEntry::with_shortcut(MENU_RUN, MenuIcon::Play, s.open_run_dialog, "Win+R"),
        MenuEntry::with_shortcut(
            MENU_CONTROL_CENTER,
            MenuIcon::Settings,
            s.quick_settings_panel,
            "Win+A",
        ),
        MenuEntry::with_shortcut(
            MENU_NOTIFICATION_CENTER,
            MenuIcon::Bell,
            s.notification_center,
            "Win+N",
        ),
        MenuEntry::item(MENU_TERMINAL, MenuIcon::Terminal, s.open_terminal),
        MenuEntry::item(MENU_TERMINAL_ADMIN, MenuIcon::Shield, s.open_terminal_admin),
        MenuEntry::Separator,
        MenuEntry::item(MENU_DEV_MGMT, MenuIcon::Settings, s.open_device_manager),
        MenuEntry::item(MENU_DISK_MGMT, MenuIcon::Drive, s.open_disk_management),
        MenuEntry::item(
            MENU_COMP_MGMT,
            MenuIcon::Monitor,
            s.open_computer_management,
        ),
        MenuEntry::item(MENU_EVENT_VWR, MenuIcon::Activity, s.open_event_viewer),
        MenuEntry::item(MENU_NET_CONN, MenuIcon::Refresh, s.open_network_connections),
        MenuEntry::Separator,
        MenuEntry::with_shortcut(
            MENU_SHOW_DESKTOP,
            MenuIcon::Monitor,
            s.show_desktop,
            "Win+D",
        ),
        MenuEntry::Separator,
        MenuEntry::with_shortcut(MENU_LOCK_PC, MenuIcon::Shield, s.lock_workstation, "Win+L"),
        MenuEntry::item(MENU_SIGN_OUT, MenuIcon::SignOut, s.sign_out),
        MenuEntry::item(MENU_SLEEP_PC, MenuIcon::Power, s.sleep_computer),
        MenuEntry::item(MENU_RESTART_PC, MenuIcon::Refresh, s.restart_computer),
    ];
    if settings.quick_power_actions_enabled() {
        entries.push(MenuEntry::item(
            MENU_SCHEDULE_SHUTDOWN_PC,
            MenuIcon::Power,
            scheduled_shutdown
                .map(Cow::Owned)
                .unwrap_or_else(|| Cow::Borrowed(loc::t(loc::Key::ScheduleShutdown))),
        ));
    }
    entries.push(MenuEntry::destructive(
        MENU_SHUTDOWN_PC,
        MenuIcon::Power,
        s.shut_down_computer,
    ));
    map_context_action(
        menu::show_popup_menu_with_anchor(
            hwnd,
            is_dark,
            &entries,
            BorderStyle::from_menu_settings(is_dark, settings),
            anchor,
        )
        .unwrap_or(0),
    )
}

/// Same dock menu with extra entries inserted into Group 1 (Quick System Access)
/// right after Notification Center, keeping Exit last. The raw chosen id is
/// returned alongside the mapped action so integration layers (native window
/// commands) can dispatch their own ids without colliding with the dock's
/// reserved `MENU_*` range.
pub fn show_dock_context_menu_with_entries(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    extra: Vec<MenuEntry>,
    anchor: Option<crate::menu::MenuAnchor>,
) -> (u32, ContextAction) {
    let entries = build_dock_menu_entries(settings, extra);
    // The modal menu pumps messages, so a reload can reorder or remove items
    // before it returns. Snapshot the identities the menu displays first.
    let profile_names: Vec<String> = settings
        .profiles
        .iter()
        .take(MENU_PROFILE_LIMIT)
        .map(|profile| profile.name.clone())
        .collect();
    let stack_paths: Vec<String> = settings
        .stack_folders
        .iter()
        .take((MENU_STACK_REMOVE_MAX - MENU_STACK_REMOVE_BASE + 1) as usize)
        .cloned()
        .collect();
    let group_ids: Vec<String> = settings
        .app_groups
        .iter()
        .take((MENU_GROUP_EDIT_MAX - MENU_GROUP_EDIT_BASE + 1) as usize)
        .map(|group| group.id.clone())
        .collect();
    let chosen = menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0);
    let action = dock_menu_identity_action(chosen, &profile_names, &stack_paths, &group_ids)
        .unwrap_or_else(|| map_context_action(chosen));
    (chosen, action)
}

/// Resolves positional dock-menu ids against the identities snapshotted before
/// the modal menu opened so a concurrent settings reload cannot shift a choice
/// onto a neighbouring profile, folder stack, or app group.
fn dock_menu_identity_action(
    id: u32,
    profile_names: &[String],
    stack_paths: &[String],
    group_ids: &[String],
) -> Option<ContextAction> {
    if (MENU_PROFILE_APPLY_BASE..=MENU_PROFILE_APPLY_MAX).contains(&id) {
        let index = (id - MENU_PROFILE_APPLY_BASE) as usize;
        return profile_names
            .get(index)
            .map(|name| ContextAction::ApplyProfile {
                index,
                name: name.clone(),
            });
    }
    if (MENU_PROFILE_DELETE_BASE..=MENU_PROFILE_DELETE_MAX).contains(&id) {
        let index = (id - MENU_PROFILE_DELETE_BASE) as usize;
        return profile_names
            .get(index)
            .map(|name| ContextAction::DeleteProfile {
                index,
                name: name.clone(),
            });
    }
    if (MENU_STACK_REMOVE_BASE..=MENU_STACK_REMOVE_MAX).contains(&id) {
        let index = (id - MENU_STACK_REMOVE_BASE) as usize;
        return stack_paths
            .get(index)
            .map(|path| ContextAction::RemoveStack {
                index,
                path: path.clone(),
            });
    }
    if (MENU_GROUP_EDIT_BASE..=MENU_GROUP_EDIT_MAX).contains(&id) {
        let index = (id - MENU_GROUP_EDIT_BASE) as usize;
        return group_ids
            .get(index)
            .map(|group_id| ContextAction::EditAppGroup {
                index,
                id: group_id.clone(),
            });
    }
    None
}

/// Outcome of [`show_app_jump_list_menu`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JumpListMenuOutcome {
    /// The menu was shown (the app published at least one Jump List entry).
    pub shown: bool,
    /// The user picked the shell-style "Close window" item.
    pub close_window: bool,
    /// The user picked the shell-style "Pin/Unpin" item.
    pub toggle_pin: bool,
}

/// Ids for the shell-added footer items (the app's own commands use small ids).
const JUMP_MENU_CLOSE: u32 = 0xFF00;
const JUMP_MENU_PIN: u32 = 0xFF01;

/// Shows the application's own Windows Jump List as a native Win32 menu at
/// `click_point`, followed by the shell-style footer items Windows adds to the
/// taskbar menu (Pin/Unpin, Close window), and invokes the selected command.
///
/// The menu is drawn by Win32 (no dock design). `outcome.shown` is `false` when
/// the app publishes no displayable Jump List, so the caller can fall back.
pub fn show_app_jump_list_menu(
    owner_hwnd: usize,
    app_window: Option<usize>,
    app_launch_path: &str,
    click_point: POINT,
    pinned: bool,
) -> JumpListMenuOutcome {
    show_app_jump_list_menu_at(
        owner_hwnd,
        app_window,
        app_launch_path,
        click_point,
        pinned,
        false,
        false,
    )
}

/// Like [`show_app_jump_list_menu`], with explicit alignment so menus anchored
/// to a bottom or right dock pill open cleanly away from the pill.
#[allow(clippy::too_many_arguments)]
pub fn show_app_jump_list_menu_at(
    owner_hwnd: usize,
    app_window: Option<usize>,
    app_launch_path: &str,
    click_point: POINT,
    pinned: bool,
    align_bottom: bool,
    align_right: bool,
) -> JumpListMenuOutcome {
    use opentaskbar_platform::jumplist;
    let mut outcome = JumpListMenuOutcome::default();
    let window = app_window.unwrap_or(0);
    let launch_path = app_launch_path.to_owned();
    let taskbar_generation = opentaskbar_platform::live_tray::taskbar_generation();
    let key = jump_list_key(window, &launch_path, taskbar_generation);
    let Some(list) = resolve_jump_list_bounded(
        &key,
        window,
        &launch_path,
        taskbar_generation,
        JUMPLIST_SYNC_WAIT_BUDGET,
    ) else {
        return outcome;
    };
    if list
        .list
        .groups
        .iter()
        .all(|group| group.entries.is_empty())
    {
        return outcome;
    }
    // SAFETY: standard Win32 menu construction; the handle is destroyed below.
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return outcome;
    }
    let mut commands: Vec<(u32, i32)> = Vec::new();
    let mut next_id = 1u32;
    for group in &list.list.groups {
        let header: Vec<u16> = group.title.encode_utf16().chain(Some(0)).collect();
        // Grey, disabled section label, like the shell's Pinned/Recent headings.
        // SAFETY: `header` is NUL-terminated and outlives the call.
        unsafe {
            AppendMenuW(
                menu,
                MF_STRING | MF_DISABLED | MF_GRAYED,
                0,
                header.as_ptr(),
            )
        };
        for entry in &group.entries {
            if entry.is_separator {
                // SAFETY: separator has no text payload.
                unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
                continue;
            }
            let label: Vec<u16> = entry.title.encode_utf16().chain(Some(0)).collect();
            // SAFETY: `label` is NUL-terminated and outlives the call.
            unsafe { AppendMenuW(menu, MF_STRING, next_id as usize, label.as_ptr()) };
            commands.push((next_id, entry.command_id));
            next_id += 1;
        }
        // SAFETY: separator has no text payload.
        unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
    }
    // Shell-style footer: Windows adds Pin/Unpin and Close window to the taskbar
    // menu on top of the app's Jump List.
    // SAFETY: separator has no text payload.
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
    let pin_label = if pinned {
        loc::t(loc::Key::Unpin)
    } else {
        loc::t(loc::Key::PinApplication)
    };
    let pin_label: Vec<u16> = pin_label.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `pin_label` is NUL-terminated and outlives the call.
    unsafe { AppendMenuW(menu, MF_STRING, JUMP_MENU_PIN as usize, pin_label.as_ptr()) };
    if app_window.is_some() {
        let close_label: Vec<u16> = loc::t(loc::Key::CloseWindow)
            .encode_utf16()
            .chain(Some(0))
            .collect();
        // SAFETY: `close_label` is NUL-terminated and outlives the call.
        unsafe {
            AppendMenuW(
                menu,
                MF_STRING,
                JUMP_MENU_CLOSE as usize,
                close_label.as_ptr(),
            )
        };
    }
    // The native menu dismisses on an outside click only while its owner is the
    // foreground window; the taskbar-button flow relies on the same contract.
    // SAFETY: `owner_hwnd` is the live dock window.
    unsafe { SetForegroundWindow(owner_hwnd as HWND) };
    // SAFETY: `menu` is a live popup menu owned by this function; the owner HWND
    // belongs to the dock and the coordinates are screen-space.
    let halign = if align_right {
        TPM_RIGHTALIGN
    } else {
        TPM_LEFTALIGN
    };
    let valign = if align_bottom {
        TPM_BOTTOMALIGN
    } else {
        TPM_TOPALIGN
    };
    let chosen = unsafe {
        TrackPopupMenuEx(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | halign | valign,
            click_point.x,
            click_point.y,
            owner_hwnd as HWND,
            std::ptr::null(),
        )
    };
    // SAFETY: wake the dock loop after the modal menu so hover/capture state
    // recovers; WM_NULL (0) is the documented no-op companion to TrackPopupMenu.
    unsafe { PostMessageW(owner_hwnd as HWND, 0, 0, 0) };
    // SAFETY: `menu` was created above and is no longer used.
    unsafe { DestroyMenu(menu) };
    match chosen as u32 {
        JUMP_MENU_PIN => outcome.toggle_pin = true,
        JUMP_MENU_CLOSE => outcome.close_window = true,
        id if id != 0 => {
            if let Some((_, command)) = commands.iter().find(|(cmd, _)| *cmd == id) {
                jumplist::invoke_command(list.list.session_id, *command, owner_hwnd);
            }
        }
        _ => {}
    }
    outcome.shown = true;
    outcome
}

/// Recursively remaps native app menu command IDs into
/// `APP_NATIVE_MENU_ID_BASE..=APP_NATIVE_MENU_ID_MAX` while preserving nested
/// submenu hierarchy and collapsing orphan separators.
fn remap_app_native_entries(
    entries: Vec<MenuEntry>,
    next_id: &mut u32,
    commands: &mut HashMap<u32, u32>,
) -> Vec<MenuEntry> {
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            MenuEntry::Item { id, label, .. } => {
                if *next_id > APP_NATIVE_MENU_ID_MAX {
                    break;
                }
                let mapped = *next_id;
                *next_id += 1;
                commands.insert(mapped, id);
                out.push(MenuEntry::item(mapped, MenuIcon::None, label));
            }
            MenuEntry::Submenu { label, items, .. } => {
                let mapped_items = remap_app_native_entries(items, next_id, commands);
                if !mapped_items.is_empty() {
                    out.push(MenuEntry::submenu(MenuIcon::None, label, mapped_items));
                }
            }
            MenuEntry::Separator => {
                if !out.is_empty() && !matches!(out.last(), Some(MenuEntry::Separator)) {
                    out.push(MenuEntry::Separator);
                }
            }
        }
    }
    while matches!(out.last(), Some(MenuEntry::Separator)) {
        out.pop();
    }
    out
}

/// Builds the two-section app context menu:
/// - Top (scrollable): Jump List entries/submenus followed by filtered
///   app-specific native menu entries. Empty when the app exposes no custom
///   actions (no empty top area and no orphan divider).
/// - Bottom (fixed, non-scrolling): OpenTaskbar standard actions in fixed order:
///   1. App groups submenu
///   2. Icon look submenu (single apps only)
///   3. New window
///   4. Run as administrator
///   5. Pin / Unpin
///   6. Minimize / Restore (when running)
///   7. Close window (when running)
///   8. Terminate (when running)
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_app_context_menu_sections(
    jump_entries: Vec<MenuEntry>,
    native_entries: Vec<MenuEntry>,
    pinned: bool,
    running: bool,
    minimized: bool,
    is_group: bool,
    groups: &[opentaskbar_core::settings::DockAppGroup],
    icon_style: Option<IconStyle>,
) -> (Vec<MenuEntry>, Vec<MenuEntry>) {
    let mut top = Vec::new();
    for entry in jump_entries {
        if matches!(entry, MenuEntry::Separator)
            && (top.is_empty() || matches!(top.last(), Some(MenuEntry::Separator)))
        {
            continue;
        }
        top.push(entry);
    }
    while matches!(top.last(), Some(MenuEntry::Separator)) {
        top.pop();
    }
    if !native_entries.is_empty() {
        if !top.is_empty() {
            top.push(MenuEntry::Separator);
        }
        top.extend(native_entries);
    }

    let group_menu = if is_group {
        MenuEntry::submenu(
            MenuIcon::Layers,
            loc::t(loc::Key::AppGroups),
            vec![
                MenuEntry::item(
                    APP_MENU_EDIT_GROUP,
                    MenuIcon::Settings,
                    loc::t(loc::Key::AppGroupEditGroup),
                ),
                MenuEntry::item(
                    APP_MENU_RENAME_GROUP,
                    MenuIcon::Layers,
                    loc::t(loc::Key::RenameGroup),
                ),
                MenuEntry::destructive(
                    APP_MENU_UNGROUP,
                    MenuIcon::Close,
                    loc::t(loc::Key::AppGroupUngroup),
                ),
            ],
        )
    } else {
        let group_capacity = (APP_MENU_ADD_GROUP_MAX - APP_MENU_ADD_GROUP_BASE + 1) as usize;
        let mut group_items: Vec<_> = groups
            .iter()
            .take(group_capacity)
            .enumerate()
            .map(|(index, group)| {
                MenuEntry::item(
                    APP_MENU_ADD_GROUP_BASE + index as u32,
                    MenuIcon::Layers,
                    group.name.clone(),
                )
            })
            .collect();
        if !group_items.is_empty() {
            group_items.push(MenuEntry::Separator);
        }
        group_items.push(MenuEntry::item(
            APP_MENU_CREATE_GROUP,
            MenuIcon::Layers,
            loc::t(loc::Key::NewGroup),
        ));
        MenuEntry::submenu(MenuIcon::Layers, loc::t(loc::Key::AppGroups), group_items)
    };
    let mut bottom = Vec::with_capacity(8);
    bottom.push(group_menu);
    if !is_group {
        let active_style = icon_style.map(IconStyle::resolved);
        let global_text = loc::t("AppIconStyleUseGlobal");
        let global_label = if active_style.is_none() {
            Cow::Owned(format!("✓ {global_text}"))
        } else {
            Cow::Borrowed(global_text)
        };
        let mut style_items = Vec::with_capacity(IconStyle::ALL.len() + 2);
        style_items.push(MenuEntry::item(
            APP_MENU_ICON_STYLE_GLOBAL,
            MenuIcon::Refresh,
            global_label,
        ));
        style_items.push(MenuEntry::Separator);
        for (idx, style) in IconStyle::ALL.iter().copied().enumerate() {
            let text = loc::t(style.label_key());
            let label = if active_style == Some(style) {
                Cow::Owned(format!("✓ {text}"))
            } else {
                Cow::Borrowed(text)
            };
            style_items.push(MenuEntry::item(
                APP_MENU_ICON_STYLE_BASE + idx as u32,
                MenuIcon::None,
                label,
            ));
        }
        bottom.push(MenuEntry::submenu(
            MenuIcon::Focus,
            loc::t("IconStyleMenu"),
            style_items,
        ));
    }
    bottom.extend([
        MenuEntry::with_shortcut(
            APP_MENU_NEW_WINDOW,
            MenuIcon::Plus,
            loc::t(loc::Key::NewInstance),
            "Shift+Click",
        ),
        MenuEntry::with_shortcut(
            APP_MENU_ADMIN,
            MenuIcon::Shield,
            loc::t(loc::Key::RunAsAdmin),
            "Ctrl+Shift",
        ),
        MenuEntry::item(
            APP_MENU_TOGGLE_PIN,
            MenuIcon::Pin,
            if pinned {
                loc::t(loc::Key::Unpin)
            } else {
                loc::t(loc::Key::PinApplication)
            },
        ),
    ]);
    if running {
        if minimized {
            bottom.push(MenuEntry::item(
                APP_MENU_RESTORE,
                MenuIcon::Play,
                loc::t(loc::Key::Restore),
            ));
        } else {
            bottom.push(MenuEntry::item(
                APP_MENU_MINIMIZE,
                MenuIcon::ChevronLeft,
                loc::t(loc::Key::Minimize),
            ));
        }
        bottom.push(MenuEntry::item(
            APP_MENU_CLOSE,
            MenuIcon::Close,
            loc::t(loc::Key::CloseWindow),
        ));
        bottom.push(MenuEntry::destructive(
            APP_MENU_TERMINATE,
            MenuIcon::Close,
            loc::t(loc::Key::Terminate),
        ));
    }

    (top, bottom)
}

/// Drops "End task" for a window whose process must not be ended, such as a
/// File Explorer window: it lives in the process that draws the desktop.
fn remove_terminate_entry(entries: &mut Vec<MenuEntry>) {
    entries
        .retain(|entry| !matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_TERMINATE));
}

#[allow(clippy::too_many_arguments)]
pub fn show_app_context_menu(
    hwnd: usize,
    app_window: Option<usize>,
    is_dark: bool,
    app_launch_path: &str,
    pinned: bool,
    running: bool,
    can_terminate: bool,
    is_group: bool,
    settings: &DockSettings,
    anchor: Option<crate::menu::MenuAnchor>,
    icon_style: Option<IconStyle>,
) -> AppContextAction {
    // Keep the command map and session local to this popup, including cancellation.
    let mut jump_entries = Vec::new();
    let mut jump_commands = HashMap::new();
    let mut jump_session = None;
    let mut jump_list_lease = None;
    let mut pending_jump_icons: Vec<(u32, opentaskbar_platform::jumplist::JumpListIconSource)> =
        Vec::new();
    // A closed pinned app must resolve its shortcut, not the dock's own HWND.
    let identity_hwnd = app_window.unwrap_or(0);
    let taskbar_generation = opentaskbar_platform::live_tray::taskbar_generation();
    let jump_list_key = jump_list_key(identity_hwnd, app_launch_path, taskbar_generation);
    let jump_list = resolve_jump_list_bounded(
        &jump_list_key,
        identity_hwnd,
        app_launch_path,
        taskbar_generation,
        JUMPLIST_SYNC_WAIT_BUDGET,
    );
    let initial_icon_px =
        opentaskbar_platform::icon_cache::jumplist_icon_px_for_dpi(dpi_scale(hwnd));
    if let Some(list) = jump_list {
        use opentaskbar_platform::jumplist::JumpListGroupKind;

        jump_list_lease = Some(list.clone());
        jump_session = Some(list.list.session_id);
        let mut next_id = JUMPLIST_ID_BASE;
        // Prioritize tasks over document destinations when the command budget is full.
        for group in list
            .list
            .groups
            .iter()
            .filter(|group| group.kind == JumpListGroupKind::Tasks)
            .chain(
                list.list
                    .groups
                    .iter()
                    .filter(|group| group.kind != JumpListGroupKind::Tasks),
            )
        {
            let mut items = Vec::new();
            for entry in &group.entries {
                if next_id > JUMPLIST_ID_MAX {
                    break;
                }
                if entry.is_separator {
                    if matches!(items.last(), Some(MenuEntry::Item { .. })) {
                        items.push(MenuEntry::Separator);
                    }
                    continue;
                }
                jump_commands.insert(next_id, entry.command_id);
                let cached_icon = entry.icon.clone().or_else(|| {
                    entry
                        .icon_source
                        .as_ref()
                        .and_then(|src| src.lookup_cached_icon(initial_icon_px))
                });
                let bitmap = cached_icon
                    .map(|icon| menu::MenuBitmap::new(icon.width, icon.height, icon.pixels));
                if bitmap.is_none()
                    && let Some(source) = entry.icon_source.clone()
                {
                    pending_jump_icons.push((next_id, source));
                }
                items.push(MenuEntry::item_with_image(
                    next_id,
                    MenuIcon::None,
                    bitmap,
                    entry.title.clone(),
                ));
                next_id += 1;
            }
            if matches!(items.last(), Some(MenuEntry::Separator)) {
                items.pop();
            }
            if items.is_empty() {
                continue;
            }
            if group.kind == JumpListGroupKind::Tasks {
                if !jump_entries.is_empty() {
                    jump_entries.push(MenuEntry::Separator);
                }
                jump_entries.extend(items);
            } else {
                jump_entries.push(MenuEntry::submenu(
                    MenuIcon::Folder,
                    group.title.clone(),
                    items,
                ));
            }
        }
    }

    // Merge the clicked application's own custom menu commands (filtering out
    // standard Windows system menu commands like Restore/Move/Size/Minimize/
    // Maximize/Close by stable Win32 SC_* command IDs).
    APP_NATIVE_MENU_COMMANDS.with(|commands| commands.borrow_mut().clear());
    let native_entries = if let Some(target) = app_window {
        let filtered = menu::filter_standard_system_commands(menu::native_app_menu_entries(target));
        let mut next_id = APP_NATIVE_MENU_ID_BASE;
        let mut mapped_commands = HashMap::new();
        let remapped = remap_app_native_entries(filtered, &mut next_id, &mut mapped_commands);
        APP_NATIVE_MENU_COMMANDS.with(|commands| *commands.borrow_mut() = mapped_commands);
        remapped
    } else {
        Vec::new()
    };

    let minimized = app_window.is_some_and(|w| {
        // SAFETY: `IsIconic` safely inspects any HWND value.
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsIconic(w as HWND) != 0 }
    });
    let (top_entries, mut bottom_entries) = build_app_context_menu_sections(
        jump_entries,
        native_entries,
        pinned,
        running,
        minimized,
        is_group,
        &settings.app_groups,
        icon_style,
    );
    if !can_terminate {
        remove_terminate_entry(&mut bottom_entries);
    }

    let icon_loader: Option<menu::MenuIconLoader> = if pending_jump_icons.is_empty() {
        None
    } else {
        Some(Box::new(move |root_hwnd, menu_dpi, tx, cancel| {
            if JUMPLIST_ICON_WORKER_ACTIVE
                .compare_exchange(
                    false,
                    true,
                    std::sync::atomic::Ordering::AcqRel,
                    std::sync::atomic::Ordering::Acquire,
                )
                .is_err()
            {
                // A previous menu's worker still owns a blocked shell call. Show
                // cached icons for this menu instead of stacking another thread.
                return;
            }
            let target_px = opentaskbar_platform::icon_cache::jumplist_icon_px_for_dpi(menu_dpi);
            let spawned = std::thread::Builder::new()
                .name("opentaskbar-jumplist-icons".into())
                .spawn(move || {
                    let _guard = JumpListIconWorkerGuard;
                    for (menu_id, source) in pending_jump_icons {
                        if cancel.load(std::sync::atomic::Ordering::Acquire) {
                            break;
                        }
                        if let Some(icon) = source.resolve_icon(target_px) {
                            let bitmap =
                                menu::MenuBitmap::new(icon.width, icon.height, icon.pixels);
                            if tx.send((menu_id, bitmap)).is_err() {
                                break;
                            }
                            // SAFETY: `PostMessageW` to a closed HWND is a safe no-op;
                            // `WM_MENU_ICONS_READY` carries no pointers in wparam/lparam.
                            unsafe {
                                PostMessageW(root_hwnd as HWND, menu::WM_MENU_ICONS_READY, 0, 0);
                            }
                        }
                    }
                });
            if spawned.is_err() {
                JUMPLIST_ICON_WORKER_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
            }
        }))
    };
    let group_ids: Vec<String> = settings
        .app_groups
        .iter()
        .take((APP_MENU_ADD_GROUP_MAX - APP_MENU_ADD_GROUP_BASE + 1) as usize)
        .map(|group| group.id.clone())
        .collect();
    let chosen = menu::show_popup_menu_with_sections_and_icons(
        hwnd,
        is_dark,
        &top_entries,
        &bottom_entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
        icon_loader,
    )
    .unwrap_or(0);
    let _jump_list_lease = jump_list_lease;
    match chosen {
        APP_MENU_NEW_WINDOW => AppContextAction::NewWindow,
        APP_MENU_ADMIN => AppContextAction::RunAsAdmin,
        APP_MENU_TOGGLE_PIN => AppContextAction::TogglePin,
        APP_MENU_CREATE_GROUP => AppContextAction::CreateGroup,
        id if app_menu_add_group_action(id, &group_ids).is_some() => {
            app_menu_add_group_action(id, &group_ids).unwrap_or(AppContextAction::None)
        }
        APP_MENU_EDIT_GROUP => AppContextAction::EditGroup,
        APP_MENU_RENAME_GROUP => AppContextAction::RenameGroup,
        APP_MENU_UNGROUP => AppContextAction::Ungroup,
        id if map_icon_style_action(id).is_some() => {
            map_icon_style_action(id).unwrap_or(AppContextAction::None)
        }
        APP_MENU_MINIMIZE => AppContextAction::Minimize,
        APP_MENU_RESTORE => AppContextAction::Restore,
        APP_MENU_CLOSE => AppContextAction::Close,
        APP_MENU_TERMINATE => AppContextAction::Terminate,
        id if (JUMPLIST_ID_BASE..=JUMPLIST_ID_MAX).contains(&id) => {
            if let (Some(session), Some(command)) = (jump_session, jump_commands.remove(&id)) {
                opentaskbar_platform::jumplist::invoke_command(session, command, hwnd);
            }
            AppContextAction::None
        }
        id if (APP_NATIVE_MENU_ID_BASE..=APP_NATIVE_MENU_ID_MAX).contains(&id) => {
            if let (Some(target), Some(command)) = (
                app_window,
                APP_NATIVE_MENU_COMMANDS.with(|commands| commands.borrow_mut().remove(&id)),
            ) {
                AppContextAction::NativeAppCommand(target, command)
            } else {
                AppContextAction::None
            }
        }
        id => match map_context_action(id) {
            ContextAction::None => AppContextAction::None,
            act => AppContextAction::Dock(act),
        },
    }
}

/// Entries of the small menu shown when a group member tile is right-clicked.
fn group_member_menu_entries() -> Vec<MenuEntry> {
    vec![MenuEntry::destructive(
        GROUP_MEMBER_MENU_REMOVE,
        MenuIcon::Close,
        loc::t(loc::Key::AppGroupRemoveMember),
    )]
}

/// Group member tile right-click menu. Returns `true` when the user asked to
/// remove that member from the group.
pub fn show_group_member_context_menu(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    anchor: Option<crate::menu::MenuAnchor>,
) -> bool {
    menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &group_member_menu_entries(),
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .is_some_and(|id| id == GROUP_MEMBER_MENU_REMOVE)
}

pub fn show_taskview_context_menu(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    anchor: Option<crate::menu::MenuAnchor>,
) -> TaskViewAction {
    let [prev, next, new_desktop, task_view] = loc::t([
        loc::Key::DesktopPrevious,
        loc::Key::DesktopNext,
        loc::Key::DesktopNew,
        loc::Key::DesktopTaskView,
    ]);
    let entries = vec![
        MenuEntry::item(TV_MENU_PREV, MenuIcon::ChevronLeft, prev),
        MenuEntry::item(TV_MENU_NEXT, MenuIcon::ChevronRight, next),
        MenuEntry::item(TV_MENU_NEW, MenuIcon::Plus, new_desktop),
        MenuEntry::Separator,
        MenuEntry::item(TV_MENU_VIEW, MenuIcon::Layers, task_view),
    ];
    match menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0)
    {
        TV_MENU_PREV => TaskViewAction::PreviousDesktop,
        TV_MENU_NEXT => TaskViewAction::NextDesktop,
        TV_MENU_NEW => TaskViewAction::NewDesktop,
        TV_MENU_VIEW => TaskViewAction::TaskView,
        _ => TaskViewAction::None,
    }
}

pub fn show_recycle_bin_context_menu(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    anchor: Option<crate::menu::MenuAnchor>,
) -> RecycleBinAction {
    let entries = vec![
        MenuEntry::item(
            BIN_MENU_OPEN,
            MenuIcon::Folder,
            loc::t(loc::Key::OpenRecycleBin),
        ),
        MenuEntry::Separator,
        MenuEntry::destructive(
            BIN_MENU_EMPTY,
            MenuIcon::Trash,
            loc::t(loc::Key::EmptyRecycleBin),
        ),
    ];
    match menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0)
    {
        BIN_MENU_OPEN => RecycleBinAction::Open,
        BIN_MENU_EMPTY => RecycleBinAction::Empty,
        _ => RecycleBinAction::None,
    }
}

fn folder_stack_menu_entries(folder_name: &str) -> Vec<MenuEntry> {
    let [
        open_in_explorer,
        show_contents,
        add_stack,
        settings,
        remove_stack,
    ] = loc::t([
        loc::Key::OpenFolderInExplorer,
        loc::Key::StackShowContents,
        loc::Key::AddStack,
        loc::Key::Settings,
        loc::Key::RemoveStack,
    ]);
    let trimmed = folder_name.trim();
    let open_label = if trimmed.is_empty() {
        Cow::Borrowed(open_in_explorer)
    } else {
        Cow::Owned(format!("{open_in_explorer} ({trimmed})"))
    };
    vec![
        MenuEntry::item(STACK_MENU_OPEN, MenuIcon::Folder, open_label),
        MenuEntry::item(STACK_MENU_CONTENTS, MenuIcon::Layers, show_contents),
        MenuEntry::Separator,
        MenuEntry::item(STACK_MENU_ADD, MenuIcon::Plus, add_stack),
        MenuEntry::item(STACK_MENU_MANAGE, MenuIcon::Settings, settings),
        MenuEntry::Separator,
        MenuEntry::destructive(STACK_MENU_REMOVE, MenuIcon::Trash, remove_stack),
    ]
}

pub fn show_folder_stack_context_menu(
    hwnd: usize,
    is_dark: bool,
    folder_name: &str,
    settings: &DockSettings,
    anchor: Option<crate::menu::MenuAnchor>,
) -> FolderStackAction {
    let entries = folder_stack_menu_entries(folder_name);
    match menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0)
    {
        STACK_MENU_OPEN => FolderStackAction::OpenInExplorer,
        STACK_MENU_CONTENTS => FolderStackAction::ShowContents,
        STACK_MENU_ADD => FolderStackAction::AddFolder,
        STACK_MENU_MANAGE => FolderStackAction::ManageInSettings,
        STACK_MENU_REMOVE => FolderStackAction::RemoveFromDock,
        _ => FolderStackAction::None,
    }
}

#[cfg(test)]
mod tests;
