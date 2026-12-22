#![allow(clippy::map_unwrap_or)]
use crate::dock::*;
use std::sync::Arc;

const DISPLAY_REFRESH_RETRIES: u8 = 3;
thread_local! {
    static DISPLAY_RETRIES: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// The handle-less startup fallback cannot replace a live monitor snapshot.
/// Retry a transient enumeration failure on the existing primary poll timer.
pub(super) fn refresh_monitors() -> Option<Vec<MonitorInfo>> {
    DISPLAY_RETRIES.set(DISPLAY_REFRESH_RETRIES);
    read_monitors()
}

fn read_monitors() -> Option<Vec<MonitorInfo>> {
    let monitors = win32::enumerate_display_monitors();
    if !monitors.iter().any(|m| m.is_primary) || monitors.iter().any(|m| m.handle == 0) {
        return None;
    }
    DISPLAY_RETRIES.set(0);
    Some(monitors)
}

/// Whether a display snapshot change can alter a Dock window: the resolved Dock
/// monitor set (main first) changed by handle, geometry, DPI, primary flag or
/// main/secondary role. Work-area, CCD identity and non-Dock displays do not
/// count, so they never destroy and recreate every Dock window.
fn dock_layout_changed(
    previous: &[MonitorInfo],
    current: &[MonitorInfo],
    settings: &DockSettings,
) -> bool {
    let old = resolve_dock_monitors(previous, settings);
    let new = resolve_dock_monitors(current, settings);
    old.len() != new.len()
        || old.iter().any(|(old, old_main)| {
            let Some((new, new_main)) = new.iter().find(|(new, _)| new.handle == old.handle) else {
                return true;
            };
            old_main != new_main
                || (old.left, old.top, old.right, old.bottom)
                    != (new.left, new.top, new.right, new.bottom)
                || old.dpi_scale.to_bits() != new.dpi_scale.to_bits()
                || old.is_primary != new.is_primary
                // A recovered CCD identity rebinds saved per-display
                // settings, and a renamed GDI device changes their keys:
                // keep the rebuild `same_display_topology` requested for
                // those. A temporary loss of identity alone changes
                // nothing.
                || match (old.stable_id.as_deref(), new.stable_id.as_deref()) {
                    (Some(old), Some(new)) => !old.eq_ignore_ascii_case(new),
                    (None, Some(_)) => true,
                    _ => false,
                }
                || !old.device_name.eq_ignore_ascii_case(&new.device_name)
        })
}

/// Bounded field-level summary of two monitor snapshots for the log, so a
/// rebuild (or a skipped one) is attributable without dumping the whole list.
fn topology_diff(previous: &[MonitorInfo], current: &[MonitorInfo]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for old in previous {
        match current.iter().find(|new| new.handle == old.handle) {
            None => parts.push(format!("{:x}:gone", old.handle)),
            Some(new) => {
                let mut changed: Vec<&str> = Vec::new();
                if (old.left, old.top, old.right, old.bottom)
                    != (new.left, new.top, new.right, new.bottom)
                {
                    changed.push("rect");
                }
                if old.dpi_scale.to_bits() != new.dpi_scale.to_bits() {
                    changed.push("dpi");
                }
                if old.is_primary != new.is_primary {
                    changed.push("primary");
                }
                if old.stable_id != new.stable_id {
                    changed.push("id");
                }
                if !old.device_name.eq_ignore_ascii_case(&new.device_name) {
                    changed.push("name");
                }
                if !changed.is_empty() {
                    parts.push(format!("{:x}:{}", old.handle, changed.join("+")));
                }
            }
        }
    }
    for new in current {
        if !previous.iter().any(|old| old.handle == new.handle) {
            parts.push(format!("{:x}:new", new.handle));
        }
    }
    if parts.is_empty() {
        "none".to_owned()
    } else {
        parts.join(",")
    }
}

impl DockState {
    pub(super) fn check_display_change(&mut self, dpi_changed: bool) {
        DISPLAY_RETRIES.set(DISPLAY_REFRESH_RETRIES);
        self.compare_displays(dpi_changed);
    }

    fn compare_displays(&mut self, dpi_changed: bool) {
        if run::shutdown_requested() || run::rebuild_pending() {
            return;
        }
        let Some(current) = read_monitors() else {
            return;
        };
        if !dpi_changed && same_display_topology(&self.all_monitors, &current) {
            return;
        }
        if !dpi_changed && !dock_layout_changed(&self.all_monitors, &current, &self.settings) {
            // A display that hosts no Dock changed - or only non-layout fields
            // such as a CCD identity flip did. Adopt the fresh snapshot instead
            // of destroying and recreating every Dock window.
            opentaskbar_core::log::info(format!(
                "Display snapshot changed outside the Dock layout ({}); keeping dock windows.",
                topology_diff(&self.all_monitors, &current)
            ));
            self.all_monitors = current;
            // Islands can live on displays that host no Dock, so a skipped Dock
            // rebuild must still re-apply them with the fresh monitor snapshot
            // (DPI, scale, position, per-display enable state).
            if let Some(ref mut island) = self.dynamic_island {
                island.apply(&self.settings, &self.all_monitors, self.is_dark);
            }
            return;
        }
        if run::request_rebuild(if dpi_changed {
            run::RebuildReason::Dpi
        } else {
            run::RebuildReason::DisplayTopology
        }) {
            self.cancel_genie(true);
            opentaskbar_core::log::info(format!(
                "Dock rebuild requested: display topology or DPI changed ({}).",
                topology_diff(&self.all_monitors, &current)
            ));
            // SAFETY: posts to this UI thread, whose loop handles the rebuild.
            unsafe { PostQuitMessage(0) };
        }
    }

    pub(super) fn retry_display_change(&mut self) {
        let remaining = DISPLAY_RETRIES.get();
        if remaining > 0 {
            DISPLAY_RETRIES.set(remaining - 1);
            self.compare_displays(false);
        }
    }

    /// A pinned app can be running outside this dock's filtered window list.
    /// Resolve it with the same pin identity rules as the visible slots before
    /// treating a normal click as a new launch. Shift+click still launches.
    pub(super) fn activate_existing_on_other_monitor(&mut self, index: usize) -> bool {
        let Some(slot) = self.slots.get(index) else {
            return false;
        };
        if self.all_monitors.len() < 2
            || self.monitor.handle == 0
            || !slot.pinned
            || slot.group_index.is_some()
            || !slot.windows.is_empty()
        {
            return false;
        }
        let mut running = self.window_inventory.clone();
        if self.settings.current_desktop_only {
            Arc::make_mut(&mut running)
                .retain(|window| tracker::is_on_current_desktop(window.hwnd));
        }
        let global_slots = build_slot_list(&self.pins, &running, None, &self.settings);
        let target = global_slots
            .iter()
            .find(|global| global.pinned && global.key == slot.key)
            .and_then(|global| {
                global.windows.iter().find(|window| {
                    tracker::window_identity_matches(window.hwnd, window.pid)
                        && tracked_window_is_visible(window.hwnd)
                        && !win32::is_window_on_monitor(window.hwnd, self.monitor.handle)
                })
            })
            .map(|window| window.hwnd);
        let Some(hwnd) = target else {
            return false;
        };
        self.cancel_genie(true);
        tracker::activate_window(hwnd);
        self.note_external_foreground();
        opentaskbar_core::log::info(format!(
            "Dock click: action=activate-existing-other-monitor hwnd={hwnd:#x}"
        ));
        true
    }

    /// Preserve the originating display for new Shell launches. Activating an
    /// existing window continues through the normal activation path.
    pub(crate) fn launch_app_on_dock(&self, path: String, window: Option<usize>, elevated: bool) {
        pins::launch_app_on_monitor(path, window, elevated, self.hwnd, self.monitor.clone());
    }
}

pub use opentaskbar_platform::monitors::{
    main_dock_monitor_index, migrate_monitor_bindings, migrate_reloaded_monitor_bindings,
    migrate_saved_monitor_bindings, monitor_matches_target, resolve_dock_monitors,
    same_display_topology,
};

/// Combines Windows' display DPI with the user's per-display dock multiplier.
/// The result applies to dock-local DIP geometry; monitor bounds stay physical pixels.
pub fn display_dock_dpi_scale(monitor: &MonitorInfo, settings: &DockSettings) -> f32 {
    monitor.dpi_scale * settings.display_dock_scale(monitor.settings_id()) as f32
}

pub fn monitor_topology_changed(prev: &DockSettings, next: &DockSettings) -> bool {
    prev.target_display != next.target_display
        || prev
            .monitor_dock_profiles
            .iter()
            .map(|(id, profile)| (id, profile.mode, profile.edge))
            .ne(next
                .monitor_dock_profiles
                .iter()
                .map(|(id, profile)| (id, profile.mode, profile.edge)))
        || prev.show_on_all_monitors != next.show_on_all_monitors
        || prev.mirror_main_dock != next.mirror_main_dock
        || prev
            .extra
            .get(opentaskbar_core::settings::DISPLAY_DOCK_SCALE_KEY)
            != next
                .extra
                .get(opentaskbar_core::settings::DISPLAY_DOCK_SCALE_KEY)
}

/// One dock window's shell-button rect, in physical screen coordinates. The
/// `FlyoutKind` tag keeps Start/Search/ControlCenter anchors independent: each
/// native flyout owns its own generation and its own per-monitor selection.
pub type AnchorEntry = (usize, FlyoutKind, (i32, i32, i32, i32));

/// Physical rects of every dock's shell buttons, keyed by (dock HWND, kind).
/// `on_opened` runs on the WinEvent thread, so the registry is shared
/// rather than thread-local; the primary dock is registered first.
pub static SHELL_BUTTON_ANCHORS: Mutex<Vec<AnchorEntry>> = Mutex::new(Vec::new());
/// Gate shared with the global low-level keyboard hook, which has no `DockState`.
pub static WIN_KEY_REVEAL_GATE: AtomicBool = AtomicBool::new(true);
/// A Start-button toggle is ignored within this window to stop a double click
/// (or a cloak + pointer-up race) from opening and immediately closing Start.
pub const START_TOGGLE_DEBOUNCE: Duration = Duration::from_millis(300);

pub fn anchor_is_valid(anchor: (i32, i32, i32, i32)) -> bool {
    anchor.2 > anchor.0 && anchor.3 > anchor.1
}

/// Case-insensitive hover-flyout capability check for dock hover intent.
pub fn widget_has_hover_flyout_ci(id: &str) -> bool {
    let canonical = registry::canonical_widget_id(id);
    widgets::widget_has_hover_flyout(canonical)
        || widgets::widget_has_hover_flyout(&id.to_ascii_lowercase())
}

#[cfg(test)]
pub fn first_valid_anchor(anchors: &[AnchorEntry], kind: FlyoutKind) -> (i32, i32, i32, i32) {
    anchors
        .iter()
        .find_map(|(_, k, rect)| (*k == kind && anchor_is_valid(*rect)).then_some(*rect))
        .unwrap_or((0, 0, 0, 0))
}

/// Picks the button rect of the dock on the monitor hosting `hwnd`, for one
/// specific flyout kind. `monitor_of` returns 0 for an invalid handle, which
/// falls back to the first valid dock of that kind. Kept pure so multi-monitor
/// and per-kind selection are unit testable.
#[cfg(test)]
pub fn select_anchor_for(
    anchors: &[AnchorEntry],
    kind: FlyoutKind,
    hwnd: usize,
    monitor_of: impl Fn(usize) -> usize,
) -> (i32, i32, i32, i32) {
    pick_anchor_for_monitor(anchors, kind, hwnd, monitor_of).1
}

/// Same selection as [`select_anchor_for`], also reporting the dock HWND that
/// supplied the rect (0 for the first-valid fallback). Needed to attribute
/// monitor-only Start opens to a real dock owner.
#[cfg(test)]
fn pick_anchor_for_monitor(
    anchors: &[AnchorEntry],
    kind: FlyoutKind,
    hwnd: usize,
    monitor_of: impl Fn(usize) -> usize,
) -> (usize, (i32, i32, i32, i32)) {
    let fallback = anchors
        .iter()
        .find(|(_, k, rect)| *k == kind && anchor_is_valid(*rect))
        .map_or((0, (0, 0, 0, 0)), |(owner, _, rect)| (*owner, *rect));
    if hwnd == 0 {
        return fallback;
    }
    let target = monitor_of(hwnd);
    if target == 0 {
        return fallback;
    }
    anchors
        .iter()
        .find(|(dock_hwnd, k, rect)| {
            *k == kind && anchor_is_valid(*rect) && monitor_of(*dock_hwnd) == target
        })
        .map_or(fallback, |(owner, _, rect)| (*owner, *rect))
}

/// Resolves the Start dock owner when the press did not name one (the Windows
/// key path): the dock on the monitor where the Start window opened, so a
/// multi-monitor setup never anchors to the first-inserted dock. Falls back to
/// the deterministic first-valid rect only when that monitor hosts no dock.
/// Pure so the selection is unit testable.
#[must_use]
#[cfg(test)]
pub fn select_start_owner_for(
    anchors: &[AnchorEntry],
    flyout_hwnd: usize,
    monitor_of: impl Fn(usize) -> usize,
) -> (usize, (i32, i32, i32, i32)) {
    pick_anchor_for_monitor(anchors, FlyoutKind::Start, flyout_hwnd, monitor_of)
}

/// Resolve the clicked dock's button. A stale owner must not select another
/// dock's anchor after a display change.
pub fn shell_button_anchor_for(hwnd: usize, kind: FlyoutKind) -> (i32, i32, i32, i32) {
    let Ok(anchors) = SHELL_BUTTON_ANCHORS.lock() else {
        return (0, 0, 0, 0);
    };
    anchors
        .iter()
        .find_map(|(owner, k, rect)| {
            (*owner == hwnd && *k == kind && anchor_is_valid(*rect)).then_some(*rect)
        })
        .unwrap_or((0, 0, 0, 0))
}

/// Picks the anchor for a flyout opened by a *known* dock. When the clicked
/// dock has a valid rect, that rect wins outright; a monitor match on the
/// flyout HWND is only a fallback. Pure so multi-monitor and per-kind choices
/// stay unit testable.
#[must_use]
#[cfg(test)]
pub fn select_anchor_for_owner(
    anchors: &[AnchorEntry],
    kind: FlyoutKind,
    owner_hwnd: usize,
    flyout_hwnd: usize,
    monitor_of: impl Fn(usize) -> usize,
) -> (i32, i32, i32, i32) {
    if owner_hwnd != 0 {
        let owned = anchors
            .iter()
            .find(|(dock_hwnd, k, rect)| {
                *dock_hwnd == owner_hwnd && *k == kind && anchor_is_valid(*rect)
            })
            .map(|(_, _, rect)| *rect);
        if let Some(rect) = owned {
            return rect;
        }
    }
    select_anchor_for(anchors, kind, flyout_hwnd, monitor_of)
}

/// Picks the button rect of the dock on an *explicit* monitor handle, for one
/// flyout kind. Used by the Win-key hook, which snapshots the foreground
/// monitor at keydown — before any Start window exists to derive it from.
/// Falls back to the first valid dock of that kind. Pure like
/// [`select_anchor_for`].
#[cfg(test)]
pub fn select_anchor_for_monitor_handle(
    anchors: &[AnchorEntry],
    kind: FlyoutKind,
    monitor_handle: usize,
    monitor_of: impl Fn(usize) -> usize,
) -> (i32, i32, i32, i32) {
    let fallback = first_valid_anchor(anchors, kind);
    if monitor_handle == 0 {
        return fallback;
    }
    anchors
        .iter()
        .find_map(|(dock_hwnd, k, rect)| {
            (*k == kind && anchor_is_valid(*rect) && monitor_of(*dock_hwnd) == monitor_handle)
                .then_some(*rect)
        })
        .unwrap_or(fallback)
}

/// Start anchor for the dock on `monitor_handle`. An unknown monitor or a
/// monitor without a dock must never pre-position Start on another display.
pub fn start_button_anchor_for_monitor(monitor_handle: usize) -> (i32, i32, i32, i32) {
    let Ok(anchors) = SHELL_BUTTON_ANCHORS.lock() else {
        return (0, 0, 0, 0);
    };
    let monitor_of = |handle: usize| -> usize {
        if handle == 0 {
            return 0;
        }
        // SAFETY: monitor queries tolerate stale handles and return NULL.
        unsafe { MonitorFromWindow(handle as HWND, MONITOR_DEFAULTTONEAREST) as usize }
    };
    if monitor_handle == 0 {
        return (0, 0, 0, 0);
    }
    anchors
        .iter()
        .find_map(|(owner, kind, rect)| {
            (*kind == FlyoutKind::Start
                && anchor_is_valid(*rect)
                && monitor_of(*owner) == monitor_handle)
                .then_some(*rect)
        })
        .unwrap_or((0, 0, 0, 0))
}

/// Start lookup used by `on_opened`. When the click named a dock, that dock's
/// rect wins. Otherwise (Windows-key open, or a press-time anchor for one of
/// the docks) the anchor comes from the dock on the monitor where the Start
/// window opened. A missing match leaves the native placement unchanged
/// when no dock sits on that monitor.
pub fn start_button_anchor_for_dock(flyout_hwnd: usize, dock_hwnd: usize) -> (i32, i32, i32, i32) {
    let Ok(anchors) = SHELL_BUTTON_ANCHORS.lock() else {
        return (0, 0, 0, 0);
    };
    let monitor_of = |handle: usize| -> usize {
        if handle == 0 {
            return 0;
        }
        // SAFETY: monitor queries tolerate stale handles and return NULL.
        unsafe { MonitorFromWindow(handle as HWND, MONITOR_DEFAULTTONEAREST) as usize }
    };
    let (selected_owner, selected) = if dock_hwnd != 0 {
        anchors.iter().find_map(|(owner, kind, rect)| {
            (*owner == dock_hwnd && *kind == FlyoutKind::Start && anchor_is_valid(*rect))
                .then_some((*owner, *rect))
        })
    } else {
        let target = monitor_of(flyout_hwnd);
        anchors.iter().find_map(|(owner, kind, rect)| {
            (target != 0
                && *kind == FlyoutKind::Start
                && anchor_is_valid(*rect)
                && monitor_of(*owner) == target)
                .then_some((*owner, *rect))
        })
    }
    .unwrap_or((0, (0, 0, 0, 0)));
    // The rect captured at press wins whenever it is valid, even if the
    // registry refresh has not landed yet on the WinEvent thread.
    let (owner, clicked) = crate::platform::start_menu_state::pressed_start_anchor();
    let owner_matches = if dock_hwnd != 0 {
        owner == dock_hwnd
    } else {
        // A press-time rect without a named dock must still belong to the dock
        // this call resolved, so one monitor's button can never anchor another.
        owner != 0 && owner == selected_owner
    };
    if owner_matches {
        crate::platform::start_menu_state::choose_start_anchor(clicked, selected)
    } else {
        selected
    }
}

/// Drops every anchor published by `destroyed`, so a dock that was destroyed
/// (monitor hot-unplug, settings reload) cannot keep supplying a stale Start
/// rect to a later `on_opened` selection.
pub fn retain_dock(anchors: &mut Vec<AnchorEntry>, destroyed: usize) {
    anchors.retain(|(owner, _, _)| *owner != destroyed);
}

pub fn publish_shell_button_anchor(hwnd: usize, kind: FlyoutKind, anchor: (i32, i32, i32, i32)) {
    if let Ok(mut anchors) = SHELL_BUTTON_ANCHORS.lock() {
        if let Some(entry) = anchors
            .iter_mut()
            .find(|(owner, k, _)| *owner == hwnd && *k == kind)
        {
            entry.2 = anchor;
        } else {
            anchors.push((hwnd, kind, anchor));
        }
    }
}

/// Wire codes used by `WM_APP_SHELL_FLYOUT`: stable, distinct per kind, and
/// deliberately small so the message payload stays obvious at every call site.
pub fn flyout_code(kind: FlyoutKind) -> usize {
    match kind {
        FlyoutKind::Start => 0,
        FlyoutKind::Search => 1,
        FlyoutKind::ControlCenter => 2,
    }
}

pub fn flyout_kind_from_code(code: usize) -> FlyoutKind {
    match code {
        1 => FlyoutKind::Search,
        2 => FlyoutKind::ControlCenter,
        _ => FlyoutKind::Start,
    }
}
