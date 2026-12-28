#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::bool_to_int_with_if,
    clippy::redundant_closure_for_method_calls
)]
use crate::dock::drag_input;
use crate::dock::widget_transfer::{self, WidgetTransferSource, WidgetTransferSurface};
use crate::dock::*;
use crate::touch::{FLICK_MIN_VELOCITY, TouchEvent, TouchGesture};
use opentaskbar_platform::core_audio::AppVolumeChange;
use opentaskbar_ui::chip_look::TailAction;
use windows_sys::Win32::Foundation::POINT;

const DOCK_SCROLL_WIDGET_WHEEL_GUARD: Duration = Duration::from_millis(450);

fn wheel_widget_for_tick(
    widget: Option<String>,
    last: Option<Instant>,
    now: Instant,
    scrollable: bool,
) -> Option<String> {
    if scrollable && last.is_some_and(|at| now.duration_since(at) < DOCK_SCROLL_WIDGET_WHEEL_GUARD)
    {
        None
    } else {
        widget
    }
}

/// App slot chosen for a click point: geometry must actually be over the app
/// area, and the index must come from `(mx, my)` - never from `hovered_idx`,
/// which is only refreshed by `WM_MOUSEMOVE` and can be stale after a reveal,
/// a modal close or an auto-hide slide.
#[must_use]
fn app_slot_from_point(hit_app_area: bool, slot_at_x: Option<usize>) -> Option<usize> {
    if hit_app_area { slot_at_x } else { None }
}

/// A middle click acts only when the release hit-tests to the same item the
/// press landed on. Stale hover, or a press that began elsewhere, never acts.
#[must_use]
fn middle_press_matches(
    pressed: Option<MiddlePressTarget>,
    released: Option<MiddlePressTarget>,
) -> bool {
    pressed.is_some() && pressed == released
}

/// Target insertion slot (`0..spans.len()`) of the item measured at
/// `spans[from]` among the resting `(start, width)` spans of the strip, with
/// `center` its dragged main-axis center and `current` its present target.
///
/// The item swaps with a neighbour once its center passes that neighbour's
/// center by `max(DRAG_THRESHOLD_PX, ratio × neighbour width)`, and swaps back
/// only once it returns as far past the other side. A wide neighbour therefore
/// moves late and predictably instead of jumping its full width as soon as the
/// gap is crossed, and a jitter at the threshold never flips the order.
#[must_use]
pub(crate) fn drag_reorder_target_centers(
    spans: &[(f32, f32)],
    center: f32,
    from: usize,
    current: usize,
    ratio: f32,
) -> usize {
    if spans.len() <= 1 {
        return 0;
    }
    let last = spans.len() - 1;
    let from = from.min(last);
    let dragged_width = spans[from].1;
    // The neighbour that changes sides between targets `t` and `t + 1`. Items
    // past the dragged one keep their measured place until it passes them.
    // Narrow utility items (such as the 24 DIP tray chevron) otherwise sit
    // completely buried under a wide chip before the chip's center crosses them,
    // so shift their crossing boundary symmetrically by half the width excess.
    let crossing = |t: usize| {
        let (start, width) = spans[if t >= from { t + 1 } else { t }];
        let excess = if width <= 36.0 && dragged_width > width {
            (dragged_width - width) * 0.5
        } else {
            0.0
        };
        let boundary = if t < from {
            start + width * 0.5 + excess
        } else {
            start + width * 0.5 - excess
        };
        (boundary, (width * ratio).max(DRAG_THRESHOLD_PX))
    };
    let mut target = current.min(last);
    while target < last {
        let (neighbour, hysteresis) = crossing(target);
        if center > neighbour + hysteresis {
            target += 1;
        } else {
            break;
        }
    }
    while target > 0 {
        let (neighbour, hysteresis) = crossing(target - 1);
        if center < neighbour - hysteresis {
            target -= 1;
        } else {
            break;
        }
    }
    target
}

