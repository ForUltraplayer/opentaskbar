#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
use std::borrow::Cow;

use opentaskbar_shell::appbar::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP};
use opentaskbar_shell::native_tray::{NativeBar, NativeBarPending};

use crate::dock::*;

/// Space kept between the visible dock and a native taskbar it runs beside.
pub(crate) const NATIVE_BAR_GAP_DIPS: f32 = 8.0;
/// Outer margin of a side dock's window.
pub(crate) const SIDE_DOCK_MARGIN_DIPS: f32 = 12.0;

/// `monitor` without the strip of `px` pixels along `edge` (`ABE_*`).
fn trimmed(monitor: &MonitorInfo, edge: u32, px: i32) -> MonitorInfo {
    let mut area = monitor.clone();
    match edge {
        ABE_LEFT => area.left = (area.left + px).min(area.right - 1),
        ABE_TOP => area.top = (area.top + px).min(area.bottom - 1),
        ABE_RIGHT => area.right = (area.right - px).max(area.left + 1),
        ABE_BOTTOM => area.bottom = (area.bottom - px).max(area.top + 1),
        _ => {}
    }
    area
}

/// The native taskbar to stay clear of after a new measurement. Explorer being
/// gone for a moment is not a change: the dock keeps its place until it returns.
pub(crate) fn next_native_bar(
    current: Option<NativeBar>,
    replaces_taskbar: bool,
    measured: Result<Option<NativeBar>, NativeBarPending>,
) -> Option<NativeBar> {
    if replaces_taskbar {
        None
    } else {
        measured.unwrap_or(current)
    }
}

/// Measures the native taskbar on `monitor` unless this session hides it.
pub(crate) fn measure_native_bar(monitor: usize, current: Option<NativeBar>) -> Option<NativeBar> {
    let replaces = !crate::taskbar_consent::native_taskbar_stays();
    let measured = if replaces {
        Ok(None)
    } else {
        opentaskbar_shell::native_tray::native_bar_on_monitor(monitor)
    };
    next_native_bar(current, replaces, measured)
}

pub fn guid_eq(a: windows_sys::core::GUID, b: windows_sys::core::GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

pub fn full_width_active(settings: &DockSettings) -> bool {
    layout::themed_full_width_active(settings)
}

// Settings and monitor changes replace EffectiveMetrics. These inputs can also
// change in place between reloads (resize, edit mode and live content).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WindowInputs {
    slots: usize,
    folders: usize,
    monitor_width: f32,
    dpi: f32,
    custom: Option<f32>,
    live: Option<f32>,
    reserve: f32,
}

#[derive(Clone, Debug, Default)]
pub struct EffectiveMetrics {
    pub(crate) active_widgets: Option<Vec<widgets::WidgetDescriptorHandle>>,
    pub(crate) window: std::cell::Cell<Option<(WindowInputs, (f32, f32))>>,
    pub(crate) width_dips: Option<f32>,
    pub(crate) height_dips: Option<f32>,
    pub(crate) top_gap_dips: Option<i32>,
    pub(crate) bottom_gap_dips: Option<i32>,
    pub(crate) widget_densities: HashMap<String, f32>,
    /// Live resting content width (shell, unmagnified apps, live widget widths,
    /// trail, and viewport insets). Lets the window grow with dynamic widget widths
    /// (Clock seconds, Stats columns, ...) that the static descriptors don't know.
    pub(crate) live_rest_content_dips: Option<f32>,
    /// Main-axis span held for the edit-mode Done slot (0 outside edit mode).
    pub(crate) edit_reserve_dips: f32,
    /// Visible native taskbar on this dock's display.
    pub(crate) native_bar: Option<NativeBar>,
}

impl EffectiveMetrics {
    /// [`Self::for_monitor`] beside a visible native taskbar.
    pub(crate) fn beside_native_bar(
        settings: &DockSettings,
        monitor: &MonitorInfo,
        native_bar: Option<NativeBar>,
    ) -> Self {
        let probe = Self {
            native_bar,
            ..Self::default()
        };
        let width = probe.dock_area_size(settings, monitor).0 as f32;
        Self {
            native_bar,
            ..Self::for_monitor_rect(
                settings,
                width / monitor.dpi_scale,
                monitor.height() as f32 / monitor.dpi_scale,
                monitor.dpi_scale,
            )
        }
    }

