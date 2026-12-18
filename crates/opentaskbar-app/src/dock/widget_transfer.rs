//! Shared pointer session for moving a widget between Dock and Dynamic Island
//! surfaces. The session lives on the dock UI thread, where all native window
//! callbacks already run. It deliberately owns no widget settings or layout
//! state. Callers commit a completed drop only after validating their surface
//! and insertion point.

use std::cell::RefCell;
use std::sync::Arc;

use opentaskbar_core::dynamic_island as placement;
use opentaskbar_core::settings::{self, DockSettings};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsWindow, IsWindowVisible, PostMessageW,
};

use crate::dock::dcomp::DcompEngine;
use crate::dock::widget_drag_ghost::WidgetGhostFrame;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidgetTransferSurface {
    Dock,
    Island,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WidgetTransferSource {
    pub widget_id: String,
    pub surface: WidgetTransferSurface,
    pub hwnd: usize,
    pub display_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WidgetTransferTarget {
    pub surface: WidgetTransferSurface,
    pub hwnd: usize,
    pub display_key: String,
    pub insertion_index: Option<usize>,
    pub display_order: Option<Arc<[String]>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WidgetTransferDrop {
    pub source: WidgetTransferSource,
    pub target: WidgetTransferTarget,
}

#[derive(Clone, Debug)]
struct RegisteredSurface {
    surface: WidgetTransferSurface,
    hwnd: usize,
    display_key: String,
    visible_bounds: Option<(i32, i32, i32, i32)>,
}

#[derive(Clone, Debug)]
struct WidgetTransferSession {
    source: WidgetTransferSource,
    target: Option<WidgetTransferTarget>,
    point: (i32, i32),
}

thread_local! {
    static REGISTERED_SURFACES: RefCell<Vec<RegisteredSurface>> = const { RefCell::new(Vec::new()) };
    static SESSION: RefCell<Option<WidgetTransferSession>> = const { RefCell::new(None) };
}

fn window_rect(hwnd: usize) -> Option<RECT> {
    if hwnd == 0 {
        return None;
    }
    let mut rect = RECT::default();
    // SAFETY: the handle is revalidated immediately before querying its bounds.
    (unsafe {
        IsWindow(hwnd as HWND) != 0
            && IsWindowVisible(hwnd as HWND) != 0
            && GetWindowRect(hwnd as HWND, &raw mut rect) != 0
    })
    .then_some(rect)
}

fn contains(rect: RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

/// Visible bounds of one registered surface, preferring the renderer geometry
/// over the (possibly transparent) HWND rect.
fn surface_bounds(hwnd: usize) -> Option<(i32, i32, i32, i32)> {
    REGISTERED_SURFACES.with(|surfaces| {
        let surfaces = surfaces.borrow();
        let entry = surfaces.iter().find(|entry| entry.hwnd == hwnd)?;
        entry.visible_bounds.or_else(|| {
            window_rect(hwnd).map(|rect| (rect.left, rect.top, rect.right, rect.bottom))
        })
    })
}

/// A Dock already lifts the dragged widget inside its own visual tree, so the
/// popup ghost stays hidden while the pointer is over it. An Island chip does
/// not follow the pointer, so its ghost remains visible there.
fn dock_source_covers(source: &WidgetTransferSource, point: POINT) -> bool {
    source.surface == WidgetTransferSurface::Dock
        && surface_bounds(source.hwnd).is_some_and(|(left, top, right, bottom)| {
            point.x >= left && point.x < right && point.y >= top && point.y < bottom
        })
}

/// Registers one live Dock or Island HWND as a possible drop surface.
pub(crate) fn register_surface(surface: WidgetTransferSurface, hwnd: usize, display_key: &str) {
    if hwnd == 0 {
        return;
    }
    REGISTERED_SURFACES.with(|surfaces| {
        let mut surfaces = surfaces.borrow_mut();
        surfaces.retain(|entry| entry.hwnd != hwnd);
        surfaces.push(RegisteredSurface {
            surface,
            hwnd,
            display_key: display_key.to_owned(),
            visible_bounds: None,
        });
    });
}

/// Store the same visible geometry used by the surface renderer. The HWND can
/// include transparent headroom, which must never accept a drop.
pub(crate) fn set_surface_bounds(hwnd: usize, bounds: Option<windows::Win32::Foundation::RECT>) {
    REGISTERED_SURFACES.with(|surfaces| {
        if let Some(surface) = surfaces
            .borrow_mut()
            .iter_mut()
            .find(|entry| entry.hwnd == hwnd)
        {
            surface.visible_bounds =
                bounds.map(|rect| (rect.left, rect.top, rect.right, rect.bottom));
        }
    });
}

pub(crate) fn unregister_surface(hwnd: usize) {
    REGISTERED_SURFACES.with(|surfaces| surfaces.borrow_mut().retain(|entry| entry.hwnd != hwnd));
    let affected = SESSION.with(|session| {
        let session = session.borrow();
        let active = session.as_ref()?;
        (active.source.hwnd == hwnd
            || active
                .target
                .as_ref()
                .is_some_and(|target| target.hwnd == hwnd))
        .then_some(active.source.hwnd)
    });
    if let Some(source) = affected {
        cancel();
        if source != hwnd {
            // SAFETY: the generation prevents this abort from affecting a later drag.
            unsafe {
                let _ = PostMessageW(
                    source as HWND,
                    crate::dock::drag_input::DRAG_ABORT,
                    crate::dock::drag_input::generation(),
                    0,
                );
            }
        }
    }
}

/// Resolves the topmost registered surface containing a physical screen point.
/// Registration order is used as the tie breaker because islands and Docks can
/// overlap while a hidden or auto-hiding surface is transitioning.
pub(crate) fn target_at(point: POINT) -> Option<WidgetTransferTarget> {
    REGISTERED_SURFACES.with(|surfaces| {
        surfaces.borrow().iter().rev().find_map(|entry| {
            let (left, top, right, bottom) = entry.visible_bounds?;
            if point.x < left || point.x >= right || point.y < top || point.y >= bottom {
                return None;
            }
            let rect = window_rect(entry.hwnd)?;
            contains(rect, point).then_some(WidgetTransferTarget {
                surface: entry.surface,
                hwnd: entry.hwnd,
                display_key: entry.display_key.clone(),
                insertion_index: None,
                display_order: None,
            })
        })
    })
}

pub(crate) fn begin(
    source: WidgetTransferSource,
    point: POINT,
    engine: &DcompEngine,
    frame: WidgetGhostFrame,
) -> bool {
    if source.widget_id.trim().is_empty() || source.hwnd == 0 {
        return false;
    }
    if !crate::dock::widget_drag_ghost::begin(point, engine, frame) {
        crate::dock::widget_drag_ghost::end();
        opentaskbar_core::log::warn("Widget drag feedback could not be created.");
        return false;
    }
    // While the pointer is still over a Dock source, that surface's own lifted
    // widget is the visual; the popup takes over when the pointer leaves it.
    crate::dock::widget_drag_ghost::set_visible(!dock_source_covers(&source, point));
    SESSION.with(|session| {
        *session.borrow_mut() = Some(WidgetTransferSession {
            target: target_at(point),
            source,
            point: (point.x, point.y),
        });
    });
    true
}

pub(crate) fn update_point(
    point: POINT,
    engine: Option<&DcompEngine>,
) -> Option<WidgetTransferTarget> {
    crate::dock::widget_drag_ghost::update(point, engine);
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        let active = session.as_mut()?;
        active.point = (point.x, point.y);
        crate::dock::widget_drag_ghost::set_visible(!dock_source_covers(&active.source, point));
        let previous = active.target.as_ref().map(|target| target.hwnd);
        let Some(mut target) = target_at(point) else {
            // A drag leaving every registered surface must not retain the last
            // valid target. Keeping it would turn an invalid release in a gap
            // into an accidental drop on the previous monitor.
            active.target = None;
            if let Some(hwnd) = previous {
                notify_surface(hwnd);
            }
            return None;
        };
        if let Some(previous) = active.target.as_ref()
            && previous.surface == target.surface
            && previous.hwnd == target.hwnd
            && previous
                .display_key
                .eq_ignore_ascii_case(&target.display_key)
        {
            target.insertion_index = previous.insertion_index;
            target.display_order.clone_from(&previous.display_order);
        }
        let changed = active.target.as_ref().is_none_or(|previous| {
            previous.surface != target.surface
                || previous.hwnd != target.hwnd
                || !previous
                    .display_key
                    .eq_ignore_ascii_case(&target.display_key)
        });
        active.target = Some(target.clone());
        if changed
            && let Some(hwnd) = previous
            && target.hwnd != hwnd
        {
            notify_surface(hwnd);
        }
        Some(target)
    })
}

pub(crate) fn set_insertion_index(index: Option<usize>) {
    SESSION.with(|session| {
        if let Some(target) = session
            .borrow_mut()
            .as_mut()
            .and_then(|active| active.target.as_mut())
        {
            target.insertion_index = index;
        }
    });
}

pub(crate) fn set_island_insertion_index(index: usize, order: &[String]) {
    SESSION.with(|session| {
        if let Some(target) = session
            .borrow_mut()
            .as_mut()
            .and_then(|active| active.target.as_mut())
        {
            target.insertion_index = Some(index);
            if target.display_order.is_none() {
                target.display_order = Some(Arc::from(order));
            }
        }
    });
}

pub(crate) fn active() -> bool {
    SESSION.with(|session| session.borrow().is_some())
}

pub(crate) fn source() -> Option<WidgetTransferSource> {
    SESSION.with(|session| {
        session
            .borrow()
            .as_ref()
            .map(|active| active.source.clone())
    })
}

pub(crate) fn target() -> Option<WidgetTransferTarget> {
    SESSION.with(|session| {
        session
            .borrow()
            .as_ref()
            .and_then(|active| active.target.clone())
    })
}

/// Requests a target-surface repaint without moving input capture. The source
/// HWND remains the only armed hook destination; the target handles the
/// notification as visual feedback and insertion-index feedback only.
pub(crate) fn notify_target() {
    let Some(source) = source() else {
        return;
    };
    let Some(target) = target() else {
        return;
    };
    if target.hwnd == source.hwnd {
        return;
    }
    // SAFETY: the target receives only the session generation.
    unsafe {
        let _ = PostMessageW(
            target.hwnd as HWND,
            crate::dock::drag_input::DRAG_TARGET,
            crate::dock::drag_input::generation(),
            0,
        );
    }
}

pub(crate) fn target_point(hwnd: usize, generation: usize) -> Option<POINT> {
    if generation != crate::dock::drag_input::generation() {
        return None;
    }
    SESSION.with(|session| {
        let session = session.borrow();
        let active = session.as_ref()?;
        (active.target.as_ref()?.hwnd == hwnd).then_some(POINT {
            x: active.point.0,
            y: active.point.1,
        })
    })
}

/// Requests one final repaint after a session is committed or cancelled.
/// This is intentionally separate from [`notify_target`], because the
/// session has already been cleared by then.
pub(crate) fn notify_surface(hwnd: usize) {
    if hwnd == 0 {
        return;
    }
    // SAFETY: callers retain the target HWND from a previously validated
    // transfer surface; a destroyed HWND simply rejects the posted message.
    unsafe {
        let _ = PostMessageW(hwnd as HWND, crate::dock::drag_input::DRAG_MOVE, 0, 0);
    }
}

pub(crate) fn finish(point: POINT) -> Option<WidgetTransferDrop> {
    crate::dock::widget_drag_ghost::end();
    SESSION.with(|session| {
        let mut session = session.borrow_mut();
        let active = session.take()?;
        crate::dock::drag_input::cancel(active.source.hwnd);
        if let Some(target) = active.target.as_ref() {
            notify_surface(target.hwnd);
        }
        // Re-resolve the physical release point. The hook can deliver a final
        // point after the last coalesced move, so the cached target is only
        // useful for its insertion index, never for validity.
        let mut target = target_at(point)?;
        if let Some(previous) = active.target
            && previous.surface == target.surface
            && previous.hwnd == target.hwnd
            && previous
                .display_key
                .eq_ignore_ascii_case(&target.display_key)
        {
            target.insertion_index = previous.insertion_index;
            target.display_order = previous.display_order;
        }
        Some(WidgetTransferDrop {
            source: active.source,
            target,
        })
    })
}

pub(crate) fn cancel() {
    crate::dock::widget_drag_ghost::end();
    let active = SESSION.with(|session| session.borrow_mut().take());
    if let Some(active) = active {
        crate::dock::drag_input::cancel(active.source.hwnd);
        if let Some(target) = active.target {
            notify_surface(target.hwnd);
        }
    }
}

fn find_placement<'a>(settings: &'a DockSettings, widget_id: &str) -> Option<&'a str> {
    settings
        .dynamic_island_placements
        .iter()
        .find(|(id, _)| placement::same_widget_id(id, widget_id))
        .map(|(_, target)| target.as_str())
}

