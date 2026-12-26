#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::cast_lossless, clippy::verbose_bit_mask)]
use super::model::remap_flyout_target;
use crate::flyout::*;
use crate::touch::win32::DecodedTouch;
use crate::touch::{TouchEvent, TouchGesture};
use std::cell::RefCell;
use windows_sys::Win32::Graphics::Gdi::UpdateWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    KillTimer, PM_REMOVE, PeekMessageW, PostMessageW, SWP_NOCOPYBITS, SetTimer, WM_CLOSE,
    WM_CONTEXTMENU, WM_TOUCH,
};

/// Focus-loss close delay; long enough for a capture overlay to take over.
const BLUR_CLOSE_DELAY_MS: u32 = 180;

fn advance_slider(
    values: &mut std::collections::HashMap<u32, f32>,
    id: u32,
    hot: bool,
    elapsed_ms: f32,
    ms: u32,
) -> (bool, bool) {
    let current = values.get(&id).copied().unwrap_or(0.0);
    let next = hover_progress(hot, current, elapsed_ms, ms);
    if next != current {
        if next > 0.0 {
            values.insert(id, next);
        } else {
            values.remove(&id);
        }
    }
    (next != current, next != f32::from(hot))
}

/// Minimum interval between consecutive non-seek slider dispatches during
/// pointer dragging so high-polling-rate mice (1000–4000 Hz) never flood
/// synchronous audio/brightness COM backends.
const SLIDER_DRAG_MIN_INTERVAL: Duration = Duration::from_millis(6);
const SEEK_DRAG_MIN_INTERVAL: Duration = Duration::from_millis(16);
/// Exponential decay speed (1/s) for smooth flyout wheel scrolling.
const SMOOTH_SCROLL_LAMBDA: f32 = 18.0;

#[must_use]
fn slider_quantized_step(ratio: f32) -> i32 {
    (ratio.clamp(0.0, 1.0) * 100.0).round() as i32
}

#[must_use]
fn should_dispatch_slider_drag(
    last: Option<(u32, i32, Instant)>,
    id: u32,
    ratio: f32,
    is_seek: bool,
    now: Instant,
) -> bool {
    let Some((prev_id, prev_step, prev_at)) = last else {
        return true;
    };
    if prev_id != id {
        return true;
    }
    let min_interval = if is_seek {
        SEEK_DRAG_MIN_INTERVAL
    } else {
        SLIDER_DRAG_MIN_INTERVAL
    };
    if now.saturating_duration_since(prev_at) < min_interval {
        return false;
    }
    if is_seek {
        true
    } else {
        slider_quantized_step(ratio) != prev_step
    }
}

#[must_use]
fn should_flush_slider_on_release(last: Option<(u32, i32, Instant)>, id: u32, ratio: f32) -> bool {
    last.is_some_and(|(prev_id, prev_step, _)| {
        prev_id == id && prev_step != slider_quantized_step(ratio)
    })
}

#[must_use]
fn scroll_wheel_base(scroll_anim: bool, current_px: i32, target_px: f32) -> i32 {
    if scroll_anim {
        target_px.round() as i32
    } else {
        current_px
    }
}

#[must_use]
pub(super) fn step_smooth_scroll(pos: &mut f32, target: f32, dt_secs: f32) -> (i32, bool) {
    let diff = target - *pos;
    if diff.abs() < 0.5 {
        *pos = target;
        return (target.round() as i32, false);
    }
    let alpha = 1.0 - (-dt_secs.clamp(0.001, 0.05) * SMOOTH_SCROLL_LAMBDA).exp();
    *pos += diff * alpha;
    if (target - *pos).abs() < 0.5 {
        *pos = target;
        (target.round() as i32, false)
    } else {
        (pos.round() as i32, true)
    }
}

fn animation_idle(opening_or_closing: bool, hover: bool, height: bool) -> bool {
    !opening_or_closing && !hover && !height
}

#[test]
fn slider_drag_throttle_coalesces_high_frequency_and_unchanged_steps() {
    let t0 = Instant::now();
    assert!(should_dispatch_slider_drag(None, 2, 0.50, false, t0));
    let last = Some((2, slider_quantized_step(0.50), t0));
    // Sub-interval move is coalesced even if the step changed.
    assert!(!should_dispatch_slider_drag(
        last,
        2,
        0.55,
        false,
        t0 + Duration::from_millis(4),
    ));
    // Same rounded percentage after interval is still skipped.
    assert!(!should_dispatch_slider_drag(
        last,
        2,
        0.504,
        false,
        t0 + Duration::from_millis(20),
    ));
    // New rounded percentage after interval dispatches.
    assert!(should_dispatch_slider_drag(
        last,
        2,
        0.52,
        false,
        t0 + Duration::from_millis(16),
    ));
    // Seek sliders dispatch after their interval regardless of 1% rounding.
    assert!(should_dispatch_slider_drag(
        last,
        2,
        0.502,
        true,
        t0 + Duration::from_millis(20),
    ));
    // Releasing after a coalesced sub-interval move flushes the final value for any slider id.
    assert!(should_flush_slider_on_release(last, 2, 0.55));
    assert!(!should_flush_slider_on_release(last, 2, 0.502));
    assert!(!should_flush_slider_on_release(last, 9, 0.55));
}

#[test]
fn smooth_scroll_converges_monotonically_and_settles() {
    let mut pos = 0.0;
    let target = 108.0;
    let mut active = true;
    let mut steps = 0;
    while active && steps < 120 {
        let (px, still_moving) = step_smooth_scroll(&mut pos, target, 0.016);
        assert!((0..=108).contains(&px));
        active = still_moving;
        steps += 1;
    }
    assert!(!active);
    assert_eq!(pos, target);
    // While animating, subsequent wheel notches accumulate onto the target, not intermediate pos.
    assert_eq!(scroll_wheel_base(true, 42, 108.0), 108);
    assert_eq!(scroll_wheel_base(false, 42, 108.0), 42);
}

#[test]
fn hover_outlives_opening_and_redraws_both_endpoints() {
    let mut values = std::collections::HashMap::new();
    let (changed, pending) = advance_slider(&mut values, 1, true, 30.0, 120);
    assert!(changed && !animation_idle(false, pending, false));
    assert_eq!(
        advance_slider(&mut values, 1, true, 90.0, 120),
        (true, false)
    );
    assert_eq!(
        advance_slider(&mut values, 1, true, 16.0, 120),
        (false, false)
    );
    assert_eq!(values[&1], 1.0);
    assert_eq!(
        advance_slider(&mut values, 1, false, 120.0, 120),
        (true, false)
    );
    assert_eq!(values.len(), 0);
    assert!(animation_idle(false, false, false));
    assert!(!animation_idle(false, false, true));
    assert_eq!(advance_slider(&mut values, 1, true, 0.0, 0), (true, false));
}

thread_local! {
    static CAPTURE_WINDOW: Cell<(usize, bool)> = const { Cell::new((0, false)) };
}

fn screen_capture_window(hwnd: HWND) -> bool {
    // Cross-process `WM_KILLFOCUS` / `WM_ACTIVATE` often pass a null handle; fall back
    // to the current foreground window so Win+Shift+S / snipping overlays are detected.
    let target = if hwnd.is_null() {
        // SAFETY: `GetForegroundWindow` reads the current foreground HWND.
        unsafe { GetForegroundWindow() }
    } else {
        hwnd
    };
    if target.is_null() {
        return false;
    }
    if crate::launcher_compat::should_dismiss_popups_on_foreground(
        crate::launcher_compat::is_enabled(),
        crate::launcher_compat::is_launcher_hwnd(target)
            || crate::launcher_compat::is_launcher_foreground(),
    ) {
        return false;
    }
    CAPTURE_WINDOW.with(|cache| {
        let (cached, result) = cache.get();
        if cached == target as usize {
            return result;
        }
        // The process-name check covers ScreenClippingHost / Snipping Tool /
        // ScreenSketch; the overlay check additionally recognises ShareX,
        // Lightshot, Greenshot, Flameshot and Snipaste region overlays.
        let result = opentaskbar_platform::privacy_dots::is_screen_capture_window(target)
            || crate::win32::is_screen_capture_overlay_active_foreground();
        cache.set((target as usize, result));
        result
    })
}

/// Tracks a flyout HWND whose wndproc is already dispatching on this thread.
/// `SetWindowPos` and callbacks that open menus or drag-and-drop loops can
/// reenter the same window while the outer handler holds `&mut FlyoutState`;
/// reentrant `WM_CLOSE` / `WM_APP_LIVE_UPDATE` are deferred until it unwinds.
#[derive(Default)]
struct ActiveFlyoutDispatch {
    hwnd: usize,
    close_pending: bool,
    update_pending: bool,
}

thread_local! {
    static ACTIVE_FLYOUT_DISPATCHES: RefCell<Vec<ActiveFlyoutDispatch>> =
        const { RefCell::new(Vec::new()) };
}

struct FlyoutDispatchGuard(usize);

impl FlyoutDispatchGuard {
    fn try_enter(hwnd: HWND, msg: u32) -> Option<Self> {
        let hwnd = hwnd as usize;
        ACTIVE_FLYOUT_DISPATCHES.with(|active| {
            let mut active = active.borrow_mut();
            if let Some(dispatch) = active.iter_mut().find(|dispatch| dispatch.hwnd == hwnd) {
                dispatch.close_pending |= msg == WM_CLOSE;
                dispatch.update_pending |= msg == WM_APP_LIVE_UPDATE;
                return None;
            }
            active.push(ActiveFlyoutDispatch {
                hwnd,
                ..Default::default()
            });
            Some(Self(hwnd))
        })
    }
}

impl Drop for FlyoutDispatchGuard {
    fn drop(&mut self) {
        let dispatch = ACTIVE_FLYOUT_DISPATCHES.with(|active| {
            let mut active = active.borrow_mut();
            let index = active.iter().position(|dispatch| dispatch.hwnd == self.0)?;
            Some(active.swap_remove(index))
        });
        if let Some(dispatch) = dispatch {
            let hwnd = dispatch.hwnd as HWND;
            unsafe {
                if dispatch.close_pending {
                    PostMessageW(hwnd, WM_CLOSE, 0, 0);
                }
                if dispatch.update_pending {
                    PostMessageW(hwnd, WM_APP_LIVE_UPDATE, 0, 0);
                }
            }
        }
    }
}

/// Resolves the hit target at client `(x, y)` accounting for vertical flyout scroll
/// and horizontal `ImageStrip` scroll.
#[must_use]
pub fn resolve_hit_target(
    targets: &[HitTarget],
    strip_viewport: Option<RECT>,
    content_top_px: i32,
    viewport_h_px: i32,
    scroll_y: i32,
    strip_scroll_x: i32,
    (x, y): (i32, i32),
) -> Option<HitTarget> {
    if let Some(target) = targets
        .iter()
        .find(|t| t.in_header() && pt_in_rect(&t.rect, x, y))
    {
        return Some(*target);
    }
    if y < content_top_px || y >= content_top_px + viewport_h_px {
        return None;
    }
    let cy = y + scroll_y;
    if let Some(target) = targets
        .iter()
        .find(|t| !t.in_header() && t.overlay && pt_in_rect(&t.rect, x, cy))
    {
        return Some(*target);
    }
    targets
        .iter()
        .find(|t| {
            if t.in_header() {
                false
            } else if t.in_image_strip() {
                strip_viewport.is_some_and(|vp| pt_in_rect(&vp, x, cy))
                    && pt_in_rect(&t.rect, x + strip_scroll_x, cy)
            } else {
                pt_in_rect(&t.rect, x, cy)
            }
        })
        .copied()
}