    /// Part of `monitor` the dock is placed in: everything except a visible
    /// native taskbar and the gap to it.
    pub(crate) fn dock_area<'a>(
        &self,
        settings: &DockSettings,
        monitor: &'a MonitorInfo,
    ) -> Cow<'a, MonitorInfo> {
        self.native_bar.map_or(Cow::Borrowed(monitor), |bar| {
            let gap = self.native_bar_gap_px(bar, settings, monitor.dpi_scale);
            Cow::Owned(trimmed(monitor, bar.edge, bar.thickness_px + gap))
        })
    }

    /// Width and height of [`Self::dock_area`], cheap enough for every frame.
    pub(crate) fn dock_area_size(
        &self,
        settings: &DockSettings,
        monitor: &MonitorInfo,
    ) -> (i32, i32) {
        let (width, height) = (monitor.width(), monitor.height());
        let Some(bar) = self.native_bar else {
            return (width, height);
        };
        let taken = bar.thickness_px + self.native_bar_gap_px(bar, settings, monitor.dpi_scale);
        if matches!(bar.edge, ABE_LEFT | ABE_RIGHT) {
            ((width - taken).max(1), height)
        } else {
            (width, (height - taken).max(1))
        }
    }

    /// Pixels to add so the visible dock ends [`NATIVE_BAR_GAP_DIPS`] before the
    /// bar. The dock window already holds a margin of its own on some sides; it
    /// counts towards the gap, and a larger one is kept.
    fn native_bar_gap_px(&self, bar: NativeBar, settings: &DockSettings, dpi: f32) -> i32 {
        let edge = effective_edge(settings);
        let own = if layout::is_vertical(edge) {
            SIDE_DOCK_MARGIN_DIPS
        } else if bar.edge == ABE_BOTTOM {
            self.bottom_inset_dips()
        } else {
            0.0
        };
        let px = |dips: f32| (dips * dpi).round() as i32;
        (px(NATIVE_BAR_GAP_DIPS) - px(own)).max(0)
    }

    /// Part of `monitor` a visible native taskbar leaves free, without the gap.
    pub(crate) fn free_area<'a>(&self, monitor: &'a MonitorInfo) -> Cow<'a, MonitorInfo> {
        self.native_bar.map_or(Cow::Borrowed(monitor), |bar| {
            Cow::Owned(trimmed(monitor, bar.edge, bar.thickness_px))
        })
    }

    /// AppBar rectangle of a dock of `window_width` x `strip_px`. Below a bottom
    /// dock it always reaches the display edge: the shell cuts its own bar out,
    /// and an auto-hidden bar has no strip that could be cut out.
    pub(crate) fn appbar_rect(
        &self,
        settings: &DockSettings,
        monitor: &MonitorInfo,
        window_width: i32,
        strip_px: i32,
    ) -> RECT {
        let edge = effective_edge(settings);
        if layout::is_vertical(edge) {
            return monitor_appbar_rect(edge, &self.free_area(monitor), window_width, strip_px);
        }
        let below = monitor.bottom - self.dock_area(settings, monitor).bottom;
        monitor_appbar_rect(edge, monitor, window_width, strip_px + below)
    }
    /// `_dpi_scale` is retained for the existing callers only: the native
    /// taskbar thickness is resolved with Explorer's own tray DPI, never with
    /// the dock's combined DPI scale (which includes the user dock multiplier).
    #[cfg(test)]
    pub(crate) fn for_monitor(settings: &DockSettings, mon_w_dips: f32, dpi_scale: f32) -> Self {
        Self::for_monitor_rect(
            settings,
            mon_w_dips,
            opentaskbar_core::settings::dock_metrics::DEFAULT_MONITOR_EXTENT,
            dpi_scale,
        )
    }

    pub(crate) fn for_monitor_rect(
        settings: &DockSettings,
        mon_w_dips: f32,
        mon_h_dips: f32,
        _dpi_scale: f32,
    ) -> Self {
        let positive = |v: f32| (v.is_finite() && v > 0.0).then_some(v);
        let mut widget_densities = HashMap::new();
        let active_widgets = widgets::active_widgets(settings);
        for wd in &active_widgets {
            let density = settings::widget_density_for(settings, wd.id.as_ref());
            if density.is_finite() && density > 0.0 {
                widget_densities.insert(wd.id.to_string(), density);
                // Additional finance instance chips share their parent widget's density.
                let extra_ids = match wd.id.as_ref() {
                    "currency" => settings.currency_instance_ids(),
                    "crypto" => settings.crypto_instance_ids(),
                    "stockmarket" => settings.stock_market_instance_ids(),
                    _ => Vec::new(),
                };
                for id in extra_ids.into_iter().skip(1) {
                    widget_densities.insert(id, density);
                }
            }
        }
        // Only override content-fitted dimensions when the user selected an explicit
        // fixed/fill mode; `Auto` lets `resting_pill_width` / `pill_height_dips` size
        // the dock naturally so icons and widgets never trigger false scrollbars.
        let width_dips = if settings.dock_width_mode == DockWidthMode::Auto {
            None
        } else {
            positive(settings::effective_width(settings, mon_w_dips))
        };
        let height_extent = if layout::is_vertical(effective_edge(settings)) {
            mon_w_dips
        } else {
            mon_h_dips
        };
        let height_dips = match settings.dock_height_mode {
            DockHeightMode::Pixels | DockHeightMode::Percent => {
                positive(settings::effective_height_for(settings, height_extent))
            }
            DockHeightMode::Auto | DockHeightMode::Unknown => None,
            DockHeightMode::Fill if settings.edge == DockEdge::Bottom => {
                // Explorer's taskbar thickness is a physical measurement and is
                // converted with the tray's own DPI inside this helper. The
                // dock's DPI scale also carries the user's dock multiplier, so
                // dividing by it would silently shrink the native taskbar at
                // any non-100% dock scale (and on mixed-DPI monitors).
                // Without a reliable DIP measurement, Fill keeps the natural
                // pill height instead of guessing.
                opentaskbar_shell::taskbar::native_bottom_taskbar_height_dips().and_then(positive)
            }
            DockHeightMode::Fill => None,
        };
        Self {
            width_dips,
            height_dips,
            top_gap_dips: Some(if settings.dock_height_mode == DockHeightMode::Fill {
                0
            } else {
                settings::effective_top_gap_for(settings, mon_h_dips)
            }),
            bottom_gap_dips: Some(if settings.dock_height_mode == DockHeightMode::Fill {
                0
            } else {
                settings::effective_bottom_gap_for(settings, mon_h_dips)
            }),
            active_widgets: Some(active_widgets),
            window: std::cell::Cell::default(),
            widget_densities,
            live_rest_content_dips: None,
            edit_reserve_dips: 0.0,
            native_bar: None,
        }
    }

    pub(crate) fn refresh_widget_list(&mut self, settings: &DockSettings) {
        self.active_widgets = Some(widgets::active_widgets(settings));
        self.window.set(None);
    }

    pub(crate) fn window_dips(
        &self,
        settings: &DockSettings,
        animations: &IconAnimationSettings,
        slots: usize,
        monitor_width: f32,
        dpi: f32,
    ) -> (f32, f32) {
        let inputs = WindowInputs {
            slots,
            folders: settings.stack_folders.len(),
            monitor_width,
            dpi,
            custom: settings.dock_custom_width_dips,
            live: self.live_rest_content_dips,
            reserve: self.edit_reserve_dips,
        };
        if let Some((key, size)) = self.window.get()
            && key == inputs
        {
            return size;
        }
        let size =
            compute_window_dips_with_animations(settings, animations, slots, monitor_width, self);
        self.window.set(Some((inputs, size)));
        size
    }

    pub(crate) fn size_profile(&self, settings: &DockSettings) -> layout::SizeProfile {
        layout::size_profile_for_height(settings, self.height_dips)
    }

    pub(crate) fn bottom_inset_dips(&self) -> f32 {
        self.bottom_gap_dips
            .map_or(VERTICAL_EDGE_GAP, |gap| gap.max(0) as f32)
    }

    /// Height of the screen strip Windows reserves for a bottom dock, in
    /// physical pixels. It ends at the top of the visible bar, so maximized
    /// windows meet the dock; tooltip and magnification headroom is not
    /// reserved.
    pub(crate) fn reserved_strip_px(&self, settings: &DockSettings, dpi_scale: f32) -> i32 {
        let height = self
            .height_dips
            .unwrap_or_else(|| pill_height_dips(settings));
        ((height + self.bottom_inset_dips()) * dpi_scale).ceil() as i32
    }

    /// Height of the Show-Desktop corner strip: the visible shelf plus the
    /// resolved external bottom gap (0 in Fill mode). Percent/unit gap variants
    /// come from `bottom_gap_dips`, never from the raw pixel field, so the
    /// startup and reload paths agree.
    pub(crate) fn corner_height_dips(&self, settings: &DockSettings) -> f32 {
        self.size_profile(settings).shelf + self.bottom_inset_dips()
    }

    pub(crate) fn widget_density(&self, id: &str) -> f32 {
        self.widget_densities
            .get(id)
            .copied()
            .unwrap_or(1.0)
            .clamp(0.45, 1.35)
    }
}