impl DockState {
    /// (Re-)arms the one-shot `TME_LEAVE` notification for this dock window.
    fn register_mouse_leave(&self) {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd as HWND,
            dwHoverTime: 0,
        };
        // SAFETY: `tme` is a fully initialized TRACKMOUSEEVENT for a live HWND.
        unsafe {
            TrackMouseEvent(&mut tme);
        }
    }

    pub(crate) fn handle_mouse_move(&mut self, mx: f32, my: f32) {
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let phys_main = axis.main_coordinate(mx, my);
        let main = self.logical_main_coordinate(axis, mx, my);
        let cleared_keyboard_nav = self.clear_keyboard_navigation(true);
        self.pointer_over_content = self.hit_test_dips(mx, my);
        if cleared_keyboard_nav {
            self.update_visuals(); // Also synchronizes the input region.
        } else {
            self.sync_input_region();
        }
        if !self.tracking_mouse {
            self.register_mouse_leave();
            self.tracking_mouse = true;
            self.evaluate_auto_hide();
        }

        if let Some((start_mx, start_off, ref mut moved)) = self.scroll_pan {
            let delta = start_mx - main;
            if delta.abs() > 3.0 {
                *moved = true;
            }
            let max_s = self.live_scroll_metrics().max_scroll;
            self.scroll_offset = (start_off + delta).clamp(0.0, max_s);
            self.scroll_target = self.scroll_offset;
            self.cancel_widget_hover();
            self.update_visuals();
            return;
        }

        if let Some(rdrag) = self.resize_drag {
            self.hide_preview_now();
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
            }
            let vertical = layout::is_vertical(effective_edge(&self.settings));
            let delta_px = if vertical {
                pt.y - rdrag.start_screen_y
            } else {
                pt.x - rdrag.start_screen_x
            };
            let delta_dips = delta_px as f32 / self.dpi;
            let signed = match rdrag.edge {
                ResizeEdge::Right | ResizeEdge::Bottom => delta_dips * 2.0,
                ResizeEdge::Left | ResizeEdge::Top => -delta_dips * 2.0,
            };
            let natural_w = if vertical {
                layout::side_dock_height_dips(
                    self.slots.len() + 3,
                    self.size_profile().cell + self.slot_gap(),
                    22.0,
                    self.settings.show_desktop_button,
                    self.mon_h_dips() - 24.0,
                )
            } else {
                content_min_with_widgets_with_profile(
                    &self.settings,
                    self.slots.len(),
                    self.mon_w_dips(),
                    self.effective.active_widgets.as_deref().unwrap_or_default(),
                    self.size_profile(),
                )
            };
            let min_w = if vertical {
                layout::MIN_CELL_SIZE_DIPS * 2.0
            } else {
                scroll_min_pill_width_with(self.size_profile()).min(natural_w)
            };
            let max_w = if vertical {
                self.mon_h_dips() - 24.0
            } else {
                (self.mon_w_dips() - 16.0).max(min_w)
            };
            let next_w = (rdrag.start_width_dips + signed)
                .clamp(min_w, max_w)
                .round();
            self.settings.dock_custom_width_dips = Some(next_w);
            self.sync_window_bounds();
            self.cancel_widget_hover();
            self.update_visuals();
            return;
        }

        // A widget transfer is routed by the low-level mouse hook after the
        // pointer leaves this NOACTIVATE window. Keep the existing Dock
        // reorder path for a target in this same HWND, but stop feeding local
        // hit tests while the target is another surface or a gap.
        if widget_transfer::active()
            && widget_transfer::source().is_some_and(|source| {
                source.surface == WidgetTransferSurface::Dock && source.hwnd == self.hwnd
            })
        {
            let mut point = POINT::default();
            let target = if unsafe { GetCursorPos(&raw mut point) } != 0 {
                let target = widget_transfer::update_point(point, Some(&self.dcomp));
                widget_transfer::notify_target();
                target
            } else {
                None
            };
            let same_dock = target.is_some_and(|target| {
                target.surface == WidgetTransferSurface::Dock && target.hwnd == self.hwnd
            });
            if !same_dock {
                self.update_visuals();
                return;
            }
        }

        // Item drags only record the pointer here; the next VSync tick applies
        // it once (reorder target, follow spring, visuals), however fast the
        // mouse reports.
        if self.drag.is_some() {
            self.hide_preview_now();
            let cross = if layout::is_vertical(effective_edge(&self.settings)) {
                mx
            } else {
                my
            };
            self.track_drag_pointer(main, cross);
            if self.drag.is_some_and(|drag| drag.active) {
                self.update_app_drag_ghost(self.click_screen_point(mx, my));
            }
            self.cancel_widget_hover();
            self.request_drag_frame();
            return;
        }

        if let Some(scrub) = self.media_scrub {
            self.widget_runtime
                .update_media_drag(scrub.ratio_at(phys_main));
            self.refresh_widgets();
            self.update_visuals();
            return;
        }

        if let Some(mut wdrag) = self.widget_drag {
            self.hide_preview_now();
            wdrag.current_x = main;
            let cross = if layout::is_vertical(effective_edge(&self.settings)) {
                mx
            } else {
                my
            };
            // A widget dragged off the Dock toward another surface moves along
            // the cross axis, so either axis may cross the drag threshold.
            if !wdrag.active
                && ((main - wdrag.origin_x).abs() >= DRAG_THRESHOLD_PX
                    || (cross - wdrag.origin_cross).abs() >= DRAG_THRESHOLD_PX)
            {
                wdrag.active = true;
                self.hovered_widget = None;
                self.hovered_widget_sub = None;
                self.hover_mouse_x = None;
                self.hovered_idx = None;
                self.hovered_shell = None;
                self.hovered_stack = None;
                self.stack_hover_x = None;
                self.pressed_widget = None;
                self.cancel_widget_hover();
                self.hover_capture_id = None;
                let _ = self.widget_runtime.hover.end_slider_capture(Instant::now());
            }
            self.widget_drag = Some(wdrag);
            if wdrag.active {
                if !widget_transfer::active()
                    && let Some(widget_id) = self
                        .widget_visuals
                        .get(wdrag.from_index)
                        .map(|widget| widget.id.clone())
                {
                    let mut point = POINT::default();
                    let ghost = self.widget_ghost_frame(wdrag.from_index);
                    let started = unsafe { GetCursorPos(&raw mut point) } != 0
                        && ghost.is_some_and(|frame| {
                            widget_transfer::begin(
                                WidgetTransferSource {
                                    widget_id,
                                    surface: WidgetTransferSurface::Dock,
                                    hwnd: self.hwnd,
                                    display_key: self.monitor.settings_id().to_owned(),
                                },
                                point,
                                &self.dcomp,
                                frame,
                            )
                        });
                    if !started {
                        self.cancel_widget_or_stack_drag();
                        self.finish_widget_pointer_capture();
                        self.release_capture(CAP_LEFT);
                        self.update_visuals();
                        return;
                    }
                }
                self.request_drag_frame();
            }
            return;
        }

        if let Some(mut tdrag) = self.tray_drag {
            self.hide_preview_now();
            tdrag.current_x = main;
            if !tdrag.active && (main - tdrag.origin_x).abs() >= DRAG_THRESHOLD_PX {
                tdrag.active = true;
                self.pressed_tray = false;
                self.hovered_tray = false;
                self.hovered_tray_pin = None;
                self.hover_mouse_x = None;
                self.hovered_idx = None;
                self.cancel_widget_hover();
            }
            self.tray_drag = Some(tdrag);
            if tdrag.active {
                if self.pressed_tray_pin.is_some() {
                    let tray = self.right_widget_rects_dips().0;
                    self.hovered_tray_pin = self.hit_tray_pin(tray, mx, my);
                }
                self.request_drag_frame();
            }
            return;
        }

        if let Some(mut sdrag) = self.stack_drag {
            self.hide_preview_now();
            sdrag.current_x = main;
            if !sdrag.active && (main - sdrag.origin_x).abs() >= DRAG_THRESHOLD_PX {
                sdrag.active = true;
                self.hovered_stack = None;
                self.pressed_stack = None;
                self.stack_hover_x = None;
                self.hover_mouse_x = None;
                self.hovered_idx = None;
                self.cancel_widget_hover();
                self.ensure_animation();
            }
            self.stack_drag = Some(sdrag);
            if sdrag.active {
                self.request_drag_frame();
            }
            return;
        }

        if self.edit.active() {
            self.edit_move(mx, my);
            return;
        }
        let resize_edge = self.hit_resize_edge(mx, my);
        if resize_edge != self.hovered_resize {
            self.hovered_resize = resize_edge;
            if resize_edge.is_some() {
                self.hovered_shell = None;
                self.hovered_tray = false;
                self.hovered_tray_pin = None;
                self.hovered_bin = false;
                self.hovered_stack = None;
                self.stack_hover_x = None;
                self.hovered_widget = None;
                self.hover_mouse_x = None;
                self.hovered_idx = None;
                self.sync_preview_hover();
                self.ensure_animation();
                self.update_visuals();
            }
        }
        if resize_edge.is_some() {
            self.cancel_widget_hover();
            return;
        }

        let over_scroll = self.hit_scroll_button(mx, my);
        if over_scroll != self.hovered_scroll {
            let previous_widget = self.hovered_widget.clone();
            self.hovered_scroll = over_scroll;
            if over_scroll.is_some() {
                self.hovered_shell = None;
                self.hovered_tray = false;
                self.hovered_tray_pin = None;
                self.hovered_bin = false;
                self.hovered_stack = None;
                self.stack_hover_x = None;
                self.hovered_widget = None;
                self.hovered_widget_sub = None;
                self.hover_mouse_x = None;
                self.hovered_idx = None;
                self.sync_preview_hover();
                if previous_widget.is_some() {
                    let pressed_widget = self.pressed_widget.clone();
                    self.repaint_widget_interaction(
                        previous_widget.as_deref(),
                        pressed_widget.as_deref(),
                    );
                }
            }
            self.ensure_animation();
            self.update_visuals();
        }
        if over_scroll.is_some() {
            self.cancel_widget_hover();
            return;
        }

        // `End` / `InWidgets` place the Start button inside the trailing group,
        // so shell hit testing must precede the widget/tray boxes to win ties.
        if let Some(shell) = self.hit_shell_button(mx, my) {
            // Only the lead shell group shares the app fisheye. A Start button
            // placed `AfterApps` / `InWidgets` is a non-magnified zone: hovering
            // it must not start (or drag) an app arch (P1-6).
            let magnifies = shell != ShellButton::Start
                || layout::start_strip_group(&self.settings) == layout::StartStripGroup::Head;
            let pointer = magnifies.then_some(main);
            let changed = self.hovered_shell != Some(shell)
                || match (self.hover_mouse_x, pointer) {
                    (Some(prev), Some(next)) => (prev - next).abs() >= 0.75,
                    (None, None) => false,
                    _ => true,
                };
            self.hovered_shell = Some(shell);
            self.hovered_stack = None;
            self.stack_hover_x = None;
            if magnifies {
                self.begin_hover_session();
            }
            // Shell hover feeds the same fisheye pointer as app icons: the shell
            // glyphs then magnify around the pointer instead of staying at 1.0.
            self.hover_mouse_x = pointer;
            self.hovered_idx = None;
            self.sync_preview_hover();
            if changed {
                self.ensure_animation();
                self.update_visuals();
            }
            return;
        }

        let sm = self.live_scroll_metrics();
        let (tray_rc, bin_rc, wrects) = self.right_widget_rects_dips();
        let over_tray = self.hit_rect_in_dock_viewport(&sm, tray_rc, mx, my);
        let over_tray_pin = self.hit_tray_pin(tray_rc, mx, my);
        let over_bin = self.hit_rect_in_dock_viewport(&sm, bin_rc, mx, my);
        let over_stack = self.hit_stack(mx, my);
        if over_stack != self.hovered_stack
            || (over_stack.is_some()
                && self
                    .stack_hover_x
                    .is_none_or(|prev| (prev - main).abs() >= 0.75))
        {
            let entered = over_stack != self.hovered_stack;
            self.hovered_stack = over_stack;
            self.stack_hover_x = over_stack.map(|_| main);
            if over_stack.is_some() {
                self.hovered_shell = None;
                self.begin_hover_session();
                self.hover_mouse_x = Some(main);
                self.hovered_idx = None;
                self.sync_preview_hover();
            }
            self.ensure_animation();
            if entered {
                self.update_visuals();
            }
        }
        if over_stack.is_some() {
            self.cancel_widget_hover();
            if self.hovered_tray
                || self.hovered_tray_pin.is_some()
                || self.hovered_bin
                || self.hovered_widget.is_some()
            {
                let previous_widget = self.hovered_widget.clone();
                self.hovered_tray = false;
                self.hovered_tray_pin = None;
                self.hovered_bin = false;
                self.hovered_widget = None;
                self.hovered_widget_sub = None;
                if previous_widget.is_some() {
                    let pressed_widget = self.pressed_widget.clone();
                    self.repaint_widget_interaction(
                        previous_widget.as_deref(),
                        pressed_widget.as_deref(),
                    );
                    // Lets a chip that was open close again.
                    self.ensure_animation();
                }
                self.update_visuals();
            }
            return;
        }
        let over_widget_hit = wrects
            .iter()
            .find(|(_, rc)| self.hit_rect_in_dock_viewport(&sm, Some(*rc), mx, my))
            .copied();
        let over_widget_index = over_widget_hit.map(|(index, _)| index);
        let widget_hover_matches =
            over_widget_index.map_or(self.hovered_widget.is_none(), |index| {
                self.widget_visuals.get(index).is_some_and(|widget| {
                    self.hovered_widget.as_deref() == Some(widget.id.as_str())
                })
            });
        let over_widget_sub = (!layout::is_vertical(effective_edge(&self.settings)))
            .then_some(over_widget_hit)
            .flatten()
            .and_then(|(index, rc)| {
                let id = self.widget_visuals.get(index)?.id.as_str();
                let ((rel_x, _), (width, h)) = self.chip_point(rc, mx, my);
                let width = width.max(1.0);
                let Some(w) = self.chip_body_at(index, width, rel_x) else {
                    return self
                        .tail_action_at(index, width, rel_x)
                        .map(TailAction::zone);
                };
                match id {
                    "media" => {
                        let has_media = !self.widget_runtime.media_snapshot().title.is_empty();
                        widgets::media_button_at(&self.settings, w, h.max(1.0), has_media, rel_x)
                            .map(|(sub, _)| sub)
                    }
                    // Wi-Fi and Bluetooth (each with a picker chevron), Night light and the
                    // Control Center chevron (`5`).
                    "quicksettings" => Some(layout::quick_settings_zone(
                        rel_x,
                        w,
                        &self.settings.quick_settings_order(),
                    )),
                    "screenshot" => Some(opentaskbar_ui::chip_look::capture_zone(
                        widgets::capture_look(&self.settings),
                        rel_x,
                        w,
                    )),
                    "bluetoothbattery" => {
                        self.widget_runtime
                            .bluetooth_tile_at_for(&self.settings, rel_x, w)
                    }
                    _ => None,
                }
            });
        let over_control = over_widget_hit.is_some_and(|(index, rc)| {
            let (point, size) = self.chip_point(rc, mx, my);
            self.on_chip_control(index, point, size)
        });
        let control_crossed = self.personal.set_over_control(over_control);
        if over_tray != self.hovered_tray
            || over_tray_pin != self.hovered_tray_pin
            || over_bin != self.hovered_bin
            || !widget_hover_matches
            || over_widget_sub != self.hovered_widget_sub
        {
            let previous_widget = self.hovered_widget.clone();
            let widget_changed =
                !widget_hover_matches || over_widget_sub != self.hovered_widget_sub;
            self.hovered_tray = over_tray;
            self.hovered_tray_pin = over_tray_pin;
            self.hovered_bin = over_bin;
            self.hovered_widget = over_widget_index
                .and_then(|index| self.widget_visuals.get(index).map(|wv| wv.id.clone()));
            self.hovered_widget_sub = over_widget_sub;
            if over_tray || over_tray_pin.is_some() || over_bin || over_widget_index.is_some() {
                self.hovered_shell = None;
                self.hover_mouse_x = None;
                self.hovered_idx = None;
                self.sync_preview_hover();
            }
            if widget_changed {
                let pressed_widget = self.pressed_widget.clone();
                self.repaint_widget_interaction(
                    previous_widget.as_deref(),
                    pressed_widget.as_deref(),
                );
            }
            self.ensure_animation();
            self.update_visuals();
        }
        if control_crossed {
            self.sync_chip_expand();
        }
        self.sync_widget_hover(mx, my);
        if over_tray || over_tray_pin.is_some() || over_bin || over_widget_index.is_some() {
            return;
        }

        if self.app_fisheye_continues(mx, my) {
            if self.hovered_shell.is_some() {
                self.hovered_shell = None;
                self.pressed_shell = None;
            }
            if self
                .hover_mouse_x
                .is_some_and(|prev| (prev - main).abs() < 0.75)
            {
                return;
            }
            let prev_idx = self.hovered_idx;
            // Freeze the resting layout for this hover session (P0-3/P1-5).
            self.begin_hover_session();
            self.hover_mouse_x = Some(main);
            self.update_hovered_index_from_mouse();
            if self.hovered_idx != prev_idx {
                self.sync_preview_hover();
                // Start the icon's mouse-over effect now, not at the next frame:
                // a pointer that crosses several icons between two frames would
                // otherwise skip the effects of the icons it passed.
                self.sync_hover_effect(Instant::now());
            }
            if fisheye_enabled(&self.settings) {
                self.ensure_animation();
            } else if self.hovered_idx != prev_idx {
                self.update_visuals();
            }
        } else if self.hovered_shell.is_some() || self.hover_mouse_x.is_some() {
            self.hovered_shell = None;
            self.hover_mouse_x = None;
            self.hovered_idx = None;
            self.hover_rest_sm = None;
            self.sync_preview_hover();
            self.ensure_animation();
            self.update_visuals();
        }
    }

    pub(crate) fn is_cursor_over_dock_hit_area(&self) -> bool {
        let mut pt = POINT { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut pt) == 0 {
                return false;
            }
            ScreenToClient(self.hwnd as HWND, &mut pt);
        }
        let mx = pt.x as f32 / self.dpi;
        let my = pt.y as f32 / self.dpi;
        self.hit_test_dips(mx, my)
    }

    /// App slot under a click point, derived from the point itself. `hit_test_dips`
    /// gates the geometry (including magnified icon rects and the Fitts edge strip)
    /// and `slot_index_at` resolves which icon, so a click works even when no
    /// `WM_MOUSEMOVE` was delivered before it.
    pub(crate) fn app_slot_at(&self, mx: f32, my: f32) -> Option<usize> {
        if self.slots.is_empty() {
            return None;
        }
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let main = self.logical_main_coordinate(axis, mx, my);
        app_slot_from_point(self.hit_test_dips(mx, my), self.slot_index_at(main))
    }

    /// Widget chip under a click point, using the same viewport-aware rect test
    /// as the down/up handlers (never the hover snapshot).
    pub(crate) fn widget_at(&self, mx: f32, my: f32) -> Option<String> {
        let sm = self.live_scroll_metrics();
        let (_, _, wrects) = self.right_widget_rects_dips();
        wrects
            .into_iter()
            .find(|(_, rc)| self.hit_rect_in_dock_viewport(&sm, Some(*rc), mx, my))
            .and_then(|(index, _)| self.widget_visuals.get(index).map(|wv| wv.id.clone()))
    }

    pub(crate) fn has_active_hover(&self) -> bool {
        self.hover_mouse_x.is_some()
            || self.hovered_idx.is_some()
            || self.hovered_shell.is_some()
            || self.hovered_tray
            || self.hovered_tray_pin.is_some()
            || self.hovered_bin
            || self.hovered_stack.is_some()
            || self.hovered_widget.is_some()
            || self.hovered_scroll.is_some()
            || self.hovered_resize.is_some()
    }

    /// True when another top-level window (a context menu, a flyout, an app
    /// window) is the one under the cursor, even though the cursor is inside
    /// the dock's rect. Our own preview popup does not count as covering.
    pub(crate) fn is_cursor_covered_by_other_window(&self) -> bool {
        let Some(pt) = self.screen_cursor() else {
            return false;
        };
        let top = unsafe { WindowFromPoint(pt) } as usize;
        // Pooled accessible children belong to this dock; they must never
        // read as a foreign window covering it.
        if top == 0 || top == self.hwnd || self.accessible.borrow().owns_window(top) {
            return false;
        }
        let over_preview = self
            .preview
            .as_deref()
            .and_then(|p| p.try_borrow().ok())
            .and_then(|p| p.window_rect())
            .is_some_and(|rc| {
                pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom
            });
        !over_preview
    }

    /// Reconciles pointer hover and animation state after drags, modal flyouts, or context menus,
    /// where `WM_MOUSELEAVE` or `WM_APP_VSYNC` may have been suppressed.
    pub(crate) fn reconcile_pointer_after_interaction(&mut self) {
        // Do NOT clear `tick_pending` here: it belongs to the VSync producer and
        // clearing it on the interaction path floods the queue with new ticks.
        if self.interaction_locked() {
            return;
        }
        // A menu/popup/window covering the dock means the pointer is no longer
        // on the dock even if it is inside its rect: decay the magnification.
        // A leave notification swallowed by the modal loop must be recovered
        // here, otherwise `tracking_mouse` pins auto-hide open forever.
        let pointer_elsewhere =
            self.is_cursor_covered_by_other_window() || !self.is_cursor_over_dock_hit_area();
        match layout::reconcile_pointer_action(
            self.has_active_hover(),
            self.tracking_mouse,
            pointer_elsewhere,
        ) {
            layout::PointerReconcile::Leave => self.handle_mouse_leave(),
            layout::PointerReconcile::RearmTracking => self.register_mouse_leave(),
            layout::PointerReconcile::None => {}
        }
        if (self.slots.iter().any(|s| (s.scale - 1.0).abs() > 0.004)
            || self.shell_scales.iter().any(|s| (s - 1.0).abs() > 0.004)
            || (self.bin_hover_scale - 1.0).abs() > 0.004
            || self
                .stack_visuals
                .iter()
                .any(|s| (s.scale - 1.0).abs() > 0.004))
            && self.hover_mouse_x.is_none()
        {
            self.ensure_animation();
        }
    }

    pub(crate) fn handle_mouse_leave(&mut self) {
        self.last_dock_scroll_at = None;
        self.tracking_mouse = false;
        self.pointer_over_content = false;
        // Re-entry at the same coordinates must run hit testing again.
        self.last_mouse_move = None;
        // A slider capture keeps the panel open; `on_leave` is a no-op while captured.
        self.cancel_widget_hover();
        self.edit_mouse_leave();
        if self.interaction_locked() {
            return;
        }
        self.hover_mouse_x = None;
        self.hovered_idx = None;
        let previous_widget = self.hovered_widget.clone();
        let previous_press = self.pressed_widget.clone();
        self.hovered_shell = None;
        self.hovered_tray = false;
        self.hovered_tray_pin = None;
        self.hovered_bin = false;
        self.hovered_stack = None;
        self.pressed_stack = None;
        self.stack_hover_x = None;
        // The hover session ends: the next one re-freezes the resting layout.
        self.hover_rest_sm = None;
        self.hovered_widget = None;
        self.hovered_widget_sub = None;
        self.hovered_scroll = None;
        self.hovered_resize = None;
        self.pressed_shell = None;
        self.pressed_tray = false;
        self.pressed_tray_pin = None;
        self.pressed_bin = false;
        self.pressed_widget = None;
        self.pressed_scroll = None;
        self.scroll_pan = None;
        self.pressed_idx = None;
        if previous_widget.is_some() || previous_press.is_some() {
            self.repaint_widget_interaction(previous_widget.as_deref(), previous_press.as_deref());
        }
        self.schedule_preview_hide();
        self.evaluate_auto_hide();
        // Leaving content always shrinks the input region back to the pill so
        // the app above the empty headroom can be clicked immediately.
        self.sync_input_region();
        if self.settings.auto_hide != AutoHideMode::Disabled {
            unsafe {
                SetTimer(
                    self.hwnd as HWND,
                    TIMER_HIDE_DELAY,
                    layout::AUTOHIDE_DELAY_MS as u32,
                    None,
                );
            }
        }
        self.ensure_animation();
        self.update_visuals();
    }

    /// Pointer-down snapshot for a shell button. The Start decision also folds
    /// in The `was_open_at_press(now)`, which attributes a cloak that landed
    /// immediately before the click to the same gesture.
    pub(crate) fn press_shell_button(&mut self, shell: ShellButton) {
        use crate::platform::start_menu_state;
        let now = Instant::now();
        let is_search_press = shell == ShellButton::Search
            || (shell == ShellButton::Start
                && self.settings.start_action == StartButtonAction::Launcher);
        if is_search_press {
            start_menu_state::note_search_press(now);
            let was_open = self.search_open_on_this_dock(now);
            self.pressed_shell_search_was_open = was_open;
            if !was_open {
                let foreground = unsafe { GetForegroundWindow() } as usize;
                let target = restore_target_for_press(
                    foreground,
                    start_menu_state::search_window(),
                    self.hwnd,
                );
                if target != 0 {
                    self.start_restore_hwnd = target;
                }
            }
        } else if shell == ShellButton::Start {
            // Capture the *resting* Start button rect - the same cell that is
            // painted and that `refresh_shell_button_anchors` publishes, never a
            // magnified/pressed one - so the menu cannot shift by the hover scale
            // or pill-width delta. `on_opened` resolves it through the clicked dock.
            let anchor = self.shell_button_screen_anchor(ShellButton::Start);
            start_menu_state::note_press_with_owner(now, self.hwnd, anchor);
            // Avoid synchronous full-system `EnumProcesses` (`find_start_window`)
            // on `WM_LBUTTONDOWN`, which freezes the dock UI thread on Windows 10
            // and causes capture loss. `start_menu_state` tracks Start via hooks
            // and a lightweight live check.
            let was_open = start_menu_state::is_open() || start_menu_state::was_open_at_press(now);
            self.pressed_shell_start_was_open = was_open;
            if !was_open {
                let foreground = unsafe { GetForegroundWindow() } as usize;
                let target = restore_target_for_press(
                    foreground,
                    start_menu_state::start_window(),
                    self.hwnd,
                );
                if target != 0 {
                    self.start_restore_hwnd = target;
                }
            }
        }
        self.pressed_shell = Some(shell);
        self.ensure_animation();
        self.update_visuals();
    }

    pub(crate) fn handle_lbutton_down(&mut self, mx: f32, my: f32) {
        // A fresh press edge ends any pending Escape release swallow.
        clear_escape_click_latch();
        self.hide_preview_now();
        // Remember the real app under the flyout before any modal takes focus.
        let foreground = unsafe { GetForegroundWindow() } as usize;
        let target = restore_target_for_press(
            foreground,
            crate::platform::start_menu_state::start_window(),
            self.hwnd,
        );
        self.flyout_focus_return = if target == 0 {
            self.start_restore_hwnd
        } else {
            target
        };
        self.note_external_foreground();
        acquire_capture(self.hwnd as HWND, CAP_LEFT);
        if self.edit_down(mx, my) {
            return;
        }
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let main = self.logical_main_coordinate(axis, mx, my);
        if let Some(edge) = self.hit_resize_edge(mx, my) {
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
            }
            let (_, _, pill_w, pill_h) = self.live_pill_geometry();
            let vertical = layout::is_vertical(effective_edge(&self.settings));
            self.resize_drag = Some(ResizeDragState {
                edge,
                start_screen_x: pt.x,
                start_screen_y: pt.y,
                start_width_dips: if vertical { pill_h } else { pill_w },
            });
            return;
        }
        if let Some(is_next) = self.hit_scroll_button(mx, my) {
            self.pressed_scroll = Some(is_next);
            self.update_visuals();
            return;
        }
        // Trailing Start (`End` / `InWidgets`) shares a box with widgets/tray.
        if let Some(shell) = self.hit_shell_button(mx, my) {
            self.press_shell_button(shell);
            return;
        }
        let sm = self.live_scroll_metrics();
        let (tray_rc, bin_rc, wrects) = self.right_widget_rects_dips();
        if let Some(index) = self.hit_stack(mx, my) {
            self.pressed_stack = Some(index);
            if let Some(&rect) = self.stack_rects_dips().get(index) {
                let (main_start, main_end) = axis.main_span(rect);
                self.stack_drag = Some(StackDragState {
                    origin_x: main,
                    current_x: main,
                    grab_offset_x: main - (main_start + main_end) * 0.5,
                    active: false,
                    from_index: index,
                });
                self.begin_content_order_drag(layout::ContentItem::Stack(index), main);
            }
            self.ensure_animation();
            self.update_visuals();
            return;
        }
        if let Some(index) = self.hit_tray_pin(tray_rc, mx, my) {
            self.pressed_tray_pin = self.active_tray_pins.get(index).cloned();
            self.tray_drag = Some(TrayDragState {
                origin_x: main,
                current_x: main,
                grab_offset_x: 0.0,
                active: false,
            });
            self.ensure_animation();
            self.update_visuals();
            return;
        }
        if self.hit_rect_in_dock_viewport(&sm, tray_rc, mx, my) {
            self.pressed_tray = true;
            self.arm_tray_drag(main, tray_rc);
            self.ensure_animation();
            self.update_visuals();
            return;
        }
        if self.hit_rect_in_dock_viewport(&sm, bin_rc, mx, my) {
            self.pressed_bin = true;
            self.ensure_animation();
            self.update_visuals();
            return;
        }
        if let Some((widget_index, rc)) = wrects
            .iter()
            .find(|(_, rc)| self.hit_rect_in_dock_viewport(&sm, Some(*rc), mx, my))
            .copied()
        {
            let Some(wid) = self
                .widget_visuals
                .get(widget_index)
                .map(|wv| wv.id.clone())
            else {
                return;
            };
            let (main_start, main_end) = axis.main_span(rc);
            if wid == "media" && self.begin_media_scrub(widget_index, rc, mx, my) {
                return;
            }
            self.pressed_widget = Some(wid.clone());
            self.widget_drag = Some(WidgetDragState {
                origin_x: main,
                origin_cross: if layout::is_vertical(effective_edge(&self.settings)) {
                    mx
                } else {
                    my
                },
                current_x: main,
                grab_offset_x: main - (main_start + main_end) * 0.5,
                active: false,
                from_index: widget_index,
            });
            self.begin_content_order_drag(layout::ContentItem::Widget(widget_index), main);
            // Explicit click wins over the post-flyout suppression window.
            self.widget_runtime.hover.clear_suppression();
            // Hold the coordinator in `Captured` for the duration of the press so a
            // WM_MOUSELEAVE or gap-crossing cannot collapse the panel mid-interaction.
            let slider_id = u32::from(self.hovered_widget_sub.unwrap_or(0)) + 1;
            self.widget_runtime
                .hover
                .begin_slider_capture(wid.as_str(), slider_id);
            self.hover_capture_id = Some(wid);
            self.refresh_widgets_throttled();
            self.update_visuals();
            return;
        }

        if let Some(idx) = self.app_slot_at(mx, my) {
            let center = self.live_slot_center_x(idx);
            self.pressed_idx = Some(idx);
            self.drag = Some(DragState {
                idx,
                start_x: main,
                start_cross: if layout::is_vertical(effective_edge(&self.settings)) {
                    mx
                } else {
                    my
                },
                current_x: main,
                grab_offset_x: main - center,
                active: false,
                ghost_external: false,
                shift_at_press: win32::is_shift_down(),
                merge_candidate: None,
                merge_target: None,
            });
            self.begin_content_order_drag(layout::ContentItem::App(idx), main);
            self.ensure_animation();
            self.update_visuals();
        }
    }

    /// Arms a drag of the background-apps group from the overflow button.
    fn arm_tray_drag(&mut self, main: f32, tray: Option<DipRect>) {
        let Some(tray) = tray else {
            return;
        };
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (_, group_end) = axis.main_span(tray);
        let group_center = group_end - self.tray_group_width() * 0.5;
        self.tray_drag = Some(TrayDragState {
            origin_x: main,
            current_x: main,
            grab_offset_x: main - group_center,
            active: false,
        });
        self.begin_content_order_drag(layout::ContentItem::Tray, main);
    }

    fn search_open_on_this_dock(&self, now: Instant) -> bool {
        use crate::platform::start_menu_state;
        let hwnd = opentaskbar_shell::flyout_reposition::find_search_window()
            .unwrap_or_else(start_menu_state::search_window);
        hwnd != 0
            && win32::is_window_on_monitor(hwnd, self.monitor.handle)
            && (start_menu_state::search_is_open()
                || start_menu_state::search_was_open_at_press(now))
    }

    /// Keep light-dismiss tied to the display where the press started.
    pub(crate) fn toggle_search_menu(&mut self) {
        use crate::platform::start_menu_state;
        let was_open = std::mem::take(&mut self.pressed_shell_search_was_open)
            || self.search_open_on_this_dock(Instant::now());
        if was_open {
            let hwnd = opentaskbar_shell::flyout_reposition::find_search_window()
                .unwrap_or_else(start_menu_state::search_window);
            if hwnd != 0 && !win32::is_window_on_monitor(hwnd, self.monitor.handle) {
                return;
            }
            opentaskbar_shell::taskbar::cancel_search_open();
            if hwnd != 0 && !opentaskbar_shell::flyout_reposition::close_search(hwnd) {
                return;
            }
            start_menu_state::reset_search();
            restore_app_foreground(self.start_restore_hwnd, hwnd);
            return;
        }
        // The queued refresh runs after this handler. The cached Search host
        // needs the current button cell before the opening chord is sent.
        let anchor = self.shell_button_screen_anchor(ShellButton::Search);
        if anchor_is_valid(anchor) {
            publish_shell_button_anchor(self.hwnd, FlyoutKind::Search, anchor);
        }
        self.request_flyout_anchor(FlyoutKind::Search);
        // Pre-position the cloaked Search window (it persists between
        // opens) before the open chord uncloaks it at its resting rect,
        // the Start pattern. The queued stability worker still verifies
        // and corrects for content-driven size changes afterwards.
        let (sl, st, sr, sb) = crate::dock::shell_button_anchor_for(self.hwnd, FlyoutKind::Search);
        let _ = opentaskbar_shell::flyout_reposition::apply_cached_search_window(
            opentaskbar_shell::flyout_reposition::Anchor {
                left: sl,
                top: st,
                right: sr,
                bottom: sb,
            },
        );
        opentaskbar_shell::taskbar::open_search_with_owner(self.hwnd);
    }

    /// Start button toggle: a press that found Start open dismisses it and
    /// returns focus to the previously active app; otherwise the Start flyout is
    /// opened through the shell (`SC_TASKLIST`) and anchored by `on_opened`.
    pub(crate) fn toggle_start_menu(&mut self, from_winkey: bool) {
        use crate::platform::start_menu_state;
        // The Windows key always means Start itself; the Launcher remap is a
        // Start-*button* preference and must not hijack the keyboard path.
        if !from_winkey && self.settings.start_action == StartButtonAction::Launcher {
            self.pressed_shell_start_was_open = false;
            self.toggle_search_menu();
            return;
        }
        let now = Instant::now();
        if !start_toggle_allowed(self.start_toggle_last, now) {
            self.pressed_shell_start_was_open = false;
            return;
        }
        self.start_toggle_last = Some(now);
        // The was_open_at_press folds a cloak that landed immediately before
        // the click into the down snapshot; a live re-query here would turn a
        // dismiss into a reopen after the cloak.
        let was_open =
            self.pressed_shell_start_was_open || start_menu_state::was_open_at_press(now);
        if was_open {
            // Prefer the live visible Start HWND over a cached auxiliary handle
            // from cloak hooks so Win11 actually receives the dismiss ESC.
            let hwnd = opentaskbar_shell::flyout_reposition::find_start_window()
                .unwrap_or_else(start_menu_state::start_window);
            if hwnd != 0 {
                let restore_hwnd = self.start_restore_hwnd;
                match opentaskbar_shell::flyout_reposition::close_start(hwnd, move || {
                    crate::platform::start_menu_state::mark_closed_window(hwnd);
                    restore_app_foreground(restore_hwnd, hwnd);
                }) {
                    opentaskbar_shell::flyout_reposition::StartCloseResult::Verified
                    | opentaskbar_shell::flyout_reposition::StartCloseResult::Scheduled => {}
                    opentaskbar_shell::flyout_reposition::StartCloseResult::Failed => {
                        opentaskbar_core::log::warn(
                            "Start close was not verified; preserving the open state.",
                        );
                    }
                }
            }
            // A failed close must keep the verified open state intact. The cloak
            // hook or verified close worker alone clears shell state.
            return;
        }
        // `handle_lbutton_up` refreshes resting anchors before reaching
        // here; republishing the press-time rect keeps them idempotent (both
        // come from the resting layout) and never lets a stale registry entry
        // win if the refresh was skipped.
        let (owner, clicked) = start_menu_state::pressed_start_anchor();
        if owner == self.hwnd && clicked.2 > clicked.0 && clicked.3 > clicked.1 {
            publish_shell_button_anchor(self.hwnd, FlyoutKind::Start, clicked);
        }
        // Pre-position the cached Start canvas while it is still cloaked,
        // before the open syscommand below uncloaks it at its centered
        // resting origin. Anchored opens then never flash the centered
        // panel; opens without a usable cache keep the regular worker path.
        let press_anchor = if owner == self.hwnd && clicked.2 > clicked.0 && clicked.3 > clicked.1 {
            clicked
        } else {
            crate::dock::shell_button_anchor_for(self.hwnd, FlyoutKind::Start)
        };
        let _ = opentaskbar_shell::flyout_reposition::apply_cached_start_canvas(
            opentaskbar_shell::flyout_reposition::Anchor {
                left: press_anchor.0,
                top: press_anchor.1,
                right: press_anchor.2,
                bottom: press_anchor.3,
            },
        );
        // `open_start_via_syscommand` already verifies the open and falls
        // back to VK_LWIN internally - a second chord here would toggle it
        // straight back closed.
        let _ = opentaskbar_shell::flyout_reposition::open_start_via_syscommand(self.hwnd);
        self.pressed_shell_start_was_open = false;
    }

    fn finish_widget_surface_transfer(&mut self) -> bool {
        let Some(source) = widget_transfer::source() else {
            return false;
        };
        if source.surface != WidgetTransferSurface::Dock || source.hwnd != self.hwnd {
            return false;
        }
        let Some(point) = drag_input::drop_point().or_else(|| {
            let mut point = POINT::default();
            // SAFETY: GetCursorPos writes the current physical screen point to a local value.
            (unsafe { GetCursorPos(&raw mut point) } != 0).then_some(point)
        }) else {
            widget_transfer::cancel();
            self.cancel_widget_or_stack_drag();
            self.finish_widget_pointer_capture();
            self.release_capture(CAP_LEFT);
            self.update_visuals();
            return true;
        };
        let target = widget_transfer::target_at(point);
        if target.as_ref().is_some_and(|target| {
            target.surface == WidgetTransferSurface::Dock && target.hwnd == self.hwnd
        }) {
            // Same-surface reorder continues through the established content
            // order state machine below.
            widget_transfer::cancel();
            return false;
        }

        let drop = widget_transfer::finish(point);
        let previous_settings = self.settings.clone();
        let changed = drop.as_ref().is_some_and(|drop| {
            widget_transfer::apply_drop(&mut self.settings, &self.settings_baseline, drop)
        });
        self.widget_drag.take();
        self.pressed_widget = None;
        self.cancel_content_order_drag();
        self.finish_widget_pointer_capture();
        self.release_capture(CAP_LEFT);
        if changed {
            if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                self.settings = previous_settings;
                opentaskbar_core::log::error(format!(
                    "Could not save cross-surface widget drop: {error}"
                ));
            } else {
                self.reload_settings_live();
                if self.reload_msg != 0 {
                    unsafe {
                        let _ = PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0);
                    }
                }
            }
        }
        self.update_visuals();
        true
    }

    pub(crate) fn handle_lbutton_up(&mut self, mx: f32, my: f32) {
        if self.edit_up(mx, my) {
            return;
        }
        if widget_transfer::active()
            && widget_transfer::source().is_some_and(|source| {
                source.surface == WidgetTransferSurface::Dock && source.hwnd == self.hwnd
            })
            && self.finish_widget_surface_transfer()
        {
            return;
        }
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let phys_main = axis.main_coordinate(mx, my);
        let main = self.logical_main_coordinate(axis, mx, my);
        if let Some(scrub) = self.media_scrub.take() {
            self.release_capture(CAP_LEFT);
            self.widget_runtime
                .finish_media_drag(Some(scrub.ratio_at(phys_main)));
            self.refresh_widgets();
            self.update_visuals();
            return;
        }
        // Snapshot whether this gesture started on the dock before the handlers
        // below take the individual press fields. It guards the up-path fallback
        // so a release over an icon never activates it after a press that began
        // outside the dock.
        let had_dock_press = self.resize_drag.is_some()
            || self.drag.is_some()
            || self.widget_drag.is_some()
            || self.stack_drag.is_some()
            || self.tray_drag.is_some()
            || self.pressed_scroll.is_some()
            || self.pressed_shell.is_some()
            || self.pressed_stack.is_some()
            || self.pressed_tray_pin.is_some()
            || self.pressed_tray
            || self.pressed_bin
            || self.pressed_widget.is_some()
            || self.pressed_idx.is_some();
        if self.resize_drag.take().is_some() {
            self.release_capture(CAP_LEFT);
            if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                opentaskbar_core::log::error(format!("Could not save dock size: {error}"));
            }
            // Snap quantized SpatialGlass surfaces to the final resized pill width.
            self.update_visuals();
            return;
        }
        if let Some(is_next) = self.pressed_scroll.take() {
            self.release_capture(CAP_LEFT);
            if self.hit_scroll_button(mx, my) == Some(is_next) {
                self.scroll_by_step(is_next);
            }
            self.update_visuals();
            return;
        }
        // Shell buttons are resolved before widgets/tray so a trailing Start
        // button cannot be swallowed by an overlapping widget chip.
        if let Some(shell) = self.pressed_shell.take() {
            self.release_capture(CAP_LEFT);
            if self.animations_effective() {
                let i = shell.index();
                self.shell_press_scales[i] = self.shell_press_scales[i].min(0.92);
                self.shell_press_vels[i] = self.shell_press_vels[i].min(-1.8);
            }
            self.ensure_animation();
            self.update_visuals();
            if self.hit_shell_button(mx, my) == Some(shell) {
                self.invoke_shell_button(shell);
            }
            return;
        }
        let sm = self.live_scroll_metrics();
        let (tray_rc, bin_rc, wrects) = self.right_widget_rects_dips();
        if self.stack_drag.is_some_and(|drag| drag.active)
            || self.widget_drag.is_some_and(|drag| drag.active)
            || self.tray_drag.is_some_and(|drag| drag.active)
        {
            self.update_content_order_drag(main);
        }
        if self.drag.is_some_and(|drag| drag.active) {
            let cross = if layout::is_vertical(effective_edge(&self.settings)) {
                mx
            } else {
                my
            };
            self.update_drag(main, cross);
        }
        let sdrag = self.stack_drag.take();
        let pressed_stack = self.pressed_stack.take();
        let wdrag = self.widget_drag.take();
        let pressed_widget = self.pressed_widget.take();
        self.release_capture(CAP_LEFT);
        if let Some(sdrag) = sdrag
            && sdrag.active
        {
            self.finish_content_order_drag();
            self.update_visuals();
            return;
        }
        if pressed_stack.is_some() {
            self.cancel_content_order_drag();
        }
        if let Some(index) = pressed_stack {
            if self.animations_effective()
                && let Some(sv) = self.stack_visuals.get_mut(index)
            {
                sv.press_scale = sv.press_scale.min(0.92);
                sv.press_vel = sv.press_vel.min(-1.8);
            }
            self.ensure_animation();
            self.update_visuals();
            if self.hit_stack(mx, my) == Some(index) {
                self.open_stack_in_explorer(index);
            }
            return;
        }
        if let Some(tdrag) = self.tray_drag.take() {
            if tdrag.active {
                if let Some(path) = self.pressed_tray_pin.take() {
                    if let Some(index) = self.hit_tray_pin(tray_rc, mx, my)
                        && let Some(target) = self.active_tray_pins.get(index).cloned()
                    {
                        self.reorder_background_pin(&path, &target);
                    } else if self.hit_rect_in_dock_viewport(&sm, tray_rc, mx, my) {
                        self.set_background_pin(&path, false);
                    }
                } else {
                    self.finish_content_order_drag();
                }
                self.update_visuals();
                return;
            }
            self.cancel_content_order_drag();
        }
        if let Some(path) = self.pressed_tray_pin.take() {
            if self.animations_effective()
                && let Some(pos) = self
                    .active_tray_pins
                    .iter()
                    .position(|p| p.eq_ignore_ascii_case(&path))
                && let Some(pin) = self.tray_pin_visuals.get_mut(pos)
            {
                pin.press_scale = pin.press_scale.min(0.92);
                pin.press_vel = pin.press_vel.min(-1.8);
            }
            self.ensure_animation();
            self.update_visuals();
            if self
                .hit_tray_pin(tray_rc, mx, my)
                .is_some_and(|index| self.active_tray_pins[index].eq_ignore_ascii_case(&path))
            {
                let double_click = std::mem::take(&mut self.tray_double_press);
                self.last_tray_click = (!double_click).then(|| path.clone());
                tray::click_pinned_app(self.hwnd, &path, double_click);
            }
            return;
        }
        if self.pressed_tray {
            self.pressed_tray = false;
            if self.animations_effective() {
                self.tray_press_scale = self.tray_press_scale.min(0.92);
                self.tray_press_vel = self.tray_press_vel.min(-1.8);
            }
            self.ensure_animation();
            self.update_visuals();
            if !self.hover_flyout_open
                && let Some(rc) = tray_rc
                && self.hit_rect_in_dock_viewport(&sm, Some(rc), mx, my)
            {
                self.open_background_apps_menu(rc);
            }
            return;
        }
        if self.pressed_bin {
            self.pressed_bin = false;
            let clicked = self.hit_rect_in_dock_viewport(&sm, bin_rc, mx, my);
            if self.animations_effective() {
                let (squish, push) = tap_impulse(self.icon_animations.press_depth);
                self.bin_press_scale = self.bin_press_scale.min(squish);
                self.bin_press_vel = self.bin_press_vel.min(push);
                if clicked {
                    self.bin_bounce_started = Some(Instant::now());
                }
            }
            self.ensure_animation();
            self.update_visuals();
            if clicked {
                self.launch_app_on_dock("shell:RecycleBinFolder".to_owned(), None, false);
            }
            return;
        }
        if let Some(wdrag) = wdrag
            && wdrag.active
        {
            if let Some(wv) = self.widget_visuals.get(wdrag.from_index) {
                wv.set_chip_opacity(1.0);
                wv.bg.hide();
            }
            self.finish_content_order_drag();
            self.update_visuals();
            return;
        }
        if pressed_widget.is_some() {
            self.cancel_content_order_drag();
        }
        if let Some(wid) = pressed_widget {
            let stopped_blink = self.clear_ai_reset_alert(&wid);
            self.update_visuals();
            // The click that stops the reset blink acknowledges it; it must not
            // also bring Claude to the front.
            if stopped_blink && widgets::telemetry::chip_click_opens_claude(&wid, &self.settings) {
                return;
            }
            // The click that merely dismisses a flyout must not re-open it.
            if self
                .widget_runtime
                .hover
                .is_suppressed(&wid, Instant::now())
            {
                self.widget_runtime.hover.clear_suppression();
                if self.flyout_focus_return != 0 {
                    restore_app_foreground(self.flyout_focus_return, 0);
                    self.flyout_focus_return = 0;
                }
                return;
            }
            if let Some((index, rc)) = wrects.iter().find(|(index, rc)| {
                self.widget_visuals
                    .get(*index)
                    .is_some_and(|widget| widget.id == wid.as_str())
                    && self.hit_rect_in_dock_viewport(&sm, Some(*rc), mx, my)
            }) {
                let ((rel_x, rel_y), (full_width, height)) = self.chip_point(*rc, mx, my);
                let (full_width, height) = (full_width.max(1.0), height.max(1.0));
                let width = self.chip_body_dips(*index, full_width);
                let on_details = self.chip_body_at(*index, full_width, rel_x).is_none();
                let vertical = layout::is_vertical(effective_edge(&self.settings));
                // N6: the Media chip's album art cycles between SMTC sessions.
                if wid == "media"
                    && !vertical
                    && !on_details
                    && widgets::media_art_at(
                        &self.settings,
                        &self.widget_runtime.media_snapshot(),
                        width,
                        height,
                        rel_x,
                    )
                {
                    dynamic_island::cycle_media_session_async();
                    self.refresh_widgets_throttled();
                    self.update_visuals();
                    return;
                }
                // Dismiss any active flyout/tooltip and clear pending focus return
                // before launching the native snipping overlay so nothing steals
                // foreground back from ScreenClippingHost.
                if wid == "screenshot" {
                    crate::ui::flyout::dismiss_active_flyout();
                    self.hide_tooltip_for_flyout();
                    self.flyout_focus_return = 0;
                }
                let tail_action = self.tail_action_at(*index, full_width, rel_x);
                let outcome = if let Some(action) = tail_action {
                    self.press_tail_action(&wid, action)
                } else if wid == "screenshot" && on_details {
                    // The name of the last capture is not a button.
                    widgets::DirectClickOutcome::Handled
                } else if wid == "awake" {
                    if vertical {
                        widgets::DirectClickOutcome::OpenFlyout
                    } else {
                        self.widget_runtime.handle_awake_click(
                            rel_x,
                            rel_y,
                            width,
                            height,
                            &self.settings,
                        )
                    }
                } else if wid == "media" {
                    if vertical {
                        self.widget_runtime
                            .handle_vertical_media_click(rel_x, width)
                    } else if on_details {
                        // Like the title: no button, no flyout.
                        widgets::DirectClickOutcome::Handled
                    } else {
                        self.widget_runtime
                            .handle_media_click(rel_x, width, height, &self.settings)
                    }
                } else {
                    let rel_x = if wid == "screenshot" && !vertical {
                        layout::screenshot_click_x(
                            widgets::capture_look(&self.settings),
                            rel_x,
                            width,
                        )
                    } else if wid == "quicksettings" && !vertical {
                        let order = self.settings.quick_settings_order();
                        let zone = layout::quick_settings_zone(rel_x, width, &order);
                        layout::quick_settings_click_x(zone, width)
                    } else {
                        layout::widget_direct_click_x(wid.as_str(), rel_x, vertical)
                    };
                    self.widget_runtime.handle_direct_click(
                        wid.as_str(),
                        rel_x,
                        width,
                        &mut self.settings,
                    )
                };
                match outcome {
                    widgets::DirectClickOutcome::SettingsChanged => {
                        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                            opentaskbar_core::log::error(format!(
                                "Could not save widget settings: {error}"
                            ));
                        }
                        self.reload_settings_live();
                    }
                    widgets::DirectClickOutcome::Handled => {
                        let _ = self.refresh_widgets();
                        self.update_visuals();
                    }
                    widgets::DirectClickOutcome::Failed => {
                        self.update_visuals();
                    }
                    widgets::DirectClickOutcome::OpenFlyout
                    | widgets::DirectClickOutcome::OpenNetworkFlyout(_) => {
                        crate::ui::flyout::set_next_hover_anchor(None);
                        let flyout_id = match outcome {
                            widgets::DirectClickOutcome::OpenNetworkFlyout(
                                widgets::NetworkPickerFocus::Wifi,
                            ) => "quicknetworkwifi",
                            widgets::DirectClickOutcome::OpenNetworkFlyout(
                                widgets::NetworkPickerFocus::Bluetooth,
                            ) => "quicknetworkbt",
                            _ => wid.as_str(),
                        };
                        let changed = self.open_widget_flyout_at(flyout_id, *rc);
                        if changed {
                            if let Err(error) =
                                self.save_settings_change(&settings::settings_path())
                            {
                                opentaskbar_core::log::error(format!(
                                    "Could not save widget settings: {error}"
                                ));
                            }
                            self.reload_settings_live();
                        } else {
                            let _ = self.refresh_widgets();
                            self.update_visuals();
                        }
                    }
                }
            }
            return;
        }
        // The hook can deliver the release after Shift has already gone up.
        // Only the originating dock's matching app press can carry that intent.
        let shift_pressed = self.drag.is_some_and(|drag| {
            !drag.active && drag.shift_at_press && self.pressed_idx == Some(drag.idx)
        });
        let was_drag = self.finish_drag();
        // Re-hit-test on release like every other target: a modal, a slot list
        // refresh or an auto-hide slide can invalidate the press snapshot, while
        // `hovered_idx` alone is never a valid click target.
        let clicked_idx = self
            .pressed_idx
            .take()
            .or_else(|| had_dock_press.then(|| self.app_slot_at(mx, my)).flatten());
        if was_drag {
            self.ensure_animation();
            self.update_visuals();
            return;
        }

        if let Some(idx) = clicked_idx
            && let Some(slot) = self.slots.get_mut(idx)
        {
            let group_index = slot.group_index;
            let shift_down = win32::is_shift_down();
            let shift = shift_pressed || shift_down;
            let ctrl = shift_down && win32::is_ctrl_down();
            let hwnds = slot.hwnds();
            let launch_path = slot.launch_path.clone();
            let identities: Vec<(usize, u32)> =
                slot.windows.iter().map(|w| (w.hwnd, w.pid)).collect();
            let animations_on = effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            );
            if animations_on {
                // Inject crisp tap impulse so ultra-fast clicks always feel tactile.
                let (squish, push) = tap_impulse(self.icon_animations.press_depth);
                slot.press_scale = slot.press_scale.min(squish);
                slot.press_vel = slot.press_vel.min(push);
                if hwnds.is_empty() || shift {
                    // Cold launch or Shift+click new instance: 2-arc parabolic gravity bounce.
                    slot.bounce_started = Some(Instant::now());
                    slot.bounce_kind = BounceKind::Launch;
                } else if hwnds.len() == 1 && unsafe { IsIconic(hwnds[0] as HWND) != 0 } {
                    // Restoring a minimized window: crisp 0.26s hop.
                    slot.bounce_started = Some(Instant::now());
                    slot.bounce_kind = BounceKind::Restore;
                } else {
                    // Already-running visible window click: no full launch bounce.
                    slot.bounce_started = None;
                }
            }
            self.ensure_animation();
            self.update_visuals();

            if let Some(gidx) = group_index {
                self.open_group_flyout(gidx, &launch_path);
                return;
            }

            // Multi-window clicks activate/cycle the app's windows directly.
            // Shift+click keeps the classic "launch a new instance" behaviour.
            // With no visible window the app may still be tray-resident:
            // wake that instance instead of executing the exe again.
            if shift || !self.activate_dock_windows(idx, &identities) {
                let wake_tray = !shift
                    && identities.is_empty()
                    && tray::try_wake_tray_resident(self.hwnd, &launch_path);
                if !wake_tray {
                    self.launch_app_on_dock(launch_path, hwnds.first().copied(), ctrl);
                }
            }
        } else {
            self.update_visuals();
        }
    }

    /// Runs a shell button's action for the pointer path and for accessible
    /// invocation. Re-publishes the resting-layout anchors first so the
    /// Start/Search flyout lands on the button even if the strip was magnified
    /// (P1-7). Kept next to `handle_lbutton_up` so both callers share one
    /// action table.
    pub(crate) fn invoke_shell_button(&mut self, shell: ShellButton) {
        self.refresh_shell_button_anchors();
        match shell {
            ShellButton::Start => self.toggle_start_menu(false),
            ShellButton::Search => self.toggle_search_menu(),
            ShellButton::TaskView => opentaskbar_shell::taskbar::open_task_view(),
            ShellButton::NotificationCenter => opentaskbar_shell::taskbar::open_notifications(),
        }
    }

    /// Middle-click target derived from the point itself, in the same
    /// precedence the handlers have always used: tray pin, widget, app slot.
    fn middle_target_at(&self, mx: f32, my: f32) -> Option<MiddlePressTarget> {
        let (tray_rc, _, _) = self.right_widget_rects_dips();
        if let Some(index) = self.hit_tray_pin(tray_rc, mx, my) {
            return Some(MiddlePressTarget::TrayPin(index));
        }
        if let Some(wid) = self.widget_at(mx, my) {
            return Some(MiddlePressTarget::Widget(wid));
        }
        self.app_slot_at(mx, my).map(MiddlePressTarget::App)
    }

    pub(crate) fn open_background_apps_menu(&mut self, rc: DipRect) {
        if self.hover_flyout_open {
            return;
        }
        let (ax, ay) = self.flyout_anchor_px(rc);
        let edge = self.dock_flyout_edge();
        self.hide_tooltip_for_flyout();
        self.hover_flyout_open = true;
        let flyout_settings = self.settings.clone();
        let owner = self.hwnd;
        let is_dark = self.is_dark;
        let pin_changes = {
            let _modal_guard = dynamic_island::ModalFlyoutGuard::enter();
            // The owner WndProc cannot borrow DockState again in the nested
            // flyout loop. Apply live tray changes through this existing borrow.
            let mut refresh_dock = |update| match update {
                tray::TrayDockUpdate::OwnerMessage {
                    message,
                    wparam,
                    lparam,
                } => {
                    self.handle_tray_owner_message(message, wparam, lparam);
                }
                tray::TrayDockUpdate::Pins(changes) => {
                    for (path, pinned) in changes {
                        self.set_background_pin(&path, pinned);
                    }
                    if self.sync_live_tray_icons() {
                        self.update_visuals();
                    }
                }
            };
            tray::open_background_apps_flyout(
                owner,
                is_dark,
                &flyout_settings,
                ax,
                ay,
                edge,
                &mut refresh_dock,
            )
        };
        self.hover_flyout_open = false;
        // Restore all wake sources after the tray flyout nested loop overwrote
        // TIMER_SCHEDULER with WakeBatch::only(WakeSource::Poll).
        self.arm_wake_timer();
        for (path, pinned) in pin_changes {
            self.set_background_pin(&path, pinned);
        }
        self.reconcile_pointer_after_interaction();
        self.update_visuals();
    }

    pub(crate) fn handle_mbutton_down(&mut self, mx: f32, my: f32) {
        self.hide_preview_now();
        // Capture on every middle press, including a non-scrollable dock: without
        // it a drag that leaves the window loses the matching WM_MBUTTONUP and
        // leaves the dock (or the shell) in a stuck press state.
        acquire_capture(self.hwnd as HWND, CAP_MIDDLE);
        // Snapshot the press target from the coordinates: `hovered_*` alone
        // is never a valid click target on release either.
        self.pressed_middle = self.middle_target_at(mx, my);
        let tray = self.right_widget_rects_dips().0;
        self.pressed_middle_tray_pin = self
            .hit_tray_pin(tray, mx, my)
            .and_then(|index| self.active_tray_pins.get(index).cloned());
        if self.pressed_middle_tray_pin.is_some() {
            return;
        }
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let main = self.logical_main_coordinate(axis, mx, my);
        if has_scroll_overflow(self.live_scroll_metrics().max_scroll) {
            self.scroll_pan = Some((main, self.scroll_offset, false));
        }
    }

    pub(crate) fn handle_mbutton_up(&mut self, mx: f32, my: f32) {
        self.hide_preview_now();
        self.release_capture(CAP_MIDDLE);
        if let Some(path) = self.pressed_middle_tray_pin.take() {
            let tray = self.right_widget_rects_dips().0;
            if self
                .hit_tray_pin(tray, mx, my)
                .and_then(|index| self.active_tray_pins.get(index))
                .is_some_and(|pin| pin == &path)
            {
                tray::middle_click_pinned_app(&path);
            }
            return;
        }
        if self
            .hit_tray_pin(self.right_widget_rects_dips().0, mx, my)
            .is_some()
        {
            return;
        }
        let pressed = self.pressed_middle.take();
        if let Some((_, _, moved)) = self.scroll_pan.take()
            && moved
        {
            return;
        }
        // Re-hit-test at the release coordinates and act only on the item
        // the press actually landed on.
        let released = self.middle_target_at(mx, my);
        if !middle_press_matches(pressed.clone(), released.clone()) {
            return;
        }
        match released {
            Some(MiddlePressTarget::TrayPin(index)) => {
                if let Some(path) = self.active_tray_pins.get(index).cloned() {
                    tray::middle_click_pinned_app(&path);
                }
            }
            // Widget chips own their middle click (mute, play/pause, lap, refresh, ...).
            Some(MiddlePressTarget::Widget(wid))
                if self
                    .widget_runtime
                    .handle_middle_click(&wid, &self.settings) =>
            {
                let _ = self.refresh_widgets();
                self.tooltip_cache = None;
                self.update_visuals();
            }
            Some(MiddlePressTarget::App(idx)) if self.app_volume_modifier() => {
                self.request_app_volume(idx, AppVolumeChange::ToggleMute);
            }
            Some(MiddlePressTarget::App(idx)) => {
                if let Some(slot) = self.slots.get_mut(idx) {
                    match self.settings.middle_click_action {
                        MiddleClickAction::NewWindow | MiddleClickAction::Unknown => {
                            if effective_animations_enabled(
                                self.settings.animations_enabled,
                                self.settings.focus_mode,
                            ) {
                                slot.bounce_started = Some(Instant::now());
                                slot.bounce_kind = BounceKind::Launch;
                            }
                            let launch_path = slot.launch_path.clone();
                            let window = slot.windows.first().map(|window| window.hwnd);
                            self.ensure_animation();
                            self.launch_app_on_dock(launch_path, window, false);
                        }
                        MiddleClickAction::CloseWindow => {
                            // A group slot combines several apps' windows;
                            // close only the primary member's, never every
                            // member's (native taskbar semantics).
                            let windows = middle_click_close_windows(
                                slot,
                                &self.settings,
                                &self.running_windows,
                            );
                            // Single-window slots get the genie close (snapshot
                            // shrinks into the icon once the window is gone);
                            // anything else keeps the immediate native close.
                            let genie_handled = matches!(windows.as_slice(), [(hwnd, pid)] if self.close_dock_window(idx, *hwnd, *pid));
                            if !genie_handled {
                                for (hwnd, pid) in windows {
                                    tracker::close_window_verified(hwnd, pid);
                                }
                            }
                        }
                        MiddleClickAction::Nothing => {}
                    }
                }
            }
            None | Some(MiddlePressTarget::Widget(_)) => {}
        }
    }

    /// Widget chip under `(mx, my)` for wheel routing. Uses the full pill height
    /// (no 6 DIP top/bottom dead band like the hover/click rects).
    pub(crate) fn wheel_widget_at(&self, mx: f32, my: f32) -> Option<String> {
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        let pill = (pill_left, pill_top, pill_left + pill_w, pill_top + pill_h);
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (cross_start, cross_end) = axis.cross_span(pill);
        let cross = if axis == layout::DockAxis::Vertical {
            mx
        } else {
            my
        };
        if cross < cross_start || cross > cross_end {
            return None;
        }
        let sm = self.live_scroll_metrics();
        let main = self.logical_main_coordinate(axis, mx, my);
        let (mx, my) = if layout::rtl_horizontal(axis) {
            (main, my)
        } else {
            (mx, my)
        };
        if main < sm.vp_left || main > sm.vp_right {
            return None;
        }
        let (_, _, rects) = self.right_widget_rects_dips();
        rects
            .into_iter()
            .find(|(_, (l, t, r, b))| mx >= *l && mx <= *r && my >= *t && my <= *b)
            .and_then(|(index, _)| self.widget_visuals.get(index).map(|wv| wv.id.clone()))
    }

    /// Pointer position on the chip in logical `rect` and the chip's size, in chip DIPs.
    fn chip_point(&self, rect: DipRect, mx: f32, my: f32) -> ((f32, f32), (f32, f32)) {
        layout::chip_point_for(
            layout::axis_for_edge(effective_edge(&self.settings)),
            opentaskbar_ui::direction::direction(),
            self.live_pill_main_span(),
            rect,
            self.widget_fit_scale(),
            (mx, my),
        )
    }

    /// Starts a seek drag when a press lands on the Media chip's timeline of a seekable item.
    fn begin_media_scrub(&mut self, index: usize, rect: DipRect, mx: f32, my: f32) -> bool {
        if layout::is_vertical(effective_edge(&self.settings)) {
            return false;
        }
        let (point, (width, height)) = self.chip_point(rect, mx, my);
        let Some(bar) = widgets::media_seek_bar_at(
            &self.settings,
            &self.widget_runtime.media_snapshot(),
            (self.chip_body_dips(index, width), height),
            point,
        ) else {
            return false;
        };
        let fit = self.widget_fit_scale();
        let scrub = MediaScrubState {
            chip_main_start: mx - point.0 * fit,
            fit,
            bar,
        };
        if !self.widget_runtime.begin_media_drag(scrub.ratio_at(mx)) {
            return false;
        }
        self.media_scrub = Some(scrub);
        self.cancel_widget_hover();
        self.refresh_widgets();
        self.update_visuals();
        true
    }

    /// Cancels an active or armed widget/folder-stack drag (`WM_CAPTURECHANGED` / `Esc`),
    /// restoring the dragged visual opacity and landing highlight without modifying order.
    pub(crate) fn cancel_widget_or_stack_drag(&mut self) -> bool {
        self.end_app_drag_ghost();
        self.cancel_edit_press();
        let mut cancelled = false;
        if widget_transfer::source().is_some_and(|source| source.hwnd == self.hwnd) {
            widget_transfer::cancel();
            cancelled = true;
        }
        if self.media_scrub.take().is_some() {
            self.widget_runtime.cancel_media_drag();
            self.refresh_widgets();
            cancelled = true;
        }
        if let Some(wdrag) = self.widget_drag.take() {
            if let Some(wv) = self.widget_visuals.get(wdrag.from_index) {
                wv.set_chip_opacity(1.0);
                wv.bg.hide();
            }
            cancelled = true;
        }
        if self.pressed_widget.is_some() || self.hover_capture_id.is_some() {
            self.pressed_widget = None;
            self.finish_widget_pointer_capture();
            cancelled = true;
        }
        if self.stack_drag.take().is_some() {
            self.pressed_stack = None;
            cancelled = true;
        }
        if self.tray_drag.take().is_some() {
            self.pressed_tray = false;
            self.pressed_tray_pin = None;
            cancelled = true;
        }
        if self.drag.take().is_some() {
            self.pressed_idx = None;
            unsafe {
                let _ = KillTimer(self.hwnd as HWND, TIMER_DRAG_MERGE);
            }
            cancelled = true;
        }
        if cancelled {
            self.cancel_content_order_drag();
        }
        cancelled
    }

    /// True when any dock item gesture is active or merely armed by a press.
    pub(crate) fn any_drag_active(&self) -> bool {
        self.edit.control_pressed()
            || self.drag.is_some()
            || self.widget_drag.is_some()
            || self.stack_drag.is_some()
            || self.tray_drag.is_some()
            || self.media_scrub.is_some()
            || self.content_order_drag.is_some()
            || self.resize_drag.is_some()
    }

    /// True when a pointer gesture (drag, scrub or scroll-pan) is in progress;
    /// the dock must stay visible and interactive while it runs.
    pub(crate) fn interaction_locked(&self) -> bool {
        self.edit.active() || self.any_drag_active() || self.scroll_pan.is_some()
    }

    /// Marks the follow-up release of an Escape-cancelled gesture to be swallowed.
    /// Kept until that release so a `WM_LBUTTONDOWN` queued *after* the cancel is
    /// swallowed too instead of re-arming a drag.
    fn latch_escape_release(&self) {
        let left_down = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
        ESCAPE_DRAG_CANCELLED.with(|flag| flag.set(left_down));
        ESCAPE_CLICK_LATCH.with(|latch| latch.set(true));
        LAST_ESCAPE_CANCEL_AT.with(|slot| slot.set(Some(Instant::now())));
    }

    /// Single central cancel for Escape: ends every dock item gesture without
    /// committing order, preview or resize, restores the pre-drag visuals,
    /// releases capture and reconciles hover/auto-hide. The pressed fields are
    /// cleared so the release cannot activate the item that was grabbed.
    pub(crate) fn cancel_active_drag(&mut self) -> bool {
        if !escape_cancels_drag(self.any_drag_active()) {
            return false;
        }
        let _ = self.cancel_widget_or_stack_drag();
        self.stack_drag = None;
        self.pressed_stack = None;
        self.drag = None;
        self.pressed_idx = None;
        unsafe {
            let _ = KillTimer(self.hwnd as HWND, TIMER_DRAG_MERGE);
        }
        // Resize cancel restores nothing persisted: the size is only saved by the
        // matching release, which the latch below swallows.
        self.resize_drag = None;
        self.cancel_content_order_drag();
        self.pressed_shell = None;
        self.pressed_scroll = None;
        self.pressed_tray = false;
        self.pressed_tray_pin = None;
        self.pressed_bin = false;
        self.pressed_widget = None;
        self.pressed_middle = None;
        self.pressed_shell_start_was_open = false;
        self.pressed_shell_search_was_open = false;
        drag_input::cancel(self.hwnd);
        self.latch_escape_release();
        self.release_capture(CAP_LEFT);
        self.ensure_animation();
        self.update_visuals();
        self.reconcile_pointer_after_interaction();
        true
    }

    /// Handles the release that may follow an Escape cancel. Returns `true` when
    /// the release was actually swallowed (nothing may launch or open). The
    /// latch is cleared here so it can never eat a later real click.
    pub(crate) fn consume_escaped_release(&mut self) -> bool {
        let (swallowed, _) =
            swallow_escaped_left_release(LAST_ESCAPE_CANCEL_AT.with(std::cell::Cell::get));
        if !swallowed {
            return false;
        }
        self.pressed_idx = None;
        self.pressed_shell = None;
        self.pressed_stack = None;
        self.pressed_scroll = None;
        self.pressed_tray = false;
        self.pressed_tray_pin = None;
        self.pressed_bin = false;
        self.pressed_widget = None;
        true
    }

    /// Applies one volume wheel step and repaints `%`, speaker glyph and tooltip
    /// on the same frame (unthrottled). Also pushes an instant Dynamic Island HUD
    /// update when the volume HUD is enabled.
    pub(crate) fn apply_volume_wheel(&mut self, delta: i16) {
        self.widget_runtime
            .adjust_volume_wheel(i32::from(delta), widgets::volume_wheel_step(&self.settings));
        if self.settings.dynamic_island_enable
            && self.settings.hud_volume_enabled()
            && let Some((pct, muted)) = self.widget_runtime.audio_volume_snapshot()
            && let Some(island) = self.dynamic_island.as_mut()
        {
            let event = dynamic_island::make_volume_hud_event(pct, muted, &self.settings);
            island.push_hud_event(event);
        }
        let _ = self.refresh_widgets();
        self.tooltip_cache = None;
        self.wake_visuals();
    }

    /// Applies one brightness wheel step and repaints `%`, sun glyph and tooltip on the same
    /// frame (unthrottled). Also pushes an instant Dynamic Island Brightness HUD when enabled.
    pub(crate) fn apply_brightness_wheel(&mut self, delta: i16) {
        let updated = self.widget_runtime.adjust_brightness_wheel(
            i32::from(delta),
            Some(self.monitor.device_name.as_str()),
            &self.settings,
        );
        if self.settings.dynamic_island_enable
            && self.settings.hud_brightness_enabled()
            && let Some(pct) = updated
            && let Some(island) = self.dynamic_island.as_mut()
        {
            let event = dynamic_island::make_brightness_hud_event(pct, &self.settings);
            island.push_hud_event(event);
        }
        let _ = self.refresh_widgets();
        self.tooltip_cache = None;
        self.wake_visuals();
    }

    pub(crate) fn handle_mouse_wheel(&mut self, mx: f32, my: f32, delta: i16, horizontal: bool) {
        if delta == 0 {
            return;
        }
        if !horizontal && self.handle_app_volume_wheel(mx, my, delta) {
            return;
        }
        let now = Instant::now();
        let sm = self.live_scroll_metrics();
        let scrollable = sm.max_scroll > 0.5;
        if !scrollable {
            self.last_dock_scroll_at = None;
        }
        if !horizontal {
            let hit_widget = wheel_widget_for_tick(
                self.wheel_widget_at(mx, my),
                self.last_dock_scroll_at,
                now,
                scrollable,
            );
            match hit_widget.as_deref().map(registry::canonical_widget_id) {
                // Only the Audio chip owns the volume wheel; Media does not adjust system volume
                // on scroll. The user can turn the Audio wheel off.
                Some("audio") if widgets::audio_wheel_volume_enabled(&self.settings) => {
                    self.apply_volume_wheel(delta);
                    return;
                }
                Some("brightness") if self.settings.brightness_wheel_enabled() => {
                    self.apply_brightness_wheel(delta);
                    return;
                }
                Some("keyboard") => {
                    self.note_external_foreground();
                    if self.keyboard_target_hwnd != 0 {
                        self.widget_runtime
                            .set_keyboard_target_hwnd(self.keyboard_target_hwnd);
                    }
                    self.widget_runtime.cycle_keyboard_layout(delta < 0);
                    let _ = self.refresh_widgets();
                    self.tooltip_cache = None;
                    self.wake_visuals();
                    return;
                }
                _ => {}
            }
            if hit_widget.is_some_and(|id| self.rotate_group_by_wheel(&id, delta)) {
                return;
            }
        }
        if scrollable {
            self.last_dock_scroll_at = Some(now);
            let step = wheel_scroll_step(self.size_profile().cell, self.slot_gap());
            let axis = layout::axis_for_edge(effective_edge(&self.settings));
            let mut signed =
                wheel_to_axis_delta(delta, horizontal, effective_edge(&self.settings), step);
            if horizontal && layout::rtl_horizontal(axis) {
                signed = -signed;
            }
            let base = if (self.scroll_offset - self.scroll_target).abs() > 1.0
                && signed.signum() == (self.scroll_target - self.scroll_offset).signum()
            {
                self.scroll_target
            } else {
                self.scroll_offset
            };
            self.scroll_target = (base + signed).clamp(0.0, sm.max_scroll);
            // Paint on the next VSync frame: a notch burst coalesces into one
            // frame instead of a full synchronous `update_visuals` per notch.
            self.wake_visuals();
            return;
        }
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let main = self.logical_main_coordinate(axis, mx, my);
        let over_slot = self.hovered_idx.or_else(|| self.slot_index_at(main));
        if !horizontal
            && let Some(idx) = over_slot
            && let Some(slot) = self.slots.get(idx)
            && !slot.windows.is_empty()
        {
            let identities: Vec<(usize, u32)> =
                slot.windows.iter().map(|w| (w.hwnd, w.pid)).collect();
            let _ = self.cycle_dock_windows_with_genie(idx, &identities, delta < 0);
        }
    }

    // -----------------------------------------------------------------------
    // Touch (`WM_TOUCH`). `RegisterTouchWindow` disables the OS touch->mouse
    // emulation, so this recognizer-driven path is the dock's only touch
    // authority. Single-finger gestures reuse the mouse handlers above; the
    // recognizer adds long-press, two-finger tap and pan/flick on top.
    // -----------------------------------------------------------------------

    /// Seconds of release velocity a flick projects into scroll distance. The
    /// existing VSync easing then animates `scroll_offset` toward the projected
    /// target with deceleration, so no new per-frame inertia state is needed.
    const FLICK_PROJECTION_S: f32 = 0.25;

    /// Feeds one decoded `WM_TOUCH` contact into the recognizer and dispatches
    /// the resulting gesture onto the existing mouse handlers. `decoded`
    /// carries client DIPs (the recognizer's unit) plus screen pixels.
    pub(crate) fn handle_touch(&mut self, decoded: crate::touch::win32::DecodedTouch) {
        let crate::touch::win32::DecodedTouch {
            event,
            at,
            screen_x,
            screen_y,
        } = decoded;
        // The OS no longer moves the cursor for a contact; do it here so
        // GetCursorPos-based code (resize drag, hover) stays correct.
        // SAFETY: the dock HWND belongs to this thread; SetCursorPos takes screen px.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos(screen_x, screen_y);
        }
        let gesture = self.touch.feed(event, at);
        match event {
            TouchEvent::Down { x, y, .. } => {
                if self.touch.contact_count() == 1 {
                    self.handle_lbutton_down(x, y);
                } else {
                    // A second finger turns the gesture into a pan: drop the
                    // single-finger press (drag, scrub, resize, capture) so
                    // its visual cannot linger.
                    self.cancel_touch_pointer_gesture();
                }
            }
            TouchEvent::Move { x, y, .. } => match gesture {
                Some(TouchGesture::PanMoved { dx, dy }) => self.handle_touch_pan(dx, dy),
                // Single-contact move: drive the existing hover/drag flow.
                _ => self.handle_mouse_move(x, y),
            },
            TouchEvent::Up { .. } => match gesture {
                Some(TouchGesture::Tap { x, y } | TouchGesture::DragEnded { x, y }) => {
                    self.handle_lbutton_up(x, y);
                    self.finish_widget_pointer_capture();
                    self.reconcile_pointer_after_interaction();
                }
                Some(TouchGesture::LongPress { x, y }) if self.content_order_drag.is_some() => {
                    self.handle_lbutton_up(x, y);
                    self.finish_widget_pointer_capture();
                    self.reconcile_pointer_after_interaction();
                }
                // Other long presses and two-finger taps use the right-click path.
                // The single-finger press armed at Down must not survive as
                // a ghost drag or a leaked left capture behind the menu.
                Some(TouchGesture::LongPress { x, y } | TouchGesture::TwoFingerTap { x, y }) => {
                    self.cancel_touch_pointer_gesture();
                    self.handle_rbutton_up(x, y);
                }
                Some(TouchGesture::PanEnded {
                    velocity_x,
                    velocity_y,
                }) => {
                    self.cancel_touch_pointer_gesture();
                    self.handle_touch_flick(velocity_x, velocity_y);
                }
                _ => {}
            },
        }
    }

    /// Two-finger pan: scroll the dock content along its main axis. The content
    /// follows the fingers (direct manipulation), matching the mouse scroll-pan.
    fn handle_touch_pan(&mut self, dx: f32, dy: f32) {
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let delta = if axis == layout::DockAxis::Vertical {
            dy
        } else if layout::rtl_horizontal(axis) {
            -dx
        } else {
            dx
        };
        let max_scroll = self.live_scroll_metrics().max_scroll;
        if max_scroll > 0.5 {
            self.scroll_target = (self.scroll_target - delta).clamp(0.0, max_scroll);
            self.wake_visuals();
        }
    }

    /// Flick inertia: project the release velocity into a bounded scroll target
    /// and let the existing VSync easing animate toward it.
    fn handle_touch_flick(&mut self, velocity_x: f32, velocity_y: f32) {
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let velocity = if axis == layout::DockAxis::Vertical {
            velocity_y
        } else if layout::rtl_horizontal(axis) {
            -velocity_x
        } else {
            velocity_x
        };
        if velocity.abs() < FLICK_MIN_VELOCITY {
            return;
        }
        let max_scroll = self.live_scroll_metrics().max_scroll;
        if max_scroll <= 0.5 {
            return;
        }
        let projection = velocity * Self::FLICK_PROJECTION_S;
        self.scroll_target = (self.scroll_target - projection).clamp(0.0, max_scroll);
        self.wake_visuals();
    }

    /// Central touch-gesture cancel: ends every armed drag/scrub/resize via
    /// `cancel_active_drag` (or the press-only clear when no drag was active),
    /// releases the left capture armed at Down and finishes any widget
    /// pointer capture, so no ghost drag keeps `interaction_locked` set.
    fn cancel_touch_pointer_gesture(&mut self) {
        if !self.cancel_active_drag() {
            self.clear_pointer_press();
        }
        self.finish_widget_pointer_capture();
        self.release_capture(CAP_LEFT);
    }

    /// Clears any single-finger press/drag state without activating it (used
    /// when a second finger turns the gesture into a multi-finger pan).
    pub(crate) fn clear_pointer_press(&mut self) {
        drag_input::cancel(self.hwnd);
        let mut changed = self.cancel_widget_or_stack_drag();
        if self.resize_drag.take().is_some() {
            changed = true;
        }
        if self.scroll_pan.take().is_some() {
            changed = true;
        }
        if self.pressed_middle.take().is_some() {
            changed = true;
        }
        // All press fields must be cleared even when several were set.
        if self.pressed_shell.take().is_some()
            | self.pressed_idx.take().is_some()
            | self.pressed_stack.take().is_some()
            | self.pressed_widget.take().is_some()
            | self.pressed_scroll.take().is_some()
            | self.pressed_tray_pin.take().is_some()
            | std::mem::take(&mut self.pressed_tray)
            | std::mem::take(&mut self.pressed_bin)
        {
            self.pressed_shell_start_was_open = false;
            self.pressed_shell_search_was_open = false;
            changed = true;
        }
        // The Down handler captured the left button; dropping press state
        // without releasing would leak `SetCapture` and pin the dock open.
        self.release_capture(CAP_LEFT);
        self.finish_widget_pointer_capture();
        if changed {
            self.ensure_animation();
            self.evaluate_auto_hide();
            self.update_visuals();
        }
    }

    pub(crate) fn toggle_pin_for_slot(&mut self, idx: usize) {
        let Some(slot) = self.slots.get(idx).cloned() else {
            return;
        };
        let Some(pin_target) = slot_pin_target(&slot, pins::chrome_pin_target) else {
            tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorPinAppUnavailable));
            return;
        };
        self.set_dock_pin(idx, &pin_target, !slot.pinned);
    }

    /// Matches a live or pinned slot by HWND first, then by executable path
    /// against running windows, `launch_path`, `icon_candidates`, and real exe.
    pub(crate) fn find_slot_index_for_hwnd(&self, target_hwnd: usize) -> Option<usize> {
        if target_hwnd == 0 {
            return None;
        }
        if let Some(idx) = self.slots.iter().position(|slot| {
            slot.windows.iter().any(|w| w.hwnd == target_hwnd)
                || slot.rep_hwnd == Some(target_hwnd as isize)
        }) {
            return Some(idx);
        }
        let exe = exe_path_from_hwnd(target_hwnd as HWND);
        if exe.is_empty() || is_frame_host_exe(&exe) {
            return None;
        }
        self.find_slot_index_for_path(&exe)
    }

    pub(crate) fn find_slot_index_for_path(&self, exe_or_launch: &str) -> Option<usize> {
        let target = exe_or_launch.trim();
        if target.is_empty() {
            return None;
        }
        self.slots.iter().position(|slot| {
            slot.launch_path.eq_ignore_ascii_case(target)
                || slot
                    .icon_candidates
                    .iter()
                    .any(|cand| cand.eq_ignore_ascii_case(target))
                || slot_real_exe_path(slot, &self.pins, &self.running_windows)
                    .is_some_and(|real| real.eq_ignore_ascii_case(target))
                || slot.windows.iter().any(|w| {
                    self.running_windows
                        .iter()
                        .find(|rw| rw.hwnd == w.hwnd)
                        .is_some_and(|rw| {
                            !is_frame_host_exe(&rw.exe_path)
                                && rw.exe_path.eq_ignore_ascii_case(target)
                        })
                })
        })
    }
}

