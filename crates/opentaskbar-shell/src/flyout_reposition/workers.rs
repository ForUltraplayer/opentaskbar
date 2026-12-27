//! Reposition workers and the open-flyout monitor loop (including UIA panel measurement).
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

use std::cell::OnceCell;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use opentaskbar_core::log;
use opentaskbar_core::settings::{DockEdge, load_from, settings_path};
use windows::Win32::Foundation::HWND as WinHwnd;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, UIA_CustomControlTypeId, UIA_GroupControlTypeId,
    UIA_PaneControlTypeId, UIA_WindowControlTypeId,
};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;

use super::discovery::{
    anchor_display, apply_position, apply_position_async, find_control_center_window,
    find_search_window_for_anchor, find_start_window, is_core_window, is_valid_host_hwnd,
    is_valid_hwnd, is_window_live, rect_area, window_belongs_to, window_pid, window_rect,
    window_region, work_area,
};
use super::geometry::{
    anchor_fits_edge, compute_flyout_target, compute_search_target, edge_implied_by_anchor,
    is_full_screen_canvas, visible_start_panel_target,
};
use super::model::{
    ANCHOR_ATTEMPT, ANCHOR_VALID, ANCHORED, ANCHORED_HWND, ATTEMPT_DELAY_MS, ATTEMPTS, Anchor,
    CONTROL_CENTER_ATTEMPTS, CONTROL_CENTER_DELAY_MS, CONTROL_CENTER_REASSERT_MS, FlyoutKind,
    SEARCH_ATTEMPTS, SEARCH_DELAY_MS, SEARCH_MONITOR_MAX_CORRECTIONS, SEARCH_MONITOR_POLL_MS,
    SEARCH_MONITOR_TIMEOUT, SEARCH_SETTLE_DELAY_MS, SEARCH_SETTLE_FRAMES, SEARCH_SETTLE_RETRIES,
};
use super::state::{
    bump_generation, cancelled, clear_anchor_state, generation_for, is_enabled, mark_closed,
    moved_canvas_origin, remember_moved_canvas, restore_moved_canvas_if_hidden, set_anchored,
    token_is_current,
};
use crate::flyout_writer;

// ---- Public entry points -------------------------------------------------------

/// Dock edge from the last settings snapshot applied through
/// [`set_configured_edge`]. The Start/Search fast paths run on the UI thread and
/// must not read `settings.json`; the app refreshes this on every settings
/// reload, and only a standalone shell consumer falls back to one read.
static CONFIGURED_EDGE: Mutex<Option<DockEdge>> = Mutex::new(None);

pub fn set_configured_edge(edge: DockEdge) {
    if let Ok(mut slot) = CONFIGURED_EDGE.lock() {
        *slot = Some(edge);
    }
}

pub(crate) fn configured_edge() -> DockEdge {
    if let Ok(slot) = CONFIGURED_EDGE.lock()
        && let Some(edge) = *slot
    {
        return edge;
    }
    let edge = load_from(&settings_path()).edge;
    if let Ok(mut slot) = CONFIGURED_EDGE.lock() {
        *slot = Some(edge);
    }
    edge
}

struct RepositionRequest {
    anchor: Anchor,
    hwnd_hint: usize,
    token: u64,
    writer_token: u64,
}

struct RepositionQueue {
    pending: Option<RepositionRequest>,
    running: bool,
}

static REPOSITION_QUEUES: [Mutex<RepositionQueue>; 3] = [const {
    Mutex::new(RepositionQueue {
        pending: None,
        running: false,
    })
}; 3];

fn reposition_queue(kind: FlyoutKind) -> std::sync::MutexGuard<'static, RepositionQueue> {
    REPOSITION_QUEUES[kind.index()]
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Schedules a native flyout reposition on a background worker for `kind`.
///
/// Returns `false` only when nothing could be scheduled (disabled feature,
/// invalid anchor or thread creation failure). The real result is reported
/// asynchronously via [`super::is_anchored`] for Start, so the UI thread never blocks
/// on shell animation frames. A new call cancels any in-flight request for the
/// same flyout via its generation token and replaces its sole pending request.
pub fn reposition_flyout(kind: FlyoutKind, anchor: Anchor, hwnd_hint: usize) -> bool {
    if !is_enabled() {
        log::info(format!(
            "{}Anchor disabled by the native flyout flag.",
            kind.label()
        ));
        return false;
    }
    if !anchor.is_valid() {
        log::warn(format!(
            "{}Anchor rejected an empty anchor rect.",
            kind.label()
        ));
        if kind == FlyoutKind::Start {
            mark_closed();
        }
        return false;
    }
    let mut queue = reposition_queue(kind);
    let token = bump_generation(kind);
    if kind == FlyoutKind::Start {
        ANCHORED.store(false, Ordering::Release);
        ANCHOR_VALID.store(true, Ordering::Release);
        ANCHORED_HWND.store(0, Ordering::Release);
        ANCHOR_ATTEMPT.store(true, Ordering::Release);
    }
    queue.pending = Some(RepositionRequest {
        anchor,
        hwnd_hint,
        token,
        writer_token: flyout_writer::generation(),
    });
    if queue.running {
        return true;
    }
    let name = format!("opentaskbar-{}-anchor", kind.label().to_ascii_lowercase());
    let spawned = thread::Builder::new()
        .name(name)
        .spawn(move || run_reposition_queue(kind));
    if spawned.is_err() {
        queue.pending = None;
        log::error(format!(
            "{}Anchor could not spawn its reposition worker.",
            kind.label()
        ));
        if kind == FlyoutKind::Start {
            mark_closed();
        }
        return false;
    }
    queue.running = true;
    true
}

fn run_reposition_queue(kind: FlyoutKind) {
    loop {
        let request = {
            let mut queue = reposition_queue(kind);
            let Some(request) = queue.pending.take() else {
                queue.running = false;
                drop(queue);
                return;
            };
            request
        };
        let RepositionRequest {
            anchor,
            hwnd_hint,
            token,
            writer_token,
        } = request;
        let configured = configured_edge();
        let Some((work, dpi)) = anchor_display(anchor) else {
            if kind == FlyoutKind::Start {
                let _pending = PendingGuard(token);
            }
            log::result(kind.label(), "display-unavailable", false, false, &[]);
            continue;
        };
        let edge = consistent_edge(configured, anchor, work, dpi);
        log::info(format!(
            "{}Anchor repositioning [{},{}-{},{}], edge {edge:?}, hint {hwnd_hint:#x}.",
            kind.label(),
            anchor.left,
            anchor.top,
            anchor.right,
            anchor.bottom
        ));
        flyout_worker(kind, anchor, hwnd_hint, edge, work, token, writer_token);
    }
}

/// Guards against a stale settings read: the anchor comes from the live app,
/// so when it clearly belongs to a different edge than the settings file claims
/// (dock moved after the file was read), trust the anchor geometry. An anchor that
/// still fits the configured edge keeps it: a corner Start button is near two edges.
pub(crate) fn consistent_edge(
    configured: DockEdge,
    anchor: Anchor,
    work: Anchor,
    dpi: u32,
) -> DockEdge {
    if anchor_fits_edge(configured, anchor, work, dpi) {
        return configured;
    }
    let implied = edge_implied_by_anchor(anchor, work, dpi);
    if implied == configured {
        return configured;
    }
    log::debug(format!(
        "Flyout edge {configured:?} disagrees with the anchor geometry; \
         placing from the implied {implied:?} edge."
    ));
    implied
}

/// Back-compatible Start entry point. Kept for the app's UNCLOAKED callback.
pub fn reposition_start(anchor: Anchor, hwnd_hint: usize) -> bool {
    reposition_flyout(FlyoutKind::Start, anchor, hwnd_hint)
}
/// Clears the Start pending flag on every worker exit path, but never steals it
/// from a newer attempt (or from a close/open transition that bumped the token).
struct PendingGuard(u64);

impl Drop for PendingGuard {
    fn drop(&mut self) {
        let _queue = reposition_queue(FlyoutKind::Start);
        if token_is_current(self.0, generation_for(FlyoutKind::Start)) {
            ANCHOR_ATTEMPT.store(false, Ordering::Release);
        }
    }
}

/// Journals a settled original rect. The second sample prevents an entrance
/// animation frame from being recorded; `flyout_writer::remember` enforces the
/// minimum `100x100` size gate. Skips journaling if the worker was cancelled while
/// waiting for the window to settle.
fn journal_original(
    kind: FlyoutKind,
    token: u64,
    writer_token: u64,
    hwnd: usize,
    pid: u32,
    canvas: bool,
) -> Option<Position> {
    thread::sleep(Duration::from_millis(30));
    if cancelled(kind, token, writer_token) || !is_window_live(hwnd) {
        return None;
    }
    let rect = window_rect(hwnd)?;
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let (left, top) = if canvas {
        moved_canvas_origin(hwnd, pid).unwrap_or((rect.left, rect.top))
    } else {
        (rect.left, rect.top)
    };
    flyout_writer::remember(hwnd, pid, left, top, width, height);
    Some((left, top))
}
fn host_work_area(host: RECT) -> Anchor {
    work_area(Anchor {
        left: host.left,
        top: host.top,
        right: host.right,
        bottom: host.bottom,
    })
}

fn is_start_canvas(host: RECT, source: Anchor) -> bool {
    // Windows sizes the canvas for the display it opened on. The dock may be
    // on a much larger display, or on a narrow portrait display.
    is_full_screen_canvas(host.right - host.left, source.width())
        && is_full_screen_canvas(host.bottom - host.top, source.height())
}
fn flyout_worker(
    kind: FlyoutKind,
    anchor: Anchor,
    hwnd_hint: usize,
    edge: DockEdge,
    work: Anchor,
    token: u64,
    writer_token: u64,
) {
    match kind {
        FlyoutKind::Start => start_worker(anchor, hwnd_hint, edge, token, writer_token, work),
        FlyoutKind::Search => search_worker(anchor, edge, token, writer_token, work),
        FlyoutKind::ControlCenter => control_center_worker(anchor, edge, token, writer_token, work),
    }
}
fn dpi_for(hwnd: usize) -> u32 {
    // SAFETY: DPI query on a handle validated by the caller.
    let dpi = unsafe { GetDpiForWindow(hwnd as HWND) };
    if dpi == 0 { 96 } else { dpi }
}
/// Picks the real Start window between a hook hint and live discovery.
/// Larger area wins; on equal areas (for example, a full-screen auxiliary host
/// alongside the real Windows 11 `CoreWindow` canvas), `CoreWindow` wins.
#[must_use]
fn choose_start_hwnd(
    hint: Option<(usize, i64, bool)>,
    discovered: Option<(usize, i64, bool)>,
) -> Option<usize> {
    match (hint, discovered) {
        (Some((hint_hwnd, hint_area, hint_core)), Some((found_hwnd, found_area, found_core)))
            if found_hwnd != hint_hwnd =>
        {
            if found_area > hint_area || (found_area == hint_area && found_core && !hint_core) {
                Some(found_hwnd)
            } else {
                Some(hint_hwnd)
            }
        }
        (Some((hint_hwnd, _, _)), _) => Some(hint_hwnd),
        (None, Some((found_hwnd, _, _))) => Some(found_hwnd),
        (None, None) => None,
    }
}