/// AppBar reason tags of the per-monitor reservations a dock can own.
pub(crate) const SECONDARY_LIGHT_STRIP_APPBAR: &str = "secondary-light-strip";
pub(crate) const SECONDARY_DOCK_APPBAR: &str = "secondary-dock";
pub(crate) const MAIN_TARGET_APPBAR: &str = "main-target-display";

/// True for the per-monitor AppBar owners whose reservation follows the dock's
/// edge and thickness. The main dock's standalone reservation has its own
/// sync path (`sync_standalone_appbar`).
pub(crate) fn is_monitor_appbar_reason(reason: &str) -> bool {
    matches!(
        reason,
        SECONDARY_LIGHT_STRIP_APPBAR | SECONDARY_DOCK_APPBAR | MAIN_TARGET_APPBAR
    )
}

/// The bottom reservation starts at the painted pill, including any configured
/// bottom inset. Window headroom and the separate secondary shelf profile do
/// not describe the visible pill's top edge.
pub(crate) fn light_strip_appbar_rect(
    edge: DockEdge,
    window: (i32, i32, i32, i32),
    monitor: &MonitorInfo,
    pill_top: i32,
) -> RECT {
    let (x, y, w, h) = window;
    match edge {
        DockEdge::Left | DockEdge::Right => RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        DockEdge::Bottom | DockEdge::Unknown => RECT {
            left: monitor.left,
            top: pill_top.clamp(monitor.top, monitor.bottom - 1),
            right: monitor.right,
            bottom: monitor.bottom,
        },
    }
}