fn update_island_order(
    settings: &mut DockSettings,
    source_display: Option<&str>,
    target_display: Option<&str>,
    widget_id: &str,
    insertion_index: Option<usize>,
    display_order: Option<&[String]>,
) {
    // Other displays can independently host the same widget.
    if let Some(source_display) = source_display {
        for (display, order) in &mut settings.dynamic_island_widget_orders {
            if display.eq_ignore_ascii_case(source_display) {
                order.retain(|id| !placement::same_widget_id(id, widget_id));
            }
        }
    }
    let Some(target_display) = target_display else {
        return;
    };
    let key = settings
        .dynamic_island_widget_orders
        .keys()
        .find(|display| display.eq_ignore_ascii_case(target_display))
        .cloned()
        .unwrap_or_else(|| target_display.to_owned());
    let order = settings
        .dynamic_island_widget_orders
        .entry(key)
        .or_default();
    if order.is_empty()
        && let Some(display_order) = display_order
    {
        order.extend_from_slice(display_order);
    }
    order.retain(|id| !placement::same_widget_id(id, widget_id));
    // The rendered index may omit disabled widgets and the dragged item.
    // Resolve it against the visible order before changing the persisted list.
    let index = insertion_index
        .and_then(|index| {
            let visible = display_order?;
            visible
                .get(index..)?
                .iter()
                .filter(|id| !placement::same_widget_id(id, widget_id))
                .find_map(|id| {
                    order
                        .iter()
                        .position(|item| placement::same_widget_id(item, id))
                })
        })
        .unwrap_or(order.len());
    order.insert(index, widget_id.to_owned());
}

