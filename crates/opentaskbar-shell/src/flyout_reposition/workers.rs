//! Reposition workers and the open-flyout monitor loop (including UIA panel measurement).
#![allow(clippy::borrow_as_ptr)] // windows-rs out-params intentionally take `&mut`/`&` receivers
#![allow(clippy::undocumented_unsafe_blocks)] // legacy Win32 wrappers; new unsafe blocks must carry SAFETY comments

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
use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use super::discovery::{
    apply_position, find_control_center_window, find_search_windows, find_start_window,
    is_core_window, is_valid_hwnd, is_window_live, largest_window, rect_area, window_pid,
    window_rect, work_area,
};
use super::geometry::{
    anchor_fits_edge, canvas_local_x, compute_flyout_target, compute_search_target, compute_target,
    edge_implied_by_anchor, is_full_screen_canvas, visible_start_panel_target,
};
use super::model::{
    ANCHOR_ATTEMPT, ANCHOR_VALID, ANCHORED, ANCHORED_HWND, ATTEMPT_DELAY_MS, ATTEMPTS, Anchor,
    CONTROL_CENTER_ATTEMPTS, CONTROL_CENTER_DELAY_MS, CONTROL_CENTER_REASSERT_MS, FlyoutKind,
    SEARCH_ATTEMPTS, SEARCH_DELAY_MS, SEARCH_MONITOR_MAX_CORRECTIONS, SEARCH_MONITOR_POLL_MS,
    SEARCH_MONITOR_TIMEOUT, SEARCH_SETTLE_DELAY_MS, SEARCH_SETTLE_FRAMES, SEARCH_SETTLE_RETRIES,
};
use super::state::{
    bump_generation, cancelled, clear_anchor_state, generation_for, is_enabled, mark_closed,
    remember_moved_canvas, restore_moved_canvas_if_hidden, set_anchored, token_is_current,
};
use crate::flyout_writer;

// ---- Public entry points -------------------------------------------------------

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
        let configured_edge = load_from(&settings_path()).edge;
        let work = work_area(anchor);
        let edge = consistent_edge(configured_edge, anchor, work, dpi_for(hwnd_hint));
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
        canvas_resting_origin(rect)
    } else {
        (rect.left, rect.top)
    };
    flyout_writer::remember(hwnd, pid, left, top, width, height);
    Some((left, top))
}
/// The Start canvas rests at the work-area origin of the monitor Windows opened
/// it on, which is the primary monitor even when Start was requested from a
/// dock on another monitor.
fn canvas_resting_origin(host: RECT) -> Position {
    let work = work_area(Anchor {
        left: host.left,
        top: host.top,
        right: host.right,
        bottom: host.bottom,
    });
    (work.left, work.top)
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
    // Fast path: if this Start canvas was already measured on an earlier open,
    // move it immediately (0 ms settle delay) so it appears directly at the
    // Start button instead of flashing at monitor center first.
    if !cancelled(FlyoutKind::Start, token, writer_token)
        && let Some((hwnd, pid, cached_panel)) =
            try_fast_reposition_cached_canvas(anchor, edge, work)
    {
        let placement = StartPlacement {
            anchor,
            edge,
            work,
            original: (work.left, work.top),
            pid,
            canvas: true,
        };
        monitor_while_open(
            hwnd,
            token,
            writer_token,
            placement,
            Some(cached_panel),
            true,
        );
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
        let observed_rect = (rect.left, rect.top, rect.right, rect.bottom);
        if previous_rect.replace(observed_rect) != Some(observed_rect) {
            continue;
        }
        let mut pid = 0u32;
        // SAFETY: reading the PID of a window validated just above.
        unsafe { GetWindowThreadProcessId(hwnd as HWND, &mut pid) };
        let canvas = is_full_screen_canvas(width, work.width());
        // Journal the *original* settled position before the first move. The
        // writer rejects rects smaller than 100x100 (animation frames).
        let fallback_original = if canvas {
            canvas_resting_origin(rect)
        } else {
            (rect.left, rect.top)
        };
        let original = journal_original(FlyoutKind::Start, token, writer_token, hwnd, pid, canvas)
            .unwrap_or(fallback_original);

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
        monitor_while_open(hwnd, token, writer_token, placement, None, false);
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
struct AutomationApartment(bool);

impl AutomationApartment {
    fn initialize() -> Option<Self> {
        // SAFETY: This monitor thread owns its COM apartment for its lifetime.
        let result = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        result.is_ok().then_some(Self(true))
    }
}

impl Drop for AutomationApartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: paired with the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }
}

const START_PANEL_MAX_WALK_DEPTH: u8 = 4;
const START_PANEL_MAX_WALK_NODES: usize = 128;
const PANEL_HOST_OVERHANG: i32 = 64;