/// Requested AppBar rectangle spanning the dock's monitor edge. Bottom/unknown
/// edges reserve `strip_px` of height; side edges reserve the dock window's
/// cross-axis width (`window_width`).
pub(crate) fn monitor_appbar_rect(
    edge: DockEdge,
    monitor: &MonitorInfo,
    window_width: i32,
    strip_px: i32,
) -> RECT {
    let thickness = if layout::is_vertical(edge) {
        window_width.max(1)
    } else {
        strip_px.max(1)
    };
    match edge {
        DockEdge::Left => RECT {
            left: monitor.left,
            top: monitor.top,
            right: monitor.left + thickness,
            bottom: monitor.bottom,
        },
        DockEdge::Right => RECT {
            left: monitor.right - thickness,
            top: monitor.top,
            right: monitor.right,
            bottom: monitor.bottom,
        },
        DockEdge::Bottom | DockEdge::Unknown => RECT {
            left: monitor.left,
            top: (monitor.bottom - thickness).max(monitor.top),
            right: monitor.right,
            bottom: monitor.bottom,
        },
    }
}

/// `true` when `next` differs from `current` only in the settings the size
/// sliders and presets edit, so the dock can resize without a full reload.
pub fn is_sizing_only_change(current: &DockSettings, next: &DockSettings) -> bool {
    if current == next {
        return false;
    }
    let mut probe = current.clone();
    probe.position = next.position;
    probe.size = next.size;
    probe.dock_height_mode = next.dock_height_mode;
    probe.dock_scale = next.dock_scale;
    probe.dock_icon_scale = next.dock_icon_scale;
    probe.dock_icon_padding = next.dock_icon_padding;
    probe.dock_bottom_gap_pixels = next.dock_bottom_gap_pixels;
    probe.dock_top_gap_pixels = next.dock_top_gap_pixels;
    probe.dock_top_gap_percent = next.dock_top_gap_percent;
    probe.dock_top_gap_unit = next.dock_top_gap_unit;
    probe.dock_bottom_gap_percent = next.dock_bottom_gap_percent;
    probe.dock_bottom_gap_unit = next.dock_bottom_gap_unit;
    probe.dock_width_mode = next.dock_width_mode;
    probe.dock_custom_width_dips = next.dock_custom_width_dips;
    probe.edge = next.edge;
    match next
        .extra
        .get(opentaskbar_core::settings::DISPLAY_DOCK_HORIZONTAL_POSITION_KEY)
    {
        Some(value) => {
            probe.extra.insert(
                opentaskbar_core::settings::DISPLAY_DOCK_HORIZONTAL_POSITION_KEY.to_owned(),
                value.clone(),
            );
        }
        None => {
            probe
                .extra
                .remove(opentaskbar_core::settings::DISPLAY_DOCK_HORIZONTAL_POSITION_KEY);
        }
    }
    probe == *next
}

