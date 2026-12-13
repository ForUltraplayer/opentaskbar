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

use std::cell::RefCell;
use std::collections::HashMap;

use opentaskbar_platform::win32_helpers::dpi_scale;
use windows_sys::Win32::Foundation::{HWND, POINT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MF_DISABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    PostMessageW, SetForegroundWindow, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TPM_TOPALIGN, TrackPopupMenuEx,
};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;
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

const MENU_PROFILE_APPLY_BASE: u32 = 6000;
const MENU_PROFILE_APPLY_MAX: u32 = 6199;
const MENU_PROFILE_SAVE_NEW: u32 = 6201;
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
const MENU_ISLAND_ALL: u32 = 5100;
const MENU_ISLAND_TASKBAR: u32 = 5101;
const MENU_ISLAND_MOVE_EARLIER: u32 = 5102;
const MENU_ISLAND_MOVE_LATER: u32 = 5103;
const MENU_ISLAND_TOGGLE_DETAILS: u32 = 5104;
const MENU_ISLAND_TOGGLE_PIN: u32 = 5105;
const MENU_ISLAND_DISPLAY_BASE: u32 = 5200;
const MENU_ISLAND_DISPLAY_MAX: u32 = 5299;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidgetContextAction {
    None,
    OpenSettings,
    Secondary,
    Remove,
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

    let mut placement_items = Vec::new();
    if !monitors.is_empty() {
        let all_checked = current_target.is_some_and(|t| {
            t.eq_ignore_ascii_case(opentaskbar_core::settings::DYNAMIC_ISLAND_ALL_DISPLAYS)
        });
        let all_label = if all_checked {
            format!("✓ {}", loc::t("DynamicIslandAllDisplays"))
        } else {
            loc::t("DynamicIslandAllDisplays")
        };
        placement_items.push(MenuEntry::item(
            MENU_ISLAND_ALL,
            MenuIcon::Monitor,
            all_label,
        ));
        placement_items.push(MenuEntry::Separator);
        for (idx, mon) in monitors.iter().enumerate().take(100) {
            let checked = current_target.is_some_and(|t| t.eq_ignore_ascii_case(mon.settings_id()));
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
            loc::t("DynamicIslandMoveToTaskbar"),
        ));
    }

    let mut entries = vec![MenuEntry::item(
        MENU_WIDGET_SETTINGS,
        MenuIcon::Settings,
        widget_settings_label,
    )];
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
        let pin_label = loc::t("DynamicIslandPin");
        entries.push(MenuEntry::item(
            MENU_ISLAND_TOGGLE_PIN,
            MenuIcon::Pin,
            if settings.dynamic_island_pinned() {
                format!("✓ {pin_label}")
            } else {
                pin_label
            },
        ));
    }
    if !placement_items.is_empty() {
        entries.push(MenuEntry::submenu(
            MenuIcon::Monitor,
            loc::t("DynamicIslandShowOn"),
            placement_items,
        ));
    }
    if in_island && (can_move_earlier || can_move_later) {
        if can_move_earlier {
            entries.push(MenuEntry::item(
                MENU_ISLAND_MOVE_EARLIER,
                MenuIcon::ChevronLeft,
                loc::t("DynamicIslandMoveEarlier"),
            ));
        }
        if can_move_later {
            entries.push(MenuEntry::item(
                MENU_ISLAND_MOVE_LATER,
                MenuIcon::ChevronRight,
                loc::t("DynamicIslandMoveLater"),
            ));
        }
    }
    if let Some(label) = secondary_label {
        entries.push(MenuEntry::item(
            MENU_WIDGET_SECONDARY,
            MenuIcon::Refresh,
            label,
        ));
    }
    entries.push(MenuEntry::destructive(
        MENU_WIDGET_REMOVE,
        MenuIcon::Trash,
        loc::t("RemoveWidget"),
    ));
    if !in_island {
        // Widget menus keep only the dock-wide Quit action; the dock
        // workspace items (Profiles, Focus mode, Quick settings, Restore,
        // ...) belong to the dock's own context menu.
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::destructive(
            MENU_EXIT,
            MenuIcon::Power,
            loc::t("Exit"),
        ));
    }
    entries
}