fn start_hwnd_candidate(hwnd: usize) -> Option<(usize, i64, bool)> {
    is_valid_hwnd(hwnd).then(|| {
        let area = window_rect(hwnd).map_or(0, rect_area);
        (hwnd, area, is_core_window(hwnd))
    })
}

fn start_worker(
    anchor: Anchor,
    hwnd_hint: usize,
    edge: DockEdge,
    token: u64,
    writer_token: u64,
    work: Anchor,
) {
    let _pending = PendingGuard(token);
    if !cancelled(FlyoutKind::Start, token, writer_token)
        && let Some((entry, target)) = cached_canvas_target(anchor, edge, work, false)
        && !cancelled(FlyoutKind::Start, token, writer_token)
        && apply_position(entry.hwnd, target.0, target.1)
    {
        remember_moved_canvas(entry.hwnd, entry.pid, entry.original);
        let placement = StartPlacement {
            anchor,
            edge,
            work,
            original: entry.original,
            pid: entry.pid,
            canvas: true,
        };
        monitor_while_open(entry.hwnd, token, writer_token, placement, true);
        return;
    }
    let mut previous_rect = None;
    for _ in 0..ATTEMPTS {
        thread::sleep(Duration::from_millis(ATTEMPT_DELAY_MS));
        if cancelled(FlyoutKind::Start, token, writer_token) {
            return;
        }
        // A cloak-event HWND can be recycled or point to an auxiliary Win11
        // host while the visible Start canvas lives on a CoreWindow Start HWND.
        // Revalidate every round and prefer the largest / CoreWindow Start host.
        let discovered = find_start_window().and_then(start_hwnd_candidate);
        let hint = start_hwnd_candidate(hwnd_hint);
        let Some(hwnd) = choose_start_hwnd(hint, discovered) else {
            continue;
        };
        if !is_valid_hwnd(hwnd) {
            continue;
        }
        let Some(rect) = window_rect(hwnd) else {
            continue;
        };
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            continue;
        }
        let observed_rect = (hwnd, rect.left, rect.top, rect.right, rect.bottom);
        if previous_rect.replace(observed_rect) != Some(observed_rect) {
            continue;
        }
        let pid = window_pid(hwnd);
        let prepositioned = moved_canvas_origin(hwnd, pid).is_some();
        let canvas = prepositioned || is_start_canvas(rect, host_work_area(rect));
        let Some(original) =
            journal_original(FlyoutKind::Start, token, writer_token, hwnd, pid, canvas)
        else {
            continue;
        };
        // The Windows 11 HWND is a canvas, not the actual Start panel.
        // Never move it to a nominal origin and then chase its visible panel.
        // The bounded placement pass below measures the actual panel first.
        if cancelled(FlyoutKind::Start, token, writer_token) || !is_valid_hwnd(hwnd) {
            return;
        }
        let placement = StartPlacement {
            anchor,
            edge,
            work,
            original,
            pid,
            canvas,
        };
        monitor_while_open(hwnd, token, writer_token, placement, prepositioned);
        return;
    }
    let still_current = {
        let _queue = reposition_queue(FlyoutKind::Start);
        let still_current = !cancelled(FlyoutKind::Start, token, writer_token);
        if still_current {
            clear_anchor_state();
        }
        still_current
    };
    if still_current {
        log::result("StartAnchor", "window-not-found", false, false, &[]);
    }
}
struct AutomationApartment;

impl Drop for AutomationApartment {
    fn drop(&mut self) {
        // SAFETY: constructed only after successful initialization on this thread.
        unsafe { CoUninitialize() };
    }
}

struct StartAutomation {
    // Field order releases the interface before its owning COM apartment.
    client: IUIAutomation,
    _apartment: AutomationApartment,
}

impl StartAutomation {
    fn initialize() -> Option<Self> {
        // SAFETY: the monitor thread owns the apartment and all UIA interfaces.
        if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
            return None;
        }
        let apartment = AutomationApartment;
        // SAFETY: COM is initialized above and the guard outlives the client.
        let client =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()?;
        Some(Self {
            client,
            _apartment: apartment,
        })
    }
}
const START_PANEL_MAX_WALK_DEPTH: u8 = 4;
const START_PANEL_MAX_WALK_NODES: usize = 128;
const PANEL_HOST_OVERHANG: i32 = 64;

fn visible_start_panel_rect(automation: &IUIAutomation, hwnd: usize, host: RECT) -> Option<RECT> {
    // SAFETY: hwnd is checked by the caller and all returned COM interfaces are scoped locally.
    let root = unsafe { automation.ElementFromHandle(WinHwnd(hwnd as *mut _)) }.ok()?;
    let walker = unsafe { automation.ControlViewWalker() }.ok()?;
    let host_area = rect_area(host);
    let mut best: Option<(RECT, i64)> = None;
    let mut side_panes = Vec::new();
    let mut queue = VecDeque::new();
    queue.push_back((root, 0u8));
    let mut visited = 0usize;

    // Bounded shallow BFS avoids enumerating hundreds of app-grid leaf tiles on
    // Windows 11's single-page Start menu while still reaching the panel host.
    while let Some((node, depth)) = queue.pop_front() {
        if visited >= START_PANEL_MAX_WALK_NODES {
            break;
        }
        visited += 1;

        if depth > 0 {
            // SAFETY: UIA property reads on a valid element from this apartment.
            let control_type = unsafe { node.CurrentControlType() }.ok();
            let is_container = control_type.is_some_and(|ct| {
                ct == UIA_PaneControlTypeId
                    || ct == UIA_CustomControlTypeId
                    || ct == UIA_GroupControlTypeId
                    || ct == UIA_WindowControlTypeId
            });
            let on_screen = unsafe { node.CurrentIsOffscreen() }.is_ok_and(|value| value.0 == 0);
            if is_container
                && on_screen
                && let Ok(uia_rect) = unsafe { node.CurrentBoundingRectangle() }
            {
                let rect = RECT {
                    left: uia_rect.left,
                    top: uia_rect.top,
                    right: uia_rect.right,
                    bottom: uia_rect.bottom,
                };
                let width = rect.right.saturating_sub(rect.left);
                let height = rect.bottom.saturating_sub(rect.top);
                let host_width = host.right.saturating_sub(host.left);
                if width > 0
                    && height > 0
                    && !is_full_screen_canvas(width, host_width)
                    && panel_within_host_bounds(host, rect)
                {
                    let area = i64::from(width) * i64::from(height);
                    if area < host_area
                        && area >= host_area / 16
                        && best.is_none_or(|(_, best_area)| area > best_area)
                    {
                        best = Some((rect, area));
                    }
                    if area < host_area && area >= host_area / 64 {
                        side_panes.push(rect);
                    }
                }
            }
        }

        if depth < START_PANEL_MAX_WALK_DEPTH
            && let Ok(mut child) = unsafe { walker.GetFirstChildElement(&node) }
        {
            while visited + queue.len() < START_PANEL_MAX_WALK_NODES {
                let next = unsafe { walker.GetNextSiblingElement(&child) }.ok();
                queue.push_back((child, depth + 1));
                let Some(sibling) = next else {
                    break;
                };
                child = sibling;
            }
        }
    }
    best.map(|(rect, _)| start_panel_group(rect, &side_panes, dpi_for(hwnd)))
}

/// Widest gap between the Start panel and a side pane shown next to it.
const SIDE_PANE_MAX_GAP: i32 = 64;
/// Adjacent XAML shadows can overlap slightly (9 physical pixels at 125%).
const SIDE_PANE_MAX_OVERLAP_DIPS: i32 = 8;

/// Union of the Start panel with side panes laid out beside it, such as the
/// phone companion. Windows positions the panel and these panes as one group,
/// so placement must move the whole group or the panel ends up clipped.
fn start_panel_group(panel: RECT, candidates: &[RECT], dpi: u32) -> RECT {
    let panel_height = panel.bottom.saturating_sub(panel.top);
    let min_gap = -scale_dips(SIDE_PANE_MAX_OVERLAP_DIPS, dpi);
    candidates.iter().fold(panel, |group, pane| {
        let height = pane.bottom.saturating_sub(pane.top);
        let vertical_overlap = pane.bottom.min(panel.bottom) - pane.top.max(panel.top);
        // Nested containers and stale pre-move rectangles overlap the panel.
        // Unioning them feeds each canvas displacement back into the group width.
        let gap = pane
            .left
            .saturating_sub(panel.right)
            .max(panel.left.saturating_sub(pane.right));
        let beside = height.saturating_mul(2) >= panel_height
            && vertical_overlap.saturating_mul(2) >= height
            && (min_gap..=SIDE_PANE_MAX_GAP).contains(&gap)
            && (pane.left < panel.left || pane.right > panel.right);
        if !beside {
            return group;
        }
        RECT {
            left: group.left.min(pane.left),
            top: group.top.min(pane.top),
            right: group.right.max(pane.right),
            bottom: group.bottom.max(pane.bottom),
        }
    })
}

/// Windows 11 centres Start (with its side panes) in the canvas unless the
/// taskbar alignment is set to left (`TaskbarAl = 0`).
fn start_menu_centered() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let subkey: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"
        .encode_utf16()
        .chain([0])
        .collect();
    let name: Vec<u16> = "TaskbarAl".encode_utf16().chain([0]).collect();
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: both strings are NUL-terminated and `value` holds `size` bytes.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &raw mut size,
        )
    };
    status != 0 || value != 0
}
// The correction budget belongs to one open session, not to a timer tick.
// Stable observations prevent delayed UIA rectangles from accumulating a
// relative displacement. Never chase Explorer for the lifetime of Start.
const START_PLACEMENT_TIMEOUT: Duration = Duration::from_secs(3);
const START_PLACEMENT_POLL_INTERVAL: Duration = Duration::from_millis(40);
const MONITOR_POLL_INTERVAL: Duration = Duration::from_millis(100);
const START_CORRECTION_LIMIT: u8 = 3;
const START_POSITION_TOLERANCE: u32 = 2;
/// The shell can publish the region a few frames after uncloaking. Give it
/// time before walking the accessibility tree on systems without one.
const START_REGION_SETTLE: Duration = Duration::from_millis(300);
const START_GROUP_RECHECK_INTERVAL: Duration = Duration::from_millis(200);
type Position = (i32, i32);