fn visible_start_panel_rect(
    automation: &IUIAutomation,
    hwnd: usize,
    host: RECT,
    dpi: u32,
) -> Option<RECT> {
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
    let group = start_panel_group(best?.0, &side_panes, dpi);
    // UIA and GetWindowRect are separate cross-process reads. Discard samples
    // spanning a host move, including during a late companion-pane recheck.
    let after = window_rect(hwnd)?;
    ((host.left, host.top, host.right, host.bottom)
        == (after.left, after.top, after.right, after.bottom))
        .then_some(group)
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
/// After this many consecutive UIA `no-panel`/`no-automation` misses (~480 ms),
/// fall back to the standard centered Windows 11 panel geometry so Start still
/// aligns to the clicked button instead of timing out at `(0, 0)`.
const START_UIA_FALLBACK_MISSES: u8 = 12;
/// How often an open Start canvas is checked for side panes appearing or leaving.
const START_GROUP_RECHECK_INTERVAL: Duration = Duration::from_millis(200);
/// Width change of the Start group that counts as a side pane appearing or leaving.
const START_GROUP_WIDTH_TOLERANCE: u32 = 8;

/// The locked panel resized to the Start group UIA reports now, when a side
/// pane appeared or left since it was measured.
fn regrouped_panel(
    automation: &IUIAutomation,
    hwnd: usize,
    locked: LockedCanvasPanel,
    dpi: u32,
    centered: bool,
) -> Option<LockedCanvasPanel> {
    let host = window_rect(hwnd)?;
    let group = visible_start_panel_rect(automation, hwnd, host, dpi)?;
    if !panel_rests_on_canvas_bottom(host, group, dpi) {
        return None;
    }
    locked.regroup(host, group, centered)
}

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
    fn observe(&mut self, current: Position, target: Position) -> Correction {
        let stable =
            self.previous
                .replace((current, target))
                .is_some_and(|(old_current, old_target)| {
                    positions_near(old_current, current) && positions_near(old_target, target)
                });
        if !stable {
            return Correction::Wait;
        }
        if positions_near(current, target) {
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

/// Deterministic Windows 11 Start panel geometry used only when UIA cannot
/// locate a visible panel container after repeated polls. The offsets are
/// inside the Start canvas `host`, which keeps the primary monitor's size even
/// when Start is being moved to a smaller secondary monitor.
#[must_use]
fn fallback_canvas_panel(host: RECT, dpi: u32, centered: bool) -> LockedCanvasPanel {
    let host_width = host.right.saturating_sub(host.left).max(1);
    let host_height = host.bottom.saturating_sub(host.top).max(1);
    let width = scale_dips(642, dpi).min(host_width);
    let height = scale_dips(724, dpi).min(host_height);
    let gap = scale_dips(12, dpi);
    let local_x = canvas_local_x(host_width, width, gap, !centered).max(0);
    let local_y = (host_height - height - gap).max(0);
    LockedCanvasPanel {
        local_x,
        guard_x: if centered { local_x } else { 0 },
        local_y,
        width,
        height,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedCanvasPanel {
    hwnd: usize,
    pid: u32,
    work: Anchor,
    dpi: u32,
    centered: bool,
    panel: LockedCanvasPanel,
}

static CLEAN_CANVAS_PANEL: Mutex<Option<CachedCanvasPanel>> = Mutex::new(None);

fn remember_clean_canvas_panel(
    hwnd: usize,
    pid: u32,
    work: Anchor,
    dpi: u32,
    centered: bool,
    panel: LockedCanvasPanel,
) {
    if hwnd == 0 || pid == 0 {
        return;
    }
    if let Ok(mut slot) = CLEAN_CANVAS_PANEL.lock() {
        *slot = Some(CachedCanvasPanel {
            hwnd,
            pid,
            work,
            dpi,
            centered,
            panel,
        });
    }
}

fn cached_clean_canvas_panel(
    hwnd: usize,
    pid: u32,
    work: Anchor,
    dpi: u32,
    centered: bool,
) -> Option<LockedCanvasPanel> {
    CLEAN_CANVAS_PANEL
        .lock()
        .ok()
        .and_then(|slot| *slot)
        .filter(|entry| {
            entry.hwnd == hwnd
                && entry.pid == pid
                && entry.work == work
                && entry.dpi == dpi
                && entry.centered == centered
        })
        .map(|entry| entry.panel)
}

/// Cached-canvas target shared by the worker fast path (visible canvas)
/// and the synchronous pre-position paths (still-cloaked canvas before an
/// open, or the UNCLOAKED callback before queueing the worker).
/// `allow_cloaked` relaxes liveness to window-exists (proven by the
/// `window_rect` read below) plus pid match — all a still-cloaked Start
/// host can offer. Work area, DPI, monitor-sized canvas and in-bounds
/// target invariants are identical on both paths.
fn cached_canvas_target(
    anchor: Anchor,
    edge: DockEdge,
    work: Anchor,
    allow_cloaked: bool,
) -> Option<(usize, u32, LockedCanvasPanel, (i32, i32))> {
    let entry = CLEAN_CANVAS_PANEL.lock().ok().and_then(|slot| *slot)?;
    let host_valid =
        window_pid(entry.hwnd) == entry.pid && (allow_cloaked || is_valid_hwnd(entry.hwnd));
    if entry.work != work || !host_valid {
        return None;
    }
    let dpi = dpi_for(entry.hwnd);
    if dpi != entry.dpi || entry.centered != start_menu_centered() {
        return None;
    }
    // The cached panel origin is relative to a monitor-sized Start canvas. A
    // discrete (non-canvas) Start window must never be moved by it.
    let rect = window_rect(entry.hwnd)?;
    let host_is_canvas = is_full_screen_canvas(rect.right.saturating_sub(rect.left), work.width());
    if !fast_canvas_eligible(host_is_canvas) {
        return None;
    }
    let placement = StartPlacement {
        anchor,
        edge,
        work,
        original: (work.left, work.top),
        pid: entry.pid,
        canvas: true,
    };
    let target = entry.panel.target_host_origin(placement, dpi);
    panel_target_within_work_bounds(work, target, entry.panel).then_some((
        entry.hwnd,
        entry.pid,
        entry.panel,
        target,
    ))
}

/// Immediately repositions a previously measured full-screen Start canvas on
/// reopen before the 40-150 ms settle/UIA loop runs, eliminating the visible
/// jump from monitor center to the Start button.
fn try_fast_reposition_cached_canvas(
    anchor: Anchor,
    edge: DockEdge,
    work: Anchor,
) -> Option<(usize, u32, LockedCanvasPanel)> {
    let (hwnd, pid, panel, target) = cached_canvas_target(anchor, edge, work, false)?;
    if apply_position(hwnd, target.0, target.1) {
        remember_moved_canvas(hwnd, pid, (work.left, work.top));
        return Some((hwnd, pid, panel));
    }
    None
}

/// Moves a previously measured Start canvas to its anchored position
/// synchronously, on the caller's thread. Two call sites, one purpose —
/// never let the menu be *seen* at its resting (centered) origin:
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
/// cached panel exists (first ever open, geometry changed) — callers then
/// rely on the regular worker path unchanged.
pub fn apply_cached_start_canvas(anchor: Anchor) -> bool {
    // The synchronous paths must honor the same master switch as the queued
    // worker (`reposition_flyout`): with native flyout repositioning off,
    // the Start canvas must stay exactly where Windows put it.
    if !is_enabled() || !anchor.is_valid() {
        return false;
    }
    let work = work_area(anchor);
    let cached_dpi = CLEAN_CANVAS_PANEL
        .lock()
        .ok()
        .and_then(|slot| *slot)
        .map_or(96, |entry| entry.dpi);
    let configured_edge = load_from(&settings_path()).edge;
    let edge = consistent_edge(configured_edge, anchor, work, cached_dpi);
    let Some((hwnd, pid, _panel, target)) = cached_canvas_target(anchor, edge, work, true) else {
        return false;
    };
    if !apply_position(hwnd, target.0, target.1) {
        return false;
    }
    remember_moved_canvas(hwnd, pid, (work.left, work.top));
    log::info(format!(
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

#[must_use]
fn host_at_resting_origin(host: RECT, work: Anchor) -> bool {
    host.left == work.left && host.top == work.top
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LockedCanvasPanel {
    local_x: i32,
    // A second plausible horizontal offset constrains the move when UIA
    // and the Windows alignment disagree. It never drives relative corrections.
    guard_x: i32,
    local_y: i32,
    width: i32,
    height: i32,
}

impl LockedCanvasPanel {
    fn from_host_and_panel(host: RECT, panel: RECT, centered: bool, at_rest: bool) -> Self {
        let width = panel.right.saturating_sub(panel.left);
        let measured_x = panel.left.saturating_sub(host.left);
        // A centred group's offset follows from its width alone, which stays
        // right even when UIA still reports positions from before a move.
        let local_x = if centered {
            canvas_local_x(host.right.saturating_sub(host.left), width, 0, false)
        } else {
            measured_x
        };
        // A left-aligned menu may start at the canvas edge even if UIA
        // picked an inset container. A centred menu can be asymmetric, but
        // after a move UIA can still report the old screen coordinates.
        let guard_x = match (centered, at_rest) {
            (false, _) => 0,
            (true, true) => measured_x,
            (true, false) => local_x,
        };
        Self {
            local_x,
            guard_x,
            local_y: panel.top.saturating_sub(host.top),
            width,
            height: panel.bottom.saturating_sub(panel.top),
        }
    }

    fn regroup(self, host: RECT, group: RECT, centered: bool) -> Option<Self> {
        let width = group.right.saturating_sub(group.left);
        if width.abs_diff(self.width) <= START_GROUP_WIDTH_TOLERANCE {
            return None;
        }
        // Never rebase a left-aligned panel on a post-move UIA position.
        // For centred groups only the width determines the new ideal offset.
        let mut panel = Self { width, ..self };
        if centered {
            panel.local_x = canvas_local_x(host.right.saturating_sub(host.left), width, 0, false);
            panel.guard_x = group.left.saturating_sub(host.left);
        }
        Some(panel)
    }

    /// Keep both possible panel positions visible. If Windows sized Start
    /// wider than this monitor, pin the leftmost edge and allow right overflow.
    fn horizontal_host_bounds(self, work: Anchor) -> (i32, i32) {
        let min = work.left.saturating_sub(self.local_x.min(self.guard_x));
        if self.width > work.width() {
            return (min, min);
        }
        let max = work
            .right
            .saturating_sub(self.width)
            .saturating_sub(self.local_x.max(self.guard_x));
        (min, max)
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
        let work = placement.work;
        let (min_x, max_x) = self.horizontal_host_bounds(work);
        let host_x = x
            .saturating_sub(self.local_x)
            .clamp(min_x, max_x.max(min_x));
        let host_y = y
            .min(work.bottom.saturating_sub(self.height))
            .max(work.top)
            .saturating_sub(self.local_y);
        (host_x, host_y)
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

fn target_within_work_bounds(work: Anchor, target: Position) -> bool {
    target.0.abs_diff(work.left) <= work.width().unsigned_abs()
        && target.1.abs_diff(work.top) <= work.height().unsigned_abs()
}

fn panel_target_within_work_bounds(
    work: Anchor,
    target: Position,
    panel: LockedCanvasPanel,
) -> bool {
    if !target_within_work_bounds(work, target) || panel.width <= 0 || panel.height <= 0 {
        return false;
    }
    let (min_x, max_x) = panel.horizontal_host_bounds(work);
    let panel_top = target.1.saturating_add(panel.local_y);
    let panel_bottom = panel_top.saturating_add(panel.height);
    // Windows sizes Start for the primary monitor, so on a smaller secondary
    // monitor the panel can exceed the work area. Placement then pins its
    // top-left edge inside the work area and the rest may overhang.
    let max_bottom = work.bottom.max(work.top.saturating_add(panel.height));
    (min_x..=max_x).contains(&target.0) && panel_top >= work.top && panel_bottom <= max_bottom
}

fn start_target(
    automation: Option<&IUIAutomation>,
    locked_panel: Option<LockedCanvasPanel>,
    hwnd: usize,
    host: RECT,
    placement: StartPlacement,
    centered: bool,
) -> Result<(Position, Option<LockedCanvasPanel>), &'static str> {
    let width = host.right - host.left;
    let height = host.bottom - host.top;
    let dpi = dpi_for(hwnd);
    let StartPlacement {
        anchor, edge, work, ..
    } = placement;
    if !is_full_screen_canvas(width, work.width()) {
        return Ok((compute_target(anchor, width, height, work, edge, dpi), None));
    }

    // Once the panel's local offset inside the canvas has been verified before
    // the first move, compute an absolute target from that locked geometry.
    // Re-reading UIA after SetWindowPos on Windows 11 can return stale pre-move
    // coordinates and double-apply the horizontal offset.
    if let Some(panel) = locked_panel {
        let target = panel.target_host_origin(placement, dpi);
        if !panel_target_within_work_bounds(work, target, panel) {
            return Err("target-out-of-bounds");
        }
        return Ok((target, Some(panel)));
    }

    // If the canvas reopened while still shifted away from `(work.left, work.top)`,
    // Windows 11's UIA panel rect can report an inflated `panel.left - host.left`.
    // Reuse the clean panel geometry previously measured at the resting origin.
    if !host_at_resting_origin(host, work)
        && let Some(clean) = cached_clean_canvas_panel(hwnd, placement.pid, work, dpi, centered)
    {
        let target = clean.target_host_origin(placement, dpi);
        if !panel_target_within_work_bounds(work, target, clean) {
            return Err("target-out-of-bounds");
        }
        return Ok((target, Some(clean)));
    }

    let uia = automation.ok_or("no-automation")?;
    let panel = visible_start_panel_rect(uia, hwnd, host, dpi).ok_or("no-panel")?;
    if !panel_within_host_bounds(host, panel) {
        return Err("panel-outside-host");
    }
    if !panel_rests_on_canvas_bottom(host, panel, dpi) {
        return Err("panel-unsettled");
    }
    let measured = LockedCanvasPanel::from_host_and_panel(
        host,
        panel,
        centered,
        host_at_resting_origin(host, work),
    );
    let target = measured.target_host_origin(placement, dpi);
    if !panel_target_within_work_bounds(work, target, measured) {
        return Err("target-out-of-bounds");
    }
    Ok((target, Some(measured)))
}

/// Complete the attempt only after observing a stable, aligned panel. A
/// successful SetWindowPos alone does not establish that Start is aligned.
fn finish_start_placement(
    hwnd: usize,
    token: u64,
    writer_token: u64,
    aligned: bool,
    moves: u8,
    detail: &'static str,
) -> bool {
    let _queue = reposition_queue(FlyoutKind::Start);
    if cancelled(FlyoutKind::Start, token, writer_token) {
        return false;
    }
    if aligned {
        if !set_anchored(hwnd, token, writer_token) {
            return false;
        }
        ANCHOR_ATTEMPT.store(false, Ordering::Release);
    } else {
        clear_anchor_state();
    }
    let pos = window_rect(hwnd).map_or_else(
        || "unknown".to_owned(),
        |rect| format!("{},{}", rect.left, rect.top),
    );
    log::result(
        "StartAnchor",
        "placement-verified",
        aligned,
        aligned,
        &[
            ("hwnd", format!("{hwnd:#x}")),
            ("moves", moves.to_string()),
            ("pos", pos),
            ("detail", detail.to_owned()),
        ],
    );
    true
}

/// Track companion-pane changes during the bounded opening interval, then only liveness.
fn monitor_while_open(
    hwnd: usize,
    token: u64,
    writer_token: u64,
    placement: StartPlacement,
    initial_panel: Option<LockedCanvasPanel>,
    initial_canvas_moved: bool,
) {
    let StartPlacement {
        anchor,
        edge: _,
        mut work,
        original,
        pid,
        canvas,
    } = placement;
    // A canvas keeps UIA for the whole session to follow side panes appearing later.
    let _apartment = if initial_panel.is_none() || canvas {
        AutomationApartment::initialize()
    } else {
        None
    };
    let mut automation = _apartment.as_ref().and_then(|_| {
        // SAFETY: COM is initialized on this monitor thread.
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()
    });
    let group_automation = if canvas { automation.clone() } else { None };
    let centered = canvas && start_menu_centered();
    let group_check_until = Instant::now() + START_PLACEMENT_TIMEOUT;
    let mut next_group_check = Instant::now() + START_GROUP_RECHECK_INTERVAL;
    let mut deadline = Instant::now() + START_PLACEMENT_TIMEOUT;
    let mut budget = CorrectionBudget::default();
    let mut locked_panel: Option<LockedCanvasPanel> = initial_panel;
    let mut uia_misses = 0u8;
    let mut canvas_moved = initial_canvas_moved;
    let mut last_detail = "ok";
    let mut positioning = true;
    let mut first_tick = true;
    let mut misses = 0u8;
    let mut next_panel_check = Instant::now();
    loop {
        if first_tick {
            first_tick = false;
        } else {
            thread::sleep(if positioning {
                START_PLACEMENT_POLL_INTERVAL
            } else {
                MONITOR_POLL_INTERVAL
            });
        }
        if cancelled(FlyoutKind::Start, token, writer_token) {
            if canvas_moved {
                restore_moved_canvas_if_hidden();
            }
            return;
        }
        if is_valid_hwnd(hwnd) {
            misses = 0;
            let now = Instant::now();
            if positioning && now >= next_panel_check {
                next_panel_check = now + START_PLACEMENT_POLL_INTERVAL;
                work = work_area(anchor);
                let mut observed_panel = None;
                let mut observed_host = None;
                let correction = if now >= deadline {
                    Correction::Exhausted
                } else if let Some(host) = window_rect(hwnd) {
                    observed_host = Some(host);
                    match start_target(
                        automation.as_ref(),
                        locked_panel,
                        hwnd,
                        host,
                        StartPlacement { work, ..placement },
                        centered,
                    ) {
                        Ok((target, measured)) => {
                            uia_misses = 0;
                            observed_panel = measured;
                            last_detail = "unstable";
                            budget.observe((host.left, host.top), target)
                        }
                        Err(reason) => {
                            last_detail = reason;
                            budget.previous = None;
                            if canvas
                                && locked_panel.is_none()
                                && matches!(
                                    reason,
                                    "no-panel" | "no-automation" | "panel-unsettled"
                                )
                            {
                                uia_misses = uia_misses.saturating_add(1);
                                if uia_misses >= START_UIA_FALLBACK_MISSES {
                                    locked_panel = window_rect(hwnd).map(|host| {
                                        fallback_canvas_panel(host, dpi_for(hwnd), centered)
                                    });
                                    automation = None;
                                }
                            }
                            Correction::Wait
                        }
                    }
                } else {
                    last_detail = "no-host-rect";
                    budget.previous = None;
                    Correction::Wait
                };
                if cancelled(FlyoutKind::Start, token, writer_token) || !is_valid_hwnd(hwnd) {
                    return;
                }
                // A slow UIA request may have consumed the remaining budget.
                let correction = if Instant::now() >= deadline {
                    Correction::Exhausted
                } else {
                    correction
                };
                // A single opening frame must never seed the next fast open.
                if matches!(correction, Correction::Move(_) | Correction::Aligned)
                    && locked_panel.is_none()
                    && let Some(panel) = observed_panel
                {
                    if observed_host.is_some_and(|host| host_at_resting_origin(host, work)) {
                        remember_clean_canvas_panel(
                            hwnd,
                            pid,
                            work,
                            dpi_for(hwnd),
                            centered,
                            panel,
                        );
                    }
                    locked_panel = Some(panel);
                    automation = None;
                }
                match correction {
                    Correction::Wait => {}
                    Correction::Move((x, y)) => {
                        let can_move = {
                            let _queue = reposition_queue(FlyoutKind::Start);
                            !cancelled(FlyoutKind::Start, token, writer_token)
                                && is_valid_hwnd(hwnd)
                        };
                        if !can_move {
                            return;
                        }
                        let moved = apply_position(hwnd, x, y);
                        if moved && canvas {
                            canvas_moved = true;
                            remember_moved_canvas(hwnd, pid, original);
                        }
                        log::result(
                            "StartAnchor",
                            if moved { "move" } else { "move-failed" },
                            moved,
                            moved,
                            &[
                                ("hwnd", format!("{hwnd:#x}")),
                                ("x", x.to_string()),
                                ("y", y.to_string()),
                                ("moves", budget.moves.to_string()),
                                (
                                    "host",
                                    observed_host.map_or_else(
                                        || "none".to_owned(),
                                        |h| {
                                            format!("{},{},{},{}", h.left, h.top, h.right, h.bottom)
                                        },
                                    ),
                                ),
                                (
                                    "panel",
                                    locked_panel.map_or_else(
                                        || "none".to_owned(),
                                        |p| {
                                            format!(
                                                "{},{},{}x{}",
                                                p.local_x, p.local_y, p.width, p.height
                                            )
                                        },
                                    ),
                                ),
                            ],
                        );
                    }
                    Correction::Aligned | Correction::Exhausted => {
                        let aligned = correction == Correction::Aligned;
                        let detail = if aligned { "aligned" } else { last_detail };
                        let step = if aligned {
                            PlacementStep::Fail
                        } else {
                            budget.next_action(budget.moves > 0)
                        };
                        let rolls_back = matches!(
                            step,
                            PlacementStep::RollbackAndRetry | PlacementStep::RollbackAndStop
                        );
                        if rolls_back {
                            let can_rollback = {
                                let _queue = reposition_queue(FlyoutKind::Start);
                                !cancelled(FlyoutKind::Start, token, writer_token)
                                    && is_valid_hwnd(hwnd)
                            };
                            if !can_rollback {
                                return;
                            }
                            let rolled_back = apply_position(hwnd, original.0, original.1);
                            if !rolled_back {
                                log::info("StartAnchor rollback SetWindowPos failed.");
                            }
                        }
                        // One retry after a rolled-back failure: a single unstable UIA
                        // sample must not leave Start centered for the whole session.
                        // A second exhaustion is final (no loop) and reports the failed
                        // pass, whose rollback already landed.
                        if step == PlacementStep::RollbackAndRetry && budget.begin_attempt() {
                            log::info("StartAnchor retrying the bounded placement once.");
                            last_detail = "retry";
                            automation = None;
                            locked_panel = None;
                            uia_misses = 0;
                            deadline = Instant::now() + START_PLACEMENT_TIMEOUT;
                        } else {
                            if !finish_start_placement(
                                hwnd,
                                token,
                                writer_token,
                                aligned,
                                budget.moves,
                                detail,
                            ) {
                                return;
                            }
                            positioning = false;
                            if !aligned {
                                locked_panel = None;
                            }
                            automation = None;
                        }
                    }
                }
            }

            if !positioning && now < group_check_until && now >= next_group_check {
                next_group_check = now + START_GROUP_RECHECK_INTERVAL;
                let dpi = dpi_for(hwnd);
                if let (Some(uia), Some(locked)) = (group_automation.as_ref(), locked_panel)
                    && let Some(regrouped) = regrouped_panel(uia, hwnd, locked, dpi, centered)
                {
                    let target =
                        regrouped.target_host_origin(StartPlacement { work, ..placement }, dpi);
                    if panel_target_within_work_bounds(work, target, regrouped) {
                        let can_move = {
                            let _queue = reposition_queue(FlyoutKind::Start);
                            !cancelled(FlyoutKind::Start, token, writer_token)
                                && is_valid_hwnd(hwnd)
                        };
                        if !can_move {
                            return;
                        }
                        let moved = apply_position(hwnd, target.0, target.1);
                        if moved {
                            locked_panel = Some(regrouped);
                            canvas_moved = true;
                            remember_moved_canvas(hwnd, pid, original);
                            remember_clean_canvas_panel(hwnd, pid, work, dpi, centered, regrouped);
                        }
                        log::result(
                            "StartAnchor",
                            "regroup",
                            moved,
                            moved,
                            &[
                                ("x", target.0.to_string()),
                                ("y", target.1.to_string()),
                                ("width", regrouped.width.to_string()),
                            ],
                        );
                    }
                }
            }

            // Search is deliberately not handled here: its own worker/monitor
            // owns it with the Search button's anchor. Re-anchoring it from
            // this loop used the Start anchor and bounced Search between the
            // Start-aligned and Search-aligned positions.
        } else {
            misses += 1;
            if misses >= 2 {
                if canvas_moved {
                    restore_moved_canvas_if_hidden();
                }
                {
                    let _queue = reposition_queue(FlyoutKind::Start);
                    if cancelled(FlyoutKind::Start, token, writer_token) {
                        return;
                    }
                    clear_anchor_state();
                }
                log::info("StartAnchor cleared: Start window closed.");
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
/// while still hidden — the same lever as `apply_cached_start_canvas`.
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
    let work = work_area(anchor);
    let Some(entry) = CACHED_SEARCH_WINDOW.lock().ok().and_then(|slot| *slot) else {
        return false;
    };
    if entry.work != work || window_pid(entry.hwnd) != entry.pid {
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
    let dpi = dpi_for(entry.hwnd);
    if dpi != entry.dpi {
        return false;
    }
    let configured_edge = load_from(&settings_path()).edge;
    let edge = consistent_edge(configured_edge, anchor, work, dpi);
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
    let mut stability = SearchStability::default();
    for _ in 0..SEARCH_ATTEMPTS {
        thread::sleep(Duration::from_millis(SEARCH_DELAY_MS));
        if cancelled(FlyoutKind::Search, token, writer_token) {
            return;
        }
        let Some(hwnd) = largest_window(find_search_windows()) else {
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
        let dpi = dpi_for(hwnd);
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let (x, y) =
            compute_flyout_target(FlyoutKind::Search, anchor, width, height, work, edge, dpi);
        if cancelled(FlyoutKind::Search, token, writer_token) || !is_window_live(hwnd) {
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
            if cancelled(FlyoutKind::Search, token, writer_token) || !is_window_live(hwnd) {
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
            if cancelled(FlyoutKind::Search, token, writer_token) || !is_window_live(hwnd) {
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
        if !is_window_live(hwnd) {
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
        let work = work_area(anchor);
        if let Some(target) = search_monitor_action(
            (rect.left, rect.top, rect.right, rect.bottom),
            anchor,
            work,
            edge,
            dpi_for(hwnd),
        ) {
            if cancelled(FlyoutKind::Search, token, writer_token) || !is_window_live(hwnd) {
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
        let dpi = dpi_for(hwnd);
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
            || !is_window_live(hwnd)
            || !apply_position(hwnd, x, y)
        {
            return;
        }
        // One real re-assert after the entrance animation (reference line: 75 ms).
        thread::sleep(Duration::from_millis(CONTROL_CENTER_REASSERT_MS));
        if cancelled(FlyoutKind::ControlCenter, token, writer_token) || !is_window_live(hwnd) {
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
        assert!(target_within_work_bounds(work, (-632, -10)));
        assert!(!target_within_work_bounds(work, (-3404, 4)));

        let panel = LockedCanvasPanel {
            local_x: 860,
            guard_x: 860,
            local_y: 100,
            width: 840,
            height: 1200,
        };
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

    fn bottom_placement(anchor: Anchor, bottom: i32) -> StartPlacement {
        StartPlacement {
            anchor,
            edge: DockEdge::Bottom,
            work: Anchor {
                left: 0,
                top: 0,
                right: 2560,
                bottom,
            },
            original: (0, 0),
            pid: 1,
            canvas: true,
        }
    }

    #[test]
    fn overlapping_uia_rects_cannot_feed_the_100_percent_regroup_loop() {
        let placement = bottom_placement(
            Anchor {
                left: 556,
                top: 1550,
                right: 594,
                bottom: 1590,
            },
            1546,
        );
        let host = rect(0, 0, 2560, 1546);
        let panel = rect(548, 648, 1406, 1538);
        let locked = LockedCanvasPanel::from_host_and_panel(host, panel, false, true);
        // The old target used 146 - 548, cutting off an edge-aligned menu.
        assert!(!panel_target_within_work_bounds(
            placement.work,
            (-402, 0),
            locked
        ));
        let target = locked.target_host_origin(placement, 96);
        assert!(target.0 >= placement.work.left);
        assert!(panel_target_within_work_bounds(
            placement.work,
            target,
            locked
        ));

        // Replay the old host origins with an overlapping container whose
        // right edge stays at 1103 while the main panel travels left.
        for (x, inflated_width) in [(-402, 957), (-451, 1006), (-476, 1031), (-488, 1043)] {
            let moved = rect(panel.left + x, panel.top, panel.right + x, panel.bottom);
            let stale = rect(548, 648, 1103, 1538);
            assert_eq!(stale.right - moved.left, inflated_width);
            let group = start_panel_group(moved, &[moved, stale, panel], 96);
            assert_eq!((group.left, group.right), (moved.left, moved.right));
            assert_eq!(
                locked.regroup(rect(x, 0, x + 2560, 1546), group, false),
                None
            );
        }
    }

    #[test]
    fn left_and_centered_start_stay_visible_at_150_percent_through_regroup() {
        let placement = bottom_placement(
            Anchor {
                left: 194,
                top: 1525,
                right: 251,
                bottom: 1585,
            },
            1519,
        );
        let host = rect(0, 0, 2560, 1519);
        let fallback = fallback_canvas_panel(host, 144, false);
        assert!(fallback.target_host_origin(placement, 144).0 >= placement.work.left);
        // Include a large inset from a left-aligned container, a true centred
        // group, and a group whose measured left differs from its ideal centre.
        for (centered, local_x, width) in [(false, 182, 1339), (true, 577, 1406), (true, 0, 1406)] {
            let initial = rect(local_x, 170, local_x + 1000, 1507);
            let locked = LockedCanvasPanel::from_host_and_panel(host, initial, centered, true);
            let (x, y) = locked.target_host_origin(placement, 144);
            assert!(panel_target_within_work_bounds(
                placement.work,
                (x, y),
                locked
            ));
            assert!(x + local_x >= placement.work.left);
            let moved_host = rect(x, y, x + 2560, y + 1519);
            let left = x + local_x;
            let main = rect(left, y + 170, left + 1000, y + 1507);
            let pane = rect(main.right + 12, main.top, left + width, main.bottom);
            let group = start_panel_group(main, &[main, pane], 144);
            let regrouped = locked
                .regroup(moved_host, group, centered)
                .expect("phone pane joined");
            assert_eq!(regrouped.width, width);
            let target = regrouped.target_host_origin(placement, 144);
            if !centered {
                assert!(!panel_target_within_work_bounds(
                    placement.work,
                    (-170, target.1),
                    regrouped
                ));
            }
            assert!(panel_target_within_work_bounds(
                placement.work,
                target,
                regrouped
            ));
            assert!(target.0 + local_x >= placement.work.left);
            assert!(target.0 + local_x + width <= placement.work.right);
            if centered && local_x == 577 {
                // A negative canvas origin is valid when the group really is centred.
                assert_eq!(target.0, -565);
                assert_eq!(target.0 + local_x, 12);
            } else {
                assert!(target.0 >= placement.work.left);
            }
            assert_eq!(regrouped.regroup(moved_host, group, centered), None);
        }
    }

    #[test]
    fn visible_bounds_have_no_shadow_allowance_and_relax_margins_before_clipping() {
        let placement = bottom_placement(
            Anchor {
                left: 194,
                top: 1525,
                right: 251,
                bottom: 1585,
            },
            1519,
        );
        let work = placement.work;
        for (width, height) in [(2559, 1518), (2560, 1519), (2700, 1650)] {
            let panel = LockedCanvasPanel {
                local_x: 200,
                guard_x: 200,
                local_y: 100,
                width,
                height,
            };
            let target = panel.target_host_origin(placement, 144);
            assert!(panel_target_within_work_bounds(work, target, panel));
            assert!(!panel_target_within_work_bounds(work, (-201, -100), panel));
            assert!(!panel_target_within_work_bounds(work, (-200, -101), panel));
            assert!(!panel_target_within_work_bounds(work, (-198, -100), panel));
            assert!(!panel_target_within_work_bounds(work, (-200, -98), panel));
        }
        let oversized = LockedCanvasPanel::from_host_and_panel(
            rect(0, 0, 3840, 2083),
            rect(18, 970, 2718, 2070),
            false,
            true,
        );
        let target = oversized.target_host_origin(placement, 144);
        assert_eq!(target.0, work.left);
        assert!(panel_target_within_work_bounds(work, target, oversized));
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
        let panel = LockedCanvasPanel::from_host_and_panel(host, group, true, false);
        // Windows centres the 1408 px group in the 3840 px canvas.
        assert_eq!(panel.local_x, (3840 - 1408) / 2);
        let target = panel.target_host_origin(placement, 120);
        assert_eq!(target.0 + panel.local_x, 10);

        // The companion appears after a panel-only measurement: re-centre the group.
        let panel_only = LockedCanvasPanel {
            local_x: 1383,
            guard_x: 1383,
            local_y: 970,
            width: 1073,
            height: 1113,
        };
        let regrouped = panel_only
            .regroup(host, group, true)
            .expect("companion joined");
        assert_eq!(regrouped.local_x, panel.local_x);
        assert_eq!((regrouped.local_y, regrouped.height), (970, 1113));
        // Left-aligned Start keeps its offset; the pane only extends to the right.
        assert_eq!(
            panel_only
                .regroup(host, group, false)
                .expect("companion joined")
                .local_x,
            1383
        );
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
            guard_x: 1383,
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
        let locked = LockedCanvasPanel::from_host_and_panel(host, panel, true, true);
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
        let panel = fallback_canvas_panel(rect(0, 0, 2560, 1363), 96, true);
        let target = panel.target_host_origin(placement, 96);
        assert!(panel_target_within_work_bounds(work, target, panel));
        // Centered panel shifts left toward the Start button at x=602..653.
        assert!(target.0 < 0);
    }

    #[test]
    fn fallback_panel_follows_the_primary_sized_canvas_onto_a_secondary_monitor() {
        // 4K primary at 150 % with left-aligned Start; the dock is on a 1080p monitor.
        let host = rect(0, 0, 3840, 2083);
        let panel = fallback_canvas_panel(host, 144, false);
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
                guard_x: local_x,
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
            guard_x: 851,
            local_y: 477,
            width: 858,
            height: 890,
        };
        remember_clean_canvas_panel(hwnd, pid, work, dpi, true, clean);
        assert_eq!(cached_clean_canvas_panel(hwnd, pid, work, dpi, false), None);

        // Simulate second open where host is still shifted to x=-651.
        let shifted_host = RECT {
            left: -651,
            top: -8,
            right: 1909,
            bottom: 1355,
        };
        assert!(!host_at_resting_origin(shifted_host, work));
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
        // Even without UIA, start_target reuses the clean cached panel and produces
        // the exact same target (-651) instead of drifting to -1046.
        let (target, measured) = start_target(None, None, hwnd, shifted_host, placement, true)
            .expect("cached clean panel must resolve target on pre-shifted host");
        assert_eq!(measured, Some(clean));
        assert_eq!(target.0, -651);
        assert!(target.0 + clean.local_x >= work.left + 8);
    }
}