impl Drop for DockState {
    fn drop(&mut self) {
        #[cfg(nui_counters)]
        crate::dock::dcomp::counters::log_snapshot("dock-shutdown");
        crate::dock::genie::unregister_live_show_desktop_state(self);
        self.finish_show_desktop_for_shutdown();
        crate::dock::genie::clear_show_desktop_restore_state(
            &self.show_desktop_restore_monitor_key,
            self.show_desktop_restore_all_monitors,
        );
        crate::dock::genie::preserve_show_desktop_restore_state(
            &self.show_desktop_restore_monitor_key,
            self.show_desktop_restore_all_monitors,
            &self.show_desktop_hidden,
            self.show_desktop_foreground,
        );
        crate::platform::live_tray::unsubscribe_updates(self.hwnd);
        if self.power_notify != 0 {
            unsafe {
                let _ = UnregisterPowerSettingNotification(self.power_notify);
            }
            self.power_notify = 0;
        }
        // Tell the VSync producer to exit and release it from its wait. The
        // shared producer re-checks `shutdown` after every wake, and its
        // registration also wakes it on unregister.
        self.shutdown.store(true, Ordering::Release);
        if let Some(registration) = &self.vsync_registration {
            registration.wake();
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod drag_reorder_tests {
    use super::{REORDER_HYSTERESIS_RATIO, drag_reorder_target_centers};

    fn target(spans: &[(f32, f32)], center: f32, from: usize, current: usize) -> usize {
        drag_reorder_target_centers(spans, center, from, current, REORDER_HYSTERESIS_RATIO)
    }

    #[test]
    fn drag_reorder_target_respects_hysteresis_on_variable_width_widgets() {
        // Clock (0..148) dragged over Audio (154..222) and Weather (228..328).
        // Audio swaps past its center 188 + 12.24 (18% of 68 DIPs), Weather
        // past 278 + 18; going back needs the same distance on the other side.
        let spans = [(0.0, 148.0), (154.0, 68.0), (228.0, 100.0)];
        assert_eq!(target(&spans, 199.0, 0, 0), 0);
        assert_eq!(target(&spans, 201.0, 0, 0), 1);
        assert_eq!(target(&spans, 297.0, 0, 0), 2);
        assert_eq!(target(&spans, 261.0, 0, 2), 2);
        assert_eq!(target(&spans, 259.0, 0, 2), 1);
        assert_eq!(target(&spans, 176.0, 0, 1), 1);
        assert_eq!(target(&spans, 175.0, 0, 1), 0);
    }

    #[test]
    fn a_wide_neighbour_swaps_late_instead_of_at_the_gap() {
        // A 96 DIP widget dragged toward a 192 DIP one. The gap midpoint is 99,
        // where the old rule already swapped; now the dragged center must pass
        // the wide neighbour's center 198 by 34.56 DIPs (18% of its width).
        let spans = [(0.0, 96.0), (102.0, 192.0), (300.0, 96.0)];
        assert_eq!(target(&spans, 106.0, 0, 0), 0);
        assert_eq!(target(&spans, 200.0, 0, 0), 0);
        assert_eq!(target(&spans, 233.0, 0, 0), 1);
        // Released jitter around the swap point never flips the order back.
        assert_eq!(target(&spans, 170.0, 0, 1), 1);
        assert_eq!(target(&spans, 163.0, 0, 1), 0);
    }

    #[test]
    fn wide_widget_crosses_narrow_tray_without_overshooting_neighbor() {
        // [worldclock 70] [gap 6] [tray 24] [gap 6] [gitstatus 110]
        let spans = [(100.0, 70.0), (176.0, 24.0), (206.0, 110.0)];
        // Dragging gitstatus left so its left edge crosses tray (center 261 -> 224, left edge 169).
        assert_eq!(target(&spans, 224.0, 2, 2), 1);
        // Moving back right slightly within hysteresis stays at 1 (no ping-pong).
        assert_eq!(target(&spans, 232.0, 2, 1), 1);
        // Moving back right past the symmetric boundary restores 2.
        assert_eq!(target(&spans, 240.0, 2, 1), 2);
    }

    #[test]
    fn reorder_target_handles_degenerate_strips() {
        assert_eq!(target(&[], 50.0, 0, 3), 0);
        assert_eq!(target(&[(0.0, 40.0)], 500.0, 0, 0), 0);
        // An out-of-range current target is clamped to the strip.
        assert_eq!(target(&[(0.0, 40.0), (46.0, 40.0)], 0.0, 9, 9), 0);
    }

    #[test]
    fn mixed_reorder_keeps_hidden_entries_and_persists_both_directions() {
        let visible = vec![
            "app:a".to_owned(),
            "stack:folder".to_owned(),
            "widget:Clock".to_owned(),
        ];
        let saved = vec!["widget:Weather".to_owned(), "app:a".to_owned()];
        let moved = crate::dock::layout::move_visible_item(&saved, &visible, "stack:folder", 3);
        assert_eq!(
            moved,
            ["widget:Weather", "app:a", "widget:Clock", "stack:folder"]
        );
        let moved = crate::dock::layout::move_visible_item(&moved, &visible, "stack:folder", 0);
        assert_eq!(
            moved,
            ["widget:Weather", "stack:folder", "app:a", "widget:Clock"]
        );
    }

    #[test]
    fn stack_drag_reorder_target_moves_across_uniform_resting_spans() {
        // Three 52-DIP folder stacks separated by 6 DIPs: [0..52], [58..110],
        // [116..168]. Centers 26, 84 and 142; hysteresis max(6, 9.36).
        let spans = [(0.0, 52.0), (58.0, 52.0), (116.0, 52.0)];
        assert_eq!(target(&spans, 93.0, 0, 0), 0);
        assert_eq!(target(&spans, 94.0, 0, 0), 1);
        assert_eq!(target(&spans, 152.0, 0, 1), 2);
        assert_eq!(target(&spans, 133.0, 0, 2), 2);
        assert_eq!(target(&spans, 132.0, 0, 2), 1);
        assert_eq!(target(&spans, 74.0, 0, 1), 0);
        // Grabbed from the middle: each side swaps past its own neighbour.
        assert_eq!(target(&spans, 17.0, 1, 1), 1);
        assert_eq!(target(&spans, 16.0, 1, 1), 0);
        assert_eq!(target(&spans, 151.0, 1, 1), 1);
        assert_eq!(target(&spans, 152.0, 1, 1), 2);
    }

    #[test]
    fn win32_capture_changed_constant_matches_official_message_id() {
        assert_eq!(
            windows_sys::Win32::UI::WindowsAndMessaging::WM_CAPTURECHANGED,
            0x0215
        );
    }

    #[test]
    fn escape_release_latch_rearms_only_inside_the_same_key_burst() {
        use super::super::hooks::escape_click_latch_rearmed;
        use std::time::Duration;
        // Immediate release while Escape is still held (auto-repeat): keep swallowing.
        assert!(escape_click_latch_rearmed(
            Duration::from_millis(10),
            true,
            true
        ));
        // Escape held but the button already released: no release is coming, so
        // the latch must disarm instead of eating a later real click.
        assert!(!escape_click_latch_rearmed(
            Duration::from_millis(10),
            true,
            false
        ));
        // Escape already released: the next click is a normal gesture.
        assert!(!escape_click_latch_rearmed(
            Duration::from_millis(10),
            false,
            true
        ));
        // Stale cancel can never re-arm even if both keys look held.
        assert!(!escape_click_latch_rearmed(
            Duration::from_millis(300),
            true,
            true
        ));
    }

    #[test]
    fn central_cancel_clears_every_gesture_field_without_persisting() {
        let cancel = include_str!("input.rs")
            .split("pub(crate) fn cancel_active_drag")
            .nth(1)
            .expect("central cancel exists")
            .split("pub(crate) fn consume_escaped_release")
            .next()
            .expect("cancel body")
            .split("mod tests")
            .next()
            .expect("cancel body only");
        for field in [
            "self.drag = None;",
            "self.pressed_idx = None;",
            "self.stack_drag = None;",
            // Widget/folder-stack drags are cleared by the reused cancel helper.
            "self.cancel_widget_or_stack_drag()",
            "self.resize_drag = None;",
            "self.cancel_content_order_drag();",
            "self.pressed_widget = None;",
            "TIMER_DRAG_MERGE",
            "release_capture(CAP_LEFT)",
            "self.reconcile_pointer_after_interaction();",
        ] {
            assert!(cancel.contains(field), "cancel must clear `{field}`");
        }
        // Cancelling never commits order, pins or resize settings.
        for forbidden in [
            "finish_content_order_drag",
            "finish_drag",
            "persist_pin_order",
            "save_to",
        ] {
            assert!(
                !cancel.contains(forbidden),
                "cancel must not call `{forbidden}`"
            );
        }
    }

    #[test]
    fn any_drag_active_covers_every_gesture_source() {
        let body = include_str!("input.rs")
            .split("pub(crate) fn any_drag_active")
            .nth(1)
            .expect("any_drag_active exists")
            .split("fn latch_escape_release")
            .next()
            .expect("any_drag_active body");
        for field in [
            "self.drag.is_some()",
            "self.widget_drag.is_some()",
            "self.stack_drag.is_some()",
            "self.tray_drag.is_some()",
            "self.media_scrub.is_some()",
            "self.content_order_drag.is_some()",
            "self.resize_drag.is_some()",
        ] {
            assert!(body.contains(field), "any_drag_active must cover `{field}`");
        }
    }
}

#[test]
fn dock_wheel_burst_expires_after_the_last_tick() {
    let start = Instant::now();
    let tick = |ms| start + Duration::from_millis(ms);
    for id in ["audio", "brightness", "keyboard"] {
        let widget = Some(id.to_owned());
        let route = |last, ms, scrollable| {
            wheel_widget_for_tick(widget.clone(), last, tick(ms), scrollable)
        };
        assert_eq!(route(Some(start), 449, true), None);
        assert_eq!(route(Some(start), 450, true), widget);
        assert_eq!(route(Some(tick(449)), 898, true), None);
        assert_eq!(route(Some(start), 1, false), widget);
        assert_eq!(route(None, 1, true), widget); // Mouse leave clears the timestamp.
    }
}