/// `true` when only the icon animation settings differ, which need no rebuild.
pub fn is_animation_only_change(current: &DockSettings, next: &DockSettings) -> bool {
    if current.icon_animations == next.icon_animations
        && current.genie_effect == next.genie_effect
        && current.micro_animations == next.micro_animations
    {
        return false;
    }
    let mut probe = current.clone();
    probe.icon_animations = next.icon_animations;
    probe.genie_effect = next.genie_effect;
    probe.micro_animations = next.micro_animations;
    probe == *next
}

/// Badge and menu transitions: opt-in, and off together with every other animation.
pub fn micro_animations_effective(settings: &DockSettings) -> bool {
    settings.micro_animations
        && effective_animations_enabled(settings.animations_enabled, settings.focus_mode)
}

/// Vertically centers app icons inside the dock pill (matching shell buttons), while reserving
/// clean room at the bottom for the running/active indicator dot inside the pill clip.
/// `AnimationFpsCap` (`0` = unlimited, `30`/`60`/`120`): clamps an effective frame rate.
pub fn apply_fps_cap(fps: u32, settings: &DockSettings) -> u32 {
    match u32::try_from(settings.animation_fps_cap) {
        Ok(cap) if cap > 0 => fps.min(cap),
        _ => fps,
    }
}

/// VSync producer target for a `hz` monitor: `0` paces with `DwmFlush` (native refresh),
/// any other value is a fixed rate below the refresh (`animation_fps` and
/// `animation_fps_cap` both apply, the lower one wins).
pub fn target_fps_for_hz(settings: &DockSettings, hz: u32) -> u32 {
    if !effective_animations_enabled(settings.animations_enabled, settings.focus_mode) {
        return 0;
    }
    let hz = hz.max(15);
    let requested = match settings.animation_fps {
        Some(fps) if fps < hz => fps.clamp(15, hz),
        _ => hz,
    };
    let capped = apply_fps_cap(requested, settings).max(15);
    if capped < hz { capped } else { 0 }
}