fn positions_near(a: Position, b: Position) -> bool {
    a.0.abs_diff(b.0) <= START_POSITION_TOLERANCE && a.1.abs_diff(b.1) <= START_POSITION_TOLERANCE
}

/// Bounded placement attempts per open Start session. One retry after a failed
/// first attempt absorbs a single unstable UIA sample; a third attempt would be
/// a loop, so exhaustion there is final.
const START_PLACEMENT_ATTEMPTS: u8 = 2;

#[derive(Debug, PartialEq, Eq)]
enum Correction {
    Wait,
    Move(Position),
    Aligned,
    Exhausted,
}

/// What the placement policy does when an attempt stops moving.
#[derive(Debug, PartialEq, Eq)]
enum PlacementStep {
    /// The host never moved: report the failure without a rollback.
    Fail,
    /// Roll back to the original rect, then retry the full bounded pass.
    RollbackAndRetry,
    /// Roll back to the original rect and give up for this open session.
    RollbackAndStop,
}

#[derive(Default)]
struct CorrectionBudget {
    previous: Option<(Position, Position)>,
    previous_sample: Option<StartSample>,
    uia_before_move: Option<(Position, Position)>,
    moves: u8,
    /// 0-based index of the current bounded placement attempt.
    attempt: u8,
}

impl CorrectionBudget {
    /// Rearms for a fresh attempt and returns `false` when the allowance is spent.
    fn begin_attempt(&mut self) -> bool {
        if self.attempt + 1 >= START_PLACEMENT_ATTEMPTS {
            return false;
        }
        self.attempt += 1;
        self.previous = None;
        self.previous_sample = None;
        self.uia_before_move = None;
        self.moves = 0;
        true
    }

    /// Policy after a non-aligned outcome. Independent of the host state so it
    /// stays unit testable: exactly one retry is allowed after a failed pass.
    fn next_action(&self, moved: bool) -> PlacementStep {
        if !moved {
            PlacementStep::Fail
        } else if self.attempt + 1 < START_PLACEMENT_ATTEMPTS {
            PlacementStep::RollbackAndRetry
        } else {
            PlacementStep::RollbackAndStop
        }
    }
}

impl CorrectionBudget {
    fn observe_sample(
        &mut self,
        current: Position,
        placement: StartPlacement,
        sample: StartSample,
    ) -> Correction {
        // UIA can repeat a pre-move screen rect for several polls. A stable
        // but stale report must not apply the same displacement twice.
        let visible = sample.panel.screen_origin(current);
        if sample.source == PanelSource::Automation
            && self.uia_before_move.is_some_and(|(host, panel)| {
                !positions_near(host, current) && positions_near(panel, visible)
            })
        {
            self.previous = None;
            return Correction::Wait;
        }
        if self.previous_sample.replace(sample) != Some(sample) {
            self.previous = None;
        }
        let target = sample.target(placement);
        let inside = panel_target_within_work_bounds(sample.work, current, sample.panel);
        let correction = self.observe_position(current, target, inside);
        if matches!(correction, Correction::Move(_)) {
            self.uia_before_move =
                (sample.source == PanelSource::Automation).then_some((current, visible));
        }
        correction
    }

    #[cfg(test)]
    fn observe(&mut self, current: Position, target: Position) -> Correction {
        self.observe_position(current, target, true)
    }

    fn observe_position(
        &mut self,
        current: Position,
        target: Position,
        inside: bool,
    ) -> Correction {
        let stable =
            self.previous
                .replace((current, target))
                .is_some_and(|(old_current, old_target)| {
                    positions_near(old_current, current) && positions_near(old_target, target)
                });
        if !stable {
            return Correction::Wait;
        }
        if inside && positions_near(current, target) {
            return Correction::Aligned;
        }
        if self.moves >= START_CORRECTION_LIMIT {
            return Correction::Exhausted;
        }
        self.moves += 1;
        // A subsequent correction requires two fresh observations after the move.
        self.previous = None;
        Correction::Move(target)
    }
}

#[derive(Clone, Copy)]
struct StartPlacement {
    anchor: Anchor,
    edge: DockEdge,
    work: Anchor,
    original: Position,
    pid: u32,
    canvas: bool,
}

