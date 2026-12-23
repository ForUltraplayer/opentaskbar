// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use std::cell::Cell;
use std::rc::Rc;

use opentaskbar_core::settings::{
    AutoHideMode, DISPLAY_DOCK_SCALE_RANGE, DockEdge, DockHeightMode, DockShellStyle,
    DockWidthMode, MonitorDockMode, SurfaceBackground,
};
use opentaskbar_design::tokens::TypeRole;
use plainui::components::{
    Button, ButtonSize, ButtonVariant as PlainButtonVariant, Card, Orientation, SegmentedControl,
    Separator,
};

use crate::components::setting_section;
use crate::components::{CONTROL_RADIUS, DisabledReasons, ROW_INSET};
use crate::*;
use opentaskbar_platform::monitors::MonitorInfo;
use opentaskbar_platform::monitors::{
    is_focus_mode_widget, resolve_effective_dynamic_island_displays,
};
use opentaskbar_platform::monitors::{
    main_dock_monitor_index, monitor_matches_target, resolve_dock_monitors,
};
use opentaskbar_ui::layout::effective_edge;

use crate::plainui_theme::rgba_u32_to_hsla as paint;
use plainui::style::Style;

pub(crate) fn display_tile(
    frame: gpui::Stateful<gpui::Div>,
    card: Card,
    info: plainui::accessibility::AccessibilityInfo,
    focus: FocusHandle,
    index: usize,
    count: usize,
    select: impl Fn(usize, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    use plainui::semantic_actions::{ActionError, SemanticAction};
    let select = Rc::new(select);
    let click = select.clone();
    let key = select.clone();
    let frame = frame
        .track_focus(&focus)
        .tab_index(0)
        .child(card)
        .on_click(move |_, win, app| click(index, win, app))
        .on_key_down(move |ev: &KeyDownEvent, win, app| {
            let target = match ev.keystroke.key.as_str() {
                "enter" | "space" => index,
                "left" | "up" => (index + count - 1) % count,
                "right" | "down" => (index + 1) % count,
                _ => return,
            };
            key(target, win, app);
            app.stop_propagation();
        });
    plainui::accessibility::wrap_accessible_with_actions(
        frame.into_any_element(),
        info,
        Some(focus),
        Rc::new(move |action, _, win, app| match action {
            SemanticAction::Select | SemanticAction::Invoke => {
                select(index, win, app);
                Ok(())
            }
            _ => Err(ActionError::Unsupported),
        }),
    )
}

pub(crate) fn island_presets(
    t: &UiTheme,
    dark: bool,
    ratio: f32,
    enabled: bool,
    focus: FocusHandle,
    select: impl Fn(f32, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let presets = [(0.0_f32, "Left"), (0.5, "Center"), (1.0, "Right")];
    if let Some(index) = presets
        .iter()
        .position(|(target, _)| (ratio - target).abs() < f32::EPSILON)
    {
        let mut theme = crate::plainui_theme::from_ui_theme(t, dark);
        theme.tokens.spacing_unit = 3.0;
        theme.tokens.radius_sm = CONTROL_RADIUS;
        theme.tokens.radius_md = CONTROL_RADIUS + 2.0;
        theme.tokens.typography.size_base = fonts::scaled_role_size(TypeRole::Caption);
        theme.colors.surface = paint(t.accent);
        theme.colors.foreground = paint(t.accent_fg);
        let ring = if t.focus_visible {
            t.focus_indicator
        } else {
            t.border
        };
        let mut control = presets
            .iter()
            .fold(SegmentedControl::new(index), |group, (_, label)| {
                group.option(
                    SharedString::from(format!("display-island-preset-{label}")),
                    loc::t(label),
                )
            })
            .theme(theme)
            .style(Style::new().border_color(paint(t.border).into()))
            .focus_style(
                Style::new()
                    .border_width(1.0)
                    .border_color(paint(ring).into()),
            )
            .typeahead(false)
            .accessible_label(loc::t(loc::Key::DynamicIslandHorizontalPosition))
            .disabled(!enabled);
        if enabled {
            control = control
                .focus_handle(focus)
                .on_change(move |index, win, app| select(presets[index].0, win, app));
        }
        return control.into_any_element();
    }
    // SegmentedControl requires a selection and ignores reselects. Dragged
    // positions may have no match, or need a click to snap a near match exactly.
    let select = Rc::new(select);
    div()
        .flex()
        .items_center()
        .gap(px(3.0))
        .p(px(3.0))
        .rounded(px(CONTROL_RADIUS + 2.0))
        .bg(rgba(t.surface_muted))
        .border_1()
        .border_color(rgba(t.border))
        .children(presets.map(|(target, label)| {
            let active = (ratio - target).abs() < 0.025;
            let hover = paint(if active {
                t.accent_hover
            } else {
                t.surface_hover
            });
            let select = select.clone();
            Button::with_id(
                SharedString::from(format!("display-island-preset-{label}")),
                loc::t(label),
            )
            .style_override(plainui::components::ButtonStyleOverride {
                background: Some(paint(if active { t.accent } else { 0 })),
                foreground: Some(paint(if active {
                    t.accent_fg
                } else {
                    t.text_secondary
                })),
                border_color: Some(paint(0)),
                hover_background: Some(hover),
                active_background: Some(hover),
            })
            .style(
                Style::new()
                    .h_auto()
                    .px(9.0)
                    .py(6.0)
                    .font_size(fonts::scaled_role_size(TypeRole::Caption))
                    .border_width(0.0),
            )
            .disabled(!enabled)
            .on_click(move |_, win, app| select(target, win, app))
        }))
        .into_any_element()
}

const PREVIEW_MIN_CANVAS_H: f32 = 156.0;
const PREVIEW_MAX_CANVAS_H: f32 = 280.0;
const PREVIEW_PADDING: f32 = 16.0;
const ISLAND_TRACK_INSET: f32 = 6.0;
const DOCK_TRACK_INSET: f32 = 4.0;
/// Magnet snap radius (normalized `0.0..=1.0` ratio) around Left (`0.0`),
/// Center (`0.5`), and Right (`1.0`) when dragging the dock preview bar.
pub const DOCK_SNAP_MAGNET: f32 = 0.03;
/// Horizontal ratio step applied per Left/Right arrow press on a focused dock bar.
pub const DOCK_KEYBOARD_STEP: f32 = 0.05;
/// Finer horizontal ratio step when Shift is held with Left/Right arrow keys.
pub const DOCK_KEYBOARD_FINE_STEP: f32 = 0.01;
/// Corner radius of the preview chassis (the stage box hosting the monitor tiles).
const PREVIEW_CHASSIS_RADIUS: f32 = 12.0;
/// Corner radius of the crisp hairline bezel ring drawn inside the chassis.
const PREVIEW_CHASSIS_RING_RADIUS: f32 = 10.0;
const PREVIEW_STAGE_MAX_W: f32 = 760.0;

// The page has already deducted the sidebar, page insets and window border.
// Keep the stage and its layout on the same width even when the row is wider.
fn preview_stage_width(content_width: f32, card_border: f32) -> f32 {
    if !content_width.is_finite() {
        return 0.0;
    }
    (content_width - 2.0 * (ROW_INSET + card_border)).clamp(0.0, PREVIEW_STAGE_MAX_W)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonitorDockRole {
    Main,
    Mirrored,
    Secondary,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorPreviewRect {
    pub index: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorLayout {
    pub canvas_height: f32,
    pub rects: Vec<MonitorPreviewRect>,
}

/// Single per-render snapshot of authoritative Dock and Dynamic Island roles across
/// all connected monitors so neither policy is recomputed per monitor tile.
struct DisplaysSnapshot {
    dock_roles: Vec<MonitorDockRole>,
    island_active: Vec<bool>,
    selected_idx: Option<usize>,
}

impl DisplaysSnapshot {
    fn build(
        monitors: &[MonitorInfo],
        settings: &DockSettings,
        selected_display: Option<&str>,
    ) -> Self {
        let dock_resolved = resolve_dock_monitors(monitors, settings);
        let dock_roles: Vec<MonitorDockRole> = monitors
            .iter()
            .map(|mon| {
                match dock_resolved
                    .iter()
                    .find(|(candidate, _)| monitor_matches_target(candidate, mon.settings_id()))
                {
                    Some((_, true)) => MonitorDockRole::Main,
                    Some((_, false))
                        if match mon
                            .stable_id
                            .as_deref()
                            .and_then(|id| settings.monitor_dock_profile(id))
                            .map(|profile| profile.mode)
                        {
                            None | Some(MonitorDockMode::Inherit) => settings.mirror_main_dock,
                            Some(mode) => mode == MonitorDockMode::MirrorMain,
                        } =>
                    {
                        MonitorDockRole::Mirrored
                    }
                    Some((_, false)) => MonitorDockRole::Secondary,
                    None => MonitorDockRole::None,
                }
            })
            .collect();

        let focus_filter = settings.focus_mode;
        let show_focus_widgets = settings.dynamic_island_show_focus_widgets();
        let active_widget_ids: Vec<String> = widgets::active_widgets(settings)
            .into_iter()
            .map(|w| w.id.to_string())
            .filter(|id| !focus_filter || (show_focus_widgets && is_focus_mode_widget(id)))
            .collect();
        let island_resolved =
            resolve_effective_dynamic_island_displays(monitors, settings, &active_widget_ids);
        let island_active: Vec<bool> = monitors
            .iter()
            .map(|mon| {
                island_resolved
                    .iter()
                    .any(|(_, candidate, _)| monitor_matches_target(candidate, mon.settings_id()))
            })
            .collect();

        let selected_idx = resolve_selected_display_index(selected_display, monitors, settings);
        Self {
            dock_roles,
            island_active,
            selected_idx,
        }
    }
}

#[derive(Clone)]
struct IslandCapsuleDrag {
    device: String,
    capsule_w: f32,
}

#[derive(Clone)]
struct DockBarDrag {
    device: String,
    bar_w: f32,
}

/// Resolves which monitor is currently selected in the Displays UI.
/// Falls back to the main dock monitor when no selection exists or the previously
/// selected monitor was disconnected, without mutating `settings.target_display`.
pub fn resolve_selected_display_index(
    selected: Option<&str>,
    monitors: &[MonitorInfo],
    settings: &DockSettings,
) -> Option<usize> {
    if monitors.is_empty() {
        return None;
    }
    selected
        .filter(|target| !target.trim().is_empty())
        .and_then(|target| {
            monitors
                .iter()
                .position(|mon| monitor_matches_target(mon, target))
        })
        .or_else(|| main_dock_monitor_index(monitors, settings))
}

/// Returns the saved `target_display` label when it points to a currently disconnected monitor.
pub fn saved_target_disconnected(
    monitors: &[MonitorInfo],
    settings: &DockSettings,
) -> Option<String> {
    let saved = settings
        .target_display
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())?;
    if monitors
        .iter()
        .any(|mon| monitor_matches_target(mon, saved))
    {
        return None;
    }
    if saved.starts_with("monitor-") {
        return Some(loc::t(loc::Key::TargetDisplay).to_owned());
    }
    let short = saved.trim_start_matches(r"\\.\").trim();
    Some(if short.is_empty() {
        saved.to_owned()
    } else {
        short.to_owned()
    })
}

/// Normalizes real Windows monitor bounds (including negative coordinates, portrait
/// orientations, stacked layouts, and mixed aspect ratios) using a single uniform scale
/// so real aspect ratios, relative positions, and non-overlap are strictly preserved.
pub fn compute_monitor_layout(
    monitors: &[MonitorInfo],
    canvas_w: f32,
    max_canvas_h: f32,
) -> MonitorLayout {
    if monitors.is_empty()
        || !canvas_w.is_finite()
        || !max_canvas_h.is_finite()
        || canvas_w <= 0.0
        || max_canvas_h <= 0.0
    {
        return MonitorLayout {
            canvas_height: PREVIEW_MIN_CANVAS_H,
            rects: Vec::new(),
        };
    }

    let min_x = monitors.iter().map(|m| m.left).min().unwrap_or(0) as f32;
    let min_y = monitors.iter().map(|m| m.top).min().unwrap_or(0) as f32;
    let max_x = monitors
        .iter()
        .map(|m| m.left + m.width())
        .max()
        .unwrap_or(1) as f32;
    let max_y = monitors
        .iter()
        .map(|m| m.top + m.height())
        .max()
        .unwrap_or(1) as f32;

    let bbox_w = (max_x - min_x).max(1.0);
    let bbox_h = (max_y - min_y).max(1.0);
    let inner_w = (canvas_w - PREVIEW_PADDING * 2.0).max(1.0);
    let target_w = if monitors.len() == 1 {
        inner_w.min(320.0)
    } else {
        inner_w
    };

    let max_h = max_canvas_h.max(PREVIEW_MIN_CANVAS_H);
    let natural_h = target_w * (bbox_h / bbox_w) + PREVIEW_PADDING * 2.0;
    let canvas_height = natural_h.clamp(PREVIEW_MIN_CANVAS_H, max_h);
    let inner_h = (canvas_height - PREVIEW_PADDING * 2.0).max(1.0);

    let scale = (target_w / bbox_w).min(inner_h / bbox_h);
    let scaled_w = bbox_w * scale;
    let scaled_h = bbox_h * scale;
    let offset_x = (canvas_w - scaled_w) * 0.5;
    let offset_y = (canvas_height - scaled_h) * 0.5;

    let rects = monitors
        .iter()
        .enumerate()
        .map(|(index, mon)| MonitorPreviewRect {
            index,
            x: offset_x + (mon.left as f32 - min_x) * scale,
            y: offset_y + (mon.top as f32 - min_y) * scale,
            width: mon.width() as f32 * scale,
            height: mon.height() as f32 * scale,
        })
        .collect();

    MonitorLayout {
        canvas_height,
        rects,
    }
}

/// Computes the effective normalized horizontal position (`0.0..=1.0`) of the Dynamic Island
/// on `monitor`, preserving legacy `dx_dips` offset compatibility when no ratio is stored.
pub fn effective_island_horizontal_ratio(settings: &DockSettings, monitor: &MonitorInfo) -> f32 {
    settings
        .dynamic_island_horizontal_ratio(monitor.settings_id())
        .unwrap_or_else(|| {
            let monitor_width_dips = monitor.width() as f32 / monitor.dpi_scale.max(0.5);
            settings
                .dynamic_island_custom_position(monitor.settings_id())
                .map_or(0.5, |(_, dx, _)| {
                    (dx / (monitor_width_dips * 0.75).max(1.0)).clamp(0.0, 1.0)
                })
        })
}

/// Returns the grab offset inside the Dynamic Island capsule when `pointer_x` lands on
/// the capsule itself (preventing an initial jump on drag), or `None` when the pointer
/// clicked elsewhere on the track.
pub fn island_grab_offset_on_capsule(
    pointer_x: f32,
    track_left: f32,
    track_w: f32,
    capsule_w: f32,
    inset: f32,
    current_ratio: f32,
) -> Option<f32> {
    if !(pointer_x.is_finite()
        && track_left.is_finite()
        && track_w.is_finite()
        && capsule_w.is_finite()
        && inset.is_finite()
        && current_ratio.is_finite())
    {
        return None;
    }
    let usable = (track_w - capsule_w - inset * 2.0).max(0.0);
    let capsule_left = track_left + inset + usable * current_ratio.clamp(0.0, 1.0);
    let capsule_right = capsule_left + capsule_w;
    if pointer_x >= capsule_left && pointer_x <= capsule_right {
        Some((pointer_x - capsule_left).clamp(0.0, capsule_w))
    } else {
        None
    }
}

/// Maps a pointer x-coordinate and preserved `grab_offset` inside the capsule to a
/// clamped, 1%-quantized `0.0..=1.0` Dynamic Island horizontal ratio.
pub fn island_ratio_from_drag(
    pointer_x: f32,
    track_left: f32,
    track_w: f32,
    capsule_w: f32,
    inset: f32,
    grab_offset: f32,
) -> f32 {
    if !(pointer_x.is_finite()
        && track_left.is_finite()
        && track_w.is_finite()
        && capsule_w.is_finite()
        && inset.is_finite()
        && grab_offset.is_finite())
    {
        return 0.5;
    }
    let usable = (track_w - capsule_w - inset * 2.0).max(1.0);
    let next_left = pointer_x - grab_offset;
    let raw = ((next_left - track_left - inset) / usable).clamp(0.0, 1.0);
    (raw * 100.0).round() / 100.0
}

/// Resolves the persisted drag grab offset for `device`, falling back to the capsule
/// center when no gesture offset is active for that monitor.
pub fn resolve_drag_grab_offset(
    active: Option<&(String, f32)>,
    device: &str,
    capsule_w: f32,
) -> f32 {
    active
        .filter(|(active_dev, offset)| {
            active_dev.eq_ignore_ascii_case(device) && offset.is_finite()
        })
        .map_or(capsule_w * 0.5, |(_, offset)| offset.clamp(0.0, capsule_w))
}

/// Quantizes a normalized `0.0..=1.0` dock horizontal ratio to 1% and snaps
/// within [`DOCK_SNAP_MAGNET`] to Left (`0.0`), Center (`0.5`), or Right (`1.0`).
pub fn snap_dock_horizontal_ratio(raw: f32) -> f32 {
    if !raw.is_finite() {
        return 0.5;
    }
    let clamped = raw.clamp(0.0, 1.0);
    for anchor in [0.0_f32, 0.5, 1.0] {
        if (clamped - anchor).abs() <= DOCK_SNAP_MAGNET {
            return anchor;
        }
    }
    (clamped * 100.0).round() / 100.0
}

/// Returns the grab offset inside the dock preview bar when `pointer_x` lands on
/// the bar itself (preventing an initial jump on drag), or `None` when the pointer
/// clicked elsewhere on the track.
pub fn dock_grab_offset_on_bar(
    pointer_x: f32,
    track_left: f32,
    track_w: f32,
    bar_w: f32,
    inset: f32,
    current_ratio: f32,
) -> Option<f32> {
    island_grab_offset_on_capsule(pointer_x, track_left, track_w, bar_w, inset, current_ratio)
}

/// Maps a pointer x-coordinate and preserved `grab_offset` inside the dock bar to a
/// clamped, magnet-snapped `0.0..=1.0` dock horizontal ratio.
pub fn dock_ratio_from_drag(
    pointer_x: f32,
    track_left: f32,
    track_w: f32,
    bar_w: f32,
    inset: f32,
    grab_offset: f32,
) -> f32 {
    if !(pointer_x.is_finite()
        && track_left.is_finite()
        && track_w.is_finite()
        && bar_w.is_finite()
        && inset.is_finite()
        && grab_offset.is_finite())
    {
        return 0.5;
    }
    let usable = (track_w - bar_w - inset * 2.0).max(1.0);
    let next_left = pointer_x - grab_offset;
    let raw = ((next_left - track_left - inset) / usable).clamp(0.0, 1.0);
    snap_dock_horizontal_ratio(raw)
}

/// Nudges a normalized dock horizontal ratio by `delta`, clamping to `0.0..=1.0`
/// and quantizing to 1% so keyboard arrow navigation steps cleanly away from anchors.
pub fn nudge_dock_horizontal_ratio(current: f32, delta: f32) -> f32 {
    if !(current.is_finite() && delta.is_finite()) {
        return 0.5;
    }
    let next = (current + delta).clamp(0.0, 1.0);
    (next * 100.0).round() / 100.0
}

/// Resets `device`'s dock horizontal position to center/default without disturbing
/// other displays when per-display docks are enabled.
pub fn reset_display_dock_horizontal_position(settings: &mut DockSettings, device: &str) {
    if !settings.show_on_all_monitors {
        settings.position = DockPosition::Center;
        settings.clear_display_dock_horizontal_ratio(device);
    } else if settings.position == DockPosition::Center {
        settings.clear_display_dock_horizontal_ratio(device);
    } else {
        settings.set_display_dock_horizontal_ratio(device, 0.5);
    }
}

/// Computes the dock preview bar's proportional span along its edge using the shared
/// dock width policy (`full_width_active`, `DockShellStyle::FullWidthBar`, and
/// `settings::effective_width`) without starting any renderer.
pub fn preview_dock_bar_fraction(
    settings: &DockSettings,
    monitor: &MonitorInfo,
    edge: DockEdge,
) -> f32 {
    let span_dips = match edge {
        DockEdge::Bottom | DockEdge::Unknown => monitor.width() as f32 / monitor.dpi_scale.max(0.5),
        DockEdge::Left | DockEdge::Right => monitor.height() as f32 / monitor.dpi_scale.max(0.5),
    }
    .max(1.0);

    if opentaskbar_ui::layout::themed_full_width_active(settings) {
        return 0.92;
    }
    if settings.dock_width_mode == DockWidthMode::Auto {
        return 0.56;
    }
    (settings::effective_width(settings, span_dips) / span_dips).clamp(0.24, 0.92)
}

fn preview_capsule_width(tile_w: f32) -> f32 {
    (tile_w * 0.28)
        .clamp(22.0, 64.0)
        .min((tile_w - ISLAND_TRACK_INSET * 2.0).max(14.0))
}

opentaskbar_core::translation_bundle! {
    struct DisplayLayoutStrings {
        inherit: loc::Key::DisplayDockInherit,
        floating_pill: loc::Key::ShellStyleFloatingPill,
        split_islands: loc::Key::ShellStyleSplitIslands,
        full_width_bar: loc::Key::ShellStyleFullWidthBar,
        bare: loc::Key::ShellStyleBare,
        shell_style_label: loc::Key::ShellStyleLabel,
        hotkey_disabled: loc::Key::HotkeyDisabled,
        auto_hide_smart: loc::Key::AutoHideSmart,
        auto_hide_always: loc::Key::AutoHideAlways,
        auto_hide: loc::Key::AutoHide,
        unit_auto: loc::Key::UnitAuto,
        unit_pixels: loc::Key::UnitPixels,
        unit_percent: loc::Key::UnitPercent,
        dock_width_fill: loc::Key::DockWidthFill,
        dock_width_mode: loc::Key::DockWidthMode,
        dock_height_fill: loc::Key::DockHeightFill,
        dock_height_mode: loc::Key::DockHeightMode,
    }
}

impl SettingsView {
    fn display_layout_controls(
        &self,
        device: &str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = loc::t(DisplayLayoutStrings::BUNDLE);
        let profile = self
            .settings
            .monitor_dock_profile(device)
            .cloned()
            .unwrap_or_default();
        let mut rows = Vec::new();
        let style_device = device.to_owned();
        let style = self.enum_dropdown_with_state(
            "display-shell-style",
            t,
            true,
            vec![
                (s.inherit, None),
                (s.floating_pill, Some(DockShellStyle::FloatingPill)),
                (s.split_islands, Some(DockShellStyle::SplitIslands)),
                (s.full_width_bar, Some(DockShellStyle::FullWidthBar)),
                (s.bare, Some(DockShellStyle::Bare)),
            ],
            profile.shell_style,
            move |this, value, cx| {
                this.settings
                    .monitor_dock_profile_mut(&style_device)
                    .shell_style = value;
                this.auto_save(cx);
            },
            cx,
        );
        rows.push(self.setting_row(
            None,
            t,
            None,
            s.shell_style_label,
            None,
            style,
            SettingRowLayout::Inline,
        ));
        let hide_device = device.to_owned();
        let hide = self.enum_dropdown_with_state(
            "display-auto-hide",
            t,
            true,
            vec![
                (s.inherit, None),
                (s.hotkey_disabled, Some(AutoHideMode::Disabled)),
                (s.auto_hide_smart, Some(AutoHideMode::Smart)),
                (s.auto_hide_always, Some(AutoHideMode::Always)),
            ],
            profile.auto_hide,
            move |this, value, cx| {
                this.settings
                    .monitor_dock_profile_mut(&hide_device)
                    .auto_hide = value;
                this.auto_save(cx);
            },
            cx,
        );
        rows.push(self.setting_row(
            None,
            t,
            None,
            s.auto_hide,
            None,
            hide,
            SettingRowLayout::Inline,
        ));
        let width_device = device.to_owned();
        let width = self.enum_dropdown_with_state(
            "display-width-mode",
            t,
            true,
            vec![
                (s.inherit, None),
                (s.unit_auto, Some(DockWidthMode::Auto)),
                (s.unit_pixels, Some(DockWidthMode::Pixels)),
                (s.unit_percent, Some(DockWidthMode::Percent)),
                (s.dock_width_fill, Some(DockWidthMode::Fill)),
            ],
            profile.width_mode,
            move |this, value, cx| {
                this.settings
                    .monitor_dock_profile_mut(&width_device)
                    .width_mode = value;
                this.auto_save(cx);
            },
            cx,
        );
        rows.push(self.setting_row(
            None,
            t,
            None,
            s.dock_width_mode,
            None,
            width,
            SettingRowLayout::Inline,
        ));
        let width_mode = profile.width_mode.unwrap_or(self.settings.dock_width_mode);
        if matches!(width_mode, DockWidthMode::Pixels | DockWidthMode::Percent) {
            let percent = width_mode == DockWidthMode::Percent;
            let (min, max, step) = crate::dock_width_stepper_bounds(width_mode);
            let read_device = device.to_owned();
            let write_device = device.to_owned();
            let read = move |s: &DockSettings| {
                let p = s.monitor_dock_profile(&read_device);
                if percent {
                    p.and_then(|p| p.width_percent)
                        .unwrap_or(s.dock_width_percent)
                } else {
                    p.and_then(|p| p.width_pixels)
                        .unwrap_or(s.dock_width_pixels)
                }
            };
            let value = read(&self.settings);
            let control = self.number_stepper_with_suffix_with_state(
                "display-width-value",
                t,
                true,
                value,
                if percent { "%" } else { "" },
                min,
                max,
                step,
                read,
                move |s, value| {
                    let p = s.monitor_dock_profile_mut(&write_device);
                    if percent {
                        p.width_percent = Some(value);
                    } else {
                        p.width_pixels = Some(value);
                    }
                },
                cx,
            );
            rows.push(self.setting_row(
                None,
                t,
                None,
                loc::t(if percent {
                    "DockWidthPercent"
                } else {
                    "DockWidthPixels"
                }),
                None,
                control,
                SettingRowLayout::Inline,
            ));
        }
        let height_device = device.to_owned();
        let height = self.enum_dropdown_with_state(
            "display-height-mode",
            t,
            true,
            vec![
                (s.inherit, None),
                (s.unit_auto, Some(DockHeightMode::Auto)),
                (s.unit_pixels, Some(DockHeightMode::Pixels)),
                (s.unit_percent, Some(DockHeightMode::Percent)),
                (s.dock_height_fill, Some(DockHeightMode::Fill)),
            ],
            profile.height_mode,
            move |this, value, cx| {
                this.settings
                    .monitor_dock_profile_mut(&height_device)
                    .height_mode = value;
                this.auto_save(cx);
            },
            cx,
        );
        rows.push(self.setting_row(
            None,
            t,
            None,
            s.dock_height_mode,
            None,
            height,
            SettingRowLayout::Inline,
        ));
        let height_mode = profile
            .height_mode
            .unwrap_or(self.settings.dock_height_mode);
        if matches!(
            height_mode,
            DockHeightMode::Pixels | DockHeightMode::Percent
        ) {
            let percent = height_mode == DockHeightMode::Percent;
            let (min, max, step) = crate::dock_height_stepper_bounds(height_mode);
            let read_device = device.to_owned();
            let write_device = device.to_owned();
            let read = move |s: &DockSettings| {
                let p = s.monitor_dock_profile(&read_device);
                if percent {
                    p.and_then(|p| p.height_percent)
                        .unwrap_or(s.dock_height_percent)
                } else {
                    p.and_then(|p| p.height_pixels)
                        .unwrap_or(s.dock_height_pixels)
                }
            };
            let value = read(&self.settings);
            let control = self.number_stepper_with_suffix_with_state(
                "display-height-value",
                t,
                true,
                value,
                if percent { "%" } else { "" },
                min,
                max,
                step,
                read,
                move |s, value| {
                    let p = s.monitor_dock_profile_mut(&write_device);
                    if percent {
                        p.height_percent = Some(value);
                    } else {
                        p.height_pixels = Some(value);
                    }
                },
                cx,
            );
            rows.push(self.setting_row(
                None,
                t,
                None,
                loc::t(if percent {
                    "DockHeightPercent"
                } else {
                    "DockHeightPixels"
                }),
                None,
                control,
                SettingRowLayout::Inline,
            ));
        }
        rows
    }

    pub(crate) fn render_displays(
        &self,
        t: &UiTheme,
        content_width: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let monitors = &self.display_monitors;
        let single_monitor = monitors.len() <= 1;
        let di_disabled = !self.settings.dynamic_island_enable;
        let follow_mouse = self.settings.dynamic_island_follow_mouse();
        let snapshot =
            DisplaysSnapshot::build(monitors, &self.settings, self.selected_display.as_deref());
        let selected_idx = snapshot.selected_idx;

        let canvas_w = preview_stage_width(content_width, t.border_width);
        let layout = compute_monitor_layout(monitors, canvas_w, PREVIEW_MAX_CANVAS_H);
        let dock_edge = effective_edge(&self.settings);
        let is_horizontal_dock = !matches!(dock_edge, DockEdge::Left | DockEdge::Right);
        let dock_full_width = opentaskbar_ui::layout::themed_full_width_active(&self.settings);

        let mut canvas = div()
            .relative()
            .w(px(canvas_w))
            .h(px(layout.canvas_height))
            .rounded(px(PREVIEW_CHASSIS_RADIUS))
            .border_1()
            .border_color(rgba(t.border))
            .bg(rgba(t.canvas_bg))
            .overflow_hidden();

        let monitor_devices: Rc<[String]> = monitors
            .iter()
            .map(|m| m.settings_id().to_owned())
            .collect();
        for rect in layout.rects {
            let mon = &monitors[rect.index];
            let is_selected = selected_idx == Some(rect.index);
            let dock_role = snapshot.dock_roles[rect.index];
            // In follow-mouse mode the runtime owns a single moving HWND: show it once
            // on the selected display with a follow-cursor marker rather than duplicating
            // capsules across every monitor.
            let show_follow_marker = follow_mouse && !di_disabled && is_selected;
            let show_per_monitor_island =
                !follow_mouse && !di_disabled && snapshot.island_active[rect.index];
            let show_island_capsule = show_follow_marker || show_per_monitor_island;
            let ratio = if show_follow_marker {
                0.5
            } else {
                effective_island_horizontal_ratio(&self.settings, mon)
            };
            let capsule_w = preview_capsule_width(rect.width);
            let capsule_left = ISLAND_TRACK_INSET
                + (rect.width - capsule_w - ISLAND_TRACK_INSET * 2.0).max(0.0) * ratio;

            let device = mon.settings_id().to_owned();
            let id = SharedString::from(format!("display-tile-{}", rect.index));
            let focus = self.switch_focus_handle(&id.clone().into(), cx);
            let frame = apply_focus_ring(
                div()
                    .id(id)
                    .absolute()
                    .left(px(rect.x))
                    .top(px(rect.y))
                    .w(px(rect.width))
                    .h(px(rect.height))
                    .rounded(px(8.0))
                    .border_color(rgba(if is_selected { t.accent } else { t.border }))
                    .when(is_selected, gpui::Styled::border_2)
                    .when(!is_selected, gpui::Styled::border_1)
                    .overflow_hidden()
                    .cursor_pointer(),
                t,
                FocusPolicy::FocusVisible,
            )
            .hover({
                let hover_border = if is_selected { t.accent } else { t.line_strong };
                move |style| style.border_color(rgba(hover_border))
            });

            let mut tile = Card::new()
                .padding_steps(0.0)
                .style(
                    Style::new()
                        .size_full()
                        .border_width(0.0)
                        .rounded(7.0)
                        .gap(0.0),
                )
                .background(paint(if is_selected {
                    t.accent_soft
                } else {
                    t.surface
                }));

            // Slider maps the pointer directly to a value, losing the capsule grab offset.
            if show_island_capsule {
                let track_bounds: Rc<Cell<Option<(f32, f32)>>> = Rc::new(Cell::new(None));
                let measure_bounds = track_bounds.clone();

                let mut track = div()
                    .id(SharedString::from(format!(
                        "display-island-track-{}",
                        rect.index
                    )))
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .h(px(22.0))
                    .child(
                        gpui::canvas(
                            move |bounds, _, _| {
                                measure_bounds.set(Some((
                                    f32::from(bounds.origin.x),
                                    f32::from(bounds.size.width).max(1.0),
                                )));
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    // Center alignment hairline.
                    .child(
                        div()
                            .absolute()
                            .top(px(0.0))
                            .left(px(rect.width * 0.5 - 0.5))
                            .h(px(13.0))
                            .flex()
                            .child(Separator::new().orientation(Orientation::Vertical)),
                    )
                    // Full-width hairline under the capsule keeps the drag range
                    // readable on every theme, including High Contrast.
                    .child(
                        div()
                            .absolute()
                            .top(px(8.5))
                            .left(px(0.0))
                            .right(px(0.0))
                            .h(px(1.0))
                            .bg(rgba(t.separator)),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(4.0))
                            .left(px(capsule_left))
                            .w(px(capsule_w))
                            .h(px(10.0))
                            .rounded(px(5.0))
                            .bg(rgba(if show_follow_marker {
                                t.line_strong
                            } else {
                                t.accent
                            }))
                            // Contrast ring keeps the pill readable over both
                            // plain and selected tiles in every theme.
                            .border_1()
                            .border_color(rgba(if show_follow_marker {
                                t.accent
                            } else {
                                t.accent_fg
                            })),
                    );

                if show_per_monitor_island {
                    let down_bounds = track_bounds;
                    let down_device = device.clone();
                    let drag_start_device = device.clone();
                    let drag_move_device = device.clone();

                    track = track
                        .cursor_ew_resize()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                this.selected_display = Some(down_device.clone());
                                if let Some((left, width)) = down_bounds.get() {
                                    let pointer_x = f32::from(ev.position.x);
                                    if let Some(offset) = island_grab_offset_on_capsule(
                                        pointer_x,
                                        left,
                                        width,
                                        capsule_w,
                                        ISLAND_TRACK_INSET,
                                        ratio,
                                    ) {
                                        // Persist the grab point on SettingsView so rerenders
                                        // from `cx.notify()` or `live_save()` never reset it.
                                        this.island_drag_grab_offset =
                                            Some((down_device.clone(), offset));
                                        cx.notify();
                                    } else {
                                        // Direct click on the track moves the capsule center there.
                                        let center_offset = capsule_w * 0.5;
                                        this.island_drag_grab_offset =
                                            Some((down_device.clone(), center_offset));
                                        let next = island_ratio_from_drag(
                                            pointer_x,
                                            left,
                                            width,
                                            capsule_w,
                                            ISLAND_TRACK_INSET,
                                            center_offset,
                                        );
                                        if this
                                            .settings
                                            .dynamic_island_horizontal_ratio(&down_device)
                                            .is_none_or(|cur| (cur - next).abs() >= 0.005)
                                        {
                                            this.settings.set_dynamic_island_horizontal_ratio(
                                                &down_device,
                                                &down_device,
                                                next,
                                            );
                                            this.auto_save(cx);
                                        } else {
                                            cx.notify();
                                        }
                                    }
                                }
                            }),
                        )
                        .on_drag(
                            IslandCapsuleDrag {
                                device: drag_start_device,
                                capsule_w,
                            },
                            |_, _, _, cx| cx.new(|_| gpui::Empty),
                        )
                        .on_drag_move::<IslandCapsuleDrag>(cx.listener(
                            move |this, ev: &gpui::DragMoveEvent<IslandCapsuleDrag>, _, cx| {
                                let payload = ev.drag(cx);
                                if !payload.device.eq_ignore_ascii_case(&drag_move_device) {
                                    return;
                                }
                                let left = f32::from(ev.bounds.origin.x);
                                let width = f32::from(ev.bounds.size.width).max(1.0);
                                let pointer_x = f32::from(ev.event.position.x);
                                let grab = resolve_drag_grab_offset(
                                    this.island_drag_grab_offset.as_ref(),
                                    &drag_move_device,
                                    payload.capsule_w,
                                );
                                let next = island_ratio_from_drag(
                                    pointer_x,
                                    left,
                                    width,
                                    payload.capsule_w,
                                    ISLAND_TRACK_INSET,
                                    grab,
                                );
                                this.selected_display = Some(drag_move_device.clone());
                                if this
                                    .settings
                                    .dynamic_island_horizontal_ratio(&drag_move_device)
                                    .is_none_or(|cur| (cur - next).abs() >= 0.005)
                                {
                                    this.settings.set_dynamic_island_horizontal_ratio(
                                        &drag_move_device,
                                        &drag_move_device,
                                        next,
                                    );
                                    this.live_save(cx);
                                }
                            },
                        ));
                }
                tile = tile.child(track);
            }

            // Adaptive center label so narrow/many-monitor tiles stay legible without clipping.
            let friendly = monitor_display_name(mon, &self.display_friendly_names);
            let dpi_pct = (mon.dpi_scale * 100.0).round() as i32;
            let meta_line = if dpi_pct != 100 {
                format!(
                    "{}×{} · {}",
                    mon.width(),
                    mon.height(),
                    loc::t(loc::Key::Percent.arg(&dpi_pct.to_string()))
                )
            } else {
                format!("{}×{}", mon.width(), mon.height())
            };
            let title_text = if rect.width >= 104.0 {
                format!("{} · {friendly}", rect.index + 1)
            } else {
                format!("{}", rect.index + 1)
            };

            let mut center = div()
                .w_full()
                .h_full()
                .px(px(6.0))
                .pt(px(16.0))
                .pb(px(18.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(fonts::scaled_role_size(
                            opentaskbar_design::tokens::TypeRole::RowTitle,
                        )))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgba(t.text_primary))
                        .truncate()
                        .child(title_text),
                );

            if rect.height >= 64.0 && rect.width >= 88.0 {
                center = center.child(
                    div()
                        .text_size(px(fonts::scaled_role_size(
                            opentaskbar_design::tokens::TypeRole::Metadata,
                        )))
                        .text_color(rgba(t.text_secondary))
                        .truncate()
                        .child(meta_line),
                );
            }

            if rect.height >= 92.0 && rect.width >= 112.0 {
                let mut tags = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .mt(px(2.0));
                let mut has_tag = false;
                if mon.is_primary {
                    has_tag = true;
                    tags = tags.child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(rgba(t.surface_muted))
                            .border_1()
                            .border_color(rgba(t.border))
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::ChipSecondary,
                            )))
                            .text_color(rgba(t.text_secondary))
                            .child(loc::t(loc::Key::TargetDisplayPrimary)),
                    );
                }
                if dock_role == MonitorDockRole::Main {
                    has_tag = true;
                    tags = tags.child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(rgba(t.accent))
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::ChipSecondary,
                            )))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgba(t.accent_fg))
                            .child(loc::t(loc::Key::DisplayMainDockBadge)),
                    );
                }
                if has_tag {
                    center = center.child(tags);
                }
            }

            tile = tile.child(center);
            // Effective Dock bar indicator reflecting width mode, Full Width, edge, and role.
            if dock_role != MonitorDockRole::None {
                let dock_color = match dock_role {
                    MonitorDockRole::Main => t.accent,
                    MonitorDockRole::Mirrored => (t.accent & 0xffff_ff00) | 0x8c,
                    MonitorDockRole::Secondary => t.line_strong,
                    MonitorDockRole::None => 0,
                };
                let frac = preview_dock_bar_fraction(&self.settings, mon, dock_edge);
                match dock_edge {
                    DockEdge::Bottom | DockEdge::Unknown => {
                        let dock_draggable = !dock_full_width;
                        let bar_w = (rect.width * frac)
                            .clamp(18.0, (rect.width - DOCK_TRACK_INSET * 2.0).max(10.0));
                        let dock_ratio = if dock_full_width {
                            0.5
                        } else {
                            self.settings.effective_dock_horizontal_ratio(&device)
                        };
                        let bar_left = DOCK_TRACK_INSET
                            + (rect.width - bar_w - DOCK_TRACK_INSET * 2.0).max(0.0) * dock_ratio;

                        let dock_track_bounds: Rc<Cell<Option<(f32, f32)>>> =
                            Rc::new(Cell::new(None));
                        let measure_dock_bounds = dock_track_bounds.clone();
                        #[cfg(test)]
                        let test_bounds_entity = cx.entity().downgrade();
                        #[cfg(test)]
                        let test_bounds_idx = rect.index;
                        let dock_track_id =
                            SharedString::from(format!("display-dock-track-{}", rect.index));

                        let mut dock_track = div()
                            .id(dock_track_id.clone())
                            .absolute()
                            .bottom(px(0.0))
                            .left(px(0.0))
                            .right(px(0.0))
                            .h(px(20.0))
                            .child(
                                gpui::canvas(
                                    move |bounds, _, _app| {
                                        measure_dock_bounds.set(Some((
                                            f32::from(bounds.origin.x),
                                            f32::from(bounds.size.width).max(1.0),
                                        )));
                                        #[cfg(test)]
                                        if let Some(view) = test_bounds_entity.upgrade() {
                                            view.read(_app)
                                                .dock_track_test_bounds
                                                .borrow_mut()
                                                .insert(test_bounds_idx, bounds);
                                        }
                                    },
                                    |_, (), _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            );

                        if dock_draggable {
                            dock_track = dock_track
                                // Center alignment hairline.
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(0.0))
                                        .left(px(rect.width * 0.5 - 0.5))
                                        .h(px(12.0))
                                        .flex()
                                        .child(Separator::new().orientation(Orientation::Vertical)),
                                )
                                // Full-width hairline under the bar keeps the drag range
                                // readable on every theme, including High Contrast.
                                .child(
                                    div()
                                        .absolute()
                                        .bottom(px(6.5))
                                        .left(px(0.0))
                                        .right(px(0.0))
                                        .h(px(1.0))
                                        .bg(rgba(t.separator)),
                                );
                        }

                        dock_track = dock_track.child(
                            div()
                                .absolute()
                                .bottom(px(4.0))
                                .left(px(bar_left))
                                .w(px(bar_w))
                                .h(px(6.0))
                                .rounded(px(3.0))
                                .bg(rgba(dock_color))
                                .when(dock_draggable, |bar| {
                                    bar.border_1().border_color(rgba(
                                        if dock_role == MonitorDockRole::Main {
                                            t.accent_fg
                                        } else {
                                            t.accent
                                        },
                                    ))
                                }),
                        );

                        if dock_draggable {
                            let dock_focus =
                                self.switch_focus_handle(&gpui::ElementId::from(dock_track_id), cx);
                            let down_bounds = dock_track_bounds;
                            let down_device = device.clone();
                            let drag_start_device = device.clone();
                            let drag_move_device = device.clone();
                            let key_dock_device = device.clone();

                            dock_track = apply_focus_ring(dock_track, t, FocusPolicy::FocusVisible)
                                .track_focus(&dock_focus)
                                .cursor_ew_resize()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                                        this.selected_display = Some(down_device.clone());
                                        if let Some((left, width)) = down_bounds.get() {
                                            let pointer_x = f32::from(ev.position.x);
                                            if let Some(offset) = dock_grab_offset_on_bar(
                                                pointer_x,
                                                left,
                                                width,
                                                bar_w,
                                                DOCK_TRACK_INSET,
                                                dock_ratio,
                                            ) {
                                                this.dock_drag_grab_offset =
                                                    Some((down_device.clone(), offset));
                                                cx.notify();
                                            } else {
                                                let center_offset = bar_w * 0.5;
                                                this.dock_drag_grab_offset =
                                                    Some((down_device.clone(), center_offset));
                                                let next = dock_ratio_from_drag(
                                                    pointer_x,
                                                    left,
                                                    width,
                                                    bar_w,
                                                    DOCK_TRACK_INSET,
                                                    center_offset,
                                                );
                                                if (this
                                                    .settings
                                                    .effective_dock_horizontal_ratio(&down_device)
                                                    - next)
                                                    .abs()
                                                    >= 0.005
                                                {
                                                    this.settings
                                                        .set_display_dock_horizontal_ratio(
                                                            &down_device,
                                                            next,
                                                        );
                                                    this.auto_save(cx);
                                                } else {
                                                    cx.notify();
                                                }
                                            }
                                        }
                                    }),
                                )
                                .on_drag(
                                    DockBarDrag {
                                        device: drag_start_device,
                                        bar_w,
                                    },
                                    |_, _, _, cx| cx.new(|_| gpui::Empty),
                                )
                                .on_drag_move::<DockBarDrag>(cx.listener(
                                    move |this, ev: &gpui::DragMoveEvent<DockBarDrag>, _, cx| {
                                        let payload = ev.drag(cx);
                                        if !payload.device.eq_ignore_ascii_case(&drag_move_device) {
                                            return;
                                        }
                                        let left = f32::from(ev.bounds.origin.x);
                                        let width = f32::from(ev.bounds.size.width).max(1.0);
                                        let pointer_x = f32::from(ev.event.position.x);
                                        let grab = resolve_drag_grab_offset(
                                            this.dock_drag_grab_offset.as_ref(),
                                            &drag_move_device,
                                            payload.bar_w,
                                        );
                                        let next = dock_ratio_from_drag(
                                            pointer_x,
                                            left,
                                            width,
                                            payload.bar_w,
                                            DOCK_TRACK_INSET,
                                            grab,
                                        );
                                        this.selected_display = Some(drag_move_device.clone());
                                        if (this
                                            .settings
                                            .effective_dock_horizontal_ratio(&drag_move_device)
                                            - next)
                                            .abs()
                                            >= 0.005
                                        {
                                            this.settings.set_display_dock_horizontal_ratio(
                                                &drag_move_device,
                                                next,
                                            );
                                            this.live_save(cx);
                                        }
                                    },
                                ))
                                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                                    let step = if ev.keystroke.modifiers.shift {
                                        DOCK_KEYBOARD_FINE_STEP
                                    } else {
                                        DOCK_KEYBOARD_STEP
                                    };
                                    let cur = this
                                        .settings
                                        .effective_dock_horizontal_ratio(&key_dock_device);
                                    match ev.keystroke.key.as_str() {
                                        "left" => {
                                            let next = nudge_dock_horizontal_ratio(cur, -step);
                                            this.selected_display = Some(key_dock_device.clone());
                                            if (cur - next).abs() >= 0.005 {
                                                this.settings.set_display_dock_horizontal_ratio(
                                                    &key_dock_device,
                                                    next,
                                                );
                                                this.auto_save(cx);
                                            } else {
                                                cx.notify();
                                            }
                                            cx.stop_propagation();
                                        }
                                        "right" => {
                                            let next = nudge_dock_horizontal_ratio(cur, step);
                                            this.selected_display = Some(key_dock_device.clone());
                                            if (cur - next).abs() >= 0.005 {
                                                this.settings.set_display_dock_horizontal_ratio(
                                                    &key_dock_device,
                                                    next,
                                                );
                                                this.auto_save(cx);
                                            } else {
                                                cx.notify();
                                            }
                                            cx.stop_propagation();
                                        }
                                        "home" => {
                                            this.selected_display = Some(key_dock_device.clone());
                                            this.settings.set_display_dock_horizontal_ratio(
                                                &key_dock_device,
                                                0.0,
                                            );
                                            this.auto_save(cx);
                                            cx.stop_propagation();
                                        }
                                        "end" => {
                                            this.selected_display = Some(key_dock_device.clone());
                                            this.settings.set_display_dock_horizontal_ratio(
                                                &key_dock_device,
                                                1.0,
                                            );
                                            this.auto_save(cx);
                                            cx.stop_propagation();
                                        }
                                        "backspace" | "delete" => {
                                            this.selected_display = Some(key_dock_device.clone());
                                            reset_display_dock_horizontal_position(
                                                &mut this.settings,
                                                &key_dock_device,
                                            );
                                            this.auto_save(cx);
                                            cx.stop_propagation();
                                        }
                                        _ => {}
                                    }
                                }));
                        }
                        tile = tile.child(dock_track);
                    }
                    DockEdge::Left => {
                        let bar_h = (rect.height * frac).clamp(18.0, (rect.height - 8.0).max(10.0));
                        tile = tile.child(
                            div()
                                .absolute()
                                .left(px(4.0))
                                .top(px((rect.height - bar_h) * 0.5))
                                .w(px(5.0))
                                .h(px(bar_h))
                                .rounded(px(2.5))
                                .bg(rgba(dock_color)),
                        );
                    }
                    DockEdge::Right => {
                        let bar_h = (rect.height * frac).clamp(18.0, (rect.height - 8.0).max(10.0));
                        tile = tile.child(
                            div()
                                .absolute()
                                .right(px(4.0))
                                .top(px((rect.height - bar_h) * 0.5))
                                .w(px(5.0))
                                .h(px(bar_h))
                                .rounded(px(2.5))
                                .bg(rgba(dock_color)),
                        );
                    }
                }
            }

            let mut info = plainui::accessibility::AccessibilityInfo::for_role(
                plainui::accessibility::SemanticRole::RadioButton,
            );
            info.name = Some(friendly.into());
            info.selected = Some(is_selected);
            let devices = monitor_devices.clone();
            let select = cx.listener(move |this, index: &usize, _, cx| {
                this.selected_display = Some(devices[*index].clone());
                cx.notify();
            });
            canvas = canvas.child(display_tile(
                frame,
                tile,
                info,
                focus,
                rect.index,
                monitor_devices.len(),
                move |index, win, app| select(&index, win, app),
            ));
        }

        // Crisp theme-token bezel ring inset inside the chassis. The overlay
        // carries no handlers, so tile hover/click/drag hit-testing is untouched.
        canvas = canvas.child(
            div()
                .absolute()
                .top(px(2.0))
                .left(px(2.0))
                .right(px(2.0))
                .bottom(px(2.0))
                .rounded(px(PREVIEW_CHASSIS_RING_RADIUS))
                .border_1()
                .border_color(rgba(t.separator)),
        );

        let refresh_entity = cx.entity().downgrade();
        let layout_row = div()
            .w_full()
            .px(px(ROW_INSET))
            .py(px(14.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                            .text_color(rgba(t.text_secondary))
                            .child(if single_monitor {
                                loc::t(loc::Key::DisplaySingleMonitorHint)
                            } else {
                                loc::t(loc::Key::SettingsPageDisplaysDescription)
                            }),
                    )
                    .child(
                        Button::with_id(
                            "displays-refresh",
                            loc::t(loc::Key::WirelessBatteryRefresh),
                        )
                        .variant(PlainButtonVariant::Secondary)
                        .size(ButtonSize::Md)
                        .style_override(crate::plainui_theme::secondary_button_override(t))
                        .on_click(move |_, _, app| {
                            let _ = refresh_entity.update(app, |this, cx| {
                                this.refresh_display_monitors(cx);
                            });
                        }),
                    ),
            )
            .child(
                // Matching centered inner box: the stage renders at exactly the
                // width its rect layout was computed for, centered in the row.
                div().w_full().flex().justify_center().child(canvas),
            )
            .into_any_element();

        let mut cards = vec![setting_section(
            loc::t(loc::Key::DisplayLayoutHeading),
            vec![layout_row],
        )];

        // Section 2: Selected Display Settings (single panel reflecting the selected monitor).
        if let Some(idx) = selected_idx
            && let Some(sel) = monitors.get(idx)
        {
            let sel_device = sel.settings_id().to_owned();
            let sel_friendly = monitor_display_name(sel, &self.display_friendly_names);
            let sel_dock_role = snapshot.dock_roles[idx];
            let sel_dpi = (sel.dpi_scale * 100.0).round() as i32;
            let sel_summary = format!(
                "{} · {} ({}×{}, {})",
                idx + 1,
                sel_friendly,
                sel.width(),
                sel.height(),
                loc::t(loc::Key::Percent.arg(&sel_dpi.to_string()))
            );

            let explicit_target = self
                .settings
                .target_display
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let already_main = sel_dock_role == MonitorDockRole::Main
                && (explicit_target.is_some_and(|saved| monitor_matches_target(sel, saved))
                    || (explicit_target.is_none() && sel.is_primary));
            let can_set_main = !already_main;
            let set_main_device = sel_device.clone();

            let mut target_controls = div().flex().items_center().gap(px(8.0)).flex_shrink_0();
            if explicit_target.is_some() {
                let follow_primary_entity = cx.entity().downgrade();
                target_controls = target_controls.child(
                    Button::with_id(
                        "display-follow-primary",
                        loc::t(loc::Key::DisplayFollowPrimary),
                    )
                    .variant(PlainButtonVariant::Secondary)
                    .size(ButtonSize::Md)
                    .style_override(crate::plainui_theme::secondary_button_override(t))
                    .on_click(move |_, _, app| {
                        let _ = follow_primary_entity.update(app, |this, cx| {
                            this.settings.target_display = None;
                            this.auto_save(cx);
                        });
                    }),
                );
            }
            let set_main_entity = cx.entity().downgrade();
            let set_main_btn = Button::with_id(
                "display-set-main-dock",
                if already_main {
                    loc::t(loc::Key::DisplayMainDockBadge)
                } else {
                    loc::t(loc::Key::DisplaySetMainDock)
                },
            )
            .variant(if can_set_main {
                PlainButtonVariant::Solid
            } else {
                PlainButtonVariant::Secondary
            })
            .size(ButtonSize::Md)
            .disabled(!can_set_main)
            .on_click(move |_, _, app| {
                let _ = set_main_entity.update(app, |this, cx| {
                    this.settings.target_display = Some(set_main_device.clone());
                    this.auto_save(cx);
                });
            });
            let set_main_btn = if can_set_main {
                set_main_btn
            } else {
                set_main_btn.style_override(crate::plainui_theme::secondary_button_override(t))
            };
            target_controls = target_controls.child(set_main_btn);

            let mut selected_rows: Vec<AnyElement> = vec![
                div()
                    .w_full()
                    .px(px(ROW_INSET))
                    .py(px(12.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(icon_glyph("\u{E7F4}", 15.0, t.accent))
                            .child(
                                div()
                                    .text_size(px(fonts::scaled_role_size(
                                        opentaskbar_design::tokens::TypeRole::RowTitle,
                                    )))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgba(t.text_primary))
                                    .child(sel_summary),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(sel.is_primary, |row| {
                                row.child(badge(t, loc::t(loc::Key::TargetDisplayPrimary), false))
                            })
                            .when(sel_dock_role == MonitorDockRole::Main, |row| {
                                row.child(badge(t, loc::t(loc::Key::DisplayMainDockBadge), true))
                            }),
                    )
                    .into_any_element(),
            ];

            if let Some(disconnected_name) = saved_target_disconnected(monitors, &self.settings) {
                selected_rows.push(
                    div()
                        .w_full()
                        .px(px(ROW_INSET))
                        .py(px(10.0))
                        .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t(
                            loc::Key::DisplayDisconnectedNote.arg(&disconnected_name),
                        ))
                        .into_any_element(),
                );
            }

            selected_rows.push(self.setting_row(
                Some("TargetDisplay"),
                t,
                Some("\u{E7F4}"),
                loc::t(loc::Key::TargetDisplay),
                Some(loc::t(loc::Key::TargetDisplayDescription).into()),
                target_controls,
                SettingRowLayout::Inline,
            ));

            // Per-display dock size on top of the display's own scaling, with Reset to native.
            let has_dock = sel_dock_role != MonitorDockRole::None;
            if sel_dock_role == MonitorDockRole::Main {
                let mut targets = vec![(loc::t(loc::Key::HotkeyDisabled).to_owned(), None)];
                for (index, monitor) in monitors.iter().enumerate() {
                    if matches!(
                        snapshot.dock_roles[index],
                        MonitorDockRole::Secondary | MonitorDockRole::Mirrored
                    ) && let Some(id) = monitor.stable_id.as_ref()
                        && self.settings.monitor_accepts_widget_overflow(id)
                    {
                        targets.push((monitor.display_label(), Some(id.clone())));
                    }
                }
                if let Some(saved) = self.settings.dock_widget_overflow_display.as_ref()
                    && !targets.iter().any(|(_, id)| id.as_ref() == Some(saved))
                {
                    targets.push((saved.clone(), Some(saved.clone())));
                }
                let current = targets
                    .iter()
                    .position(|(_, id)| *id == self.settings.dock_widget_overflow_display)
                    .unwrap_or(0);
                let options = targets
                    .iter()
                    .enumerate()
                    .map(|(i, (label, _))| (label.clone(), i))
                    .collect();
                let control = self.enum_dropdown_with_state(
                    "display-widget-overflow",
                    t,
                    true,
                    options,
                    current,
                    move |this, index, cx| {
                        if let Some((_, id)) = targets.get(index) {
                            this.settings.dock_widget_overflow_display.clone_from(id);
                            this.auto_save(cx);
                        }
                    },
                    cx,
                );
                selected_rows.push(self.setting_row(
                    None,
                    t,
                    None,
                    loc::t(loc::Key::DisplayDockOverflow),
                    Some(loc::t(loc::Key::DisplayDockOverflowDescription).into()),
                    control,
                    SettingRowLayout::Inline,
                ));
            }
            if sel_dock_role != MonitorDockRole::Main && sel.stable_id.is_some() {
                let mode = self
                    .settings
                    .monitor_dock_profile(&sel_device)
                    .map_or(MonitorDockMode::Inherit, |profile| profile.mode);
                let mode_device = sel_device.clone();
                let mode_control = self.enum_dropdown_with_state(
                    "display-dock-mode",
                    t,
                    true,
                    vec![
                        (
                            loc::t(loc::Key::DisplayDockInherit),
                            MonitorDockMode::Inherit,
                        ),
                        (loc::t(loc::Key::HotkeyDisabled), MonitorDockMode::Disabled),
                        (
                            loc::t(loc::Key::DisplayDockLightStrip),
                            MonitorDockMode::LightStrip,
                        ),
                        (loc::t(loc::Key::DisplayDockFull), MonitorDockMode::FullDock),
                        (
                            loc::t(loc::Key::DisplayDockWidgetsOnly),
                            MonitorDockMode::WidgetsOnly,
                        ),
                        (
                            loc::t(loc::Key::MirrorMainDock),
                            MonitorDockMode::MirrorMain,
                        ),
                    ],
                    mode,
                    move |this, mode, cx| {
                        if mode == MonitorDockMode::Inherit {
                            this.settings.remove_monitor_dock_profile(&mode_device);
                        } else {
                            this.settings.monitor_dock_profile_mut(&mode_device).mode = mode;
                        }
                        this.auto_save(cx);
                    },
                    cx,
                );
                selected_rows.push(self.setting_row(
                    Some("DisplayDockMode"),
                    t,
                    Some("\u{E7F4}"),
                    loc::t(loc::Key::DisplayDockMode),
                    None,
                    mode_control,
                    SettingRowLayout::Inline,
                ));
                if matches!(
                    mode,
                    MonitorDockMode::FullDock
                        | MonitorDockMode::WidgetsOnly
                        | MonitorDockMode::LightStrip
                ) {
                    let scope = self
                        .settings
                        .monitor_dock_profile(&sel_device)
                        .and_then(|profile| profile.apps)
                        .unwrap_or(self.settings.secondary_apps);
                    let apps_device = sel_device.clone();
                    let apps_control = self.enum_dropdown_with_state(
                        "display-dock-apps",
                        t,
                        mode != MonitorDockMode::WidgetsOnly,
                        vec![
                            (
                                loc::t(loc::Key::SecondaryAppsCurrent),
                                SecondaryAppScope::CurrentMonitorOnly,
                            ),
                            (
                                loc::t(loc::Key::SecondaryAppsAll),
                                SecondaryAppScope::AllMonitors,
                            ),
                        ],
                        scope,
                        move |this, scope, cx| {
                            this.settings.monitor_dock_profile_mut(&apps_device).apps = Some(scope);
                            this.auto_save(cx);
                        },
                        cx,
                    );
                    selected_rows.push(self.setting_row(
                        None,
                        t,
                        Some("\u{E7C4}"),
                        loc::t(loc::Key::SecondaryApps),
                        Some(loc::t(loc::Key::SecondaryAppsDescription).into()),
                        apps_control,
                        SettingRowLayout::Inline,
                    ));
                }
                if matches!(
                    mode,
                    MonitorDockMode::FullDock | MonitorDockMode::WidgetsOnly
                ) {
                    selected_rows.extend(self.display_layout_controls(&sel_device, t, cx));
                    let background = self
                        .settings
                        .monitor_dock_profile(&sel_device)
                        .and_then(|p| p.background);
                    let background_device = sel_device.clone();
                    let background_control = self.enum_dropdown_with_state(
                        "display-dock-background",
                        t,
                        true,
                        vec![
                            (loc::t(loc::Key::DisplayDockInherit), None),
                            (
                                loc::t(loc::Key::SurfaceGlass),
                                Some(SurfaceBackground::Glass),
                            ),
                            (
                                loc::t(loc::Key::SurfaceSolid),
                                Some(SurfaceBackground::Solid),
                            ),
                            (loc::t(loc::Key::SurfaceNone), Some(SurfaceBackground::None)),
                            (
                                loc::t(loc::Key::SurfaceTrueBlack),
                                Some(SurfaceBackground::TrueBlack),
                            ),
                        ],
                        background,
                        move |this, value, cx| {
                            this.settings
                                .monitor_dock_profile_mut(&background_device)
                                .background = value;
                            this.auto_save(cx);
                        },
                        cx,
                    );
                    selected_rows.push(self.setting_row(
                        None,
                        t,
                        None,
                        loc::t(loc::Key::DockBackground),
                        None,
                        background_control,
                        SettingRowLayout::Inline,
                    ));
                    let opacity = self
                        .settings
                        .monitor_dock_profile(&sel_device)
                        .and_then(|p| p.opacity)
                        .unwrap_or(self.settings.dock_opacity)
                        .clamp(0.0, 1.0);
                    let opacity_device = sel_device.clone();
                    let opacity_control = self.setting_slider_with_state(
                        "display-dock-opacity",
                        t,
                        true,
                        opacity as f32,
                        101,
                        loc::t(
                            loc::Key::OpacityPercent
                                .arg(&((opacity * 100.0).round() as i32).to_string()),
                        ),
                        move |this, index, _, cx| {
                            this.settings
                                .monitor_dock_profile_mut(&opacity_device)
                                .opacity = Some(index as f64 / 100.0);
                            this.auto_save(cx);
                        },
                        cx,
                    );
                    selected_rows.push(self.setting_row(
                        None,
                        t,
                        None,
                        loc::t(loc::Key::SurfaceOpacityLabel),
                        None,
                        opacity_control,
                        SettingRowLayout::Inline,
                    ));
                    let mut effective = self.settings.clone();
                    effective.focus_mode = false;
                    let global_active: Vec<_> = widgets::active_widgets(&effective)
                        .into_iter()
                        .map(|widget| widget.id.to_string())
                        .collect();
                    effective.apply_monitor_dock_profile(&sel_device);
                    let active = widgets::active_widgets(&effective);
                    for widget in widgets::catalog_widgets().filter(|widget| {
                        active.iter().any(|item| item.id == widget.id)
                            || global_active.iter().any(|id| id == widget.id.as_ref())
                            || self.settings.installed_widgets.iter().any(|id| {
                                opentaskbar_core::dynamic_island::same_widget_id(
                                    id,
                                    widget.id.as_ref(),
                                )
                            })
                    }) {
                        let id = widget.id.to_string();
                        let checked = active.iter().any(|item| item.id == id);
                        let device = sel_device.clone();
                        let toggle_id = id.clone();
                        let control = self.bool_switch_with_state(
                            format!("display-widget-{id}"),
                            t,
                            true,
                            BoolSwitchBinding::Custom {
                                checked,
                                on_toggle: Rc::new(move |this, _win, cx| {
                                    let mut scoped = this.settings.clone();
                                    scoped.apply_monitor_dock_profile(&device);
                                    scoped.focus_mode = false;
                                    let mut selected: Vec<String> =
                                        widgets::active_widgets(&scoped)
                                            .into_iter()
                                            .map(|item| item.id.to_string())
                                            .collect();
                                    if checked {
                                        selected.retain(|item| item != &toggle_id);
                                    } else {
                                        selected.push(toggle_id.clone());
                                    }
                                    this.settings.monitor_dock_profile_mut(&device).widgets =
                                        Some(selected);
                                    this.auto_save(cx);
                                }),
                            },
                            cx,
                        );
                        selected_rows.push(self.setting_row(
                            None,
                            t,
                            None,
                            widgets::widget_name(&id),
                            None,
                            control,
                            SettingRowLayout::Inline,
                        ));
                    }
                }
            }
            let scale_pct = (self.settings.display_dock_scale(&sel_device) * 100.0).round() as i32;
            let (scale_min, scale_steps) = super::dock::percent_slider_range(
                DISPLAY_DOCK_SCALE_RANGE.0,
                DISPLAY_DOCK_SCALE_RANGE.1,
            );
            let slider_device = sel_device.clone();
            let scale_reset_device = sel_device.clone();
            let scale_reset_entity = cx.entity().downgrade();
            let scale_controls = div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .flex_shrink_0()
                .when(scale_pct != 100, |row| {
                    row.child(
                        Button::with_id("display-dock-scale-reset", loc::t(loc::Key::Reset))
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .disabled(!has_dock)
                            .on_click(move |_, _, app| {
                                let _ = scale_reset_entity.update(app, |this, cx| {
                                    this.settings
                                        .set_display_dock_scale(&scale_reset_device, 1.0);
                                    this.auto_save(cx);
                                });
                            }),
                    )
                })
                .child(self.setting_slider_with_state(
                    "display-dock-scale",
                    t,
                    has_dock,
                    (scale_pct - scale_min) as f32 / (scale_steps - 1) as f32,
                    scale_steps,
                    loc::t(loc::Key::Percent.arg(&scale_pct.to_string())),
                    move |this, i, _, cx| {
                        let next = f64::from(scale_min + i as i32) / 100.0;
                        if (this.settings.display_dock_scale(&slider_device) - next).abs() > 0.001 {
                            this.settings.set_display_dock_scale(&slider_device, next);
                            this.auto_save(cx);
                        }
                    },
                    cx,
                ));
            selected_rows.push(
                disabled_hint_with_state(
                    SharedString::from("hint-displays-0"),
                    t,
                    !has_dock,
                    loc::t(loc::Key::DisabledReasonDockHidden),
                    |_enabled, _cx| {
                        self.setting_row(
                            Some("DisplayDockScale"),
                            t,
                            Some("\u{E8A3}"),
                            loc::t(loc::Key::DisplayDockScale),
                            Some(loc::t(loc::Key::DisplayDockScaleDesc).into()),
                            scale_controls,
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
            );

            // Per-display Dock horizontal position presets + percentage readout + reset.
            let sel_dock_ratio = if dock_full_width {
                0.5
            } else {
                self.settings.effective_dock_horizontal_ratio(&sel_device)
            };
            let dock_pos_enabled = has_dock && is_horizontal_dock && !dock_full_width;
            let dock_segmented = div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .p(px(3.0))
                .rounded(px(CONTROL_RADIUS + 2.0))
                .bg(rgba(t.surface_muted))
                .border_1()
                .border_color(rgba(t.border))
                .children(
                    [
                        (0.0_f32, "Left", DockPosition::Left),
                        (0.5, "Center", DockPosition::Center),
                        (1.0, "Right", DockPosition::Right),
                    ]
                    .into_iter()
                    .map(|(target, label, dock_pos)| {
                        let preset_device = sel_device.clone();
                        let key_preset_device = sel_device.clone();
                        let active = (sel_dock_ratio - target).abs() < 0.025;
                        let hover_bg = if active {
                            t.accent_hover
                        } else {
                            t.surface_hover
                        };
                        let hover_fg = if active { t.accent_fg } else { t.text_primary };
                        let btn_id = SharedString::from(format!("display-dock-preset-{label}"));
                        let btn = div()
                            .id(btn_id.clone())
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(CONTROL_RADIUS))
                            .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                            .font_weight(if active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .bg(rgba(if active { t.accent } else { 0x0000_0000 }))
                            .text_color(rgba(if active {
                                t.accent_fg
                            } else {
                                t.text_secondary
                            }));
                        let btn = if dock_pos_enabled {
                            let btn_focus =
                                self.switch_focus_handle(&gpui::ElementId::from(btn_id), cx);
                            apply_focus_ring(btn, t, FocusPolicy::FocusVisible)
                                .track_focus(&btn_focus)
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgba(hover_bg)).text_color(rgba(hover_fg)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.settings
                                        .set_display_dock_horizontal_ratio(&preset_device, target);
                                    if !this.settings.show_on_all_monitors {
                                        this.settings.position = dock_pos;
                                    }
                                    this.auto_save(cx);
                                }))
                                .on_key_up(cx.listener(
                                    move |this, ev: &gpui::KeyUpEvent, _, cx| {
                                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                                            this.settings.set_display_dock_horizontal_ratio(
                                                &key_preset_device,
                                                target,
                                            );
                                            if !this.settings.show_on_all_monitors {
                                                this.settings.position = dock_pos;
                                            }
                                            this.auto_save(cx);
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                        } else {
                            btn
                        };
                        btn.child(loc::t(label))
                    }),
                );

            let reset_dock_device = sel_device.clone();
            let reset_dock_pos_entity = cx.entity().downgrade();
            let dock_pos_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(badge(
                    t,
                    loc::t(loc::Key::Percent.arg(&format!("{:.0}", sel_dock_ratio * 100.0))),
                    false,
                ))
                .child(dock_segmented)
                .child(
                    Button::with_id("display-dock-reset", loc::t(loc::Key::Reset))
                        .variant(PlainButtonVariant::Secondary)
                        .size(ButtonSize::Md)
                        .style_override(crate::plainui_theme::secondary_button_override(t))
                        .disabled(!dock_pos_enabled)
                        .on_click(move |_, _, app| {
                            let _ = reset_dock_pos_entity.update(app, |this, cx| {
                                reset_display_dock_horizontal_position(
                                    &mut this.settings,
                                    &reset_dock_device,
                                );
                                this.auto_save(cx);
                            });
                        }),
                );

            selected_rows.push(
                disabled_hint_with_state(
                    SharedString::from("hint-displays-8"),
                    t,
                    !dock_pos_enabled,
                    DisabledReasons::from_reasons(
                        [
                            (!has_dock).then(|| loc::t(loc::Key::DisabledReasonDockHidden)),
                            (!is_horizontal_dock)
                                .then(|| loc::t(loc::Key::DisabledReasonDockSideEdge)),
                            dock_full_width.then(|| loc::t(loc::Key::DisabledReasonDockFullWidth)),
                        ]
                        .into_iter()
                        .flatten(),
                    ),
                    |_enabled, _cx| {
                        self.setting_row(
                            Some("DisplayDockHorizontalPosition"),
                            t,
                            Some("\u{E8E3}"),
                            loc::t(loc::Key::DisplayDockHorizontalPosition),
                            Some(loc::t(loc::Key::DisplayDockPositionDesc).into()),
                            dock_pos_controls,
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
            );

            // Follow-mouse sits with the selected display's island rows: the
            // per-display toggle and position below are inert while it is on.
            let follow_mouse_enabled = !di_disabled && !single_monitor;
            selected_rows.push(
                disabled_hint_with_state(
                    SharedString::from("hint-displays-1"),
                    t,
                    !follow_mouse_enabled,
                    DisabledReasons::from_reasons(
                        [
                            di_disabled.then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonEnableAbove
                                        .arg(loc::t(loc::Key::DynamicIslandEnable)),
                                )
                            }),
                            single_monitor
                                .then(|| loc::t(loc::Key::DisabledReasonSingleDisplay).to_owned()),
                        ]
                        .into_iter()
                        .flatten(),
                    ),
                    |enabled, cx| {
                        self.setting_row(
                            Some("DynamicIslandFollowMouse"),
                            t,
                            Some("\u{E962}"),
                            loc::t(loc::Key::DynamicIslandFollowMouse),
                            None,
                            self.bool_switch_with_state(
                                "di-follow-mouse",
                                t,
                                enabled,
                                BoolSwitchBinding::Custom {
                                    checked: follow_mouse,
                                    on_toggle: std::rc::Rc::new(move |this, _win, cx| {
                                        if !follow_mouse_enabled {
                                            return;
                                        }
                                        let next = !this.settings.dynamic_island_follow_mouse();
                                        this.settings.set_dynamic_island_follow_mouse(next);
                                        this.auto_save(cx);
                                    }),
                                },
                                cx,
                            ),
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
            );

            // Per-monitor Dynamic Island toggle with optional return-to-automatic Reset.
            let sel_island_active = snapshot.island_active[idx];
            let has_override = self
                .settings
                .dynamic_island_display_override(&sel_device)
                .is_some();
            let island_toggle_enabled = !di_disabled && !follow_mouse;
            let toggle_device = sel_device.clone();
            let clear_device = sel_device.clone();
            let mut island_toggle_controls =
                div().flex().items_center().gap(px(8.0)).flex_shrink_0();
            if has_override {
                let clear_override_entity = cx.entity().downgrade();
                island_toggle_controls = island_toggle_controls.child(
                    Button::with_id("display-island-override-reset", loc::t(loc::Key::Reset))
                        .variant(PlainButtonVariant::Secondary)
                        .size(ButtonSize::Md)
                        .style_override(crate::plainui_theme::secondary_button_override(t))
                        .disabled(!island_toggle_enabled)
                        .on_click(move |_, _, app| {
                            let _ = clear_override_entity.update(app, |this, cx| {
                                this.settings
                                    .clear_dynamic_island_display_override(&clear_device);
                                this.auto_save(cx);
                            });
                        }),
                );
            }
            island_toggle_controls = island_toggle_controls.child(self.bool_switch_with_state(
                "display-island-enabled",
                t,
                island_toggle_enabled,
                BoolSwitchBinding::Custom {
                    checked: sel_island_active,
                    on_toggle: std::rc::Rc::new(move |this, _win, cx| {
                        if !this.settings.dynamic_island_enable
                            || this.settings.dynamic_island_follow_mouse()
                        {
                            return;
                        }
                        let next = !sel_island_active;
                        this.settings
                            .set_dynamic_island_display_enabled(&toggle_device, next);
                        this.auto_save(cx);
                    }),
                },
                cx,
            ));
            selected_rows.push(
                disabled_hint_with_state(
                    SharedString::from("hint-displays-2"),
                    t,
                    !island_toggle_enabled,
                    DisabledReasons::from_reasons(
                        [
                            di_disabled.then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonEnableAbove
                                        .arg(loc::t(loc::Key::DynamicIslandEnable)),
                                )
                            }),
                            follow_mouse.then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonTurnOffAbove
                                        .arg(loc::t(loc::Key::DynamicIslandFollowMouse)),
                                )
                            }),
                        ]
                        .into_iter()
                        .flatten(),
                    ),
                    |_enabled, _cx| {
                        self.setting_row(
                            Some("DisplayIslandEnabled"),
                            t,
                            Some("\u{E8A1}"),
                            loc::t(loc::Key::DisplayIslandEnabled),
                            Some(loc::t(loc::Key::DisplayIslandEnabledDesc).into()),
                            island_toggle_controls,
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
            );

            // Dynamic Island horizontal position presets + percentage readout + reset.
            let sel_ratio = effective_island_horizontal_ratio(&self.settings, sel);
            let pos_enabled = island_toggle_enabled && sel_island_active;
            let preset_device = sel_device.clone();
            let select = cx.listener(move |this, target: &f32, _, cx| {
                this.settings.set_dynamic_island_horizontal_ratio(
                    &preset_device,
                    &preset_device,
                    *target,
                );
                this.auto_save(cx);
            });
            let segmented = island_presets(
                t,
                self.resolve_is_dark(),
                sel_ratio,
                pos_enabled,
                self.switch_focus_handle(&"display-island-presets".into(), cx),
                move |target, window, app| select(&target, window, app),
            );

            let reset_device = sel_device.clone();
            let reset_pos_entity = cx.entity().downgrade();
            let pos_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .child(badge(
                    t,
                    loc::t(loc::Key::Percent.arg(&format!("{:.0}", sel_ratio * 100.0))),
                    false,
                ))
                .child(segmented)
                .child(
                    Button::with_id("display-island-reset", loc::t(loc::Key::Reset))
                        .variant(PlainButtonVariant::Secondary)
                        .size(ButtonSize::Md)
                        .style_override(crate::plainui_theme::secondary_button_override(t))
                        .disabled(!pos_enabled)
                        .on_click(move |_, _, app| {
                            let _ = reset_pos_entity.update(app, |this, cx| {
                                this.settings
                                    .clear_dynamic_island_custom_position(&reset_device);
                                this.auto_save(cx);
                            });
                        }),
                );

            selected_rows.push(
                disabled_hint_with_state(
                    SharedString::from("hint-displays-3"),
                    t,
                    !pos_enabled,
                    DisabledReasons::from_reasons(
                        [
                            follow_mouse.then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonTurnOffAbove
                                        .arg(loc::t(loc::Key::DynamicIslandFollowMouse)),
                                )
                            }),
                            (!sel_island_active).then(|| {
                                loc::t(loc::Key::DisabledReasonIslandNotOnDisplay).to_owned()
                            }),
                            di_disabled.then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonEnableAbove
                                        .arg(loc::t(loc::Key::DynamicIslandEnable)),
                                )
                            }),
                        ]
                        .into_iter()
                        .flatten(),
                    ),
                    |_enabled, _cx| {
                        self.setting_row(
                            Some("DynamicIslandHorizontalPosition"),
                            t,
                            Some("\u{E745}"),
                            loc::t(loc::Key::DynamicIslandHorizontalPosition),
                            Some(
                                if follow_mouse {
                                    loc::t(loc::Key::SettingDescDynamicIslandFollowMouse)
                                } else {
                                    loc::t(loc::Key::DisplayIslandPositionDesc)
                                }
                                .into(),
                            ),
                            pos_controls,
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
            );

            cards.push(setting_section(
                loc::t(loc::Key::DisplaySelectedHeading),
                selected_rows,
            ));
        }

        // Section 3: General Dock Display Behavior (moved from Dock page).
        let multi_dock_enabled = !single_monitor && self.settings.show_on_all_monitors;
        let secondary_controls_enabled = multi_dock_enabled && !self.settings.mirror_main_dock;
        let secondary_apps_dd = self.enum_dropdown_with_state(
            "dock-secondary-apps",
            t,
            multi_dock_enabled,
            vec![
                (
                    loc::t(loc::Key::SecondaryAppsCurrent),
                    SecondaryAppScope::CurrentMonitorOnly,
                ),
                (
                    loc::t(loc::Key::SecondaryAppsAll),
                    SecondaryAppScope::AllMonitors,
                ),
            ],
            self.settings.secondary_apps,
            move |this, scope, cx| {
                if !multi_dock_enabled {
                    return;
                }
                this.settings.secondary_apps = scope;
                this.auto_save(cx);
            },
            cx,
        );

        cards.push(setting_section(
            loc::t(loc::Key::DisplayDockBehaviorHeading),
            vec![
                disabled_hint_with_state(
                    SharedString::from("hint-displays-4"),
                    t,
                    single_monitor,
                    loc::t(loc::Key::DisabledReasonSingleDisplay),
                    |enabled, cx| {
                        self.setting_row(
                            Some("AllMonitors"),
                            t,
                            Some("\u{E7F4}"),
                            loc::t(loc::Key::AllMonitors),
                            Some(loc::t(loc::Key::AllMonitorsDescription).into()),
                            self.bool_switch_with_state(
                                "sw-allmon",
                                t,
                                enabled,
                                BoolSwitchBinding::Custom {
                                    checked: self.settings.show_on_all_monitors,
                                    on_toggle: std::rc::Rc::new(move |this, _win, cx| {
                                        if single_monitor {
                                            return;
                                        }
                                        this.settings.show_on_all_monitors =
                                            !this.settings.show_on_all_monitors;
                                        this.auto_save(cx);
                                    }),
                                },
                                cx,
                            ),
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
                disabled_hint_with_state(
                    SharedString::from("hint-displays-5"),
                    t,
                    !multi_dock_enabled,
                    loc::t(loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::AllMonitors))),
                    |enabled, cx| {
                        self.setting_row(
                            Some("MirrorMainDock"),
                            t,
                            Some("\u{E7F4}"),
                            loc::t(loc::Key::MirrorMainDock),
                            Some(loc::t(loc::Key::MirrorMainDockDescription).into()),
                            self.bool_switch_with_state(
                                "sw-mirror-dock",
                                t,
                                enabled,
                                BoolSwitchBinding::Custom {
                                    checked: self.settings.mirror_main_dock,
                                    on_toggle: std::rc::Rc::new(move |this, _win, cx| {
                                        if !multi_dock_enabled {
                                            return;
                                        }
                                        this.settings.mirror_main_dock =
                                            !this.settings.mirror_main_dock;
                                        this.auto_save(cx);
                                    }),
                                },
                                cx,
                            ),
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
                disabled_hint_with_state(
                    SharedString::from("hint-displays-6"),
                    t,
                    !secondary_controls_enabled,
                    DisabledReasons::from_reasons(
                        [
                            (!multi_dock_enabled).then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonEnableAbove
                                        .arg(loc::t(loc::Key::AllMonitors)),
                                )
                            }),
                            self.settings.mirror_main_dock.then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonTurnOffAbove
                                        .arg(loc::t(loc::Key::MirrorMainDock)),
                                )
                            }),
                        ]
                        .into_iter()
                        .flatten(),
                    ),
                    |_enabled, _cx| {
                        self.setting_row(
                            Some("SecondaryApps"),
                            t,
                            Some("\u{E7C4}"),
                            loc::t(loc::Key::SecondaryApps),
                            Some(loc::t(loc::Key::SecondaryAppsDescription).into()),
                            secondary_apps_dd,
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
                disabled_hint_with_state(
                    SharedString::from("hint-displays-7"),
                    t,
                    !secondary_controls_enabled,
                    DisabledReasons::from_reasons(
                        [
                            (!multi_dock_enabled).then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonEnableAbove
                                        .arg(loc::t(loc::Key::AllMonitors)),
                                )
                            }),
                            self.settings.mirror_main_dock.then(|| {
                                loc::t(
                                    loc::Key::DisabledReasonTurnOffAbove
                                        .arg(loc::t(loc::Key::MirrorMainDock)),
                                )
                            }),
                        ]
                        .into_iter()
                        .flatten(),
                    ),
                    |enabled, cx| {
                        self.setting_row(
                            Some("SecondaryWidgets"),
                            t,
                            Some("\u{E74C}"),
                            loc::t(loc::Key::SecondaryWidgets),
                            Some(loc::t(loc::Key::SecondaryWidgetsDescription).into()),
                            self.bool_switch_with_state(
                                "sw-secondary-widgets",
                                t,
                                enabled,
                                BoolSwitchBinding::Custom {
                                    checked: self.settings.secondary_widgets,
                                    on_toggle: std::rc::Rc::new(move |this, _win, cx| {
                                        if !secondary_controls_enabled {
                                            return;
                                        }
                                        this.settings.secondary_widgets =
                                            !this.settings.secondary_widgets;
                                        this.auto_save(cx);
                                    }),
                                },
                                cx,
                            ),
                            SettingRowLayout::Inline,
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
                // Moved from the Dock page: window-scope behavior belongs
                // with the multi-display page.
                self.setting_row(
                    Some("CurrentDesktopOnly"),
                    t,
                    Some("\u{E7C4}"),
                    loc::t(loc::Key::CurrentDesktopOnly),
                    Some(loc::t(loc::Key::CurrentDesktopOnlyDescription).into()),
                    self.bool_switch(
                        "sw-vdesk",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.current_desktop_only,
                            field: |s| &mut s.current_desktop_only,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            ],
        ));

        cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview_monitor(
        handle: usize,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        primary: bool,
    ) -> MonitorInfo {
        MonitorInfo {
            handle,
            device_name: format!(r"\\.\DISPLAY{handle}"),
            stable_id: None,
            left,
            top,
            right,
            bottom,
            dpi_scale: 1.0,
            is_primary: primary,
        }
    }

    /// The stage element must render at exactly the width its rect layout is
    /// computed for. The original bug stretched the canvas to the full row
    /// width (`w_full`) while `compute_monitor_layout` centered rects inside
    /// the capped stage width, leaving wide-window previews off-center.
    #[test]
    fn stage_width_tracks_content_then_caps_for_centering() {
        assert_eq!(preview_stage_width(f32::NAN, 1.0), 0.0);
        assert_eq!(preview_stage_width(0.0, 1.0), 0.0);
        assert_eq!(preview_stage_width(732.0, 1.0), 698.0);
        assert_eq!(preview_stage_width(732.0, 2.0), 696.0);
        for content_width in [
            160.0, 280.0, 320.0, 520.0, 732.0, 800.0, 1366.0, 1920.0, 4096.0,
        ] {
            let row = content_width - ROW_INSET * 2.0 - 2.0;
            let stage = preview_stage_width(content_width, 1.0);
            assert_eq!(stage, row.min(PREVIEW_STAGE_MAX_W));
        }
    }

    #[test]
    fn single_monitor_preview_centers_narrow_and_wide() {
        for content_width in [640.0, 732.0, 800.0, 1366.0, 1920.0] {
            let stage_w = preview_stage_width(content_width, 1.0);
            let monitors = vec![preview_monitor(1, 0, 0, 2560, 1440, true)];
            let layout = compute_monitor_layout(&monitors, stage_w, PREVIEW_MAX_CANVAS_H);
            assert_eq!(layout.rects.len(), 1);
            let rect = layout.rects[0];
            // Existing single-monitor readability cap (pinned in tests.rs).
            assert!(
                rect.width <= 320.5,
                "single-monitor cap regressed at content width {content_width}"
            );
            let mid = rect.x + rect.width * 0.5;
            assert!(
                (mid - stage_w * 0.5).abs() <= 0.5,
                "single monitor drifted {} px off-center at content width {content_width}",
                (mid - stage_w * 0.5).abs()
            );
        }
    }

    #[test]
    fn multi_monitor_preview_centers_narrow_and_wide() {
        for content_width in [560.0, 640.0, 800.0, 1366.0, 1920.0] {
            let stage_w = preview_stage_width(content_width, 1.0);
            let monitors = vec![
                preview_monitor(1, 0, 0, 1920, 1080, true),
                preview_monitor(2, 1920, 0, 3840, 1080, false),
            ];
            let layout = compute_monitor_layout(&monitors, stage_w, PREVIEW_MAX_CANVAS_H);
            assert_eq!(layout.rects.len(), 2);
            // Horizontal: the scaled desktop bounding box is centered in the stage.
            let left = layout.rects[0].x;
            let last = layout.rects[1];
            let right = stage_w - (last.x + last.width);
            assert!(
                (left - right).abs() <= 0.5,
                "horizontal centering drifted {left} vs {right} at content width {content_width}"
            );
            // Vertical: equal gaps above and below the bounding box.
            let top = layout.rects[0].y;
            let bottom = layout.canvas_height - (layout.rects[0].y + layout.rects[0].height);
            assert!(
                (top - bottom).abs() <= 0.5,
                "vertical centering drifted {top} vs {bottom} at content width {content_width}"
            );
            // Responsive stage height stays inside the authored band.
            assert!(layout.canvas_height >= PREVIEW_MIN_CANVAS_H);
            assert!(layout.canvas_height <= PREVIEW_MAX_CANVAS_H);
        }
    }

    /// Portrait + landscape mixes clamp the stage height; horizontal centering
    /// must survive that clamp instead of hugging the left edge.
    #[test]
    fn mixed_orientation_multi_monitor_preview_stays_centered() {
        for content_width in [560.0, 800.0, 1920.0] {
            let stage_w = preview_stage_width(content_width, 1.0);
            let monitors = vec![
                preview_monitor(1, 0, 0, 1080, 1920, true),
                preview_monitor(2, -1920, 0, 0, 1080, false),
            ];
            let layout = compute_monitor_layout(&monitors, stage_w, PREVIEW_MAX_CANVAS_H);
            assert_eq!(layout.rects.len(), 2);
            let first = layout.rects[0];
            let last = layout.rects[1];
            let left = first.x.min(last.x);
            let right = stage_w - (first.x + first.width).max(last.x + last.width);
            assert!(
                (left - right).abs() <= 0.5,
                "clamped-height centering drifted {left} vs {right} at content width {content_width}"
            );
            assert!(layout.canvas_height <= PREVIEW_MAX_CANVAS_H);
        }
    }
}