/// Public crate entry point mirroring `DockState::compute_target_fps`.
pub fn compute_target_fps(settings: &DockSettings, device_name: &str) -> u32 {
    DockState::compute_target_fps(settings, device_name)
}

/// Visible pill thickness for a monitor: the effective height override for a
/// horizontal dock, the size profile's shelf for a vertical one. Shared by the
/// constructor (before the first surface) and the live path so the initial
/// surfaces already use the final height.
pub(crate) fn effective_pill_height_for(
    settings: &DockSettings,
    effective: &EffectiveMetrics,
) -> f32 {
    if layout::is_vertical(effective_edge(settings)) {
        return effective.size_profile(settings).shelf;
    }
    effective
        .height_dips
        .unwrap_or_else(|| pill_height_dips(settings))
}

/// OLED display care: the dock switches to `TrueBlack` while the low-battery trigger or
/// the Night Light trigger is active; otherwise the configured background applies.
pub fn effective_dock_background(
    settings: &DockSettings,
    on_low_battery: bool,
    night_light_on: bool,
) -> SurfaceBackground {
    if (settings.oled_auto_trigger_enabled && on_low_battery)
        || (settings.oled_auto_on_night_light && night_light_on)
    {
        SurfaceBackground::TrueBlack
    } else {
        settings.dock_background
    }
}

/// Deterministic burn-in shift cycle (logical pixels).
pub const BURN_IN_SHIFT_CYCLE: [(i32, i32); 8] = [
    (0, 0),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
];

/// `(dx, dy)` burn-in nudge after `elapsed_minutes`: one cycle step every
/// `burn_in_shift_minutes`, `(0, 0)` while the feature is off.
pub fn burn_in_shift_px(settings: &DockSettings, elapsed_minutes: u64) -> (i32, i32) {
    if !settings.burn_in_shift_enabled {
        return (0, 0);
    }
    let interval = settings.burn_in_shift_minutes.clamp(5, 120) as u64;
    BURN_IN_SHIFT_CYCLE[((elapsed_minutes / interval) % BURN_IN_SHIFT_CYCLE.len() as u64) as usize]
}

/// Ambient mode dims the dock after this much user inactivity.
pub const AMBIENT_IDLE_SECS: u64 = 5 * 60;
pub const AMBIENT_DIM_OPACITY: f32 = 0.45;

pub fn idle_millis() -> Option<u64> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a valid, correctly sized LASTINPUTINFO.
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return None;
    }
    // Both counters are 32-bit tick counts; wrapping subtraction handles the 49.7 day wrap.
    let now = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount() };
    Some(u64::from(now.wrapping_sub(info.dwTime)))
}

pub(crate) fn widget_needs_shrink(overflow_dips: f32) -> bool {
    overflow_dips.is_finite() && overflow_dips > 0.5
}