fn update_dock_order(settings: &mut DockSettings, widget_id: &str, insertion_index: Option<usize>) {
    if settings.widget_order.is_empty() {
        // An empty persisted order means the catalog's default order, not an
        // empty Dock. Materialize that default before applying a cross-surface
        // insertion so a move cannot discard the other enabled widgets.
        let default_order: Vec<String> = crate::widgets::active_widgets(settings)
            .into_iter()
            .map(|widget| widget.id.to_owned())
            .collect();
        settings.widget_order = default_order;
    }
    settings
        .widget_order
        .retain(|id| !placement::same_widget_id(id, widget_id));
    let index = insertion_index
        .unwrap_or(settings.widget_order.len())
        .min(settings.widget_order.len());
    settings
        .widget_order
        .insert(index, settings::canonical_widget_order_id(widget_id));
}

/// Commits a valid surface drop while preserving the independent placement
/// component that the drag did not move. The caller remains responsible for
/// persistence and live broadcast after this returns `true`.
pub(crate) fn apply_drop(settings: &mut DockSettings, drop: &WidgetTransferDrop) -> bool {
    if drop.source.widget_id.trim().is_empty() || drop.target.display_key.trim().is_empty() {
        return false;
    }
    if drop.target.surface == WidgetTransferSurface::Island
        && (settings.focus_mode
            && (!opentaskbar_platform::monitors::is_focus_mode_widget(&drop.source.widget_id)
                || !settings.dynamic_island_show_focus_widgets())
            || !crate::widgets::active_widgets(settings)
                .iter()
                .any(|widget| placement::same_widget_id(widget.id, &drop.source.widget_id)))
    {
        // A stale drag must not enable an unregistered/disabled widget on an
        // island. The target HWND alone proves only that the surface is live,
        // not that this widget can be rendered there.
        return false;
    }
    if drop.source.surface == WidgetTransferSurface::Dock
        && drop.target.surface == WidgetTransferSurface::Dock
        && drop.source.hwnd == drop.target.hwnd
    {
        return false;
    }
    let current = find_placement(settings, &drop.source.widget_id)
        .map(|target| placement::widget_placement_targets(Some(target)))
        .unwrap_or_else(|| placement::widget_placement_targets(None));
    let mut next = current;
    match (drop.source.surface, drop.target.surface) {
        (WidgetTransferSurface::Dock, WidgetTransferSurface::Island) => {
            next.dock = placement::remove_display_from_target(&next.dock, &drop.source.display_key);
            next.island = placement::add_display_to_target(&next.island, &drop.target.display_key);
            update_island_order(
                settings,
                None,
                Some(&drop.target.display_key),
                &drop.source.widget_id,
                drop.target.insertion_index,
                drop.target.display_order.as_deref(),
            );
        }
        (WidgetTransferSurface::Island, WidgetTransferSurface::Dock) => {
            next.island =
                placement::remove_display_from_target(&next.island, &drop.source.display_key);
            next.dock = placement::add_display_to_target(&next.dock, &drop.target.display_key);
            update_island_order(
                settings,
                Some(&drop.source.display_key),
                None,
                &drop.source.widget_id,
                None,
                None,
            );
            update_dock_order(
                settings,
                &drop.source.widget_id,
                drop.target.insertion_index,
            );
        }
        (WidgetTransferSurface::Island, WidgetTransferSurface::Island) => {
            next.island = placement::move_display_target(
                &next.island,
                &drop.source.display_key,
                &drop.target.display_key,
            );
            update_island_order(
                settings,
                Some(&drop.source.display_key),
                Some(&drop.target.display_key),
                &drop.source.widget_id,
                drop.target.insertion_index,
                drop.target.display_order.as_deref(),
            );
        }
        (WidgetTransferSurface::Dock, WidgetTransferSurface::Dock) => {
            next.dock = placement::move_display_target(
                &next.dock,
                &drop.source.display_key,
                &drop.target.display_key,
            );
            update_dock_order(
                settings,
                &drop.source.widget_id,
                drop.target.insertion_index,
            );
        }
    }
    settings
        .dynamic_island_placements
        .retain(|id, _| !placement::same_widget_id(id, &drop.source.widget_id));
    if let Some(encoded) = placement::encode_widget_placement_targets(&next) {
        settings.dynamic_island_placements.insert(
            settings::canonical_widget_setting_id(&drop.source.widget_id),
            encoded,
        );
    }
    true
}