thread_local! {
    /// Screen point of a keyboard-invoked context menu while its callback runs.
    static SECONDARY_ANCHOR: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

/// Screen point a secondary-click callback should open its menu at: the focused
/// target for Shift+F10 or the context-menu key, otherwise the pointer.
#[must_use]
pub fn secondary_anchor_point() -> (i32, i32) {
    SECONDARY_ANCHOR.get().unwrap_or_else(|| {
        let mut point = POINT::default();
        // SAFETY: `point` is a valid out parameter for the system cursor API.
        unsafe { GetCursorPos(&mut point) };
        (point.x, point.y)
    })
}

/// Keyboard focus in a tray flyout after its spec changed from `previous` to
/// `next`: the same icon wherever it moved, nothing when it is gone.
pub(crate) fn tray_focus_after_update(
    previous: &FlyoutSpec,
    next: &FlyoutSpec,
    focused: Option<u32>,
    targets: &[HitTarget],
) -> Option<usize> {
    let id = remap_flyout_target(previous, next, focused?)?;
    targets.iter().position(|target| target.id == id)
}

/// Number of icons when `spec` shows a tray icon grid.
pub(crate) fn tray_grid_cells(spec: &FlyoutSpec) -> Option<usize> {
    match spec.blocks.first() {
        Some(FlyoutBlock::TrayIconGrid(cells)) => Some(cells.len()),
        _ => None,
    }
}

/// Computes the next horizontal scroll offset for an `ImageStrip` given wheel `delta`.
/// When `horizontal_wheel` is `false` (`WM_MOUSEWHEEL`), negative delta scrolls right;
/// when `true` (`WM_MOUSEHWHEEL`), positive delta scrolls right.
#[must_use]
pub fn next_strip_scroll_x(
    current: i32,
    max_scroll: i32,
    delta: i16,
    step_px: i32,
    horizontal_wheel: bool,
) -> i32 {
    if max_scroll <= 0 {
        return 0;
    }
    let offset = (i32::from(delta) * step_px) / 120;
    let next = if horizontal_wheel {
        current + offset
    } else {
        current - offset
    };
    next.clamp(0, max_scroll)
}

/// Computes the next vertical offset of the internally scrolling
/// `ProcessTable` body given wheel `delta` (negative scrolls down).
#[must_use]
pub fn next_process_scroll_y(current: i32, max_scroll: i32, delta: i16, step_px: i32) -> i32 {
    if max_scroll <= 0 {
        return 0;
    }
    (current - (i32::from(delta) * step_px) / 120).clamp(0, max_scroll)
}

/// Pure geometry test: whether client-space point `pt` sits over any
/// `FlyoutBlock::InteractiveAreaPlot` graph area so live ticks pause while
/// the pointer inspects historical samples.
#[must_use]
pub fn point_in_interactive_plot(
    spec: &FlyoutSpec,
    width_px: i32,
    dpi: f32,
    scroll_y: i32,
    pt: (f32, f32),
) -> bool {
    let s = |v: f32| (v * dpi).round() as i32;
    let pad = s(flyout_pad_dips(spec));
    let content_w = (width_px - pad * 2).max(s(120.0));
    let (content_top, _, _) = layout_flyout(spec, width_px, dpi);
    let (hx, hy) = pt;
    if hx < pad as f32 || hx > (pad + content_w) as f32 {
        return false;
    }
    let mut y = content_top - scroll_y;
    let plot_h = 104.0 * dpi;
    let tol = 4.0 * dpi;
    for block in &spec.blocks {
        let bh = block_height_px_for_width(block, dpi, content_w);
        if matches!(block, FlyoutBlock::InteractiveAreaPlot { .. }) {
            let top = y as f32;
            if hy >= top - tol && hy <= top + plot_h + tol {
                return true;
            }
        }
        y += bh;
    }
    false
}

/// Resolves whether a mouse-wheel event over `hit` should dispatch `LiveEvent::Wheel`
/// for a slider instead of scrolling the flyout.
#[must_use]
pub fn wheel_slider_dispatch(
    hit: Option<HitTarget>,
    wheel_slider: Option<(u32, f32)>,
    wheel_any_slider_step: Option<f32>,
) -> Option<(u32, f32)> {
    let target = hit.filter(|t| t.is_slider)?;
    if let Some((slider_id, step)) = wheel_slider
        && target.id == slider_id
    {
        return Some((slider_id, step));
    }
    wheel_any_slider_step.map(|step| (target.id, step))
}

impl FlyoutState<'_> {
    /// Pointer x → slider ratio using the same thumb inset and direction policy as the painter.
    fn slider_ratio(&self, x: i32, rect: RECT) -> f32 {
        let (sid, is_seek) = self
            .dragging_slider
            .map_or((None, false), |(id, _, seek)| (Some(id), seek));
        let is_inline_pill = sid.is_some_and(|id| {
            self.spec.blocks.iter().any(|b| {
                matches!(
                    b,
                    FlyoutBlock::InlineSlider { id: bid, .. }
                        | FlyoutBlock::BrightnessSlider { slider_id: bid, .. }
                        | FlyoutBlock::AudioSliderSection { slider_id: bid, .. }
                        if *bid == id
                )
            })
        });
        let policy = if is_seek {
            crate::direction::SliderDirectionPolicy::AlwaysLtr
        } else {
            crate::direction::SliderDirectionPolicy::LocaleInline
        };
        let width = (rect.right - rect.left).max(1) as f32;
        let inset = if is_seek {
            hover_radius_px(self.dpi)
        } else if is_inline_pill {
            // `InlineSlider` fills edge-to-edge across the pill width.
            0.0
        } else {
            PANEL_THUMB_RADIUS_DIPS * self.dpi
        };
        slider_ratio_at_with_policy((x - rect.left) as f32, width, inset, policy)
    }

    fn step_hover_animation(&mut self, now: Instant, snap: bool) {
        let ms = if !snap && FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed) {
            opentaskbar_design::tokens::MotionTokens::HOVER_MS
        } else {
            0
        };
        let elapsed_ms = now
            .saturating_duration_since(self.hover_frame)
            .as_secs_f32()
            * 1000.0;
        self.hover_frame = now;
        // Prune ids that are no longer slider targets (spec changed, row scrolled away).
        self.hover_t
            .retain(|id, _| self.targets.iter().any(|t| t.is_slider && t.id == *id));
        let dragging = self.dragging_slider;
        let mut changed = false;
        self.hover_anim = false;
        for (index, target) in self.targets.iter().enumerate() {
            let id = target.id;
            if !target.is_slider {
                continue;
            }
            let hot = self.hovered_id == Some(id) || dragging.is_some_and(|(sid, _, _)| sid == id);
            if (!hot && !self.hover_t.contains_key(&id))
                || self.targets[..index]
                    .iter()
                    .any(|t| t.is_slider && t.id == id)
            {
                continue;
            }
            let (redraw, pending) = advance_slider(&mut self.hover_t, id, hot, elapsed_ms, ms);
            changed |= redraw;
            self.hover_anim |= pending;
        }
        if changed {
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    /// Starts tracking a press on row `id` of drag group `group` at client `(x, y)`.
    pub(crate) fn begin_row_drag(&mut self, group: u32, id: u32, x: i32, y: i32) {
        let Some(from) = self
            .targets
            .iter()
            .filter(|target| target.drag_group == Some(group))
            .position(|target| target.id == id)
        else {
            return;
        };
        unsafe {
            SetCapture(self.hwnd);
        }
        self.row_drag = Some(RowDrag {
            group,
            id,
            from,
            press_x: x,
            press_y: y,
            to: None,
        });
    }

    /// Moves the keyboard-focused row of a drag group one place up or down and
    /// keeps the focus on it.
    pub(crate) fn move_focused_row(&mut self, up: bool) {
        let Some(target) = self
            .keyboard_index
            .and_then(|index| self.targets.get(index))
        else {
            return;
        };
        let (Some(group), id) = (target.drag_group, target.id) else {
            return;
        };
        // Target indices of the group's rows, in order.
        let rows = |targets: &[HitTarget]| -> Vec<usize> {
            (0..targets.len())
                .filter(|&index| targets[index].drag_group == Some(group))
                .collect()
        };
        let before = rows(&self.targets);
        let Some(from) = before
            .iter()
            .position(|&index| self.targets[index].id == id)
        else {
            return;
        };
        let to = if up {
            from.checked_sub(1)
        } else {
            Some(from + 1)
        };
        let Some(to) = to.filter(|&to| to < before.len()) else {
            return;
        };
        self.dispatch_live(LiveEvent::Reorder { group, from, to });
        if let Some(&index) = rows(&self.targets).get(to) {
            self.keyboard_index = Some(index);
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    /// Follows the pointer at client `(x, y)` once it has moved far enough to
    /// be a drag. List groups keep the y-based drop index; grid groups (rows
    /// sharing a `top`) resolve the drop cell under the pointer instead.
    pub(crate) fn move_row_drag(&mut self, x: i32, y: i32) {
        let threshold = (ROW_DRAG_THRESHOLD_DIPS * self.dpi).round() as i32;
        let rows_y = y + self.scroll_y;
        let Some(drag) = self.row_drag.as_mut() else {
            return;
        };
        if drag.to.is_none()
            && (x - drag.press_x).abs() < threshold
            && (y - drag.press_y).abs() < threshold
        {
            return;
        }
        let to = Some(reorder_drop_target(
            &self.targets,
            drag.group,
            drag.from,
            x,
            rows_y,
        ));
        if drag.to != to {
            drag.to = to;
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    pub(crate) fn screen_time_anim_active(&self) -> bool {
        self.screen_time_anim
            .as_ref()
            .is_some_and(|anim| anim.is_active())
    }

    fn arm_screen_time_timer(&mut self) {
        if self.closing || !self.screen_time_anim_active() {
            return;
        }
        self.screen_time_frame = Instant::now();
        if !self.animating
            && !self.hover_anim
            && self.height_anim.is_none()
            && unsafe { SetTimer(self.hwnd, TIMER_ANIM, flyout_anim_interval_ms(), None) } == 0
            && let Some(anim) = self.screen_time_anim.as_mut()
        {
            anim.snap_all();
        }
    }

    pub(crate) fn sync_screen_time_interaction(&mut self) {
        if self.closing {
            return;
        }
        let hovered = self.hovered_id;
        let pressed = self.pressed_id;
        let animate = decorative_motion_enabled();
        let Some(anim) = self.screen_time_anim.as_mut() else {
            return;
        };
        if anim.set_interaction(hovered, pressed, animate) {
            if anim.is_active() {
                self.arm_screen_time_timer();
            }
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    fn step_screen_time_animation(&mut self, now: Instant) {
        let dt = now
            .saturating_duration_since(self.screen_time_frame)
            .as_secs_f32();
        self.screen_time_frame = now;
        let Some(anim) = self.screen_time_anim.as_mut() else {
            return;
        };
        if anim.is_active() {
            let _ = anim.step(dt);
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    pub(crate) fn wireless_battery_anim_active(&self) -> bool {
        self.wireless_battery_anim
            .as_ref()
            .is_some_and(|anim| anim.is_active())
    }

    fn arm_wireless_battery_timer(&mut self) {
        if self.closing || !self.wireless_battery_anim_active() {
            return;
        }
        self.wireless_battery_frame = Instant::now();
        if !self.animating
            && !self.hover_anim
            && self.height_anim.is_none()
            && !self.screen_time_anim_active()
            && unsafe { SetTimer(self.hwnd, TIMER_ANIM, flyout_anim_interval_ms(), None) } == 0
            && let Some(anim) = self.wireless_battery_anim.as_mut()
        {
            anim.snap_all();
        }
    }

    pub(crate) fn sync_wireless_battery_interaction(&mut self) {
        if self.closing {
            return;
        }
        let hovered = self.hovered_id;
        let pressed = self.pressed_id;
        let focused = self
            .keyboard_index
            .and_then(|idx| self.targets.get(idx))
            .map(|t| t.id);
        let animate = decorative_motion_enabled();
        let next_chart_hover = self.hover_pt.and_then(|pt| {
            wireless_battery_chart_index_at(&self.spec, self.width_px, self.dpi, self.scroll_y, pt)
        });
        let hover_on_chart = hovered == Some(WIRELESS_BATTERY_CHART_ID);
        let Some(anim) = self.wireless_battery_anim.as_mut() else {
            return;
        };
        let mut changed = anim.set_interaction(hovered, pressed, focused, animate);
        if hover_on_chart || self.hover_pt.is_some() {
            changed |= anim.set_chart_hover_idx(next_chart_hover);
        }
        if changed {
            if anim.is_active() {
                self.arm_wireless_battery_timer();
            }
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    fn step_wireless_battery_animation(&mut self, now: Instant) {
        let dt = now
            .saturating_duration_since(self.wireless_battery_frame)
            .as_secs_f32();
        self.wireless_battery_frame = now;
        let Some(anim) = self.wireless_battery_anim.as_mut() else {
            return;
        };
        if anim.is_active() {
            let _ = anim.step(dt);
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    fn handle_wireless_battery_escape(&mut self) -> bool {
        let Some(FlyoutBlock::WirelessBatteryPanel(panel)) = self.spec.blocks.first() else {
            return false;
        };
        if !matches!(panel.view, WirelessFlyoutView::Detail(_)) {
            return false;
        }
        if let Some(anim) = self.wireless_battery_anim.as_mut()
            && anim.set_chart_hover_idx(None)
        {
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            return true;
        }
        if self.on_live.is_some() {
            self.dispatch_live(LiveEvent::Click(WIRELESS_BATTERY_BACK_ID));
            return true;
        }
        false
    }

    fn handle_wireless_battery_key(&mut self, key: u16) -> bool {
        let Some(FlyoutBlock::WirelessBatteryPanel(panel)) = self.spec.blocks.first() else {
            return false;
        };
        let focused_id = self
            .keyboard_index
            .and_then(|idx| self.targets.get(idx))
            .map(|t| t.id);

        match panel.view {
            WirelessFlyoutView::Detail(dev_idx) => {
                if key == VK_BACK && self.on_live.is_some() {
                    self.dispatch_live(LiveEvent::Click(WIRELESS_BATTERY_BACK_ID));
                    return true;
                }
                if let Some(id) = focused_id
                    && (WIRELESS_BATTERY_BUD_TAB_BASE..WIRELESS_BATTERY_BUD_TAB_BASE + 3)
                        .contains(&id)
                    && matches!(key, VK_LEFT | VK_RIGHT)
                {
                    let bud_count = panel
                        .devices
                        .get(dev_idx)
                        .and_then(|d| d.earbuds.as_ref())
                        .map_or(0, |parts| parts.len().min(3));
                    if bud_count > 1 {
                        let cur = (id - WIRELESS_BATTERY_BUD_TAB_BASE) as usize;
                        let next = if key == VK_LEFT {
                            cur.saturating_sub(1)
                        } else {
                            (cur + 1).min(bud_count - 1)
                        };
                        let next_id = WIRELESS_BATTERY_BUD_TAB_BASE + next as u32;
                        if let Some(idx) = self.targets.iter().position(|t| t.id == next_id) {
                            self.focus_target(Some(idx));
                        }
                        if next != cur && self.on_live.is_some() {
                            self.dispatch_live(LiveEvent::Click(next_id));
                        }
                        return true;
                    }
                }
                if matches!(key, VK_LEFT | VK_RIGHT | VK_HOME | VK_END)
                    && (focused_id == Some(WIRELESS_BATTERY_CHART_ID) || focused_id.is_none())
                {
                    if let Some(chart_idx) = self
                        .targets
                        .iter()
                        .position(|t| t.id == WIRELESS_BATTERY_CHART_ID)
                    {
                        self.focus_target(Some(chart_idx));
                    }
                    if let Some(anim) = self.wireless_battery_anim.as_mut() {
                        let cur = anim.chart_hover_idx.unwrap_or(24);
                        let next = match key {
                            VK_LEFT => cur.saturating_sub(1),
                            VK_RIGHT => (cur + 1).min(48),
                            VK_HOME => 0,
                            VK_END => 48,
                            _ => cur,
                        };
                        if anim.set_chart_hover_idx(Some(next)) {
                            unsafe {
                                InvalidateRect(self.hwnd, std::ptr::null(), 0);
                            }
                        }
                    }
                    return true;
                }
                false
            }
            WirelessFlyoutView::Grid => {
                if !matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
                    return false;
                }
                let count = panel.devices.len().min(32);
                if count == 0 {
                    return false;
                }
                let cur_card = focused_id.and_then(|id| {
                    if (WIRELESS_BATTERY_CARD_BASE..WIRELESS_BATTERY_CARD_BASE + count as u32)
                        .contains(&id)
                    {
                        Some((id - WIRELESS_BATTERY_CARD_BASE) as usize)
                    } else if (WIRELESS_BATTERY_HIDE_BASE
                        ..WIRELESS_BATTERY_HIDE_BASE + count as u32)
                        .contains(&id)
                    {
                        Some((id - WIRELESS_BATTERY_HIDE_BASE) as usize)
                    } else {
                        None
                    }
                });
                let next_card = match (cur_card, key) {
                    (None, _) => 0,
                    (Some(i), VK_LEFT) => i.saturating_sub(1),
                    (Some(i), VK_RIGHT) => (i + 1).min(count - 1),
                    (Some(i), VK_UP) => i.saturating_sub(2),
                    (Some(i), VK_DOWN) => (i + 2).min(count - 1),
                    _ => return false,
                };
                let target_id = WIRELESS_BATTERY_CARD_BASE + next_card as u32;
                if let Some(idx) = self.targets.iter().position(|t| t.id == target_id) {
                    self.focus_target(Some(idx));
                    return true;
                }
                false
            }
        }
    }

    fn handle_screen_time_key(&mut self, key: u16) -> bool {
        let Some(selected_day) = self.spec.blocks.iter().find_map(|block| match block {
            FlyoutBlock::ScreenTimePanel(panel) => Some(panel.selected_day.min(6)),
            _ => None,
        }) else {
            return false;
        };
        let dir = crate::direction::direction();
        let next_day = match key {
            VK_LEFT => {
                let delta = crate::direction::horizontal_step(dir, true);
                (selected_day as i32 + delta).clamp(0, 6) as usize
            }
            VK_RIGHT => {
                let delta = crate::direction::horizontal_step(dir, false);
                (selected_day as i32 + delta).clamp(0, 6) as usize
            }
            VK_HOME => 0,
            VK_END => 6,
            _ => return false,
        };
        let target_id = SCREEN_TIME_DAY_BASE + next_day as u32;
        if let Some(index) = self.targets.iter().position(|t| t.id == target_id) {
            self.focus_target(Some(index));
        }
        if next_day != selected_day && self.on_live.is_some() {
            self.dispatch_live(LiveEvent::Click(target_id));
        } else {
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
        true
    }

    /// Returns `true` when the Power Mode panel has an in-flight spring, stagger, or hover/press animation.
    pub(crate) fn power_mode_anim_active(&self) -> bool {
        power_mode_panel(&self.spec)
            .zip(self.power_mode_anim.as_ref())
            .is_some_and(|(panel, anim)| anim.is_active(panel))
    }

    /// Starts `TIMER_ANIM` when Power Mode panel motion becomes active while idle.
    pub(crate) fn ensure_power_mode_anim_timer(&mut self) {
        if self.closing || !self.power_mode_anim_active() {
            return;
        }
        if !self.animating
            && !self.hover_anim
            && self.height_anim.is_none()
            && unsafe { SetTimer(self.hwnd, TIMER_ANIM, flyout_anim_interval_ms(), None) } == 0
            && let (Some(panel), Some(anim)) =
                (power_mode_panel(&self.spec), self.power_mode_anim.as_mut())
        {
            anim.sync_spec(panel, false, Instant::now());
        }
    }

    /// Syncs pointer hover/press micro-interaction state into `power_mode_anim`.
    fn sync_power_mode_interaction(&mut self) {
        let Some(anim) = self.power_mode_anim.as_mut() else {
            return;
        };
        let now = Instant::now();
        let motion = power_mode_motion_enabled();
        if anim.sync_interaction(self.hovered_id, self.pressed_id, motion, now) {
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            self.ensure_power_mode_anim_timer();
        }
    }

    /// Keeps the animation timer running while hover intensities settle. The timer interval
    /// reuses the flyout animation cadence and is stopped once everything is at rest, so an
    /// idle flyout does not render continuously.
    pub(crate) fn sync_hover_animation(&mut self) {
        if self.closing || self.hover_anim {
            return;
        }
        let now = Instant::now();
        self.hover_frame = now;
        self.step_hover_animation(now, false);
        if self.hover_anim
            && !self.animating
            && unsafe { SetTimer(self.hwnd, TIMER_ANIM, flyout_anim_interval_ms(), None) } == 0
        {
            self.step_hover_animation(now, true);
        }
    }

    pub(crate) fn scroll_vertical_to(&mut self, target: i32) {
        if self.keyboard_navigation {
            self.hovered_id = None;
        }
        if !FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed) {
            self.scroll_y = target;
            self.scroll_pos_y = target as f32;
            self.scroll_target_y = target as f32;
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            return;
        }
        if !self.scroll_anim {
            self.scroll_pos_y = self.scroll_y as f32;
        }
        self.scroll_target_y = target as f32;
        self.arm_scroll_animation();
    }

    pub(crate) fn scroll_process_to(&mut self, target: i32) {
        if !FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed) {
            self.process_scroll_y = target;
            self.process_scroll_pos_y = target as f32;
            self.process_scroll_target_y = target as f32;
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            return;
        }
        if !self.scroll_anim {
            self.process_scroll_pos_y = self.process_scroll_y as f32;
        }
        self.process_scroll_target_y = target as f32;
        self.arm_scroll_animation();
    }

    pub(crate) fn scroll_strip_to(&mut self, target: i32, pt: POINT) {
        if !FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed) {
            self.strip_scroll_x = target;
            self.strip_scroll_pos_x = target as f32;
            self.strip_scroll_target_x = target as f32;
            if self.keyboard_navigation {
                self.hovered_id = self.hit_at(pt.x, pt.y).map(|t| t.id);
            }
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            return;
        }
        if !self.scroll_anim {
            self.strip_scroll_pos_x = self.strip_scroll_x as f32;
        }
        self.strip_scroll_target_x = target as f32;
        if self.keyboard_navigation {
            self.hovered_id = self.hit_at(pt.x, pt.y).map(|t| t.id);
        }
        self.arm_scroll_animation();
    }

    fn day_grid(&self) -> Option<calendar::DayGrid> {
        calendar::DayGrid::for_clock(&self.spec, self.content_top_px, self.width_px, self.dpi)
    }

    fn calendar_grid_at(&self, x: i32, y: i32) -> Option<calendar::DayGrid> {
        if y < self.content_top_px || y >= self.content_top_px + self.viewport_h_px {
            return None;
        }
        self.day_grid()
            .filter(|grid| grid.contains(x, y + self.scroll_at(y)))
    }

    fn scroll_calendar(&mut self, x: i32, y: i32, delta: i32) -> bool {
        if self.closing || self.on_live.is_none() {
            return false;
        }
        let Some(grid) = self.calendar_grid_at(x, y) else {
            return false;
        };
        self.calendar_scroll.wheel(grid.weeks, delta);
        self.settle_calendar();
        true
    }

    fn settle_calendar(&mut self) {
        if self.calendar_scroll.moving() {
            self.hovered_id = None;
            self.keyboard_index = None;
            if decorative_motion_enabled() {
                self.arm_scroll_animation();
            } else if self.step_calendar_scroll(None) {
                // SAFETY: invalidate the live flyout on its owner thread.
                unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
            }
        }
    }

    fn step_calendar_scroll(&mut self, dt: Option<f32>) -> bool {
        if !self.calendar_scroll.moving() {
            return false;
        }
        let Some(grid) = self.day_grid().filter(|_| !self.closing) else {
            self.calendar_scroll = calendar::CalendarScroll::default();
            return false;
        };
        let before = self.calendar_scroll.offset();
        let next = self.calendar_scroll.step(grid, dt);
        if next != grid.weeks {
            self.dispatch_live(LiveEvent::CalendarScroll(next));
        }
        if let Some((x, y)) = self.hover_pt {
            self.hovered_id = self.hit_at(x as i32, y as i32).map(|target| target.id);
        }
        before != self.calendar_scroll.offset() || next != grid.weeks
    }

    fn arm_scroll_animation(&mut self) {
        let now = Instant::now();
        if !self.scroll_anim {
            self.scroll_anim = true;
            self.scroll_frame = now.checked_sub(Duration::from_millis(8)).unwrap_or(now);
            self.step_scroll_animation(now);
            if self.scroll_anim
                && !self.animating
                && unsafe { SetTimer(self.hwnd, TIMER_ANIM, flyout_anim_interval_ms(), None) } == 0
            {
                self.scroll_y = self.scroll_target_y.round() as i32;
                self.scroll_pos_y = self.scroll_target_y;
                self.process_scroll_y = self.process_scroll_target_y.round() as i32;
                self.process_scroll_pos_y = self.process_scroll_target_y;
                self.strip_scroll_x = self.strip_scroll_target_x.round() as i32;
                self.strip_scroll_pos_x = self.strip_scroll_target_x;
                self.step_calendar_scroll(None);
                self.scroll_anim = false;
                unsafe {
                    InvalidateRect(self.hwnd, std::ptr::null(), 0);
                }
            }
        }
    }

    pub(crate) fn step_scroll_animation(&mut self, now: Instant) {
        let dt = now
            .saturating_duration_since(self.scroll_frame)
            .as_secs_f32()
            .max(0.001);
        self.scroll_frame = now;
        let (next_y, moving_y) =
            step_smooth_scroll(&mut self.scroll_pos_y, self.scroll_target_y, dt);
        let (next_py, moving_py) = step_smooth_scroll(
            &mut self.process_scroll_pos_y,
            self.process_scroll_target_y,
            dt,
        );
        let (next_sx, moving_sx) =
            step_smooth_scroll(&mut self.strip_scroll_pos_x, self.strip_scroll_target_x, dt);
        let changed = self.step_calendar_scroll(Some(dt))
            || next_y != self.scroll_y
            || next_py != self.process_scroll_y
            || next_sx != self.strip_scroll_x;
        self.scroll_y = next_y;
        self.process_scroll_y = next_py;
        self.strip_scroll_x = next_sx;
        self.scroll_anim = moving_y || moving_py || moving_sx || self.calendar_scroll.moving();
        if changed {
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    pub(crate) fn apply_live_spec(&mut self, next: FlyoutSpec) {
        self.tray_click.remap_rows(&self.spec, &next);
        if let Some((editing, _)) = &self.editing {
            for block in &next.blocks {
                let next_value = match block {
                    FlyoutBlock::TextInput { id, value, .. }
                    | FlyoutBlock::Gallery {
                        item: GalleryItem::Converter { id, value, .. },
                        ..
                    }
                    | FlyoutBlock::TextArea { id, value, .. }
                    | FlyoutBlock::NotePaperEditor { id, value, .. }
                    | FlyoutBlock::InlineAddRow {
                        input_id: id,
                        value,
                        ..
                    }
                    | FlyoutBlock::InlineNumberInput { id, value, .. }
                        if *id == *editing =>
                    {
                        Some(value)
                    }
                    _ => None,
                };
                if let Some(value) = next_value
                    && let Some(previous) =
                        self.spec.blocks.iter_mut().find_map(|block| match block {
                            FlyoutBlock::TextInput { id, value, .. }
                            | FlyoutBlock::Gallery {
                                item: GalleryItem::Converter { id, value, .. },
                                ..
                            }
                            | FlyoutBlock::TextArea { id, value, .. }
                            | FlyoutBlock::NotePaperEditor { id, value, .. }
                            | FlyoutBlock::InlineAddRow {
                                input_id: id,
                                value,
                                ..
                            }
                            | FlyoutBlock::InlineNumberInput { id, value, .. }
                                if id == editing =>
                            {
                                Some(value)
                            }
                            _ => None,
                        })
                    && previous != value
                {
                    previous.clone_from(value);
                }
            }
        }
        if self.spec == next {
            return;
        }
        if self.strip_viewport.is_some() {
            self.icon_bitmaps.clear();
        } else {
            self.icon_bitmaps.end_revision();
        }
        let focused = self
            .keyboard_index
            .and_then(|index| self.targets.get(index))
            .copied();
        let s = |v: f32| (v * self.dpi).round() as i32;
        let pad = s(flyout_pad_dips(&next));
        let margin = s(10.0);
        let work_w = (self.screen.right - self.screen.left - 2 * margin).max(1);
        let width_px = resolve_flyout_width_px(next.width_dips, work_w, self.dpi);
        let (ct, ch, targets) = layout_flyout(&next, width_px, self.dpi);
        let available_h = flyout_available_height(
            self.edge,
            self.use_anchor_position,
            &self.screen,
            self.anchor_y_px,
            margin,
            s(160.0),
        );
        let new_height_px = panel_height_px(&next, ct + ch + pad, self.dpi).min(available_h);
        let keyboard_index = if self.tag == "tray" {
            tray_focus_after_update(&self.spec, &next, focused.map(|target| target.id), &targets)
        } else {
            focused.and_then(|old| matching_target_index(&targets, old))
        };
        let next_screen_time = next.blocks.iter().find_map(|block| match block {
            FlyoutBlock::ScreenTimePanel(panel) => Some(panel.as_ref()),
            _ => None,
        });
        if let Some(next_panel) = next_screen_time {
            let prev_panel = self.spec.blocks.iter().find_map(|block| match block {
                FlyoutBlock::ScreenTimePanel(panel) => Some(panel.as_ref()),
                _ => None,
            });
            let animate = decorative_motion_enabled();
            if let Some(anim) = self.screen_time_anim.as_mut() {
                anim.sync_spec(prev_panel, next_panel, animate);
            } else {
                self.screen_time_anim = Some(Box::new(ScreenTimeMotion::open(next_panel, animate)));
            }
        } else {
            self.screen_time_anim = None;
        }
        let next_wireless = next.blocks.iter().find_map(|block| match block {
            FlyoutBlock::WirelessBatteryPanel(panel) => Some(panel.as_ref()),
            _ => None,
        });
        let wb_view_switched = if let Some(next_panel) = next_wireless {
            let prev_view = self.spec.blocks.iter().find_map(|block| match block {
                FlyoutBlock::WirelessBatteryPanel(panel) => Some(panel.view),
                _ => None,
            });
            let animate = decorative_motion_enabled();
            if let Some(anim) = self.wireless_battery_anim.as_mut() {
                anim.sync_spec(next_panel, animate);
            } else {
                self.wireless_battery_anim =
                    Some(Box::new(WirelessBatteryMotion::open(next_panel, animate)));
            }
            prev_view.is_some_and(|pv| pv != next_panel.view)
        } else {
            self.wireless_battery_anim = None;
            false
        };
        self.spec = next;
        self.content_top_px = ct;
        self.content_h_px = ch;
        self.viewport_h_px = (new_height_px - ct - pad).max(1);
        let (strip_vp, strip_w) = image_strip_bounds(&self.spec, width_px, self.dpi)
            .map_or((None, 0), |(vp, w)| (Some(vp), w));
        self.strip_viewport = strip_vp;
        self.strip_content_w_px = strip_w;
        self.process_bounds = process_table_bounds(&self.spec, width_px, self.dpi);
        let max_ps = self.max_process_scroll();
        self.process_scroll_y = self.process_scroll_y.clamp(0, max_ps);
        self.process_scroll_pos_y = self.process_scroll_pos_y.clamp(0.0, max_ps as f32);
        self.process_scroll_target_y = self.process_scroll_target_y.clamp(0.0, max_ps as f32);
        self.targets = targets;
        self.keyboard_index = keyboard_index;
        if let Some(panel) = power_mode_panel(&self.spec) {
            let now = Instant::now();
            let motion = power_mode_motion_enabled();
            if let Some(anim) = self.power_mode_anim.as_mut() {
                anim.sync_spec(panel, motion, now);
            } else {
                self.power_mode_anim = Some(PowerModeAnimState::new(panel, motion, now));
            }
            self.ensure_power_mode_anim_timer();
        } else {
            self.power_mode_anim = None;
        }
        if width_px != self.width_px || new_height_px != self.height_px {
            let can_animate_height = width_px == self.width_px
                && new_height_px != self.height_px
                && !self.closing
                && FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed);
            if can_animate_height {
                let transition =
                    HeightTransition::new(self.height_px, new_height_px, Instant::now());
                let timer_ok = self.animating
                    || self.hover_anim
                    || self.height_anim.is_some()
                    || unsafe { SetTimer(self.hwnd, TIMER_ANIM, flyout_anim_interval_ms(), None) }
                        != 0;
                if timer_ok {
                    self.height_anim = Some(transition);
                    self.viewport_h_px = (self.height_px - ct - pad).max(1);
                } else {
                    self.height_anim = None;
                    self.apply_window_size(width_px, new_height_px, margin);
                }
            } else {
                self.height_anim = None;
                self.apply_window_size(width_px, new_height_px, margin);
            }
        } else {
            self.height_anim = None;
        }
        let max_s = self.max_scroll();
        self.scroll_y = self.scroll_y.clamp(0, max_s);
        self.scroll_pos_y = self.scroll_pos_y.clamp(0.0, max_s as f32);
        self.scroll_target_y = self.scroll_target_y.clamp(0.0, max_s as f32);
        let max_sx = self.max_strip_scroll_x();
        self.strip_scroll_x = self.strip_scroll_x.clamp(0, max_sx);
        self.strip_scroll_pos_x = self.strip_scroll_pos_x.clamp(0.0, max_sx as f32);
        self.strip_scroll_target_x = self.strip_scroll_target_x.clamp(0.0, max_sx as f32);
        if accessible::mirrors_targets(&self.tag, &self.spec) {
            // Elements must match the new targets before focus is announced.
            self.accessible
                .sync(self.hwnd, &self.spec, &self.targets, self.scroll_y);
        }
        if self.tick_enabled {
            // A running stopwatch switches the live cadence to 100 ms so its
            // centiseconds stay live; an idle or paused one disarms the timer
            // entirely (0-FPS idle) and Start/Resume re-arms it immediately.
            let interval = live_tick_ms_for_spec(&self.spec);
            if interval != self.live_tick_ms {
                self.live_tick_ms = interval;
                unsafe {
                    if let Some(interval) = interval {
                        SetTimer(self.hwnd, TIMER_LIVE, live_tick_delay_now(interval), None);
                    } else {
                        KillTimer(self.hwnd, TIMER_LIVE);
                    }
                }
            }
        }
        if self.screen_time_anim_active() {
            self.arm_screen_time_timer();
        }
        if self.wireless_battery_anim_active() {
            self.arm_wireless_battery_timer();
        }
        if wb_view_switched {
            self.scroll_y = 0;
            self.scroll_pos_y = 0.0;
            self.scroll_target_y = 0.0;
        }
        unsafe {
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
        }
    }

    pub(crate) fn dispatch_live(&mut self, event: LiveEvent) -> bool {
        if matches!(event, LiveEvent::Click(1..=6))
            && let Some(grid) = self.day_grid()
        {
            // Today, month arrows and drill-up supersede any pending wheel input.
            let offset = self.calendar_scroll.offset();
            self.calendar_scroll = calendar::CalendarScroll::default();
            if offset != 0 {
                let nearest = grid.weeks.nearest(offset, grid.row_h);
                if nearest.month() != grid.weeks.month() && !matches!(event, LiveEvent::Click(6)) {
                    self.dispatch_live(LiveEvent::CalendarScroll(nearest));
                }
                // SAFETY: Today can return an identical spec while a row is still sliding.
                unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
            }
        }
        let is_tick = matches!(event, LiveEvent::Update);
        let is_closing = matches!(event, LiveEvent::Closing);
        let outcome = if let Some(cb) = self.on_live.as_deref_mut() {
            cb(event)
        } else {
            return false;
        };
        if is_closing {
            // A closing flush must never re-apply or reopen content.
            return true;
        }
        if matches!(outcome, LiveOutcome::KeepOpen) {
            return true;
        }
        // A tick rebuilds `live_spec("clock")` with the current month; resolving
        // the outcome preserves the month the user navigated to.
        let animate_close = !matches!(outcome, LiveOutcome::CloseImmediately);
        match resolve_live_outcome(&self.spec, outcome, is_tick) {
            Some(spec) => self.apply_live_spec(spec),
            None => self.begin_close_with_animation(animate_close),
        }
        true
    }

    /// WM_TIMER live tick. Uses the exact same `dispatch_live` path as clicks,
    /// so a widget's `live_spec()` replaces the content in place (or closes the
    /// flyout when its callback decides the timer has expired).
    pub(crate) fn dispatch_live_tick(&mut self) {
        if self.tick_enabled && live_tick_allowed(self.closing, self.on_live.is_some()) {
            // Freeze live chart updates while the pointer is actively inspecting
            // a historical sample on an InteractiveAreaPlot.
            if self.hover_pt.is_some_and(|pt| {
                point_in_interactive_plot(&self.spec, self.width_px, self.dpi, self.scroll_y, pt)
            }) {
                return;
            }
            if matches!(
                self.spec.atmosphere,
                Some(crate::atmosphere::SurfaceAtmosphere::Battery { flowing: true, .. })
            ) {
                // Flow is a function of elapsed time. Only resample the power state once a second.
                unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
                if self.last_battery_sample.elapsed() < Duration::from_secs(1) {
                    return;
                }
                self.last_battery_sample = Instant::now();
            }
            if matches!(
                self.spec.atmosphere,
                Some(crate::atmosphere::SurfaceAtmosphere::Weather(
                    opentaskbar_widgets::telemetry::WeatherKind::Rain
                        | opentaskbar_widgets::telemetry::WeatherKind::Snow
                        | opentaskbar_widgets::telemetry::WeatherKind::Storm,
                    _
                ))
            ) {
                if decorative_motion_enabled() {
                    unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
                }
                return;
            }
            self.dispatch_live(LiveEvent::Update);
        }
    }

    /// Focus a C2 `TextInput` in place; the buffer starts from the block's current value.
    pub(crate) fn begin_editing(&mut self, id: u32) {
        if self.spec.blocks.iter().any(|block| {
            matches!(
                block,
                FlyoutBlock::InlineNumberInput { id: bid, disabled: true, .. } if *bid == id
            )
        }) {
            return;
        }
        let initial = self.spec.blocks.iter().find_map(|block| match block {
            FlyoutBlock::TextInput { id: bid, value, .. }
            | FlyoutBlock::Gallery {
                item: GalleryItem::Converter { id: bid, value, .. },
                ..
            } if *bid == id => Some(value.clone()),
            FlyoutBlock::TextArea { id: bid, value, .. } if *bid == id => Some(value.clone()),
            FlyoutBlock::NotePaperEditor { id: bid, value, .. } if *bid == id => {
                Some(value.clone())
            }
            FlyoutBlock::InlineAddRow {
                input_id: bid,
                value,
                ..
            } if *bid == id => Some(value.clone()),
            FlyoutBlock::InlineNumberInput { id: bid, value, .. } if *bid == id => {
                Some(value.clone())
            }
            _ => None,
        });
        if let Some(value) = initial {
            self.editing = Some((id, value));
            unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
        }
    }

    /// Cancel editing without emitting an event.
    pub(crate) fn cancel_editing(&mut self) {
        if self.editing.take().is_some() {
            unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
        }
    }

    /// Enter a printable character into the active C2 `TextInput` editor.
    pub(crate) fn editing_char(&mut self, ch: char) {
        let Some(id) = self.editing.as_ref().map(|(id, _)| *id) else {
            return;
        };
        let is_number = self.spec.blocks.iter().any(|block| {
            matches!(
                block,
                FlyoutBlock::InlineNumberInput { id: bid, .. } if *bid == id
            )
        });
        let is_add_row = self.spec.blocks.iter().any(|block| {
            matches!(
                block,
                FlyoutBlock::InlineAddRow { input_id: bid, .. } if *bid == id
            )
        });
        let numeric = self.spec.blocks.iter().any(|block| {
            matches!(
                block,
                FlyoutBlock::TextInput { id: bid, numeric: true, .. }
                    | FlyoutBlock::Gallery {
                        item: GalleryItem::Converter { id: bid, .. },
                        ..
                    } if *bid == id
            )
        });
        let max_chars = if is_number {
            6
        } else if is_add_row {
            400
        } else {
            self.spec
                .blocks
                .iter()
                .find_map(|block| match block {
                    FlyoutBlock::TextArea {
                        id: bid, max_chars, ..
                    }
                    | FlyoutBlock::NotePaperEditor {
                        id: bid, max_chars, ..
                    } if *bid == id => Some(*max_chars),
                    _ => None,
                })
                .unwrap_or(MAX_TEXT_CHARS)
        };
        let changed = self.editing.as_mut().is_some_and(|(_, buf)| {
            if is_number {
                if let Some(digit) = crate::text_input::normalize_decimal_digit(ch)
                    && crate::text_input::grapheme_count(buf) < 6
                {
                    buf.push(digit);
                    true
                } else {
                    false
                }
            } else {
                push_char(buf, ch, numeric, max_chars)
            }
        });
        if changed {
            unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
            self.notify_editable_change();
        }
    }

    pub(crate) fn editing_newline(&mut self) {
        let Some(id) = self.editing.as_ref().map(|(id, _)| *id) else {
            return;
        };
        let max_chars = self.spec.blocks.iter().find_map(|block| match block {
            FlyoutBlock::TextArea {
                id: bid, max_chars, ..
            }
            | FlyoutBlock::NotePaperEditor {
                id: bid, max_chars, ..
            } if *bid == id => Some(*max_chars),
            _ => None,
        });
        if let Some(max_chars) = max_chars
            && let Some((_, buffer)) = self.editing.as_mut()
            && buffer.chars().count() < max_chars
        {
            buffer.push('\n');
            unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
            self.notify_editable_change();
        }
    }

    fn notify_editable_change(&mut self) {
        let Some((id, text)) = self.editing.as_ref() else {
            return;
        };
        let emits_change = self.spec.blocks.iter().any(|block| match block {
            FlyoutBlock::TextArea { id: area_id, .. }
            | FlyoutBlock::NotePaperEditor { id: area_id, .. }
            | FlyoutBlock::InlineNumberInput { id: area_id, .. } => area_id == id,
            FlyoutBlock::InlineAddRow { input_id, .. } => input_id == id,
            FlyoutBlock::Gallery {
                item: GalleryItem::Converter { id: input_id, .. },
                ..
            } => input_id == id,
            _ => false,
        });
        if !emits_change {
            return;
        }
        let id = *id;
        let text = text.clone();
        self.dispatch_live(LiveEvent::TextChange { id, text });
    }

    fn editing_is_multiline(&self) -> bool {
        let Some(id) = self.editing.as_ref().map(|(id, _)| *id) else {
            return false;
        };
        self.spec.blocks.iter().any(|block| {
            matches!(
                block,
                FlyoutBlock::TextArea { id: bid, .. }
                    | FlyoutBlock::NotePaperEditor { id: bid, .. }
                    if *bid == id
            )
        })
    }

    /// Backspace in the active C2 `TextInput` editor (grapheme-aware, UF-017).
    pub(crate) fn editing_backspace(&mut self) {
        if let Some((_, buf)) = self.editing.as_mut()
            && !buf.is_empty()
        {
            let cut = crate::text_input::prev_grapheme_boundary(buf, buf.len());
            buf.truncate(cut);
            unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
            self.notify_editable_change();
        }
    }

    /// Delete the whole buffer, matching the GPUI `apply_keystroke("delete")` path.
    pub(crate) fn editing_delete(&mut self) {
        if let Some((_, buf)) = self.editing.as_mut()
            && !buf.is_empty()
        {
            buf.clear();
            unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
            self.notify_editable_change();
        }
    }

    /// Commit the active C2 `TextInput` as `LiveEvent::TextCommit` (clamped for numeric fields).
    pub(crate) fn commit_editing(&mut self) {
        let Some((id, mut buf)) = self.editing.take() else {
            return;
        };
        let bounds = self.spec.blocks.iter().find_map(|block| match block {
            FlyoutBlock::TextInput {
                id: bid,
                numeric,
                min,
                max,
                ..
            } if *bid == id => Some((*numeric, *min, *max)),
            _ => None,
        });
        if let Some((true, min, max)) = bounds {
            normalize_numeric(&mut buf, min, max);
        }
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
        let handled = self.dispatch_live(LiveEvent::TextCommit { id, text: buf });
        if !handled {
            self.selected = Some(FlyoutAction::Primary(id));
            self.begin_close();
        }
    }

    pub(crate) fn begin_close(&mut self) {
        self.begin_close_with_animation(true);
    }

    fn begin_close_with_animation(&mut self, animate: bool) {
        if self.closing {
            return;
        }
        // Commit the hovered slider's intensity so the close animation paints it
        // at rest instead of frozen mid-transition (the hover loop reuses TIMER_ANIM,
        // which a close keeps alive and the producer below clears for that reason).
        self.hover_anim = false;
        self.hover_t.clear();
        self.pressed_id = None;
        if let Some(anim) = self.screen_time_anim.as_mut() {
            anim.snap_all();
        }
        if let Some(anim) = self.wireless_battery_anim.as_mut() {
            anim.snap_all();
        }
        self.height_anim = None;
        self.close_from = self.opacity;
        self.closing = true;
        // Last chance for a live handler to flush pending state (an unsaved
        // note draft) before the timers and the callback are torn down.
        self.dispatch_live(LiveEvent::Closing);
        self.cancel_tray_click();
        self.sync_dismiss_timer();
        unsafe {
            KillTimer(self.hwnd, TIMER_LIVE);
        }
        if let Some(ref handle) = self.live_update {
            handle.detach();
        }
        // Arm reopen suppression immediately when dismissal starts so a fast
        // click releasing during `CLOSE_ANIM_MS` cannot reopen the flyout.
        if self.selected.is_none() && !self.recorded_close {
            record_closed(&self.tag);
            self.recorded_close = true;
        }
        if !animate
            || self.close_from <= 0.0
            || self.slide_px == 0
            || !FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed)
        {
            unsafe {
                KillTimer(self.hwnd, TIMER_ANIM);
            }
            self.done.store(true, Ordering::Release);
            return;
        }
        self.animating = true;
        self.anim_start = Instant::now();
        // The hover loop is folded into this timer, so any hover value still
        // settling would otherwise never reach its resting intensity.
        self.hover_anim = false;
        self.hover_t.clear();
        unsafe {
            if SetTimer(self.hwnd, TIMER_ANIM, flyout_anim_interval_ms(), None) == 0 {
                self.animating = false;
                self.done.store(true, Ordering::Release);
            }
        }
    }

    pub(crate) fn sync_dismiss_timer(&self) {
        unsafe {
            if !self.closing
                && !self.stays_open
                && !self.suppress_blur
                && self.dragging_slider.is_none()
            {
                SetTimer(self.hwnd, TIMER_DISMISS, DISMISS_POLL_MS, None);
            } else {
                KillTimer(self.hwnd, TIMER_DISMISS);
            }
        }
    }
    pub(crate) fn apply_alpha(&mut self, alpha: f32) {
        if !alpha.is_finite() {
            return;
        }
        let alpha = alpha.clamp(0.0, 1.0);
        self.opacity = alpha;
        if let Some(glass) = &mut self.spatial_glass {
            glass.set_opacity(alpha);
        }
        if let Some(fg) = &mut self.dcomp_fg {
            fg.set_opacity(alpha);
        } else {
            unsafe {
                SetLayeredWindowAttributes(self.hwnd, 0, (255.0 * alpha).round() as u8, LWA_ALPHA);
            }
        }
    }
    fn apply_window_size(&mut self, width_px: i32, height_px: i32, margin: i32) {
        let prev_h = self.height_px;
        let (nx, ny) = flyout_origin_for_height(
            self.edge,
            self.use_anchor_position,
            &self.screen,
            self.anchor_x_px,
            self.anchor_y_px,
            width_px,
            height_px,
            self.x_px,
            self.target_y_px,
            prev_h,
            margin,
        );
        self.width_px = width_px;
        self.height_px = height_px;
        self.x_px = nx;
        self.target_y_px = ny;
        let pad = (FLYOUT_PAD_DIPS * self.dpi).round() as i32;
        self.viewport_h_px = (height_px - self.content_top_px - pad).max(1);
        self.scroll_y = self.scroll_y.clamp(0, self.max_scroll());
        let (dx, dy) = if self.animating && !self.closing && self.slide_px != 0 {
            let elapsed = self.anim_start.elapsed().as_secs_f32() * 1000.0;
            let (_, dx, dy) = flyout_open_motion_frame(self.edge, elapsed, self.slide_px, true);
            (dx, dy)
        } else {
            (0, 0)
        };
        unsafe {
            SetWindowPos(
                self.hwnd,
                std::ptr::null_mut(),
                self.x_px + dx,
                self.target_y_px + dy,
                width_px,
                height_px,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS,
            );
        }
        super::render::apply_win10_round_region(self.hwnd, width_px, height_px, self.dpi);
        if let Some(ref mut glass) = self.spatial_glass {
            // During a height animation the capsule is resized every frame; rebuild
            // the glass surfaces only on the final frame (the dock does the same).
            glass.sync_rect_quantized(
                0.0,
                0.0,
                width_px as f32,
                height_px as f32,
                (14.0 * self.dpi).round(),
                self.dpi,
                0.0,
                0.0,
                self.height_anim.is_some(),
            );
        }
    }

    pub(crate) fn step_height_animation(&mut self) {
        let Some(anim) = self.height_anim else {
            return;
        };
        let (next_h, finished) = anim.sample_at(Instant::now());
        if finished {
            self.height_anim = None;
        }
        if next_h != self.height_px {
            let margin = (10.0 * self.dpi).round() as i32;
            self.apply_window_size(self.width_px, next_h, margin);
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
                let _ = UpdateWindow(self.hwnd);
            }
        } else if finished {
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    pub(crate) fn step_animation(&mut self) {
        if !self.animating {
            return;
        }
        let animate = FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed);
        let (alpha, dx, dy, finished) = if self.closing {
            let t = if animate {
                (self.anim_start.elapsed().as_secs_f32() * 1000.0 / CLOSE_ANIM_MS).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let alpha = self.close_from * (1.0 - t * t);
            let (dx, dy) = slide_offset(
                self.edge,
                ((1.0 - alpha) * self.slide_px as f32).round() as i32,
            );
            (alpha, dx, dy, t >= 1.0)
        } else {
            let elapsed_ms = self.anim_start.elapsed().as_secs_f32() * 1000.0;
            let (alpha, dx, dy) =
                flyout_open_motion_frame(self.edge, elapsed_ms, self.slide_px, animate);
            (alpha, dx, dy, !animate || elapsed_ms >= OPEN_ANIM_MS)
        };
        self.apply_alpha(alpha);
        unsafe {
            SetWindowPos(
                self.hwnd,
                std::ptr::null_mut(),
                self.x_px + dx,
                self.target_y_px + dy,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if finished {
            self.animating = false;
            if self.closing {
                self.done.store(true, Ordering::Release);
            }
        }
    }

    pub(crate) fn fixed_clipboard_height(&self) -> i32 {
        let rows = clipboard_text_height(&self.spec, self.dpi);
        let fixed = self.content_h_px - rows;
        if rows > 0 && self.viewport_h_px - fixed >= (42.0 * self.dpi).round() as i32 {
            fixed
        } else {
            0
        }
    }

    fn scroll_at(&self, y: i32) -> i32 {
        if y < self.content_top_px + self.fixed_clipboard_height() {
            0
        } else {
            self.scroll_y
        }
    }

    pub(crate) fn max_scroll(&self) -> i32 {
        (self.content_h_px - self.viewport_h_px).max(0)
    }

    pub(crate) fn max_strip_scroll_x(&self) -> i32 {
        self.strip_viewport.map_or(0, |vp| {
            (self.strip_content_w_px - (vp.right - vp.left)).max(0)
        })
    }

    pub(crate) fn max_process_scroll(&self) -> i32 {
        self.process_bounds
            .map_or(0, |bounds| bounds.max_scroll_px())
    }

    pub(crate) fn hit_at(&self, x: i32, y: i32) -> Option<HitTarget> {
        if self.calendar_scroll.offset() != 0
            && let Some(grid) = self.calendar_grid_at(x, y)
        {
            return grid.hit(x, y + self.scroll_at(y), self.calendar_scroll.offset());
        }
        if let Some(anim) = &self.power_mode_anim
            && y >= self.content_top_px
            && y < self.content_top_px + self.viewport_h_px
            && let Some(panel) = power_mode_panel(&self.spec)
            && !panel.plans.is_empty()
        {
            let stride = super::power_mode::row_stride_px(self.dpi);
            let cy = y + self.scroll_at(y);
            for target in &self.targets {
                if let Some(pos) = anim.positions.get(&(target.id & !POWER_PIN_BIT)) {
                    let mut hit = *target;
                    let offset = ((pos.value - pos.target) * stride).round() as i32;
                    hit.rect.top += offset;
                    hit.rect.bottom += offset;
                    if pt_in_rect(&hit.rect, x, cy) {
                        return Some(hit);
                    }
                }
            }
        }
        resolve_hit_target(
            &self.targets,
            self.strip_viewport,
            self.content_top_px,
            self.viewport_h_px,
            self.scroll_at(y),
            self.strip_scroll_x,
            (x, y),
        )
        .filter(|t| {
            !self
                .power_mode_anim
                .as_ref()
                .is_some_and(|a| a.positions.contains_key(&(t.id & !POWER_PIN_BIT)))
        })
    }

    fn tray_primary_hit(&self, x: i32, y: i32) -> Option<u32> {
        let hit = self.hit_at(x, y)?;
        (self.tag == "tray"
            && self.on_live.is_some()
            && self.spec.blocks.iter().any(|block| match block {
                FlyoutBlock::TrayIconGrid(cells) => cells.iter().any(|c| c.id == hit.id),
                _ => false,
            }))
        .then_some(hit.id)
    }

    fn cancel_tray_click(&mut self) {
        self.tray_click = TrayClickState::default();
    }

    /// Keep the flyout above the Dock after Explorer forwarding or a Dock
    /// activation raised its owner window. This runs on the flyout thread.
    pub(crate) fn restore_tray_layer(&self, reorder: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, HWND_TOP, SWP_NOMOVE, SWP_NOOWNERZORDER,
        };
        if self.tag != "tray"
            || self.closing
            || self
                .live_update
                .as_ref()
                .is_some_and(LiveUpdateHandle::forwarding_native_tray)
        {
            return;
        }
        // SAFETY: self.hwnd is this flyout's live window on the owning thread.
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            let topmost = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            if !topmost {
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
            }
            if (!topmost || reorder) && !external_context_menu_active() {
                SetWindowPos(self.hwnd, HWND_TOP, 0, 0, 0, 0, flags);
            }
        }
    }

    fn dismiss_on_blur(&self) -> bool {
        // Explorer's notification overflow remains open when a tray icon
        // activates an app and transfers focus. Outside clicks dismiss it.
        self.tag != "tray"
            && !self.suppress_blur
            && !self.stays_open
            && !external_context_menu_active()
    }

    pub(crate) fn handle_tray_mouse_up(&mut self, x: i32, y: i32) -> bool {
        if self.closing || self.tag != "tray" {
            return false;
        }
        let target = self.hit_at(x, y).map(|target| target.id);
        if !self.tray_click.accepts_release(target) {
            let _ = self.tray_click.release(None);
            return true;
        }
        let hit = self.tray_primary_hit(x, y);
        let Some(event) = self.tray_click.release(hit) else {
            return false;
        };
        self.dispatch_live(event);
        true
    }

    /// Runs the primary action of target `id` exactly like a pointer release:
    /// live flyouts dispatch `LiveEvent::Click`, static ones select and close.
    fn invoke_primary_target(&mut self, id: u32) {
        // A pointer press commits an active editor before activating a
        // non-text target; an AT invocation must do the same so a typed
        // rename is not lost.
        let is_text = self
            .targets
            .iter()
            .any(|target| target.id == id && target.is_text);
        if !is_text && self.editing.is_some() {
            self.commit_editing();
        }
        if self.on_live.is_some() {
            self.dispatch_live(LiveEvent::Click(id));
            if self.spec.blocks.iter().any(
                |block| matches!(block, FlyoutBlock::TextInput { id: field_id, .. } if *field_id == id),
            ) {
                self.begin_editing(id);
            }
        } else {
            self.selected = Some(FlyoutAction::Primary(id));
            self.begin_close();
        }
    }

    // -----------------------------------------------------------------------
    // Pointer handlers shared by the mouse arms below and `handle_touch`.
    // Coordinates are client pixels (the units the mouse messages carry).
    // -----------------------------------------------------------------------

    pub(crate) fn handle_lbutton_down(&mut self, x: i32, y: i32) {
        if self.closing {
            return;
        }
        if self.tag == "tray" {
            self.tray_ui.pointer_used();
            let target = self.hit_at(x, y).map(|target| target.id);
            self.tray_click.arm(target);
        }
        if let Some(target) = self.hit_at(x, y) {
            self.pressed_id = Some(target.id);
            self.sync_screen_time_interaction();
            self.sync_power_mode_interaction();
            self.sync_wireless_battery_interaction();
            if target.is_text {
                // C2 TextInput: clicking the field starts in-place editing.
                if self.editing.as_ref().is_none_or(|(id, _)| *id != target.id) {
                    self.commit_editing();
                }
                self.begin_editing(target.id);
            } else if (target.is_slider || target.is_seek) && self.on_live.is_some() {
                // SAFETY: the flyout HWND belongs to this thread.
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.dragging_slider = Some((target.id, target.rect, target.is_seek));
                self.sync_dismiss_timer();
                self.sync_hover_animation();
                let ratio = self.slider_ratio(x, target.rect);
                self.last_slider_dispatch =
                    Some((target.id, slider_quantized_step(ratio), Instant::now()));
                let event = if target.is_seek {
                    LiveEvent::SeekStart {
                        id: target.id,
                        ratio,
                    }
                } else {
                    LiveEvent::Slider {
                        id: target.id,
                        ratio,
                    }
                };
                self.dispatch_live(event);
            } else if let Some(group) = target.drag_group
                && self.on_live.is_some()
            {
                if self.editing.is_some() {
                    self.commit_editing();
                }
                self.begin_row_drag(group, target.id, x, y);
            } else if self.editing.is_some() {
                self.commit_editing();
            }
        } else if self.editing.is_some() {
            self.pressed_id = None;
            self.sync_screen_time_interaction();
            self.sync_power_mode_interaction();
            self.sync_wireless_battery_interaction();
            self.commit_editing();
        } else if self.pressed_id.take().is_some() {
            self.sync_screen_time_interaction();
            self.sync_power_mode_interaction();
            self.sync_wireless_battery_interaction();
        }
    }

    pub(crate) fn handle_mouse_move(&mut self, x: i32, y: i32) {
        if !self.tracking {
            self.tracking = true;
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: TrackMouseEvent on this thread's flyout HWND.
            unsafe {
                TrackMouseEvent(&mut tme);
            }
        }
        if let Some(ref mut glass) = self.spatial_glass {
            glass.set_pointer(x as f32, y as f32);
        }
        if self.row_drag.is_some() {
            self.move_row_drag(x, y);
            return;
        }
        if let Some((sid, rect, seek)) = self.dragging_slider {
            let ratio = self.slider_ratio(x, rect);
            let now = Instant::now();
            if should_dispatch_slider_drag(self.last_slider_dispatch, sid, ratio, seek, now) {
                self.last_slider_dispatch = Some((sid, slider_quantized_step(ratio), now));
                let event = if seek {
                    LiveEvent::Seek { id: sid, ratio }
                } else {
                    LiveEvent::Slider { id: sid, ratio }
                };
                self.dispatch_live(event);
            }
            return;
        }
        if self.tag == "tray" {
            let mut at = POINT::default();
            // SAFETY: `at` is a valid out parameter for the system cursor API.
            if unsafe { GetCursorPos(&mut at) } != 0 && self.tray_ui.pointer_moved((at.x, at.y)) {
                // SAFETY: invalidating this thread's flyout HWND.
                unsafe {
                    InvalidateRect(self.hwnd, std::ptr::null(), 0);
                }
            }
        }
        let next_pt = Some((x as f32, y as f32));
        let pt_changed = self.hover_pt != next_pt;
        self.hover_pt = next_pt;
        let hit = self.hit_at(x, y);
        let next_id = hit.map(|target| target.id);
        let changed = next_id != self.hovered_id;
        self.hovered_id = next_id;
        if changed || (pt_changed && self.uses_pointer_position()) {
            // SAFETY: invalidating this thread's flyout HWND.
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
        if changed {
            self.sync_screen_time_interaction();
            self.sync_power_mode_interaction();
        }
        if changed || (pt_changed && self.wireless_battery_anim.is_some()) {
            self.sync_wireless_battery_interaction();
        }
        if (changed && !self.hover_t.is_empty())
            || hit.is_some_and(|t| t.is_slider && self.hover_t.get(&t.id) != Some(&1.0))
        {
            self.sync_hover_animation();
        }
    }

    fn uses_pointer_position(&self) -> bool {
        self.spec.blocks.iter().any(|b| {
            matches!(
                b,
                FlyoutBlock::HistoryChart { .. }
                    | FlyoutBlock::InteractiveAreaPlot { .. }
                    | FlyoutBlock::ProcessTable { .. }
                    | FlyoutBlock::BarChart { .. }
                    | FlyoutBlock::TrafficSplit { .. }
            ) || matches!(
                b,
                FlyoutBlock::WirelessBatteryPanel(panel)
                    if matches!(panel.view, WirelessFlyoutView::Detail(_))
            )
        })
    }

    pub(crate) fn handle_lbutton_up(&mut self, x: i32, y: i32) {
        let pressed = self.pressed_id.take();
        if pressed.is_some() {
            self.sync_power_mode_interaction();
            self.sync_screen_time_interaction();
            self.sync_wireless_battery_interaction();
        }
        if let Some(drag) = self.row_drag.take() {
            // SAFETY: ReleaseCapture + InvalidateRect on this thread's HWND.
            unsafe {
                let _ = ReleaseCapture();
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            let event = match drag.to {
                None => Some(LiveEvent::Click(drag.id)),
                Some(to) if to != drag.from => Some(LiveEvent::Reorder {
                    group: drag.group,
                    from: drag.from,
                    to,
                }),
                Some(_) => None,
            };
            if let Some(event) = event {
                self.dispatch_live(event);
            }
            return;
        }
        if let Some((id, rect, is_seek)) = self.dragging_slider.take() {
            let last_dispatched = self.last_slider_dispatch.take();
            let ratio = self.slider_ratio(x, rect);
            self.sync_dismiss_timer();
            self.sync_hover_animation();
            // SAFETY: ReleaseCapture on this thread's flyout HWND.
            unsafe {
                let _ = ReleaseCapture();
            }
            if is_seek {
                self.dispatch_live(LiveEvent::SeekEnd {
                    id,
                    ratio: Some(ratio),
                });
            } else {
                if should_flush_slider_on_release(last_dispatched, id, ratio) {
                    self.dispatch_live(LiveEvent::Slider { id, ratio });
                } else if let Some(last) = release_sample(&self.spec, id, ratio) {
                    self.dispatch_live(last);
                }
                self.dispatch_live(LiveEvent::SliderEnd { id });
            }
            return;
        }
        if !self.closing {
            let hit = self.hit_at(x, y);
            if self.power_mode_anim.is_some() && pressed != hit.map(|target| target.id) {
                return;
            }
            if self.tag == "tray" && !self.tray_click.accepts_release(hit.map(|t| t.id)) {
                return;
            }
            if let Some(target) = hit {
                // Sliders commit on drag; text fields commit on Enter/Escape.
                if !target.is_slider && !target.is_text {
                    self.invoke_primary_target(target.id);
                }
            } else if self.tag != "tray" && self.on_live.is_none() {
                self.begin_close();
            }
        }
    }

    /// Right-click path shared by `WM_RBUTTONUP` and touch long-press /
    /// two-finger tap. Coordinates are client pixels.
    pub(crate) fn handle_rbutton_up(&mut self, x: i32, y: i32) {
        if self.closing {
            return;
        }
        let hit = self.hit_at(x, y);
        if self.tag == "tray" && !self.tray_click.accepts_release(hit.map(|t| t.id)) {
            return;
        }
        if let Some(panel) = power_mode_panel(&self.spec) {
            // Own the label: it borrows `self.spec`, which must be released
            // before dispatching the click mutably below.
            let action = hit
                .and_then(|t| panel.pin_action(t.id))
                .map(|(id, label)| (id, label.to_owned()));
            if let Some((id, label)) = action {
                use crate::menu::{MenuEntry, MenuIcon, show_popup_menu_at_point};
                let mut point = POINT { x, y };
                // SAFETY: the point belongs to this live flyout.
                unsafe {
                    windows_sys::Win32::Graphics::Gdi::ClientToScreen(self.hwnd, &mut point);
                }
                let entry = MenuEntry::with_shortcut(id, MenuIcon::Pin, label, "Ctrl+P");
                self.suppress_blur = true;
                let choice = show_popup_menu_at_point(
                    self.hwnd as usize,
                    self.is_dark,
                    &[entry],
                    self.border,
                    None,
                    point,
                );
                self.suppress_blur = false;
                if choice == Some(id) {
                    self.dispatch_live(LiveEvent::Click(id));
                }
            }
            return;
        }
        if let Some(id) = hit.map(|target| target.id) {
            if let Some(cb) = self.on_secondary.as_deref_mut() {
                self.suppress_blur = true;
                // SAFETY: KillTimer on this thread's flyout HWND.
                unsafe {
                    KillTimer(self.hwnd, TIMER_DISMISS);
                }
                let should_close = cb(id);
                // Drain any queued hook candidate from this triggering
                // right-click so it cannot immediately clear the newly
                // armed external-menu hold state.
                let mut queued = MSG::default();
                while unsafe {
                    PeekMessageW(
                        &raw mut queued,
                        self.hwnd,
                        WM_APP_MENU_CANDIDATE,
                        WM_APP_MENU_CANDIDATE,
                        PM_REMOVE,
                    )
                } != 0
                {}
                self.suppress_blur = false;
                self.sync_dismiss_timer();
                if should_close {
                    self.begin_close();
                } else if !external_context_menu_active() {
                    // Never steal foreground back when an external
                    // target process is opening its native popup menu.
                    // SAFETY: SetForegroundWindow on this thread's flyout HWND.
                    unsafe {
                        SetForegroundWindow(self.hwnd);
                    }
                }
            } else {
                self.selected = Some(FlyoutAction::Secondary(id));
                self.begin_close();
            }
        }
    }

    /// Feeds one decoded `WM_TOUCH` contact into the recognizer and dispatches
    /// the gesture. The pointer handlers above take client pixels, so DIP
    /// positions are scaled back; the recognizer itself works in DIPs.
    pub(crate) fn handle_touch(&mut self, decoded: DecodedTouch) {
        let DecodedTouch { event, at, .. } = decoded;
        let gesture = self.touch.feed(event, at);
        let dpi = self.dpi;
        if let TouchEvent::Down { x, y, .. } = event
            && self.touch.contact_count() == 1
            && self.on_live.is_some()
            && self
                .calendar_grid_at((x * dpi) as i32, (y * dpi) as i32)
                .is_some()
        {
            // Defer the click until a tap is recognized. A swipe must not submit a note.
            self.calendar_scroll.touch_y = Some(y);
            return;
        }
        if let Some(previous) = self.calendar_scroll.touch_y {
            match gesture {
                Some(TouchGesture::DragBegan { y, .. } | TouchGesture::DragMoved { y, .. }) => {
                    self.calendar_scroll.touch_y = Some(y);
                    self.pan_calendar(y - previous);
                }
                Some(TouchGesture::PanMoved { dy, .. }) => self.pan_calendar(dy),
                _ if matches!(event, TouchEvent::Up { .. }) => {
                    self.calendar_scroll.touch_y = None;
                    match gesture {
                        Some(TouchGesture::Tap { x, y }) => {
                            self.handle_lbutton_down((x * dpi) as i32, (y * dpi) as i32);
                            self.handle_lbutton_up((x * dpi) as i32, (y * dpi) as i32);
                        }
                        Some(
                            TouchGesture::LongPress { x, y } | TouchGesture::TwoFingerTap { x, y },
                        ) => {
                            self.handle_rbutton_up((x * dpi) as i32, (y * dpi) as i32);
                        }
                        _ => {}
                    }
                    self.settle_calendar();
                }
                _ => {}
            }
            return;
        }
        match event {
            TouchEvent::Down { x, y, .. } => {
                if self.touch.contact_count() == 1 {
                    self.handle_lbutton_down((x * dpi) as i32, (y * dpi) as i32);
                } else {
                    // A second finger turns the gesture into a pan: drop any
                    // single-finger drag so it cannot linger through it.
                    self.cancel_single_finger_drag();
                }
            }
            TouchEvent::Move { x, y, .. } => {
                if let Some(TouchGesture::PanMoved { dy, .. }) = gesture {
                    self.handle_touch_pan(dy);
                    return;
                }
                self.handle_mouse_move((x * dpi) as i32, (y * dpi) as i32);
            }
            TouchEvent::Up { .. } => match gesture {
                Some(TouchGesture::Tap { x, y } | TouchGesture::DragEnded { x, y }) => {
                    self.handle_lbutton_up((x * dpi) as i32, (y * dpi) as i32);
                }
                // Long-press and two-finger tap are both the right-click path.
                Some(TouchGesture::LongPress { x, y } | TouchGesture::TwoFingerTap { x, y }) => {
                    self.handle_rbutton_up((x * dpi) as i32, (y * dpi) as i32);
                }
                _ => {}
            },
        }
    }

    fn pan_calendar(&mut self, dy: f32) {
        if let Some(grid) = self.day_grid() {
            self.hovered_id = None;
            self.keyboard_index = None;
            let next = self.calendar_scroll.pan(grid, dy);
            if next != grid.weeks {
                self.dispatch_live(LiveEvent::CalendarScroll(next));
            }
            // SAFETY: touch input is handled on this flyout's UI thread.
            unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
        }
    }

    /// Drops single-finger drag state when a second finger turns the gesture
    /// into a pan, so the drag cannot linger through the gesture.
    fn cancel_single_finger_drag(&mut self) {
        if self.dragging_slider.take().is_some() || self.row_drag.take().is_some() {
            self.last_slider_dispatch = None;
            // SAFETY: ReleaseCapture + InvalidateRect on this thread's HWND.
            unsafe {
                let _ = ReleaseCapture();
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
            self.sync_hover_animation();
        }
    }

    /// Two-finger pan: scroll the flyout vertically. The content follows the
    /// fingers (direct manipulation), so a downward pan reveals earlier rows.
    fn handle_touch_pan(&mut self, dy: f32) {
        let delta_px = (dy * self.dpi).round() as i32;
        let max_s = self.max_scroll();
        let next = (self.scroll_y - delta_px).clamp(0, max_s);
        if next != self.scroll_y {
            self.scroll_y = next;
            // SAFETY: invalidating this thread's flyout HWND to repaint.
            unsafe {
                InvalidateRect(self.hwnd, std::ptr::null(), 0);
            }
        }
    }

    pub(crate) fn focus_next_target(&mut self, backwards: bool) {
        let index = next_keyboard_target(
            &self.targets,
            self.keyboard_index,
            backwards,
            self.on_live.is_some(),
        );
        self.focus_target(index);
    }

    /// Moves keyboard focus inside a Power Mode panel using Up/Down/Left/Right/Home/End.
    fn move_power_mode_focus(&mut self, key: u16) -> bool {
        let Some(panel) = power_mode_panel(&self.spec) else {
            return false;
        };
        let ids: Vec<u32> = self.targets.iter().map(|t| t.id).collect();
        let Some(index) = power_mode_key_target(panel, key, self.keyboard_index, &ids) else {
            return false;
        };
        self.focus_target(Some(index));
        true
    }

    /// Moves keyboard focus inside a tray icon grid. Returns `false` when the
    /// flyout shows no grid or `key` is not a navigation key.
    fn move_grid_focus(&mut self, key: u16) -> bool {
        let Some(cells) = tray_grid_cells(&self.spec) else {
            return false;
        };
        let content_w = self.width_px - 2 * (flyout_pad_dips(&self.spec) * self.dpi).round() as i32;
        let cols = tray_grid_metrics_px(cells, content_w, self.dpi).cols;
        let Some(index) = tray_grid_key_target(key, self.keyboard_index, cells, cols) else {
            return false;
        };
        self.focus_target(Some(index));
        true
    }

    /// Opens the context menu of the keyboard-focused tray icon at that icon.
    fn open_keyboard_context_menu(&mut self) {
        let Some(target) = self
            .keyboard_index
            .and_then(|index| self.targets.get(index))
            .copied()
        else {
            return;
        };
        let scroll = if target.in_header() { 0 } else { self.scroll_y };
        let x = (target.rect.left + target.rect.right) / 2;
        let y = (target.rect.top + target.rect.bottom) / 2 - scroll;
        let mut screen = POINT { x, y };
        // SAFETY: `screen` is a valid in/out point for this thread's flyout HWND.
        unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(self.hwnd, &mut screen);
        }
        SECONDARY_ANCHOR.set(Some((screen.x, screen.y)));
        // No pointer press belongs to this menu.
        self.tray_click.disarm();
        self.handle_rbutton_up(x, y);
        SECONDARY_ANCHOR.set(None);
    }

    fn focus_target(&mut self, index: Option<usize>) {
        self.keyboard_index = index;
        let Some(index) = index else {
            return;
        };
        if self.tag == "tray"
            || is_screen_time_panel(&self.spec)
            || is_wireless_battery_panel(&self.spec)
        {
            // The tooltip follows the keyboard until the pointer moves again.
            self.tray_ui.keyboard_used();
            self.hovered_id = None;
            self.hover_pt = None;
        }
        self.sync_wireless_battery_interaction();
        if accessible::mirrors_targets(&self.tag, &self.spec) {
            accessible::announce_focus(self.hwnd, self.targets[index].id);
        }
        if self.targets[index].in_header() {
            unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
            return;
        }
        let rect = self.targets[index].rect;
        let start = rect.bottom - self.content_top_px - self.viewport_h_px;
        let end = rect.top - self.content_top_px - self.fixed_clipboard_height();
        self.scroll_y = self
            .scroll_y
            .max(start)
            .min(end.max(0))
            .clamp(0, self.max_scroll());
        if self.targets[index].in_image_strip()
            && let Some(vp) = self.strip_viewport
        {
            let h_start = rect.right - vp.right;
            let h_end = rect.left - vp.left;
            self.strip_scroll_x = self
                .strip_scroll_x
                .max(h_start)
                .min(h_end)
                .clamp(0, self.max_strip_scroll_x());
        }
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }
}

/// # Safety
/// Called by Windows dispatch with a valid window procedure invocation for `hwnd`.
pub unsafe extern "system" fn flyout_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut FlyoutState<'_> };
    if ptr.is_null() {
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    let Some(_guard) = FlyoutDispatchGuard::try_enter(hwnd, msg) else {
        // A nested dispatch would alias the outer `&mut FlyoutState`; the guard
        // records deferred close/update messages and re-posts them on unwind.
        return match msg {
            WM_CLOSE | WM_APP_LIVE_UPDATE => 0,
            WM_ERASEBKGND => 1,
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        };
    };
    let state = unsafe { &mut *ptr };
    match msg {
        // WM_CLOSE must never reach `DefWindowProcW`: that would destroy the HWND
        // while the modal loop still owns a state pointer to it. Commit any open
        // editor and let the close animation end the loop via `state.done`.
        msg if wm_close_action(msg, state.closing) == WmCloseAction::BeginClose => {
            state.commit_editing();
            state.begin_close();
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            state.paint();
            if accessible::mirrors_targets(&state.tag, &state.spec) {
                state
                    .accessible
                    .sync(hwnd, &state.spec, &state.targets, state.scroll_y);
            }
            0
        }
        accessible::WM_APP_ACCESSIBLE_INVOKE
            if accessible::mirrors_targets(&state.tag, &state.spec) =>
        {
            if !state.closing
                && let Some(id) = state.accessible.invocation_target(wparam, &state.spec)
            {
                if state.tag == "tray" {
                    state.tray_ui.keyboard_used();
                }
                state.invoke_primary_target(id);
            }
            0
        }
        // Shift+F10 and the context-menu key arrive with no pointer position.
        WM_CONTEXTMENU
            if (state.tag == "tray" || has_power_mode_panel(&state.spec))
                && lparam as u32 == u32::MAX =>
        {
            state.open_keyboard_context_menu();
            0
        }
        WM_DROPFILES => {
            let paths = win32::extract_dropped_files_bounded(
                wparam,
                opentaskbar_core::local_widget_data::MAX_FILE_DROP_ITEMS,
            );
            if let Some(id) = state.spec.blocks.iter().find_map(|block| match block {
                FlyoutBlock::DropZone { id, .. } => Some(*id),
                _ => None,
            }) {
                state.dispatch_live(LiveEvent::DropFiles { id, paths });
            }
            0
        }
        WM_SETCURSOR => {
            let cid = if state.hovered_id.is_some() || state.dragging_slider.is_some() {
                IDC_HAND
            } else {
                IDC_ARROW
            };
            unsafe {
                SetCursor(LoadCursorW(std::ptr::null_mut(), cid));
            }
            1
        }
        WM_MOUSEMOVE => {
            let x = (lparam as u32 & 0xffff) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xffff) as i16 as i32;
            state.handle_mouse_move(x, y);
            0
        }
        WM_MOUSELEAVE => {
            state.tracking = false;
            if let Some(ref mut glass) = state.spatial_glass {
                glass.clear_pointer();
            }
            let cleared_hover_pt = state.hover_pt.take().is_some() && state.uses_pointer_position();
            let cleared_pressed = state.pressed_id.take().is_some();
            let cleared_wb_chart = state
                .wireless_battery_anim
                .as_mut()
                .is_some_and(|anim| anim.set_chart_hover_idx(None));
            if (state.dragging_slider.is_none() && state.hovered_id.take().is_some())
                || cleared_hover_pt
                || cleared_pressed
                || cleared_wb_chart
            {
                state.sync_hover_animation();
                state.sync_power_mode_interaction();
                state.sync_screen_time_interaction();
                state.sync_wireless_battery_interaction();
                unsafe {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xffff) as i16;
            // A held slider owns the pointer: nothing scrolls or adjusts under it.
            if state.dragging_slider.is_some() {
                return 0;
            }
            // Wheel coordinates are in screen space.
            let mut pt = POINT {
                x: i32::from((lparam & 0xffff) as i16),
                y: i32::from(((lparam >> 16) & 0xffff) as i16),
            };
            unsafe {
                windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            }
            if (state.wheel_slider.is_some() || state.wheel_any_slider_step.is_some())
                && state.on_live.is_some()
                && let Some((slider_id, step)) = wheel_slider_dispatch(
                    state.hit_at(pt.x, pt.y),
                    state.wheel_slider,
                    state.wheel_any_slider_step,
                )
            {
                state.dispatch_live(LiveEvent::Wheel {
                    id: slider_id,
                    step,
                    delta,
                });
                return 0;
            }
            if state.scroll_calendar(pt.x, pt.y, i32::from(delta)) {
                return 0;
            }
            if state
                .strip_viewport
                .is_some_and(|vp| pt_in_rect(&vp, pt.x, pt.y + state.scroll_at(pt.y)))
            {
                let max_sx = state.max_strip_scroll_x();
                if max_sx > 0 {
                    let step = (48.0 * state.dpi).round() as i32;
                    let base = scroll_wheel_base(
                        state.scroll_anim,
                        state.strip_scroll_x,
                        state.strip_scroll_target_x,
                    );
                    let next = next_strip_scroll_x(base, max_sx, delta, step, false);
                    if next != base || next != state.strip_scroll_x {
                        state.scroll_strip_to(next, pt);
                    }
                    return 0;
                }
            }
            // The process table scrolls its own row window; the rest of the
            // flyout must not move under it.
            if let Some(bounds) = state.process_bounds
                && bounds.max_scroll_px() > 0
                && pt_in_rect(&bounds.viewport, pt.x, pt.y + state.scroll_at(pt.y))
            {
                let step = (PROCESS_TABLE_ROW_HEIGHT_DIPS * state.dpi).round() as i32 * 3;
                let base = scroll_wheel_base(
                    state.scroll_anim,
                    state.process_scroll_y,
                    state.process_scroll_target_y,
                );
                let next = next_process_scroll_y(base, bounds.max_scroll_px(), delta, step);
                if next != base || next != state.process_scroll_y {
                    state.scroll_process_to(next);
                }
                return 0;
            }
            let max_s = state.max_scroll();
            if max_s > 0 {
                let step = (36.0 * state.dpi).round() as i32;
                let base =
                    scroll_wheel_base(state.scroll_anim, state.scroll_y, state.scroll_target_y);
                let next = (base - (i32::from(delta) * step) / 120).clamp(0, max_s);
                if next != base || next != state.scroll_y {
                    state.scroll_vertical_to(next);
                }
            }
            0
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam >> 16) & 0xffff) as i16;
            if state.dragging_slider.is_some() {
                return 0;
            }
            let mut pt = POINT {
                x: i32::from((lparam & 0xffff) as i16),
                y: i32::from(((lparam >> 16) & 0xffff) as i16),
            };
            unsafe {
                windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt);
            }
            if state
                .strip_viewport
                .is_some_and(|vp| pt_in_rect(&vp, pt.x, pt.y + state.scroll_at(pt.y)))
            {
                let max_sx = state.max_strip_scroll_x();
                if max_sx > 0 {
                    let step = (48.0 * state.dpi).round() as i32;
                    let base = scroll_wheel_base(
                        state.scroll_anim,
                        state.strip_scroll_x,
                        state.strip_scroll_target_x,
                    );
                    let next = next_strip_scroll_x(base, max_sx, delta, step, true);
                    if next != base || next != state.strip_scroll_x {
                        state.scroll_strip_to(next, pt);
                    }
                }
            }
            0
        }
        WM_TIMER if wparam == TIMER_ANIM => {
            let now = Instant::now();
            if state.animating {
                state.step_animation();
            }
            if state.hover_anim {
                state.step_hover_animation(now, false);
            }
            if state.scroll_anim {
                state.step_scroll_animation(now);
            }
            if state.height_anim.is_some() {
                state.step_height_animation();
            }
            if state.screen_time_anim_active() {
                state.step_screen_time_animation(now);
            }
            if let (Some(panel), Some(anim)) = (
                power_mode_panel(&state.spec),
                state.power_mode_anim.as_mut(),
            ) && anim.step(panel, Instant::now())
            {
                unsafe {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            if state.wireless_battery_anim_active() {
                state.step_wireless_battery_animation(now);
            }
            if animation_idle(
                state.animating,
                state.hover_anim,
                state.height_anim.is_some(),
            ) && !state.scroll_anim
                && !state.screen_time_anim_active()
                && !state.power_mode_anim_active()
                && !state.wireless_battery_anim_active()
            {
                unsafe {
                    KillTimer(hwnd, TIMER_ANIM);
                }
            }
            0
        }
        WM_TIMER if wparam == TIMER_LIVE => {
            // Re-arm first so the next 1 s tick lands on the next second boundary.
            if state.live_tick_ms == Some(LIVE_TICK_MS) {
                unsafe {
                    SetTimer(hwnd, TIMER_LIVE, live_tick_delay_now(LIVE_TICK_MS), None);
                }
            }
            state.dispatch_live_tick();
            0
        }
        WM_APP_LIVE_UPDATE => {
            if let Some(ref handle) = state.live_update {
                handle.clear_pending();
            }
            if live_tick_allowed(state.closing, state.on_live.is_some()) {
                state.dispatch_live(LiveEvent::Update);
            }
            state.restore_tray_layer(false);
            0
        }
        WM_TIMER if wparam == TIMER_DISMISS => {
            if !state.closing && screen_capture_window(unsafe { GetForegroundWindow() }) {
                state.commit_editing();
                state.begin_close();
                return 0;
            }
            if !state.closing
                && !state.suppress_blur
                && !state.stays_open
                && state.dragging_slider.is_none()
                && !external_context_menu_active()
            {
                let mut pt = POINT::default();
                let mut rc = RECT::default();
                let have_geom =
                    unsafe { GetCursorPos(&mut pt) != 0 && GetWindowRect(hwnd, &mut rc) != 0 };
                let buttons = mouse_buttons_mask();
                let newly_pressed = buttons & !state.prev_buttons_mask;
                state.prev_buttons_mask = buttons;
                if have_geom {
                    let inside_flyout =
                        pt.x >= rc.left && pt.x <= rc.right && pt.y >= rc.top && pt.y <= rc.bottom;
                    // Outside click dismiss works reliably even when Windows foreground lock
                    // prevented `SetForegroundWindow` from granting focus to the flyout.
                    if newly_pressed != 0
                        && !state
                            .live_update
                            .as_ref()
                            .is_some_and(LiveUpdateHandle::forwarding_native_tray)
                        && !inside_flyout
                        && !external_menu_at(pt)
                    {
                        state.commit_editing();
                        state.begin_close();
                        return 0;
                    }
                    // Hover-opened flyouts also dismiss smoothly after the pointer leaves the
                    // flyout + originating widget corridor for a short grace period.
                    if let Some(anchor) = state.hover_anchor
                        && state.editing.is_none()
                    {
                        let pad = (8.0 * state.dpi).round() as i32;
                        if point_in_hover_safe_zone(pt, rc, anchor, pad) {
                            state.hover_left_since = None;
                        } else {
                            let now = Instant::now();
                            let since = *state.hover_left_since.get_or_insert(now);
                            if now.duration_since(since) >= HOVER_LEAVE_GRACE {
                                state.begin_close();
                                return 0;
                            }
                        }
                    }
                }
            } else {
                state.prev_buttons_mask = mouse_buttons_mask();
                state.hover_left_since = None;
            }
            0
        }
        // The low-level hook only posts coordinates; the class/identity check
        // runs here on the UI thread, where a hung foreign window cannot block
        // system-wide input. Preserves the #32768 retain/close behavior.
        WM_APP_MENU_CANDIDATE => {
            let (x, y) = unpack_point(wparam, lparam);
            let point = POINT { x, y };
            // SAFETY: the lookup/class read runs on the UI thread and is cached
            // for one animation frame; a null point hit yields an empty class
            // and is treated as an ordinary click.
            if external_menu_at(point) {
                EXTERNAL_MENU_ACTIVE.store(true, Ordering::Release);
                // The native menu owns focus now; keep the flyout alive through
                // the resulting WM_KILLFOCUS instead of dismissing underneath it.
                state.stays_open = stays_open_for_external_menu(true, state.base_stays_open);
                state.sync_dismiss_timer();
            } else {
                let menu_dismissed = EXTERNAL_MENU_ACTIVE.swap(false, Ordering::AcqRel);
                if menu_dismissed {
                    state.stays_open = stays_open_for_external_menu(false, state.base_stays_open);
                    state.sync_dismiss_timer();
                }
                if menu_dismissed || state.tag == "tray" {
                    // Native tray activation may move focus away from the list.
                    // Dismiss on a real outside click, including one too brief
                    // for the polling timer to observe.
                    let mut rc = RECT::default();
                    // SAFETY: `rc` is a valid out parameter for our own flyout window.
                    let inside = unsafe { GetWindowRect(hwnd, &mut rc) } != 0
                        && point.x >= rc.left
                        && point.x <= rc.right
                        && point.y >= rc.top
                        && point.y <= rc.bottom;
                    if !inside {
                        state.begin_close();
                    }
                }
            }
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let x = (lparam as u32 & 0xffff) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xffff) as i16 as i32;
            if state.tag == "tray" {
                let hit = state.tray_primary_hit(x, y);
                state.tray_click.press(hit, msg == WM_LBUTTONDBLCLK);
            }
            state.handle_lbutton_down(x, y);
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_CAPTURECHANGED => {
            if state.pressed_id.take().is_some() {
                state.sync_screen_time_interaction();
                state.sync_power_mode_interaction();
                state.sync_wireless_battery_interaction();
            }
            // Capture lost mid-drag: the rows keep their order.
            if state.row_drag.take().is_some() {
                unsafe {
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            }
            if let Some((id, rect, is_seek)) = state.dragging_slider.take() {
                let last_dispatched = state.last_slider_dispatch.take();
                let mut pt = POINT::default();
                let ratio = if unsafe { GetCursorPos(&mut pt) } != 0
                    && unsafe { windows_sys::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt) }
                        != 0
                {
                    state.slider_ratio(pt.x, rect)
                } else {
                    last_dispatched.map_or(0.0, |(_, step, _)| step as f32 / 100.0)
                };
                state.sync_dismiss_timer();
                state.sync_hover_animation();
                if is_seek {
                    // Capture lost without a matching LBUTTONUP: keep the last pointer
                    // position the widget already owns instead of inventing a new one.
                    state.dispatch_live(LiveEvent::SeekEnd { id, ratio: None });
                } else {
                    if last_dispatched.is_some()
                        && should_flush_slider_on_release(last_dispatched, id, ratio)
                    {
                        state.dispatch_live(LiveEvent::Slider { id, ratio });
                    }
                    state.dispatch_live(LiveEvent::SliderEnd { id });
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let x = (lparam as u32 & 0xffff) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xffff) as i16 as i32;
            if !state.handle_tray_mouse_up(x, y) {
                state.handle_lbutton_up(x, y);
            }
            0
        }
        WM_TOUCH => {
            let events =
                unsafe { crate::touch::win32::decode_wm_touch(hwnd, wparam, lparam, state.dpi) };
            for decoded in events {
                state.handle_touch(decoded);
            }
            0
        }
        windows_sys::Win32::UI::WindowsAndMessaging::WM_RBUTTONDOWN
        | windows_sys::Win32::UI::WindowsAndMessaging::WM_RBUTTONDBLCLK
            if state.tag == "tray" && !state.closing =>
        {
            let x = (lparam as u32 & 0xffff) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xffff) as i16 as i32;
            state.tray_ui.pointer_used();
            let target = state.hit_at(x, y).map(|target| target.id);
            state.tray_click.arm(target);
            0
        }
        WM_RBUTTONUP => {
            let x = (lparam as u32 & 0xffff) as i16 as i32;
            let y = ((lparam as u32 >> 16) & 0xffff) as i16 as i32;
            state.handle_rbutton_up(x, y);
            0
        }
        WM_KEYDOWN if state.editing.is_some() && !state.closing => {
            match wparam as u16 {
                VK_RETURN
                    if state.editing_is_multiline()
                        && unsafe { GetKeyState(VK_CONTROL as i32) } >= 0 =>
                {
                    state.editing_newline();
                }
                VK_RETURN => state.commit_editing(),
                VK_ESCAPE => state.cancel_editing(),
                VK_BACK => state.editing_backspace(),
                VK_DELETE => state.editing_delete(),
                VK_TAB => {
                    state.commit_editing();
                    state.focus_next_target(unsafe { GetKeyState(VK_SHIFT as i32) } < 0);
                }
                _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
            0
        }
        WM_CHAR if state.editing.is_some() && !state.closing => {
            if let Some(ch) = opentaskbar_platform::win32_helpers::decode_wm_char(
                &mut state.pending_surrogate,
                wparam as u32,
            ) {
                state.editing_char(ch);
            }
            0
        }
        WM_KEYDOWN if wparam == VK_ESCAPE as usize => {
            if !state.handle_wireless_battery_escape() {
                state.begin_close();
            }
            0
        }
        WM_KEYDOWN if state.keyboard_navigation && !state.closing => {
            match wparam as u16 {
                VK_TAB => state.focus_next_target(unsafe { GetKeyState(VK_SHIFT as i32) } < 0),
                0x50 if has_power_mode_panel(&state.spec)
                    && unsafe { GetKeyState(VK_CONTROL as i32) } < 0 =>
                {
                    if lparam & (1 << 30) == 0
                        && let Some(target) =
                            state.keyboard_index.and_then(|i| state.targets.get(i))
                        && let Some((id, _)) =
                            power_mode_panel(&state.spec).and_then(|p| p.pin_action(target.id))
                    {
                        state.dispatch_live(LiveEvent::Click(id));
                    }
                }
                key if state.move_power_mode_focus(key) => {}
                key if state.move_grid_focus(key) => {}
                key if state.handle_screen_time_key(key) => {}
                key if state.handle_wireless_battery_key(key) => {}
                // Ctrl+Up/Down moves a focused draggable row, as dragging it would.
                key @ (VK_UP | VK_DOWN) if unsafe { GetKeyState(VK_CONTROL as i32) } < 0 => {
                    state.move_focused_row(key == VK_UP);
                }
                key @ (VK_RETURN | VK_SPACE | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) => {
                    if (key == VK_RETURN || key == VK_SPACE) && (lparam & (1 << 30)) != 0 {
                        return 0;
                    }
                    let action = state
                        .keyboard_index
                        .and_then(|index| state.targets.get(index))
                        .and_then(|target| {
                            keyboard_target_action(
                                *target,
                                key,
                                &state.spec,
                                state.on_live.is_some(),
                            )
                        });
                    match action {
                        Some(KeyboardTargetAction::Edit(id)) => state.begin_editing(id),
                        Some(KeyboardTargetAction::Activate(id)) if state.on_live.is_some() => {
                            state.dispatch_live(LiveEvent::Click(id));
                        }
                        Some(KeyboardTargetAction::Activate(id)) => {
                            state.selected = Some(FlyoutAction::Primary(id));
                            state.begin_close();
                        }
                        Some(KeyboardTargetAction::Adjust { id, ratio, seek }) => {
                            if seek {
                                // Each key press is a complete seek (no held drag state).
                                state.dispatch_live(LiveEvent::Seek { id, ratio });
                            } else {
                                state.dispatch_live(LiveEvent::Slider { id, ratio });
                            }
                        }
                        None => {}
                    }
                }
                _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
            }
            0
        }
        WM_KILLFOCUS => {
            state.commit_editing();
            if crate::launcher_compat::should_dismiss_popups_now(
                crate::launcher_compat::is_enabled(),
                crate::launcher_compat::is_launcher_hwnd(wparam as HWND)
                    || crate::launcher_compat::is_launcher_foreground(),
            ) {
                state.begin_close();
                return 0;
            }
            if screen_capture_window(wparam as HWND) {
                state.begin_close();
                return 0;
            }
            if state.dismiss_on_blur() {
                // Defer: a Win+Shift+S / Snipping Tool overlay claims the
                // foreground a beat later. Closing immediately would drop the
                // flyout from the screenshot, so re-check for the overlay from
                // the one-shot timer instead.
                // SAFETY: arming a short one-shot timer on our own flyout window.
                unsafe { SetTimer(hwnd, TIMER_BLUR_CLOSE, BLUR_CLOSE_DELAY_MS, None) };
            }
            0
        }
        WM_ACTIVATE if (wparam & 0xffff) == 0 => {
            state.commit_editing();
            if crate::launcher_compat::should_dismiss_popups_now(
                crate::launcher_compat::is_enabled(),
                crate::launcher_compat::is_launcher_hwnd(lparam as HWND)
                    || crate::launcher_compat::is_launcher_foreground(),
            ) {
                state.begin_close();
                return 0;
            }
            if screen_capture_window(lparam as HWND) {
                state.begin_close();
                return 0;
            }
            if state.dismiss_on_blur() {
                // SAFETY: arming a short one-shot timer on our own flyout window.
                unsafe { SetTimer(hwnd, TIMER_BLUR_CLOSE, BLUR_CLOSE_DELAY_MS, None) };
            }
            0
        }
        WM_ACTIVATE => {
            // Regaining focus cancels a pending deferred close and releases any
            // external-menu hold (for example after Escape dismisses a popup).
            // SAFETY: cancelling our own timer.
            unsafe { KillTimer(hwnd, TIMER_BLUR_CLOSE) };
            if EXTERNAL_MENU_ACTIVE.swap(false, Ordering::AcqRel) {
                state.stays_open = stays_open_for_external_menu(false, state.base_stays_open);
                state.sync_dismiss_timer();
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_TIMER if wparam == TIMER_BLUR_CLOSE => {
            // SAFETY: cancelling our own one-shot timer.
            unsafe { KillTimer(hwnd, TIMER_BLUR_CLOSE) };
            if !state.closing
                && (screen_capture_window(unsafe { GetForegroundWindow() })
                    || state.dismiss_on_blur())
            {
                state.begin_close();
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