/// ShrinkPriority compaction: when the resting widgets overflow by `overflow_dips`, the
/// lowest-priority widgets (`widget_shrink_priority`) are compacted first until the
/// overflow is absorbed. `bias > 0` compacts harder and reaches higher priorities,
/// `bias < 0` compacts gentler and protects more widgets; `0` uses the 0.84 scale.
pub fn widget_shrink_factors<S: AsRef<str> + Clone + Eq + std::hash::Hash>(
    widths: &[(S, f32)],
    overflow_dips: f32,
    bias: i32,
    widget_fit_scale: f32,
    clock_min_width_dips: f32,
) -> HashMap<S, f32> {
    let mut out = HashMap::new();
    if !widget_needs_shrink(overflow_dips) || widths.is_empty() {
        return out;
    }
    let bias = bias.clamp(-10, 10);
    let scale = if bias >= 0 {
        0.84 - 0.016 * bias as f32
    } else {
        0.84 + 0.012 * (-bias) as f32
    };
    // Priority ceiling: bias 0 lets every regular widget (<= 100) compact.
    let ceiling = 100 + bias * 8;
    let mut order: Vec<(u8, usize)> = widths
        .iter()
        .enumerate()
        .map(|(idx, (id, _))| (settings::widget_shrink_priority(id.as_ref()), idx))
        .filter(|(priority, _)| i32::from(*priority) <= ceiling)
        .collect();
    order.sort_by_key(|(priority, idx)| (*priority, *idx));
    let mut saved = 0.0_f32;
    for (_, idx) in order {
        if saved >= overflow_dips {
            break;
        }
        let (id, width) = &widths[idx];
        if !width.is_finite() || *width <= 0.0 {
            continue;
        }
        let widget_scale = match id.as_ref() {
            "clock" => scale.max(clock_min_width_dips * widget_fit_scale / *width),
            "stopwatch" => scale.max(crate::widgets::STOPWATCH_MIN_WIDTH_DIPS / *width),
            // These chips have no abbreviated state. Keep their glyphs and counts at
            // the same minimum scale as the audio readout instead of clipping them.
            "audio" | "dev_github_notifications" => scale.max(0.90),
            "quicksettings" => {
                scale.max(layout::QUICK_SETTINGS_MIN_WIDTH_DIPS * widget_fit_scale / *width)
            }
            _ => scale,
        };
        if widget_scale < 1.0 {
            saved += *width * (1.0 - widget_scale);
            out.insert(id.clone(), widget_scale);
        }
    }
    out
}

/// Excludes widgets explicitly set to full density from automatic overflow shrinking.
pub(crate) fn widget_shrink_candidates<S: AsRef<str> + Clone>(
    settings: &DockSettings,
    widths: &[(S, f32)],
) -> Vec<(S, f32)> {
    widths
        .iter()
        .filter(|(id, _)| {
            settings::resolve_widget_density(settings, id.as_ref())
                != settings::WidgetDensityMode::Full
        })
        .cloned()
        .collect()
}

#[cfg(test)]
#[test]
fn compact_stopwatch_has_room_for_minutes_and_seconds() {
    use crate::widgets::{
        STOPWATCH_MIN_WIDTH_DIPS, STOPWATCH_TEXT_GAP_DIPS, STOPWATCH_TEXT_LEFT_DIPS,
        TIMED_CHIP_BUTTON_INSET_DIPS, TIMED_CHIP_BUTTON_MAX_DIPS,
    };

    let full_width = 132.0;
    let scales = widget_shrink_factors(&[("stopwatch", full_width)], 100.0, 10, 1.0, 0.0);
    let compact_width = full_width * scales["stopwatch"];
    assert!((compact_width - STOPWATCH_MIN_WIDTH_DIPS).abs() < 0.01);
    let available = compact_width
        - TIMED_CHIP_BUTTON_MAX_DIPS
        - TIMED_CHIP_BUTTON_INSET_DIPS
        - STOPWATCH_TEXT_LEFT_DIPS
        - STOPWATCH_TEXT_GAP_DIPS;
    // Allow 9 DIP per character, above the 11 DIP semibold UI font's tabular advances.
    assert!(available >= 5.0 * 9.0);
}

#[cfg(test)]
#[test]
fn quick_settings_overflow_respects_compact_width_at_each_dock_scale() {
    for fit in [0.4, 0.5, 1.0] {
        let full_width = 216.0 * fit;
        let compact_width = 216.0 * 0.82 * fit;
        let scales = widget_shrink_factors(&[("quicksettings", full_width)], 100.0, 10, fit, 0.0);
        assert!((full_width * scales["quicksettings"] - compact_width).abs() < 0.001);

        // Explicit compact density already uses the minimum, so it cannot save more space.
        let scales =
            widget_shrink_factors(&[("quicksettings", compact_width)], 100.0, 10, fit, 0.0);
        assert_eq!(scales.len(), 0);
    }
}

#[cfg(test)]
#[test]
fn github_pr_issues_keeps_the_audio_minimum_width_when_dock_overflows() {
    let scales = widget_shrink_factors(
        &[("audio", 84.0), ("dev_github_notifications", 84.0)],
        1_000.0,
        0,
        1.0,
        0.0,
    );
    assert_eq!(scales["audio"], 0.90);
    assert_eq!(scales["dev_github_notifications"], 0.90);
}