fn scale_dips(dips: i32, dpi: u32) -> i32 {
    (f64::from(dips) * f64::from(dpi.max(1)) / 96.0).round() as i32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CanvasGeometry {
    host_size: (i32, i32),
    host_dpi: u32,
    work: Anchor,
    dpi: u32,
    centered: bool,
}

impl CanvasGeometry {
    fn read(hwnd: usize, host: RECT, work: Anchor, dpi: u32) -> Self {
        Self {
            host_size: (host.right - host.left, host.bottom - host.top),
            host_dpi: dpi_for(hwnd),
            work,
            dpi,
            centered: start_menu_centered(),
        }
    }
}

#[derive(Clone, Copy)]
struct CachedCanvasPanel {
    hwnd: usize,
    pid: u32,
    original: Position,
    geometry: CanvasGeometry,
    panel: LockedCanvasPanel,
}

impl CachedCanvasPanel {
    fn panel_for(
        self,
        geometry: CanvasGeometry,
        host: RECT,
        region: Option<RECT>,
    ) -> Option<LockedCanvasPanel> {
        if self.geometry != geometry {
            return None;
        }
        match region {
            Some(bounds) => LockedCanvasPanel::from_region(host, bounds),
            None => Some(self.panel),
        }
    }
}

static CLEAN_CANVAS_PANEL: Mutex<Option<CachedCanvasPanel>> = Mutex::new(None);

/// A cache hit is a provisional move only. Every open still measures the live
/// region, including a pane that appeared while the canvas was cloaked.
fn cached_canvas_target(
    anchor: Anchor,
    edge: DockEdge,
    work: Anchor,
    allow_cloaked: bool,
) -> Option<(CachedCanvasPanel, Position)> {
    let entry = (*CLEAN_CANVAS_PANEL.lock().ok()?)?;
    if window_pid(entry.hwnd) != entry.pid || (!allow_cloaked && !is_valid_hwnd(entry.hwnd)) {
        return None;
    }
    let host = window_rect(entry.hwnd)?;
    let (current_work, dpi) = anchor_display(anchor)?;
    // A translated work area can reuse a measured panel only when its size
    // and DPI match. The live placement pass still verifies the result.
    if current_work.width() != entry.geometry.work.width()
        || current_work.height() != entry.geometry.work.height()
        || dpi != entry.geometry.dpi
    {
        return None;
    }
    let geometry = CanvasGeometry::read(entry.hwnd, host, entry.geometry.work, dpi);
    let source = host_work_area(host);
    let moved = moved_canvas_origin(entry.hwnd, entry.pid);
    let original = moved.unwrap_or((host.left, host.top));
    if entry.original != original
        || !fast_canvas_eligible(moved.is_some() || is_start_canvas(host, source))
    {
        return None;
    }
    let placement = StartPlacement {
        anchor,
        edge,
        work,
        original: entry.original,
        pid: entry.pid,
        canvas: true,
    };
    let panel = entry.panel_for(geometry, host, window_region(entry.hwnd))?;
    let target = panel.target_host_origin(placement, dpi);
    panel_target_within_work_bounds(work, target, panel).then_some((entry, target))
}
/// Moves a previously measured Start canvas to its anchored position
/// synchronously, on the caller's thread. Two call sites, one purpose:
/// never let the menu be *seen* at its resting (centered) origin.
///
/// - the dock's Start-button press, before the open syscommand is sent,
///   while the canvas is still cloaked; and
/// - the UNCLOAKED callback, before the reposition request is queued, for
///   opens the dock did not initiate (Win key).
///
/// Queueing alone left a 40-250 ms window (hook dispatch, anchor lookup,
/// previous monitor thread exit) where the centered panel was already
/// visible. This is one bounded SetWindowPos on a validated cached HWND;
/// it does not touch generations, so the queued worker still runs its
/// verification/monitor pass afterwards. Returns false when no usable
/// cached panel exists (first ever open, geometry changed), callers then
/// rely on the regular worker path unchanged.
pub fn apply_cached_start_canvas(anchor: Anchor) -> bool {
    // The synchronous paths must honor the same master switch as the queued
    // worker (`reposition_flyout`): with native flyout repositioning off,
    // the Start canvas must stay exactly where Windows put it.
    if !is_enabled() || !anchor.is_valid() {
        return false;
    }
    let Some((work, dpi)) = anchor_display(anchor) else {
        return false;
    };
    let configured = configured_edge();
    let edge = consistent_edge(configured, anchor, work, dpi);
    let Some((entry, target)) = cached_canvas_target(anchor, edge, work, true) else {
        return false;
    };
    let hwnd = entry.hwnd;
    if !apply_position_async(hwnd, target.0, target.1) {
        return false;
    }
    remember_moved_canvas(hwnd, entry.pid, entry.original);
    log::debug(format!(
        "StartAnchor pre-positioned hwnd={hwnd:#x} x={} y={}.",
        target.0, target.1
    ));
    true
}

/// The cached-canvas fast path may only move a full-screen Start canvas; a
/// discrete Start window is positioned by the regular measurement pass.
pub(crate) fn fast_canvas_eligible(host_is_canvas: bool) -> bool {
    host_is_canvas
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LockedCanvasPanel {
    local_x: i32,
    local_y: i32,
    width: i32,
    height: i32,
}

impl LockedCanvasPanel {
    fn screen_origin(self, host: Position) -> Position {
        (
            host.0.saturating_add(self.local_x),
            host.1.saturating_add(self.local_y),
        )
    }

    fn from_region(host: RECT, region: RECT) -> Option<Self> {
        let width = host.right.checked_sub(host.left)?;
        let height = host.bottom.checked_sub(host.top)?;
        let region = clip_corner_frame(region, width, height);
        let panel = Self {
            local_x: region.left,
            local_y: region.top,
            width: region.right.checked_sub(region.left)?,
            height: region.bottom.checked_sub(region.top)?,
        };
        // A whole-window region contains no panel information. Reject empty,
        // transient and detached rectangles before any screen-space arithmetic.
        (region.left >= 0
            && region.top >= 0
            && region.right <= width
            && region.bottom <= height
            && (panel.width < width || panel.height < height)
            && flyout_writer::rect_is_journalable(panel.width, panel.height))
        .then_some(panel)
    }

    fn from_host_and_panel(host: RECT, panel: RECT) -> Self {
        Self {
            local_x: panel.left.saturating_sub(host.left),
            local_y: panel.top.saturating_sub(host.top),
            width: panel.right.saturating_sub(panel.left),
            height: panel.bottom.saturating_sub(panel.top),
        }
    }
    fn target_host_origin(self, placement: StartPlacement, dpi: u32) -> Position {
        let (x, y) = visible_start_panel_target(
            placement.anchor,
            self.width,
            self.height,
            placement.work,
            placement.edge,
            dpi,
        );
        (
            x.saturating_sub(self.local_x),
            y.saturating_sub(self.local_y),
        )
    }
}

/// Windows 10 docks Start in a corner of its canvas and includes the resize
/// frame in the region, so the region overhangs both canvas edges that meet
/// there. The overhang is never drawn. Any other overhang is a transient rect
/// and stays untouched for the caller to reject.
fn clip_corner_frame(region: RECT, width: i32, height: i32) -> RECT {
    let overhang_x = region.left.saturating_neg().max(region.right - width);
    let overhang_y = region.top.saturating_neg().max(region.bottom - height);
    let frame = 1..=PANEL_HOST_OVERHANG;
    if !frame.contains(&overhang_x) || !frame.contains(&overhang_y) {
        return region;
    }
    RECT {
        left: region.left.max(0),
        top: region.top.max(0),
        right: region.right.min(width),
        bottom: region.bottom.min(height),
    }
}

fn panel_within_host_bounds(host: RECT, panel: RECT) -> bool {
    let overlaps = panel.right > host.left
        && panel.left < host.right
        && panel.bottom > host.top
        && panel.top < host.bottom;
    overlaps
        && panel.left >= host.left.saturating_sub(PANEL_HOST_OVERHANG)
        && panel.top >= host.top.saturating_sub(PANEL_HOST_OVERHANG)
        && panel.right <= host.right.saturating_add(PANEL_HOST_OVERHANG)
        && panel.bottom <= host.bottom.saturating_add(PANEL_HOST_OVERHANG)
}

/// Widest gap Windows 11 leaves between the Start panel and the bottom of its canvas.
const START_PANEL_MAX_BOTTOM_GAP_DIPS: i32 = 96;

/// Windows 11 always lays the Start panel out at the bottom of its canvas. While
/// Start is opening, UIA can report the panel elsewhere (for example at the
/// canvas top), and locking that offset pushes the panel off the monitor.
fn panel_rests_on_canvas_bottom(host: RECT, panel: RECT, dpi: u32) -> bool {
    host.bottom.saturating_sub(panel.bottom) <= scale_dips(START_PANEL_MAX_BOTTOM_GAP_DIPS, dpi)
}

fn panel_target_within_work_bounds(
    work: Anchor,
    target: Position,
    panel: LockedCanvasPanel,
) -> bool {
    // Only the visible region must fit. A large source canvas can legitimately
    // extend by more than the destination monitor's width or height.
    let (left, top) = panel.screen_origin(target);
    work.is_valid()
        && panel.width > 0
        && panel.height > 0
        && (work.left..=work.right.saturating_sub(panel.width).max(work.left)).contains(&left)
        && (work.top..=work.bottom.saturating_sub(panel.height).max(work.top)).contains(&top)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelSource {
    Window,
    Region,
    Automation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct StartSample {
    panel: LockedCanvasPanel,
    source: PanelSource,
    work: Anchor,
    dpi: u32,
}

impl StartSample {
    fn target(self, placement: StartPlacement) -> Position {
        self.panel.target_host_origin(
            StartPlacement {
                work: self.work,
                ..placement
            },
            self.dpi,
        )
    }
}

fn read_start_sample(
    hwnd: usize,
    host: RECT,
    placement: StartPlacement,
    automation: Option<&IUIAutomation>,
) -> Result<StartSample, &'static str> {
    let (work, dpi) = anchor_display(placement.anchor).ok_or("display-unavailable")?;
    let (panel, source) = if !placement.canvas {
        (
            LockedCanvasPanel::from_host_and_panel(host, host),
            PanelSource::Window,
        )
    } else if let Some(region) = window_region(hwnd) {
        let panel = LockedCanvasPanel::from_region(host, region).ok_or("region-unsettled")?;
        (panel, PanelSource::Region)
    } else {
        // Some shell versions do not set a window region. UIA is in screen
        // pixels, unlike GetWindowRgnBox. Never guess a size from TaskbarAl.
        let uia = automation.ok_or("no-region")?;
        let panel = visible_start_panel_rect(uia, hwnd, host).ok_or("no-panel")?;
        if !panel_within_host_bounds(host, panel)
            || !panel_rests_on_canvas_bottom(host, panel, dpi_for(hwnd))
        {
            return Err("panel-unsettled");
        }
        (
            LockedCanvasPanel::from_host_and_panel(host, panel),
            PanelSource::Automation,
        )
    };
    // The window may have crossed monitors or resized during either read.
    let after = window_rect(hwnd).ok_or("no-rect-after")?;
    if (host.left, host.top, host.right, host.bottom)
        != (after.left, after.top, after.right, after.bottom)
    {
        return Err("host-moved");
    }
    Ok(StartSample {
        panel,
        source,
        work,
        dpi,
    })
}
/// Complete the attempt only after observing a stable, aligned panel. A
/// successful SetWindowPos alone does not establish that Start is aligned.
fn finish_start_placement(
    hwnd: usize,
    token: u64,
    writer_token: u64,
    moves: u8,
    outcome: Result<(Position, StartSample), &'static str>,
) -> bool {
    let _queue = reposition_queue(FlyoutKind::Start);
    if cancelled(FlyoutKind::Start, token, writer_token) {
        return false;
    }
    let aligned = outcome.is_ok();
    if aligned {
        if !set_anchored(hwnd, token, writer_token) {
            return false;
        }
        ANCHOR_ATTEMPT.store(false, Ordering::Release);
    } else {
        clear_anchor_state();
    }
    let (pos, visible, detail) = match outcome {
        Ok((host, sample)) => {
            let (x, y) = sample.panel.screen_origin(host);
            (
                format!("{},{}", host.0, host.1),
                format!("{x},{y},{}x{}", sample.panel.width, sample.panel.height),
                "aligned",
            )
        }
        Err(reason) => ("unknown".to_owned(), "unknown".to_owned(), reason),
    };
    log::result(
        "StartAnchor",
        "placement-verified",
        aligned,
        aligned,
        &[
            ("hwnd", format!("{hwnd:#x}")),
            ("moves", moves.to_string()),
            ("pos", pos),
            ("visible", visible),
            ("detail", detail.to_owned()),
        ],
    );
    true
}

/// Initial placement and subsequent pane changes use one correction budget.
/// A successful move never substitutes for observing the new visible bounds.
fn monitor_while_open(
    hwnd: usize,
    token: u64,
    writer_token: u64,
    placement: StartPlacement,
    initial_canvas_moved: bool,
) {
    let StartPlacement {
        original,
        pid,
        canvas,
        ..
    } = placement;
    let mut automation = OnceCell::new();
    let mut started = Instant::now();
    let mut deadline = started + START_PLACEMENT_TIMEOUT;
    let mut next_check = started;
    let mut budget = CorrectionBudget::default();
    let mut moved = initial_canvas_moved;
    let mut region_seen = initial_canvas_moved;
    let mut last_detail = "unstable";
    let mut verified = None;
    let mut finished = false;
    let mut misses = 0u8;

    loop {
        let now = Instant::now();
        if now < next_check {
            thread::sleep(next_check - now);
        }
        if cancelled(FlyoutKind::Start, token, writer_token) {
            if canvas && moved {
                restore_moved_canvas_if_hidden();
            }
            return;
        }
        let now = Instant::now();
        next_check = now + MONITOR_POLL_INTERVAL;
        if !is_valid_hwnd(hwnd) || window_pid(hwnd) != pid {
            misses += 1;
            if misses < 2 {
                continue;
            }
            if canvas && moved {
                restore_moved_canvas_if_hidden();
            }
            let _queue = reposition_queue(FlyoutKind::Start);
            if !cancelled(FlyoutKind::Start, token, writer_token) {
                clear_anchor_state();
                log::info("StartAnchor cleared: Start window closed.");
            }
            return;
        }
        misses = 0;
        if finished {
            continue;
        }
        if verified.is_some() && (now >= deadline || !canvas) {
            finished = true;
            automation = OnceCell::new();
            continue;
        }

        let uia = if canvas && !region_seen && now.duration_since(started) >= START_REGION_SETTLE {
            automation
                .get_or_init(StartAutomation::initialize)
                .as_ref()
                .map(|uia| &uia.client)
        } else {
            None
        };
        let host = window_rect(hwnd);
        let sample = host
            .ok_or("no-host-rect")
            .and_then(|host| read_start_sample(hwnd, host, placement, uia));
        if cancelled(FlyoutKind::Start, token, writer_token)
            || !is_valid_hwnd(hwnd)
            || window_pid(hwnd) != pid
        {
            // Let the liveness gate handle cancellation and hidden-canvas restoration.
            next_check = Instant::now();
            continue;
        }
        let correction = if Instant::now() >= deadline {
            if verified.is_some() {
                continue;
            }
            Correction::Exhausted
        } else if let (Some(host), Ok(sample)) = (host, sample) {
            if sample.source == PanelSource::Region {
                region_seen = true;
                automation = OnceCell::new();
            }
            let current = (host.left, host.top);
            if verified == Some(sample)
                && positions_near(current, sample.target(placement))
                && panel_target_within_work_bounds(sample.work, current, sample.panel)
            {
                next_check = now + START_GROUP_RECHECK_INTERVAL;
                continue;
            }
            // A new group or DPI change must settle and be verified like the
            // initial placement. Do not move on a single animation frame.
            if verified.take().is_some() {
                let _queue = reposition_queue(FlyoutKind::Start);
                if cancelled(FlyoutKind::Start, token, writer_token) {
                    return;
                }
                ANCHORED.store(false, Ordering::Release);
                ANCHOR_ATTEMPT.store(true, Ordering::Release);
            }
            last_detail = "unstable";
            budget.observe_sample(current, placement, sample)
        } else {
            if verified.is_some() {
                next_check = now + START_GROUP_RECHECK_INTERVAL;
                continue;
            }
            last_detail = sample.err().unwrap_or("no-host-rect");
            budget.previous = None;
            Correction::Wait
        };

        next_check = Instant::now() + START_PLACEMENT_POLL_INTERVAL;
        match correction {
            Correction::Wait => {}
            Correction::Move((x, y)) => {
                let Ok(sample) = sample else { continue };
                let applied = apply_position(hwnd, x, y);
                if applied {
                    moved = true;
                    if canvas {
                        remember_moved_canvas(hwnd, pid, original);
                    }
                } else {
                    last_detail = "move-failed";
                }
                let panel = sample.panel;
                log::result(
                    "StartAnchor",
                    if applied { "move" } else { "move-failed" },
                    applied,
                    false,
                    &[
                        ("x", x.to_string()),
                        ("y", y.to_string()),
                        ("source", format!("{:?}", sample.source)),
                        ("dpi", sample.dpi.to_string()),
                        (
                            "work",
                            format!(
                                "{},{},{},{}",
                                sample.work.left,
                                sample.work.top,
                                sample.work.right,
                                sample.work.bottom
                            ),
                        ),
                        (
                            "panel",
                            format!(
                                "{},{},{}x{}",
                                panel.local_x, panel.local_y, panel.width, panel.height
                            ),
                        ),
                    ],
                );
            }
            Correction::Aligned => {
                let (Some(host), Ok(sample)) = (host, sample) else {
                    continue;
                };
                if !finish_start_placement(
                    hwnd,
                    token,
                    writer_token,
                    budget.moves,
                    Ok(((host.left, host.top), sample)),
                ) {
                    return;
                }
                if sample.source == PanelSource::Region {
                    let geometry = CanvasGeometry::read(hwnd, host, sample.work, sample.dpi);
                    if let Ok(mut slot) = CLEAN_CANVAS_PANEL.lock() {
                        *slot = Some(CachedCanvasPanel {
                            hwnd,
                            pid,
                            original,
                            geometry,
                            panel: sample.panel,
                        });
                    }
                }
                verified = Some(sample);
                next_check = Instant::now() + START_GROUP_RECHECK_INTERVAL;
            }
            Correction::Exhausted => {
                let step = budget.next_action(moved);
                if let Ok(mut slot) = CLEAN_CANVAS_PANEL.lock() {
                    *slot = None;
                }
                if moved {
                    if apply_position(hwnd, original.0, original.1) {
                        moved = false;
                    } else {
                        last_detail = "rollback-failed";
                        log::warn("StartAnchor rollback SetWindowPos failed.");
                    }
                }
                if !moved && step == PlacementStep::RollbackAndRetry && budget.begin_attempt() {
                    started = Instant::now();
                    deadline = started + START_PLACEMENT_TIMEOUT;
                    region_seen = false;
                    automation = OnceCell::new();
                    continue;
                }
                finish_start_placement(hwnd, token, writer_token, budget.moves, Err(last_detail));
                return;
            }
        }
    }
}
/// A Search rect counts as the real panel only once it clears the entrance
/// animation size gate *and* is not the monitor-sized canvas a cold
/// SearchHost creates for its first frame before shrinking to the panel.
/// Moving that canvas clamped it to the work-area corner (8, 8) and left the
/// shrunken panel stranded there.
pub(crate) fn search_rect_is_panel(width: i32, height: i32, work_width: i32) -> bool {
    width >= 100 && height >= 100 && !is_full_screen_canvas(width, work_width)
}

/// Requires two consecutive identical rects from the same HWND before Search
/// is placed, mirroring the Start worker's `previous_rect` gate. A canvas
/// rect never stabilizes as a panel, and a changed HWND resets the sample.
#[derive(Default)]
pub(crate) struct SearchStability {
    hwnd: usize,
    previous: Option<(i32, i32, i32, i32)>,
}

impl SearchStability {
    pub(crate) fn observe(
        &mut self,
        hwnd: usize,
        rect: (i32, i32, i32, i32),
        work_width: i32,
    ) -> bool {
        let stable = self.hwnd == hwnd && self.previous == Some(rect);
        self.hwnd = hwnd;
        self.previous = Some(rect);
        stable
            && search_rect_is_panel(
                rect.2.saturating_sub(rect.0),
                rect.3.saturating_sub(rect.1),
                work_width,
            )
    }
}

/// Where Search must move from `rect`, recomputed from the rect's *current*
/// size on every call. `None` means wait (canvas/too small) or already
/// aligned, so settle/monitor frames never re-apply a frozen target computed
/// from a stale size.
pub(crate) fn search_monitor_action(
    rect: (i32, i32, i32, i32),
    anchor: Anchor,
    work: Anchor,
    edge: DockEdge,
    dpi: u32,
) -> Option<Position> {
    let width = rect.2.saturating_sub(rect.0);
    let height = rect.3.saturating_sub(rect.1);
    if !search_rect_is_panel(width, height, work.width()) {
        return None;
    }
    let target = compute_search_target(anchor, width, height, work, edge, dpi);
    (!positions_near((rect.0, rect.1), target)).then_some(target)
}

/// Last successfully anchored Search window, for synchronous
/// pre-positioning on the next open. SearchHost's window persists
/// cloaked between opens (like the Start canvas), so it can be moved
/// while still hidden, the same lever as `apply_cached_start_canvas`.
#[derive(Clone, Copy)]
struct CachedSearchWindow {
    hwnd: usize,
    pid: u32,
    work: Anchor,
    dpi: u32,
}

static CACHED_SEARCH_WINDOW: Mutex<Option<CachedSearchWindow>> = Mutex::new(None);

fn remember_search_window(hwnd: usize, work: Anchor) {
    let Some(rect) = window_rect(hwnd) else {
        return;
    };
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width < 100 || height < 100 {
        return;
    }
    if let Ok(mut slot) = CACHED_SEARCH_WINDOW.lock() {
        *slot = Some(CachedSearchWindow {
            hwnd,
            pid: window_pid(hwnd),
            work,
            dpi: dpi_for(hwnd),
        });
    }
}

/// Moves the cached Search window to its anchored position synchronously,
/// on the caller's thread. Call sites mirror the Start paths: the dock's
/// Search-button press (before `open_search_with_owner`, while the window
/// is still cloaked) and the shell-flyout-opened handler (before queueing
/// the worker, for Win+S opens). The cached size can be stale when Search
/// content changed height since the last open; the queued worker's
/// stability pass recomputes from the live rect and corrects. Honors the
/// same master switch as the worker path.
pub fn apply_cached_search_window(anchor: Anchor) -> bool {
    if !is_enabled() || !anchor.is_valid() {
        return false;
    }
    let Some((work, dpi)) = anchor_display(anchor) else {
        return false;
    };
    let Some(entry) = CACHED_SEARCH_WINDOW.lock().ok().and_then(|slot| *slot) else {
        return false;
    };
    // A cached host on a different monitor can still own a live input
    // context. Only live discovery may transfer that host across displays.
    if entry.work != work
        || window_pid(entry.hwnd) != entry.pid
        || !window_belongs_to(entry.hwnd, flyout_writer::SEARCH_EXES)
    {
        return false;
    }
    // Cloaked windows fail the visible-liveness check but still report a
    // rect; require a panel-sized one so a destroyed/resized host reads as
    // a cache miss instead of moving a recycled handle.
    let Some(rect) = window_rect(entry.hwnd) else {
        return false;
    };
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if !search_rect_is_panel(width, height, work.width()) {
        return false;
    }
    if dpi != entry.dpi {
        return false;
    }
    let configured = configured_edge();
    let edge = consistent_edge(configured, anchor, work, dpi);
    let target = compute_search_target(anchor, width, height, work, edge, dpi);
    if !apply_position(entry.hwnd, target.0, target.1) {
        return false;
    }
    log::info(format!(
        "SearchAnchor pre-positioned hwnd={:#x} x={} y={}.",
        entry.hwnd, target.0, target.1
    ));
    true
}

/// `RepositionSearchAsync` parity: bounded discovery, journal the original
/// rect, re-assert across settle frames. Search uses its own generation, so it
/// never cancels a Start worker running at the same time.
fn search_worker(anchor: Anchor, edge: DockEdge, token: u64, writer_token: u64, work: Anchor) {
    let Some((_, dpi)) = anchor_display(anchor) else {
        return;
    };
    let mut stability = SearchStability::default();
    for _ in 0..SEARCH_ATTEMPTS {
        thread::sleep(Duration::from_millis(SEARCH_DELAY_MS));
        if cancelled(FlyoutKind::Search, token, writer_token) {
            return;
        }
        let Some(hwnd) = find_search_window_for_anchor(anchor) else {
            continue;
        };
        let Some(rect) = window_rect(hwnd) else {
            continue;
        };
        let sampled = (rect.left, rect.top, rect.right, rect.bottom);
        if !stability.observe(hwnd, sampled, work.width()) {
            continue;
        }
        // Only a stabilized panel rect may journal the restore record or be
        // measured for placement; a cold full-screen canvas is neither.
        journal_original(
            FlyoutKind::Search,
            token,
            writer_token,
            hwnd,
            window_pid(hwnd),
            false,
        );
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let (x, y) =
            compute_flyout_target(FlyoutKind::Search, anchor, width, height, work, edge, dpi);
        if cancelled(FlyoutKind::Search, token, writer_token)
            || !is_valid_host_hwnd(hwnd, flyout_writer::SEARCH_EXES)
        {
            return;
        }
        if !apply_position(hwnd, x, y) {
            continue;
        }
        // Settle frames recompute the target from the fresh rect each time: if
        // SearchHost shrinks (or grows) during the entrance animation, the
        // frozen first-frame target would strand it at the clamped corner.
        let mut target = (x, y);
        let mut aborted = false;
        for _ in 0..SEARCH_SETTLE_FRAMES {
            thread::sleep(Duration::from_millis(SEARCH_SETTLE_DELAY_MS));
            if cancelled(FlyoutKind::Search, token, writer_token)
                || !is_valid_host_hwnd(hwnd, flyout_writer::SEARCH_EXES)
            {
                aborted = true;
                break;
            }
            if let Some(rect) = window_rect(hwnd)
                && let Some(next) = search_monitor_action(
                    (rect.left, rect.top, rect.right, rect.bottom),
                    anchor,
                    work,
                    edge,
                    dpi,
                )
            {
                // The shell can recycle the handle between discovery and this
                // settle frame; re-verify immediately before the move.
                if !is_valid_host_hwnd(hwnd, flyout_writer::SEARCH_EXES) {
                    aborted = true;
                    break;
                }
                apply_position(hwnd, next.0, next.1);
                target = next;
            }
        }
        if aborted {
            return;
        }
        // Bounded retry: if Search still sits away from the target recomputed
        // from its settled size, move it there instead of reporting success.
        for _ in 0..SEARCH_SETTLE_RETRIES {
            thread::sleep(Duration::from_millis(SEARCH_SETTLE_DELAY_MS));
            if cancelled(FlyoutKind::Search, token, writer_token)
                || !is_valid_host_hwnd(hwnd, flyout_writer::SEARCH_EXES)
            {
                return;
            }
            let Some(rect) = window_rect(hwnd) else {
                break;
            };
            let Some(next) = search_monitor_action(
                (rect.left, rect.top, rect.right, rect.bottom),
                anchor,
                work,
                edge,
                dpi,
            ) else {
                break;
            };
            if !is_valid_host_hwnd(hwnd, flyout_writer::SEARCH_EXES) {
                return;
            }
            if !apply_position(hwnd, next.0, next.1) {
                break;
            }
            target = next;
        }
        log::result(
            "SearchAnchor",
            "anchored",
            true,
            true,
            &[
                ("hwnd", format!("{hwnd:#x}")),
                ("x", target.0.to_string()),
                ("y", target.1.to_string()),
            ],
        );
        remember_search_window(hwnd, work);
        monitor_search_while_open(hwnd, anchor, edge, token, writer_token);
        return;
    }
    log::result("SearchAnchor", "window-not-found", false, false, &[]);
}

/// Bounded Search-only monitor: while Search stays open, correct any drift
/// from the target recomputed with Search's own anchor (never Start's). It
/// exits on cancellation, on the window closing, at the timeout, or once its
/// correction budget is spent, so it cannot chase the shell indefinitely.
fn monitor_search_while_open(
    hwnd: usize,
    anchor: Anchor,
    edge: DockEdge,
    token: u64,
    writer_token: u64,
) {
    let deadline = Instant::now() + SEARCH_MONITOR_TIMEOUT;
    let mut misses = 0u8;
    let mut corrections = 0u8;
    loop {
        thread::sleep(Duration::from_millis(SEARCH_MONITOR_POLL_MS));
        if cancelled(FlyoutKind::Search, token, writer_token) {
            return;
        }
        if Instant::now() >= deadline || corrections >= SEARCH_MONITOR_MAX_CORRECTIONS {
            return;
        }
        if !is_valid_host_hwnd(hwnd, flyout_writer::SEARCH_EXES) {
            misses += 1;
            if misses >= 2 {
                return;
            }
            continue;
        }
        misses = 0;
        let Some(rect) = window_rect(hwnd) else {
            continue;
        };
        let Some((work, dpi)) = anchor_display(anchor) else {
            return;
        };
        if let Some(target) = search_monitor_action(
            (rect.left, rect.top, rect.right, rect.bottom),
            anchor,
            work,
            edge,
            dpi,
        ) {
            if cancelled(FlyoutKind::Search, token, writer_token)
                || !is_valid_host_hwnd(hwnd, flyout_writer::SEARCH_EXES)
            {
                return;
            }
            if apply_position(hwnd, target.0, target.1) {
                corrections += 1;
                log::result(
                    "SearchAnchor",
                    "monitor-move",
                    true,
                    true,
                    &[
                        ("hwnd", format!("{hwnd:#x}")),
                        ("x", target.0.to_string()),
                        ("y", target.1.to_string()),
                        ("corrections", corrections.to_string()),
                    ],
                );
            }
        }
    }
}
/// `RepositionControlCenterAsync` parity: class + PID discovery, one
/// re-assert after the shell finishes its entrance animation, and the same
/// journal remember/restore path as the other flyouts.
fn control_center_worker(
    anchor: Anchor,
    edge: DockEdge,
    token: u64,
    writer_token: u64,
    work: Anchor,
) {
    let Some((_, dpi)) = anchor_display(anchor) else {
        return;
    };
    for _ in 0..CONTROL_CENTER_ATTEMPTS {
        thread::sleep(Duration::from_millis(CONTROL_CENTER_DELAY_MS));
        if cancelled(FlyoutKind::ControlCenter, token, writer_token) {
            return;
        }
        let Some(hwnd) = find_control_center_window() else {
            continue;
        };
        let Some(rect) = window_rect(hwnd) else {
            continue;
        };
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width < 80 || height < 80 {
            continue;
        }
        journal_original(
            FlyoutKind::ControlCenter,
            token,
            writer_token,
            hwnd,
            window_pid(hwnd),
            false,
        );
        let (x, y) = compute_flyout_target(
            FlyoutKind::ControlCenter,
            anchor,
            width,
            height,
            work,
            edge,
            dpi,
        );
        if cancelled(FlyoutKind::ControlCenter, token, writer_token)
            || !is_valid_host_hwnd(hwnd, flyout_writer::CONTROL_CENTER_EXES)
            || !apply_position(hwnd, x, y)
        {
            return;
        }
        // One real re-assert after the entrance animation (reference line: 75 ms).
        thread::sleep(Duration::from_millis(CONTROL_CENTER_REASSERT_MS));
        if cancelled(FlyoutKind::ControlCenter, token, writer_token)
            || !is_valid_host_hwnd(hwnd, flyout_writer::CONTROL_CENTER_EXES)
        {
            return;
        }
        apply_position(hwnd, x, y);
        log::result(
            "ControlCenterAnchor",
            "anchored",
            true,
            true,
            &[
                ("hwnd", format!("{hwnd:#x}")),
                ("x", x.to_string()),
                ("y", y.to_string()),
            ],
        );
        return;
    }
    log::result("ControlCenterAnchor", "window-not-found", false, false, &[]);
}

#[cfg(test)]
mod correction_tests {
    use super::*;

    #[test]
    fn correction_requires_stable_samples_and_accepts_pixel_jitter() {
        let mut budget = CorrectionBudget::default();
        assert_eq!(budget.observe((0, 0), (100, 50)), Correction::Wait);
        assert_eq!(budget.observe((0, 0), (300, 50)), Correction::Wait);
        assert_eq!(
            budget.observe((0, 0), (300, 50)),
            Correction::Move((300, 50))
        );
        assert_eq!(budget.observe((300, 50), (301, 51)), Correction::Wait);
        assert_eq!(budget.observe((300, 50), (300, 50)), Correction::Aligned);
    }

    #[test]
    fn stale_or_oscillating_measurements_cannot_move_forever() {
        let mut budget = CorrectionBudget::default();
        for i in 0..START_CORRECTION_LIMIT {
            let target = (i32::from(i) * 100 + 100, 0);
            assert_eq!(budget.observe((0, 0), target), Correction::Wait);
            assert_eq!(budget.observe((0, 0), target), Correction::Move(target));
        }
        assert_eq!(budget.observe((0, 0), (500, 0)), Correction::Wait);
        assert_eq!(budget.observe((0, 0), (500, 0)), Correction::Exhausted);
    }

    #[test]
    fn exhausted_placement_allows_exactly_one_retry_then_gives_up() {
        let mut budget = CorrectionBudget::default();
        // First pass exhausts its own bounded moves.
        for i in 0..START_CORRECTION_LIMIT {
            let target = (i32::from(i) * 100 + 100, 0);
            assert_eq!(budget.observe((0, 0), target), Correction::Wait);
            assert_eq!(budget.observe((0, 0), target), Correction::Move(target));
        }
        assert_eq!(budget.observe((0, 0), (500, 0)), Correction::Wait);
        assert_eq!(budget.observe((0, 0), (500, 0)), Correction::Exhausted);
        // Rolled back after moving: one retry is allowed.
        assert_eq!(budget.next_action(true), PlacementStep::RollbackAndRetry);
        assert!(budget.begin_attempt());
        assert_eq!(budget.attempt, 1);
        assert_eq!(budget.moves, 0);
        // The retry gets the full (unchanged) per-attempt correction limit.
        for i in 0..START_CORRECTION_LIMIT {
            let target = (i32::from(i) * 100 + 100, 0);
            assert_eq!(budget.observe((0, 0), target), Correction::Wait);
            assert_eq!(budget.observe((0, 0), target), Correction::Move(target));
        }
        // Second exhaustion is final: no third attempt, still a rollback.
        assert_eq!(budget.next_action(true), PlacementStep::RollbackAndStop);
        assert!(!budget.begin_attempt());
        assert_eq!(budget.attempt, 1);
        assert!(!budget.begin_attempt());
    }

    #[test]
    fn failed_first_pass_reports_without_retry_or_rollback() {
        // No move landed, so there is nothing to roll back and nothing to retry.
        let budget = CorrectionBudget::default();
        assert_eq!(budget.next_action(false), PlacementStep::Fail);
    }

    #[test]
    fn panel_bounds_allow_minor_shadow_overhang_but_reject_detached_rects() {
        let host = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1363,
        };
        let slight_overhang = RECT {
            left: 860,
            top: 100,
            right: 1700,
            bottom: 1375,
        };
        assert!(panel_within_host_bounds(host, slight_overhang));

        let detached = RECT {
            left: 3000,
            top: 100,
            right: 3800,
            bottom: 1100,
        };
        assert!(!panel_within_host_bounds(host, detached));
    }

    #[test]
    fn target_bounds_reject_runaway_canvas_displacement() {
        let work = Anchor {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1363,
        };
        let panel = LockedCanvasPanel {
            local_x: 860,
            local_y: 100,
            width: 840,
            height: 1200,
        };
        assert!(panel_target_within_work_bounds(work, (-632, -10), panel));
        assert!(!panel_target_within_work_bounds(work, (-3404, 4), panel));
        assert!(panel_target_within_work_bounds(work, (-632, 0), panel));
        // Even though host origin (-1200, 0) is within work width, it pushes the visible panel off-screen.
        assert!(!panel_target_within_work_bounds(work, (-1200, 0), panel));
    }

    #[test]
    fn start_panel_offset_is_only_trusted_at_the_canvas_bottom() {
        // Measured on a 4K primary at 150 %: the settled panel sits 37 px above the
        // canvas bottom, while an opening sample reported it at the canvas top.
        let host = rect(0, 0, 3840, 2083);
        assert!(panel_rests_on_canvas_bottom(
            host,
            rect(20, 1002, 980, 2046),
            144
        ));
        assert!(!panel_rests_on_canvas_bottom(
            host,
            rect(478, 0, 1441, 1029),
            144
        ));
        // A 125 % primary with the phone companion beside the panel.
        let host = rect(-1373, -2, 2467, 2089);
        assert!(panel_rests_on_canvas_bottom(
            host,
            rect(-150, 1027, 1242, 2058),
            120
        ));
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn phone_companion_joins_the_start_panel_group() {
        // Measured on a 4K canvas at 125 % with the phone companion open.
        let panel = rect(-166, 968, 907, 2081);
        let companion = rect(898, 1027, 1242, 1993);
        let inner_list = rect(-150, 1151, 890, 1361);
        let distant = rect(1400, 1027, 1744, 1993);
        let short_strip = rect(907, 1900, 1100, 1950);
        let group = start_panel_group(panel, &[inner_list, companion, distant, short_strip], 120);
        assert_eq!(group.left, panel.left);
        assert_eq!(group.right, companion.right);
        assert_eq!((group.top, group.bottom), (panel.top, panel.bottom));
        assert_eq!(
            start_panel_group(panel, &[inner_list, distant], 120).right,
            panel.right
        );
    }

    #[test]
    fn only_adjacent_side_panes_extend_the_group_on_either_side() {
        let panel = rect(500, 100, 1358, 990);
        for gap in [-9, -8, 0, 1, 32, 64, 65] {
            let left = rect(200 - gap, 120, 500 - gap, 970);
            let right = rect(1358 + gap, 120, 1658 + gap, 970);
            let group = start_panel_group(panel, &[left, panel, right], 96);
            let expected = if (-8..=64).contains(&gap) {
                (left.left, right.right)
            } else {
                (panel.left, panel.right)
            };
            assert_eq!((group.left, group.right), expected, "gap={gap}");
        }
    }

    #[test]
    fn centred_start_group_keeps_the_panel_beside_a_left_start_button() {
        let work = Anchor {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2091,
        };
        let placement = StartPlacement {
            anchor: Anchor {
                left: 26,
                top: 2096,
                right: 81,
                bottom: 2155,
            },
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid: 0,
            canvas: true,
        };
        // UIA still reports the group where the previous open moved it.
        let host = rect(-1373, -2, 2467, 2089);
        let group = rect(-166, 968, 1242, 2081);
        let region = rect(1216, 970, 2624, 2083);
        let panel = LockedCanvasPanel::from_region(host, region).unwrap();
        assert_ne!(group.left - host.left, panel.local_x);
        assert_eq!(panel.local_x, (3840 - 1408) / 2);
        let target = panel.target_host_origin(placement, 120);
        assert_eq!(target.0 + panel.local_x, 10);

        // A newly opened pane can resize and move the entire group.
        let mut budget = CorrectionBudget::default();
        let initial = LockedCanvasPanel::from_region(host, rect(1383, 970, 2456, 2083)).unwrap();
        let first = initial.target_host_origin(placement, 120);
        let sample = StartSample {
            panel,
            source: PanelSource::Region,
            work,
            dpi: 120,
        };
        assert_eq!(
            budget.observe_sample(first, placement, sample),
            Correction::Wait
        );
        assert_eq!(
            budget.observe_sample(first, placement, sample),
            Correction::Move(target)
        );
        assert_eq!(
            budget.observe_sample(target, placement, sample),
            Correction::Wait
        );
        assert_eq!(
            budget.observe_sample(target, placement, sample),
            Correction::Aligned
        );
        assert_eq!((sample.panel.local_y, sample.panel.height), (970, 1113));
        // A group that grows only to the right retains its actual offset.
        let expanded = LockedCanvasPanel::from_region(host, rect(1383, 970, 2791, 2083)).unwrap();
        assert_eq!(expanded.local_x, initial.local_x);
    }
    #[test]
    fn primary_sized_start_panel_still_moves_to_a_smaller_secondary_monitor() {
        // 1920x1080 secondary left of a 4K primary whose Start panel is 1113 px tall.
        let work = Anchor {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1032,
        };
        let anchor = Anchor {
            left: -1899,
            top: 1036,
            right: -1855,
            bottom: 1076,
        };
        let placement = StartPlacement {
            anchor,
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid: 0,
            canvas: true,
        };
        let panel = LockedCanvasPanel {
            local_x: 1383,
            local_y: 970,
            width: 1073,
            height: 1113,
        };
        let target = panel.target_host_origin(placement, 144);
        assert!(panel_target_within_work_bounds(work, target, panel));
        // The panel's top-left corner lands on the secondary monitor next to the button.
        let panel_left = target.0 + panel.local_x;
        let panel_top = target.1 + panel.local_y;
        assert!((work.left..work.left + 64).contains(&panel_left));
        assert!((work.top..work.top + 64).contains(&panel_top));
        // A panel displaced off the secondary monitor is still rejected.
        assert!(!panel_target_within_work_bounds(
            work,
            (target.0 + 1200, target.1),
            panel
        ));
    }

    #[test]
    fn locked_canvas_panel_computes_constant_absolute_target_after_move() {
        let work = Anchor {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1363,
        };
        let anchor = Anchor {
            left: 623,
            top: 1372,
            right: 673,
            bottom: 1430,
        };
        let host = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1363,
        };
        let panel = RECT {
            left: 860,
            top: 100,
            right: 1700,
            bottom: 1350,
        };
        let placement = StartPlacement {
            anchor,
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid: 0,
            canvas: true,
        };
        let locked = LockedCanvasPanel::from_host_and_panel(host, panel);
        let first_target = locked.target_host_origin(placement, 96);
        assert_eq!(first_target.0, -632);

        // After moving the host to `first_target`, the locked geometry yields
        // the exact same absolute target and aligns immediately without drift.
        let mut budget = CorrectionBudget::default();
        assert_eq!(budget.observe((0, 0), first_target), Correction::Wait);
        assert_eq!(
            budget.observe((0, 0), first_target),
            Correction::Move(first_target)
        );
        let second_target = locked.target_host_origin(placement, 96);
        assert_eq!(second_target, first_target);
        assert_eq!(
            budget.observe(first_target, second_target),
            Correction::Wait
        );
        assert_eq!(
            budget.observe(first_target, second_target),
            Correction::Aligned
        );
    }

    #[test]
    fn choose_start_hwnd_prefers_larger_area_and_core_window_on_tie() {
        let full_screen = 2560 * 1440;
        // Equal-area auxiliary hint loses to the real CoreWindow.
        assert_eq!(
            choose_start_hwnd(
                Some((0x0047_0b6c, full_screen, false)),
                Some((0x00b5_05de, full_screen, true)),
            ),
            Some(0x00b5_05de)
        );
        // CoreWindow hint is preserved against a non-CoreWindow of equal area.
        assert_eq!(
            choose_start_hwnd(
                Some((0x00b5_05de, full_screen, true)),
                Some((0x0047_0b6c, full_screen, false)),
            ),
            Some(0x00b5_05de)
        );
        // Larger discovered window always wins.
        assert_eq!(
            choose_start_hwnd(Some((0x1111, 500, true)), Some((0x2222, 5000, false))),
            Some(0x2222)
        );
        assert_eq!(choose_start_hwnd(None, None), None);
    }

    #[test]
    fn fallback_canvas_panel_aligns_within_work_bounds() {
        let work = Anchor {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1363,
        };
        let anchor = Anchor {
            left: 602,
            top: 1371,
            right: 653,
            bottom: 1430,
        };
        let placement = StartPlacement {
            anchor,
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid: 0,
            canvas: true,
        };
        let panel = LockedCanvasPanel::from_host_and_panel(
            rect(0, 0, 2560, 1363),
            rect(959, 627, 1601, 1351),
        );
        let target = panel.target_host_origin(placement, 96);
        assert!(panel_target_within_work_bounds(work, target, panel));
        // Centered panel shifts left toward the Start button at x=602..653.
        assert!(target.0 < 0);
    }

    #[test]
    fn fallback_panel_follows_the_primary_sized_canvas_onto_a_secondary_monitor() {
        // 4K primary at 150 % with left-aligned Start; the dock is on a 1080p monitor.
        let host = rect(0, 0, 3840, 2083);
        let panel = LockedCanvasPanel::from_host_and_panel(host, rect(18, 979, 981, 2065));
        assert_eq!((panel.local_x, panel.local_y), (18, 979));
        let work = Anchor {
            left: -1920,
            top: 198,
            right: 0,
            bottom: 1227,
        };
        let placement = StartPlacement {
            anchor: Anchor {
                left: -1913,
                top: 1231,
                right: -1873,
                bottom: 1274,
            },
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid: 0,
            canvas: true,
        };
        let target = panel.target_host_origin(placement, 96);
        let panel_top = target.1 + panel.local_y;
        // The panel lands on the secondary monitor instead of a canvas height below it.
        assert!(panel_top >= work.top && panel_top < work.bottom);
        assert!(target.0 + panel.local_x >= work.left);
    }

    #[test]
    fn repeated_stale_uia_positions_do_not_double_apply_a_move() {
        let work = Anchor {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1392,
        };
        let placement = StartPlacement {
            anchor: Anchor {
                left: 860,
                top: 1392,
                right: 920,
                bottom: 1440,
            },
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid: 1,
            canvas: true,
        };
        let original = rect(0, 0, 2560, 1392);
        let group = rect(851, 502, 1709, 1392);
        let fresh = StartSample {
            panel: LockedCanvasPanel::from_host_and_panel(original, group),
            source: PanelSource::Automation,
            work,
            dpi: 96,
        };
        let target = fresh.target(placement);
        let mut budget = CorrectionBudget::default();
        assert_eq!(
            budget.observe_sample((0, 0), placement, fresh),
            Correction::Wait
        );
        assert_eq!(
            budget.observe_sample((0, 0), placement, fresh),
            Correction::Move(target)
        );
        let moved = rect(target.0, target.1, target.0 + 2560, target.1 + 1392);
        let stale = StartSample {
            panel: LockedCanvasPanel::from_host_and_panel(moved, group),
            ..fresh
        };
        for _ in 0..5 {
            assert_eq!(
                budget.observe_sample(target, placement, stale),
                Correction::Wait
            );
        }
        assert_eq!(
            budget.observe_sample(target, placement, fresh),
            Correction::Wait
        );
        assert_eq!(
            budget.observe_sample(target, placement, fresh),
            Correction::Aligned
        );
        assert_eq!(budget.moves, 1);
    }

    #[test]
    fn issue_487_region_overrides_inferred_center_and_inset_content_at_150_percent() {
        let work = Anchor {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1519,
        };
        let placement = StartPlacement {
            anchor: Anchor {
                left: 194,
                top: 1525,
                right: 251,
                bottom: 1585,
            },
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid: 1,
            canvas: true,
        };
        // Reproduce the two reported host positions. The outer regions here
        // model a wider group and a left-aligned panel with inset content.
        for (old_x, region) in [
            (-565, rect(360, 184, 2200, 1519)),
            (-170, rect(18, 184, 1721, 1519)),
        ] {
            let host = rect(old_x, -12, old_x + 2560, 1507);
            let panel = LockedCanvasPanel::from_region(host, region).unwrap();
            let sample = StartSample {
                panel,
                source: PanelSource::Region,
                work,
                dpi: 144,
            };
            let current = (host.left, host.top);
            assert!(!panel_target_within_work_bounds(work, current, panel));
            let mut budget = CorrectionBudget::default();
            let target = sample.target(placement);
            assert_eq!(target.0 + region.left, 12);
            assert_eq!(target.1 + region.bottom, 1507);
            assert_eq!(
                budget.observe_sample(current, placement, sample),
                Correction::Wait
            );
            assert_eq!(
                budget.observe_sample(current, placement, sample),
                Correction::Move(target)
            );
            assert_eq!(
                budget.observe_sample(target, placement, sample),
                Correction::Wait
            );
            assert_eq!(
                budget.observe_sample(target, placement, sample),
                Correction::Aligned
            );
            // Same width, different height and offsets: the old target is no longer verified.
            let changed = StartSample {
                panel: LockedCanvasPanel {
                    local_x: panel.local_x - 15,
                    local_y: 150,
                    height: 1320,
                    ..panel
                },
                ..sample
            };
            assert_eq!(
                budget.observe_sample(target, placement, changed),
                Correction::Wait
            );
            assert_eq!(
                budget.observe_sample(target, placement, changed),
                Correction::Move(changed.target(placement))
            );
        }
    }

    #[test]
    fn region_is_window_local_and_rejects_missing_or_whole_canvas_geometry() {
        // The Win32 rectangle on build 26300 encloses the smaller UIA grid.
        let region = rect(851, 502, 1709, 1392);
        for host in [rect(0, 0, 2560, 1392), rect(-3200, -800, -640, 592)] {
            let panel = LockedCanvasPanel::from_region(host, region).unwrap();
            assert_eq!(
                (panel.local_x, panel.local_y, panel.width, panel.height),
                (851, 502, 858, 890)
            );
            for bad in [
                rect(0, 0, 2560, 1392),
                rect(0, 0, 0, 0),
                rect(-50, 0, 500, 900),
                rect(0, 0, 2561, 900),
                rect(0, 25, 500, 1400),
            ] {
                assert_eq!(LockedCanvasPanel::from_region(host, bad), None);
            }
        }
    }

    #[test]
    fn windows_10_region_with_a_resize_frame_is_anchored_above_the_dock() {
        // Measured on build 19045: the frame overhangs the canvas' left and bottom.
        let host = rect(0, 0, 2560, 1386);
        let panel = LockedCanvasPanel::from_region(host, rect(-11, 719, 660, 1398)).unwrap();
        assert_eq!(
            (panel.local_x, panel.local_y, panel.width, panel.height),
            (0, 719, 660, 667)
        );

        let work = Anchor {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1386,
        };
        let placement = |button_left| StartPlacement {
            anchor: Anchor {
                left: button_left,
                top: 1390,
                right: button_left + 38,
                bottom: 1430,
            },
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid: 1,
            canvas: true,
        };
        // Centred 12 px above the Start button, or kept on screen beside a far-left one.
        for (button_left, expected) in [(900, (589, -8)), (210, (8, -8))] {
            let target = panel.target_host_origin(placement(button_left), 96);
            assert_eq!(target, expected);
            assert!(panel_target_within_work_bounds(work, target, panel));
        }
        for bad in [rect(-65, 719, 660, 1398), rect(-11, 719, 660, 1451)] {
            assert_eq!(LockedCanvasPanel::from_region(host, bad), None);
        }
    }

    #[test]
    fn canvas_classification_uses_both_source_dimensions() {
        let source = Anchor {
            left: -1920,
            top: -150,
            right: 0,
            bottom: 882,
        };
        assert!(is_start_canvas(rect(-1920, -150, 0, 882), source));
        assert!(!is_start_canvas(rect(-1920, 450, 0, 882), source));
        assert!(!is_start_canvas(rect(-1920, -150, -1050, 882), source));
    }

    #[test]
    fn start_keeps_every_pixel_that_fits_the_target_work_area() {
        for (left, top, width, height) in [
            (0, 0, 2560, 1519),
            (-1080, -360, 1080, 1872),
            (3840, -1080, 1920, 1032),
            (-1366, 100, 1366, 720),
        ] {
            let work = Anchor {
                left,
                top,
                right: left + width,
                bottom: top + height,
            };
            for dpi in [96, 120, 144, 168, 192, 240] {
                for edge in [DockEdge::Bottom, DockEdge::Left, DockEdge::Right] {
                    let x = if edge == DockEdge::Right {
                        work.right
                    } else {
                        left
                    };
                    let y = if edge == DockEdge::Bottom {
                        work.bottom
                    } else {
                        top
                    };
                    let placement = StartPlacement {
                        anchor: Anchor {
                            left: x,
                            top: y,
                            right: x + 48,
                            bottom: y + 48,
                        },
                        edge,
                        work,
                        original: (0, 0),
                        pid: 1,
                        canvas: true,
                    };
                    for (w, h) in [
                        (width, height),
                        (width - 3, height - 5),
                        (width + 1, height + 1),
                        (800, 650),
                    ] {
                        let panel = LockedCanvasPanel {
                            local_x: 1500,
                            local_y: 1010,
                            width: w,
                            height: h,
                        };
                        let target = panel.target_host_origin(placement, dpi);
                        let x = target.0 + panel.local_x;
                        let y = target.1 + panel.local_y;
                        assert!(
                            x >= left && x + w.min(width) <= work.right,
                            "{x}, {w}, {work:?}"
                        );
                        assert!(
                            y >= top && y + h.min(height) <= work.bottom,
                            "{y}, {h}, {work:?}"
                        );
                        assert!(panel_target_within_work_bounds(work, target, panel));
                        assert!(!panel_target_within_work_bounds(
                            work,
                            (left - panel.local_x - 1, target.1),
                            panel
                        ));
                    }
                }
            }
        }
    }

    #[test]
    fn start_panel_never_clips_offscreen_for_far_left_center_or_far_right_button() {
        let work = Anchor {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1363,
        };
        let dpi = 96;
        let margin = 8;
        // Test both centered Windows 11 Start (`local_x = 851`) and left-aligned Start (`local_x = 12`).
        for local_x in [851, 12] {
            let panel = LockedCanvasPanel {
                local_x,
                local_y: 477,
                width: 858,
                height: 890,
            };
            // Far left (full-width dock), near left, center, near right, far right.
            for button_left in [0, 8, 603, 1255, 2200, 2502, 2510] {
                let placement = StartPlacement {
                    anchor: Anchor {
                        left: button_left,
                        top: 1371,
                        right: button_left + 50,
                        bottom: 1430,
                    },
                    edge: DockEdge::Bottom,
                    work,
                    original: (work.left, work.top),
                    pid: 1,
                    canvas: true,
                };
                let target = panel.target_host_origin(placement, dpi);
                let visible_left = target.0 + panel.local_x;
                let visible_right = visible_left + panel.width;
                let visible_top = target.1 + panel.local_y;
                let visible_bottom = visible_top + panel.height;
                assert!(
                    visible_left >= work.left + margin,
                    "left clipped for button_left={button_left}, local_x={local_x}: {visible_left}"
                );
                assert!(
                    visible_right <= work.right - margin,
                    "right clipped for button_left={button_left}, local_x={local_x}: {visible_right}"
                );
                assert!(visible_top >= work.top + margin);
                assert!(visible_bottom <= work.bottom - margin);
                assert!(panel_target_within_work_bounds(work, target, panel));
            }
        }
    }

    #[test]
    fn pre_shifted_host_reuses_clean_cached_panel_without_left_drift() {
        let work = Anchor {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1363,
        };
        let hwnd = 0x00b5_05de;
        let pid = 4242;
        let dpi = 96;
        let clean = LockedCanvasPanel {
            local_x: 851,
            local_y: 477,
            width: 858,
            height: 890,
        };
        let geometry = CanvasGeometry {
            host_size: (2560, 1363),
            host_dpi: dpi,
            work,
            dpi,
            centered: true,
        };
        let entry = CachedCanvasPanel {
            hwnd,
            pid,
            original: (0, 0),
            geometry,
            panel: clean,
        };

        // Simulate second open where host is still shifted to x=-651.
        let shifted_host = RECT {
            left: -651,
            top: -8,
            right: 1909,
            bottom: 1355,
        };
        assert_ne!((shifted_host.left, shifted_host.top), entry.original);
        let placement = StartPlacement {
            anchor: Anchor {
                left: 603,
                top: 1371,
                right: 654,
                bottom: 1430,
            },
            edge: DockEdge::Bottom,
            work,
            original: (0, 0),
            pid,
            canvas: true,
        };
        let measured = entry.panel_for(geometry, shifted_host, None);
        assert_eq!(measured, Some(clean));
        let target = measured.unwrap().target_host_origin(placement, dpi);
        for changed in [
            CanvasGeometry {
                host_size: (2560, 1350),
                ..geometry
            },
            CanvasGeometry {
                host_size: (3840, 1363),
                ..geometry
            },
            CanvasGeometry {
                host_dpi: 144,
                ..geometry
            },
            CanvasGeometry {
                dpi: 120,
                ..geometry
            },
            CanvasGeometry {
                centered: false,
                ..geometry
            },
            CanvasGeometry {
                work: Anchor { top: 20, ..work },
                ..geometry
            },
        ] {
            assert_eq!(entry.panel_for(changed, shifted_host, None), None);
        }
        assert_eq!(target.0, -651);
        assert!(target.0 + clean.local_x >= work.left + 8);
    }
}