fn map_widget_context_action(id: u32) -> WidgetContextAction {
    match id {
        MENU_WIDGET_SETTINGS => WidgetContextAction::OpenSettings,
        MENU_WIDGET_SECONDARY => WidgetContextAction::Secondary,
        MENU_WIDGET_REMOVE => WidgetContextAction::Remove,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextAction {
    None,
    Search,
    ApplyProfile(usize),
    SaveNewProfile,
    AddStack(&'static str),
    AddCustomFolderStack,
    RemoveStack(usize),
    ToggleFocusMode,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppContextAction {
    None,
    Open,
    NewWindow,
    RunAsAdmin,
    TogglePin,
    ToggleGroup(usize),
    CreateGroup,
    RenameGroup,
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

fn map_context_action(id: u32) -> ContextAction {
    match id {
        MENU_SEARCH => ContextAction::Search,
        MENU_PROFILE_APPLY_BASE..=MENU_PROFILE_APPLY_MAX => {
            ContextAction::ApplyProfile((id - MENU_PROFILE_APPLY_BASE) as usize)
        }
        MENU_PROFILE_SAVE_NEW => ContextAction::SaveNewProfile,
        MENU_STACK_ADD_DOWNLOADS => ContextAction::AddStack("Downloads"),
        MENU_STACK_ADD_DESKTOP => ContextAction::AddStack("Desktop"),
        MENU_STACK_ADD_DOCUMENTS => ContextAction::AddStack("Documents"),
        MENU_STACK_ADD_CUSTOM => ContextAction::AddCustomFolderStack,
        MENU_STACK_REMOVE_BASE..=MENU_STACK_REMOVE_MAX => {
            ContextAction::RemoveStack((id - MENU_STACK_REMOVE_BASE) as usize)
        }
        MENU_FOCUS_MODE => ContextAction::ToggleFocusMode,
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

fn build_dock_menu_entries(settings: &DockSettings, extra: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut profile_items: Vec<MenuEntry> = settings
        .profiles
        .iter()
        .enumerate()
        .take(20)
        .map(|(i, p)| {
            let active = settings
                .active_profile
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case(&p.name));
            if active {
                MenuEntry::with_shortcut(
                    MENU_PROFILE_APPLY_BASE + i as u32,
                    MenuIcon::Layers,
                    p.name.clone(),
                    loc::t("Active"),
                )
            } else {
                MenuEntry::item(
                    MENU_PROFILE_APPLY_BASE + i as u32,
                    MenuIcon::Layers,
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
        loc::t("ProfileNew"),
    ));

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
                format!("{} {name}", loc::t("WidgetRemove")),
            )
        })
        .collect();
    if !stack_items.is_empty() {
        stack_items.push(MenuEntry::Separator);
    }
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_CUSTOM,
        MenuIcon::Plus,
        loc::t("AddStack"),
    ));
    stack_items.push(MenuEntry::Separator);
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DOWNLOADS,
        MenuIcon::Folder,
        loc::t("Downloads"),
    ));
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DESKTOP,
        MenuIcon::Folder,
        loc::t("Desktop"),
    ));
    stack_items.push(MenuEntry::item(
        MENU_STACK_ADD_DOCUMENTS,
        MenuIcon::Folder,
        loc::t("Documents"),
    ));

    // Group 1: Dock & Workspace (extra contextual entries first, when present)
    let mut entries = Vec::new();
    if !extra.is_empty() {
        entries.extend(extra);
        entries.push(MenuEntry::Separator);
    }
    entries.extend([
        MenuEntry::submenu(MenuIcon::Layers, loc::t("Profiles"), profile_items),
        MenuEntry::submenu(MenuIcon::Folder, loc::t("FolderStacks"), stack_items),
        MenuEntry::item(
            MENU_FOCUS_MODE,
            MenuIcon::Focus,
            if settings.focus_mode {
                format!("{} ({})", loc::t("FocusMode"), loc::t("QuickOn"))
            } else {
                loc::t("FocusMode")
            },
        ),
        MenuEntry::item(MENU_SETTINGS, MenuIcon::Settings, loc::t("Settings")),
    ]);

    // Group 2: Quick System Access
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::item(MENU_SEARCH, MenuIcon::Search, loc::t("SearchApps")),
        MenuEntry::with_shortcut(
            MENU_CONTROL_CENTER,
            MenuIcon::Settings,
            loc::t("QuickSettingsPanel"),
            "Win+A",
        ),
        MenuEntry::with_shortcut(
            MENU_NOTIFICATION_CENTER,
            MenuIcon::Bell,
            loc::t("NotificationCenter"),
            "Win+N",
        ),
        MenuEntry::item(MENU_TRAY_OVERFLOW, MenuIcon::Layers, loc::t("WindowsTray")),
    ]);

    // Group 3: Windows Tools
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::with_shortcut(
            MENU_TASKMGR,
            MenuIcon::Activity,
            loc::t("TaskManager"),
            "Ctrl+Shift+Esc",
        ),
        MenuEntry::with_shortcut(
            MENU_SHOW_DESKTOP,
            MenuIcon::Monitor,
            loc::t("ShowDesktop"),
            "Win+D",
        ),
        MenuEntry::item(
            MENU_RESTORE,
            MenuIcon::Refresh,
            loc::t("RestoreWindowsTaskbar"),
        ),
    ]);

    // Group 4: Exit (always last, isolated by a separator)
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::destructive(MENU_EXIT, MenuIcon::Power, loc::t("Exit")),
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
    let mut entries = vec![
        MenuEntry::with_shortcut(
            MENU_TASKMGR,
            MenuIcon::Activity,
            loc::t("TaskManager"),
            "Ctrl+Shift+Esc",
        ),
        MenuEntry::with_shortcut(
            MENU_EXPLORER,
            MenuIcon::Folder,
            loc::t("OpenFileExplorer"),
            "Win+E",
        ),
        MenuEntry::with_shortcut(MENU_RUN, MenuIcon::Play, loc::t("OpenRunDialog"), "Win+R"),
        MenuEntry::with_shortcut(
            MENU_CONTROL_CENTER,
            MenuIcon::Settings,
            loc::t("QuickSettingsPanel"),
            "Win+A",
        ),
        MenuEntry::with_shortcut(
            MENU_NOTIFICATION_CENTER,
            MenuIcon::Bell,
            loc::t("NotificationCenter"),
            "Win+N",
        ),
        MenuEntry::item(MENU_TERMINAL, MenuIcon::Terminal, loc::t("OpenTerminal")),
        MenuEntry::item(
            MENU_TERMINAL_ADMIN,
            MenuIcon::Shield,
            loc::t("OpenTerminalAdmin"),
        ),
        MenuEntry::Separator,
        MenuEntry::item(
            MENU_DEV_MGMT,
            MenuIcon::Settings,
            loc::t("OpenDeviceManager"),
        ),
        MenuEntry::item(
            MENU_DISK_MGMT,
            MenuIcon::Layers,
            loc::t("OpenDiskManagement"),
        ),
        MenuEntry::item(
            MENU_COMP_MGMT,
            MenuIcon::Monitor,
            loc::t("OpenComputerManagement"),
        ),
        MenuEntry::item(
            MENU_EVENT_VWR,
            MenuIcon::Activity,
            loc::t("OpenEventViewer"),
        ),
        MenuEntry::item(
            MENU_NET_CONN,
            MenuIcon::Refresh,
            loc::t("OpenNetworkConnections"),
        ),
        MenuEntry::Separator,
        MenuEntry::with_shortcut(
            MENU_SHOW_DESKTOP,
            MenuIcon::Monitor,
            loc::t("ShowDesktop"),
            "Win+D",
        ),
        MenuEntry::Separator,
        MenuEntry::with_shortcut(
            MENU_LOCK_PC,
            MenuIcon::Shield,
            loc::t("LockWorkstation"),
            "Win+L",
        ),
        MenuEntry::item(MENU_SIGN_OUT, MenuIcon::ChevronRight, loc::t("SignOut")),
        MenuEntry::item(MENU_SLEEP_PC, MenuIcon::Power, loc::t("SleepComputer")),
        MenuEntry::item(
            MENU_RESTART_PC,
            MenuIcon::Refresh,
            loc::t("RestartComputer"),
        ),
    ];
    if settings.quick_power_actions_enabled() {
        entries.push(MenuEntry::item(
            MENU_SCHEDULE_SHUTDOWN_PC,
            MenuIcon::Power,
            scheduled_shutdown.unwrap_or_else(|| loc::t("ScheduleShutdown")),
        ));
    }
    entries.push(MenuEntry::destructive(
        MENU_SHUTDOWN_PC,
        MenuIcon::Power,
        loc::t("ShutDownComputer"),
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
    let chosen = menu::show_popup_menu_with_anchor(
        hwnd,
        is_dark,
        &entries,
        BorderStyle::from_menu_settings(is_dark, settings),
        anchor,
    )
    .unwrap_or(0);
    (chosen, map_context_action(chosen))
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
        loc::t("Unpin")
    } else {
        loc::t("PinApplication")
    };
    let pin_label: Vec<u16> = pin_label.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `pin_label` is NUL-terminated and outlives the call.
    unsafe { AppendMenuW(menu, MF_STRING, JUMP_MENU_PIN as usize, pin_label.as_ptr()) };
    if app_window.is_some() {
        let close_label: Vec<u16> = loc::t("CloseWindow")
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
///   1. New window
///   2. Run as administrator
///   3. Pin / Unpin
///   4. Close window (when running)
///   5. Terminate (when running)
pub(crate) fn build_app_context_menu_sections(
    jump_entries: Vec<MenuEntry>,
    native_entries: Vec<MenuEntry>,
    pinned: bool,
    running: bool,
    minimized: bool,
    is_group: bool,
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

    let mut bottom = vec![
        MenuEntry::with_shortcut(
            APP_MENU_NEW_WINDOW,
            MenuIcon::Plus,
            loc::t("NewInstance"),
            "Shift+Click",
        ),
        MenuEntry::with_shortcut(
            APP_MENU_ADMIN,
            MenuIcon::Shield,
            loc::t("RunAsAdmin"),
            "Ctrl+Shift",
        ),
        MenuEntry::item(
            APP_MENU_TOGGLE_PIN,
            MenuIcon::Pin,
            if pinned {
                loc::t("Unpin")
            } else {
                loc::t("PinApplication")
            },
        ),
    ];
    if is_group {
        bottom.push(MenuEntry::item(
            APP_MENU_RENAME_GROUP,
            MenuIcon::Layers,
            loc::t("RenameGroup"),
        ));
    } else {
        bottom.push(MenuEntry::item(
            APP_MENU_CREATE_GROUP,
            MenuIcon::Layers,
            loc::t("NewGroup"),
        ));
    }
    if running {
        if minimized {
            bottom.push(MenuEntry::item(
                APP_MENU_RESTORE,
                MenuIcon::Play,
                loc::t("Restore"),
            ));
        } else {
            bottom.push(MenuEntry::item(
                APP_MENU_MINIMIZE,
                MenuIcon::ChevronLeft,
                loc::t("Minimize"),
            ));
        }
        bottom.push(MenuEntry::item(
            APP_MENU_CLOSE,
            MenuIcon::Close,
            loc::t("CloseWindow"),
        ));
        bottom.push(MenuEntry::destructive(
            APP_MENU_TERMINATE,
            MenuIcon::Close,
            loc::t("Terminate"),
        ));
    }

    (top, bottom)
}

#[allow(clippy::too_many_arguments)]
pub fn show_app_context_menu(
    hwnd: usize,
    app_window: Option<usize>,
    is_dark: bool,
    app_launch_path: &str,
    pinned: bool,
    running: bool,
    is_group: bool,
    settings: &DockSettings,
    anchor: Option<crate::menu::MenuAnchor>,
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
                    MenuIcon::Layers,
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
    let (top_entries, bottom_entries) = build_app_context_menu_sections(
        jump_entries,
        native_entries,
        pinned,
        running,
        minimized,
        is_group,
    );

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
        APP_MENU_RENAME_GROUP => AppContextAction::RenameGroup,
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

pub fn show_taskview_context_menu(
    hwnd: usize,
    is_dark: bool,
    settings: &DockSettings,
    anchor: Option<crate::menu::MenuAnchor>,
) -> TaskViewAction {
    let entries = vec![
        MenuEntry::item(
            TV_MENU_PREV,
            MenuIcon::ChevronLeft,
            loc::t("DesktopPrevious"),
        ),
        MenuEntry::item(TV_MENU_NEXT, MenuIcon::ChevronRight, loc::t("DesktopNext")),
        MenuEntry::item(TV_MENU_NEW, MenuIcon::Plus, loc::t("DesktopNew")),
        MenuEntry::Separator,
        MenuEntry::item(TV_MENU_VIEW, MenuIcon::Layers, loc::t("DesktopTaskView")),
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
        MenuEntry::item(BIN_MENU_OPEN, MenuIcon::Folder, loc::t("OpenRecycleBin")),
        MenuEntry::Separator,
        MenuEntry::destructive(BIN_MENU_EMPTY, MenuIcon::Trash, loc::t("EmptyRecycleBin")),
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
    let trimmed = folder_name.trim();
    let open_label = if trimmed.is_empty() {
        loc::t("OpenFolderInExplorer")
    } else {
        format!("{} ({trimmed})", loc::t("OpenFolderInExplorer"))
    };
    vec![
        MenuEntry::item(STACK_MENU_OPEN, MenuIcon::Folder, open_label),
        MenuEntry::item(
            STACK_MENU_CONTENTS,
            MenuIcon::Layers,
            loc::t("StackShowContents"),
        ),
        MenuEntry::Separator,
        MenuEntry::item(STACK_MENU_ADD, MenuIcon::Plus, loc::t("AddStack")),
        MenuEntry::item(STACK_MENU_MANAGE, MenuIcon::Settings, loc::t("Settings")),
        MenuEntry::Separator,
        MenuEntry::destructive(STACK_MENU_REMOVE, MenuIcon::Trash, loc::t("RemoveStack")),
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
mod tests {
    use super::*;
    use super::{
        ContextAction, MENU_CONTROL_CENTER, MENU_EXIT, MENU_FOCUS_MODE, MENU_NOTIFICATION_CENTER,
        MENU_RESTORE, MENU_SEARCH, MENU_SETTINGS, MENU_SHOW_DESKTOP, MENU_STACK_ADD_CUSTOM,
        MENU_TASKMGR, MENU_TRAY_OVERFLOW, MENU_WIDGET_REMOVE, MENU_WIDGET_SETTINGS, MenuEntry,
        MenuIcon, STACK_MENU_ADD, STACK_MENU_MANAGE, STACK_MENU_OPEN, STACK_MENU_REMOVE,
        WidgetContextAction, build_dock_menu_entries, folder_stack_menu_entries,
        map_context_action, map_widget_context_action, widget_menu_entries,
    };
    use opentaskbar_core::settings::DockSettings;

    #[test]
    fn dock_menu_places_extra_entries_in_quick_access_and_keeps_exit_last() {
        let settings = DockSettings::default();
        let extra_one_id = 9001;
        let extra_two_id = 9002;
        let entries = build_dock_menu_entries(
            &settings,
            vec![
                MenuEntry::item(extra_one_id, MenuIcon::Monitor, "Quick action"),
                MenuEntry::item(extra_two_id, MenuIcon::Folder, "Files"),
            ],
        );

        // MENU_EXIT must always be the very last entry, isolated by a separator.
        assert!(
            matches!(
                entries.last(),
                Some(MenuEntry::Item {
                    id,
                    icon: MenuIcon::Power,
                    destructive: true,
                    ..
                }) if *id == MENU_EXIT
            ),
            "expected destructive MENU_EXIT last"
        );
        assert!(
            matches!(entries.get(entries.len() - 2), Some(MenuEntry::Separator)),
            "expected separator immediately before MENU_EXIT"
        );

        let extra_one_idx = entries
            .iter()
            .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == extra_one_id))
            .expect("first extra entry");
        let extra_two_idx = entries
            .iter()
            .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == extra_two_id))
            .expect("second extra entry");
        let profiles_idx = entries
            .iter()
            .position(|e| {
                matches!(
                    e,
                    MenuEntry::Submenu {
                        icon: MenuIcon::Layers,
                        label,
                        ..
                    } if *label == loc::t("Profiles")
                )
            })
            .expect("profiles submenu");
        let settings_idx = entries
            .iter()
            .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == MENU_SETTINGS))
            .expect("settings entry");
        let search_idx = entries
            .iter()
            .position(|e| matches!(e, MenuEntry::Item { id, .. } if *id == MENU_SEARCH))
            .expect("search entry");
        let notif_idx = entries
            .iter()
            .position(
                |e| matches!(e, MenuEntry::Item { id, .. } if *id == MENU_NOTIFICATION_CENTER),
            )
            .expect("notification center entry");
        let first_sep_idx = entries
            .iter()
            .position(|e| matches!(e, MenuEntry::Separator))
            .expect("extra separator");

        // Extra entries lead before the first separator; Dock & Workspace (Profiles, FolderStacks,
        // FocusMode, Settings) come above Quick System Access (Search, Control Center, Notifications).
        assert_eq!(extra_one_idx, 0);
        assert_eq!(extra_two_idx, 1);
        assert!(extra_two_idx < first_sep_idx);
        assert!(first_sep_idx < profiles_idx);
        assert!(profiles_idx < settings_idx);
        assert!(settings_idx < search_idx);
        assert!(search_idx < notif_idx);

        // 4 separators when extra entries are present (3 in base menu).
        let sep_count = entries
            .iter()
            .filter(|e| matches!(e, MenuEntry::Separator))
            .count();
        assert_eq!(sep_count, 4);

        // MENU_RESTORE uses the dedicated RestoreWindowsTaskbar key, and base menu also keeps Exit last.
        let restore_label = entries
            .iter()
            .find_map(|e| match e {
                MenuEntry::Item { id, label, .. } if *id == MENU_RESTORE => Some(label.as_str()),
                _ => None,
            })
            .expect("restore taskbar entry");
        assert_eq!(restore_label, loc::t("RestoreWindowsTaskbar"));

        let base = build_dock_menu_entries(&settings, Vec::new());
        assert!(matches!(
            base.last(),
            Some(MenuEntry::Item {
                id,
                destructive: true,
                ..
            }) if *id == MENU_EXIT
        ));
        assert!(matches!(
            base.get(base.len() - 2),
            Some(MenuEntry::Separator)
        ));
    }

    #[test]
    fn dock_menu_assigns_distinct_icons_to_notifications_taskmgr_focus_and_profiles() {
        let entries = build_dock_menu_entries(&DockSettings::default(), Vec::new());
        let icon_for_id = |target: u32| -> MenuIcon {
            entries
                .iter()
                .find_map(|e| match e {
                    MenuEntry::Item { id, icon, .. } if *id == target => Some(*icon),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing menu item {target}"))
        };
        let notif_icon = icon_for_id(MENU_NOTIFICATION_CENTER);
        let taskmgr_icon = icon_for_id(MENU_TASKMGR);
        let focus_icon = icon_for_id(MENU_FOCUS_MODE);
        let profiles_icon = entries
            .iter()
            .find_map(|e| match e {
                MenuEntry::Submenu { icon, label, .. } if *label == loc::t("Profiles") => {
                    Some(*icon)
                }
                _ => None,
            })
            .expect("profiles submenu");

        assert_eq!(notif_icon, MenuIcon::Bell);
        assert_eq!(taskmgr_icon, MenuIcon::Activity);
        assert_eq!(focus_icon, MenuIcon::Focus);
        assert_eq!(profiles_icon, MenuIcon::Layers);

        let icons = [notif_icon, taskmgr_icon, focus_icon, profiles_icon];
        for i in 0..icons.len() {
            for j in (i + 1)..icons.len() {
                assert_ne!(icons[i], icons[j], "duplicate menu icon at ({i}, {j})");
            }
        }

        // Only Task Manager uses MenuIcon::Activity in the dock menu.
        let activity_ids: Vec<u32> = entries
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item {
                    id,
                    icon: MenuIcon::Activity,
                    ..
                } => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(activity_ids, vec![MENU_TASKMGR]);

        assert_eq!(
            map_context_action(MENU_CONTROL_CENTER),
            ContextAction::ControlCenter
        );
        assert_eq!(
            map_context_action(MENU_NOTIFICATION_CENTER),
            ContextAction::Notifications
        );

        // Sanity-check key items across groups exist in order.
        let ordered_ids: Vec<u32> = entries
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(
            ordered_ids,
            vec![
                MENU_FOCUS_MODE,
                MENU_SETTINGS,
                MENU_SEARCH,
                MENU_CONTROL_CENTER,
                MENU_NOTIFICATION_CENTER,
                MENU_TRAY_OVERFLOW,
                MENU_TASKMGR,
                MENU_SHOW_DESKTOP,
                MENU_RESTORE,
                MENU_EXIT,
            ]
        );
    }

    #[test]
    fn folder_stack_context_menu_and_dock_submenu_expose_add_and_destructive_remove() {
        assert_eq!(
            map_context_action(MENU_STACK_ADD_CUSTOM),
            ContextAction::AddCustomFolderStack
        );
        let entries = build_dock_menu_entries(&DockSettings::default(), Vec::new());
        let stack_submenu = entries
            .iter()
            .find_map(|e| match e {
                MenuEntry::Submenu { label, items, .. } if *label == loc::t("FolderStacks") => {
                    Some(items)
                }
                _ => None,
            })
            .expect("FolderStacks submenu");
        assert!(stack_submenu.iter().any(|e| matches!(
            e,
            MenuEntry::Item {
                id,
                icon: MenuIcon::Plus,
                ..
            } if *id == MENU_STACK_ADD_CUSTOM
        )));

        let stack_menu = folder_stack_menu_entries("Projects");
        assert!(matches!(
            stack_menu.first(),
            Some(MenuEntry::Item {
                id,
                icon: MenuIcon::Folder,
                label,
                ..
            }) if *id == STACK_MENU_OPEN && label.contains("Projects")
        ));
        assert!(stack_menu.iter().any(|e| matches!(
            e,
            MenuEntry::Item {
                id,
                icon: MenuIcon::Plus,
                ..
            } if *id == STACK_MENU_ADD
        )));
        assert!(stack_menu.iter().any(|e| matches!(
            e,
            MenuEntry::Item {
                id,
                icon: MenuIcon::Settings,
                ..
            } if *id == STACK_MENU_MANAGE
        )));
        assert!(matches!(
            stack_menu.last(),
            Some(MenuEntry::Item {
                id,
                icon: MenuIcon::Trash,
                destructive: true,
                ..
            }) if *id == STACK_MENU_REMOVE
        ));
        assert!(matches!(
            stack_menu.get(stack_menu.len() - 2),
            Some(MenuEntry::Separator)
        ));
    }

    #[test]
    fn widget_context_menu_exposes_open_settings_above_remove() {
        let settings = DockSettings::default();
        let entries = widget_menu_entries(
            "clock",
            None,
            &[],
            None,
            false,
            false,
            &settings,
            "Clock — Settings",
        );

        let settings_idx = entries
            .iter()
            .position(|e| {
                matches!(
                    e,
                    MenuEntry::Item {
                        id,
                        icon: MenuIcon::Settings,
                        ..
                    } if *id == MENU_WIDGET_SETTINGS
                )
            })
            .expect("widget settings menu item");
        let remove_idx = entries
            .iter()
            .position(|e| {
                matches!(
                    e,
                    MenuEntry::Item {
                        id,
                        destructive: true,
                        ..
                    } if *id == MENU_WIDGET_REMOVE
                )
            })
            .expect("remove widget menu item");

        assert_eq!(settings_idx, 0, "widget settings should appear at the top");
        assert!(settings_idx < remove_idx);
        assert_eq!(
            map_widget_context_action(MENU_WIDGET_SETTINGS),
            WidgetContextAction::OpenSettings
        );

        // Dock-only items (Profiles/Focus/Quick settings/Task Manager/Show
        // desktop/Restore...) must not leak into the widget menu; only the
        // dock-wide Quit action stays.
        let ids: Vec<u32> = entries
            .iter()
            .filter_map(|e| match e {
                MenuEntry::Item { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        for dock_only in [
            MENU_FOCUS_MODE,
            MENU_SEARCH,
            MENU_CONTROL_CENTER,
            MENU_NOTIFICATION_CENTER,
            MENU_TRAY_OVERFLOW,
            MENU_TASKMGR,
            MENU_SHOW_DESKTOP,
            MENU_SETTINGS,
        ] {
            assert!(
                !ids.contains(&dock_only),
                "widget menu must not contain dock-only item {dock_only}"
            );
        }
        assert!(
            !ids.contains(&MENU_RESTORE),
            "widget menu must not contain dock-only Restore"
        );
        assert!(ids.contains(&MENU_EXIT), "widget menu keeps Quit");
        assert!(!ids.contains(&super::MENU_ISLAND_TOGGLE_DETAILS));
        assert!(!ids.contains(&super::MENU_ISLAND_TOGGLE_PIN));
    }

    #[test]
    fn island_widget_menu_exposes_details_and_pin_in_both_states() {
        use super::{MENU_ISLAND_TOGGLE_DETAILS, MENU_ISLAND_TOGGLE_PIN};

        let mut settings = DockSettings::default();
        for expanded in [false, true] {
            for pinned in [false, true] {
                settings.set_dynamic_island_pinned(pinned);
                let entries = widget_menu_entries(
                    "battery",
                    None,
                    &[],
                    Some(expanded),
                    false,
                    false,
                    &settings,
                    "Battery — Settings",
                );
                let details_label = loc::t(if expanded {
                    "DynamicIslandCollapse"
                } else {
                    "DynamicIslandExpand"
                });
                let pin_label = loc::t("DynamicIslandPin");
                let pin_label = if pinned {
                    format!("✓ {pin_label}")
                } else {
                    pin_label
                };
                assert!(entries.iter().any(|entry| matches!(
                    entry,
                    MenuEntry::Item { id, label, .. }
                        if *id == MENU_ISLAND_TOGGLE_DETAILS && *label == details_label
                )));
                assert!(entries.iter().any(|entry| matches!(
                    entry,
                    MenuEntry::Item { id, label, .. }
                        if *id == MENU_ISLAND_TOGGLE_PIN && *label == pin_label
                )));
            }
        }
        assert_eq!(
            map_widget_context_action(MENU_ISLAND_TOGGLE_DETAILS),
            WidgetContextAction::ToggleIslandDetails
        );
        assert_eq!(
            map_widget_context_action(MENU_ISLAND_TOGGLE_PIN),
            WidgetContextAction::ToggleIslandPin
        );
    }

    #[test]
    fn native_commands_keep_their_original_ids_and_internal_separators() {
        use super::{APP_NATIVE_MENU_ID_BASE, remap_app_native_entries};
        let mut next_id = APP_NATIVE_MENU_ID_BASE;
        let mut commands = std::collections::HashMap::new();
        let items = remap_app_native_entries(
            vec![
                MenuEntry::item(1, MenuIcon::Terminal, "Restore"),
                MenuEntry::Separator,
                MenuEntry::item(2, MenuIcon::None, "Options"),
            ],
            &mut next_id,
            &mut commands,
        );
        let [
            MenuEntry::Item { id: first, .. },
            MenuEntry::Separator,
            MenuEntry::Item { id: second, .. },
        ] = items.as_slice()
        else {
            panic!("expected two commands separated by a divider");
        };
        assert_eq!(*first, APP_NATIVE_MENU_ID_BASE);
        assert!(*first > 1000);
        assert_eq!(commands.get(first), Some(&1));
        assert_eq!(commands.get(second), Some(&2));
    }

    #[test]
    fn app_context_menu_sections_keep_fixed_bottom_order_and_omit_empty_top() {
        use super::{
            APP_MENU_ADMIN, APP_MENU_CLOSE, APP_MENU_CREATE_GROUP, APP_MENU_MINIMIZE,
            APP_MENU_NEW_WINDOW, APP_MENU_RENAME_GROUP, APP_MENU_RESTORE, APP_MENU_TERMINATE,
            APP_MENU_TOGGLE_PIN, APP_NATIVE_MENU_ID_BASE, JUMPLIST_ID_BASE,
            build_app_context_menu_sections, remap_app_native_entries,
        };
        use std::collections::HashMap;

        // Running & visible & unpinned with no app-specific items: top is empty, bottom has 7 items.
        let (top_empty, bottom_running) =
            build_app_context_menu_sections(Vec::new(), Vec::new(), false, true, false, false);
        assert!(top_empty.is_empty());
        let bottom_ids: Vec<u32> = bottom_running
            .iter()
            .map(|entry| match entry {
                MenuEntry::Item { id, .. } => *id,
                other => panic!("expected flat item in fixed bottom section, got {other:?}"),
            })
            .collect();
        assert_eq!(
            bottom_ids,
            vec![
                APP_MENU_NEW_WINDOW,
                APP_MENU_ADMIN,
                APP_MENU_TOGGLE_PIN,
                APP_MENU_CREATE_GROUP,
                APP_MENU_MINIMIZE,
                APP_MENU_CLOSE,
                APP_MENU_TERMINATE,
            ]
        );
        // Minimized running app offers Restore instead of Minimize.
        let (_, bottom_minimized) =
            build_app_context_menu_sections(Vec::new(), Vec::new(), false, true, true, false);
        assert!(
            bottom_minimized.iter().any(
                |entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_RESTORE)
            )
        );
        assert!(
            !bottom_minimized.iter().any(
                |entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_MINIMIZE)
            )
        );
        // A group slot offers Rename group instead of Create group.
        let (_, bottom_group) =
            build_app_context_menu_sections(Vec::new(), Vec::new(), true, true, false, true);
        assert!(bottom_group.iter().any(
            |entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_RENAME_GROUP)
        ));
        assert!(!bottom_group.iter().any(
            |entry| matches!(entry, MenuEntry::Item { id, .. } if *id == APP_MENU_CREATE_GROUP)
        ));
        // Pin label dynamically reflects pinned state, and Terminate stays destructive.
        assert!(matches!(
            &bottom_running[2],
            MenuEntry::Item { label, .. } if *label == loc::t("PinApplication")
        ));
        assert!(matches!(
            &bottom_running[6],
            MenuEntry::Item {
                destructive: true,
                ..
            }
        ));

        // Not running & pinned: bottom has exact 4 items (no Minimize / Close / Terminate) and shows Unpin.
        let (_, bottom_stopped) =
            build_app_context_menu_sections(Vec::new(), Vec::new(), true, false, false, false);
        let stopped_ids: Vec<u32> = bottom_stopped
            .iter()
            .map(|entry| match entry {
                MenuEntry::Item { id, .. } => *id,
                other => panic!("expected flat item in fixed bottom section, got {other:?}"),
            })
            .collect();
        assert_eq!(
            stopped_ids,
            vec![
                APP_MENU_NEW_WINDOW,
                APP_MENU_ADMIN,
                APP_MENU_TOGGLE_PIN,
                APP_MENU_CREATE_GROUP,
            ]
        );
        assert!(matches!(
            &bottom_stopped[2],
            MenuEntry::Item { label, .. } if *label == loc::t("Unpin")
        ));

        // With Jump List + filtered native submenu: top preserves order with a single separator
        // between them and preserves nested submenus without flattening.
        let mut next_id = APP_NATIVE_MENU_ID_BASE;
        let mut commands = HashMap::new();
        let native = remap_app_native_entries(
            vec![MenuEntry::submenu(
                MenuIcon::None,
                "Tools",
                vec![MenuEntry::item(42, MenuIcon::None, "Console")],
            )],
            &mut next_id,
            &mut commands,
        );
        let jump = vec![
            MenuEntry::item(JUMPLIST_ID_BASE, MenuIcon::None, "Store"),
            MenuEntry::submenu(
                MenuIcon::Layers,
                "Recently Played",
                vec![MenuEntry::item(
                    JUMPLIST_ID_BASE + 1,
                    MenuIcon::None,
                    "Hades",
                )],
            ),
        ];
        let (top, _) = build_app_context_menu_sections(jump, native, true, true, false, false);
        assert_eq!(top.len(), 4);
        assert!(matches!(&top[0], MenuEntry::Item { label, .. } if label == "Store"));
        assert!(matches!(&top[1], MenuEntry::Submenu { label, .. } if label == "Recently Played"));
        assert!(matches!(&top[2], MenuEntry::Separator));
        assert!(
            matches!(&top[3], MenuEntry::Submenu { label, items, .. } if label == "Tools" && items.len() == 1)
        );
        assert_eq!(commands.get(&APP_NATIVE_MENU_ID_BASE), Some(&42));
    }
}