#[cfg(test)]
#[test]
fn clock_overflow_preserves_the_measured_text_width() {
    for fit in [0.5, 1.0] {
        let min_width = 164.0;
        let full_width = 180.0 * fit;
        let scales = widget_shrink_factors(&[("clock", full_width)], 100.0, 10, fit, min_width);
        assert!((full_width * scales["clock"] - min_width * fit).abs() < 0.001);

        let compact = min_width * fit;
        let scales = widget_shrink_factors(&[("clock", compact)], 100.0, 10, fit, min_width);
        assert_eq!(scales.len(), 0);
    }
}

#[cfg(test)]
#[test]
fn effective_height_drives_proportional_icon_and_cell_profile() {
    let settings = DockSettings {
        size: opentaskbar_core::settings::DockSize::ExtraLarge,
        ..DockSettings::default()
    };
    let unscaled = layout::size_profile(&settings);
    let fill_48 = layout::size_profile_for_height(&settings, Some(48.0));
    assert_eq!(fill_48.shelf, 48.0);
    assert!(fill_48.cell < unscaled.cell);
    assert!(fill_48.icon < unscaled.icon);
    assert!(fill_48.cell < fill_48.shelf);
    assert!(fill_48.icon < fill_48.cell);
    assert_eq!(
        full_width_active(&settings),
        layout::themed_full_width_active(&settings)
    );
}

pub fn app_icon_vertical_metrics(pill_top: f32, pill_h: f32, icon_size: f32) -> (f32, f32, f32) {
    let k = layout::small_dock_factor(pill_h);
    let top = pill_top + ((pill_h - icon_size) * 0.5 - 1.5 * k).max(4.0 * k);
    let bottom = top + icon_size;
    // Running/active indicator sits 2 DIP higher than before so it never hugs
    // (or gets clipped by) the pill's rounded bottom edge.
    let dot_top = (bottom + 3.0 * k).min(pill_top + pill_h - 7.5 * k);
    (top, bottom, dot_top)
}

/// Returns `(show_clock_widget, show_system_stats_widget)` for a profile's
/// `enabled_widgets` list, matching canonical, legacy and mixed-case IDs
/// (`Clock`, `clock`, `SystemStats`, `stats`, ...).
pub fn profile_widget_flags(enabled_widgets: &[String]) -> (bool, bool) {
    let matches = |target: &str| {
        enabled_widgets
            .iter()
            .any(|w| settings::canonical_widget_setting_id(w).eq_ignore_ascii_case(target))
    };
    (matches("Clock"), matches("SystemStats"))
}

#[cfg(test)]
mod percent_extent_tests {
    use super::*;

    #[test]
    fn percent_height_and_edge_gaps_use_target_monitor_height() {
        let settings = DockSettings {
            edge: DockEdge::Bottom,
            dock_height_mode: DockHeightMode::Percent,
            dock_height_percent: 10,
            dock_top_gap_unit: opentaskbar_core::settings::DockGapUnit::Percent,
            dock_top_gap_percent: 2,
            dock_bottom_gap_unit: opentaskbar_core::settings::DockGapUnit::Percent,
            dock_bottom_gap_percent: 5,
            ..DockSettings::default()
        };
        let fhd = EffectiveMetrics::for_monitor_rect(&settings, 1920.0, 1080.0, 1.0);
        let uhd = EffectiveMetrics::for_monitor_rect(&settings, 3840.0, 2160.0, 1.0);
        assert_eq!(fhd.height_dips, Some(108.0));
        assert_eq!(uhd.height_dips, Some(216.0));
        assert_eq!(fhd.top_gap_dips, Some(22));
        assert_eq!(uhd.top_gap_dips, Some(43));
        assert_eq!(fhd.bottom_gap_dips, Some(54));
        assert_eq!(uhd.bottom_gap_dips, Some(108));
    }
}
