// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::dock::layout::*;

// ---------------------------------------------------------------------------
// Magnification: raised cosine + critically damped spring (reference DockFisheyeLayout).
// ---------------------------------------------------------------------------

pub fn influence_radius_for_cell(cell_size: f32, constrained: bool) -> f32 {
    if !cell_size.is_finite() || cell_size <= 0.0 {
        return INFLUENCE_RADIUS_DIPS;
    }
    if constrained {
        95.0_f32.max(cell_size * 2.1)
    } else {
        110.0_f32.max(cell_size * 2.8)
    }
}

/// C1-smooth raised-cosine falloff: 1 at the pointer, 0 at/outside the radius.
pub fn compute_falloff(distance: f32, radius: f32) -> f32 {
    if !distance.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return 0.0;
    }
    let d = distance.abs();
    if d >= radius {
        return 0.0;
    }
    if d <= 0.0 {
        return 1.0;
    }
    f32::midpoint(1.0, (std::f32::consts::PI * d / radius).cos())
}

/// Peak scale that keeps neighbours strictly non-overlapping in a constrained dock.
pub fn compute_no_overlap_max_scale(
    cell_size: f32,
    visual_icon_size: f32,
    configured_max: f32,
) -> f32 {
    if !cell_size.is_finite()
        || cell_size <= 0.0
        || !visual_icon_size.is_finite()
        || visual_icon_size <= 0.0
        || !configured_max.is_finite()
        || configured_max <= 1.0
    {
        return 1.0;
    }
    let radius = influence_radius_for_cell(cell_size, true);
    let neighbour_falloff = compute_falloff(cell_size, radius);
    let combined_slope = 0.5 * (1.0 + neighbour_falloff);
    let margin = (cell_size - MIN_NO_OVERLAP_GAP_DIPS - visual_icon_size).max(0.0);
    let safe_delta = margin / (visual_icon_size * combined_slope);
    // A user-sized peak below the default no-overlap floor must yield the
    // requested scale, not invert the clamp bounds (which panics).
    let floor = 1.08_f32.min(configured_max);
    (1.0 + safe_delta).clamp(floor, configured_max)
}

pub fn free_expansion(maximum: f32, used: f32, scrollable_overflow: f32) -> f32 {
    (maximum - used - (scrollable_overflow - 0.5).max(0.0)).max(0.0)
}

pub fn compute_expansion_fraction(cell_size: f32, configured_max: f32, available: f32) -> f32 {
    if !configured_max.is_finite()
        || configured_max <= 1.0
        || !available.is_finite()
        || available <= 0.0
    {
        return 0.0;
    }
    let need =
        FULL_ARCH_WEIGHT_SUM * (configured_max - 1.0) * cell_size.max(1.0) * SLOT_EXPANSION_FACTOR;
    (available / need.max(1.0)).clamp(0.0, 1.0)
}

pub fn compute_effective_max_scale(
    cell_size: f32,
    visual_icon_size: f32,
    configured_max: f32,
    available_expansion: f32,
) -> f32 {
    if !configured_max.is_finite() || configured_max <= 1.0 {
        return 1.0;
    }
    let no_overlap = compute_no_overlap_max_scale(cell_size, visual_icon_size, configured_max);
    let fraction = compute_expansion_fraction(cell_size, configured_max, available_expansion);
    no_overlap + (configured_max - no_overlap) * fraction
}

pub fn influence_radius_for_expansion(cell_size: f32, fraction: f32) -> f32 {
    if !cell_size.is_finite() || cell_size <= 0.0 {
        return INFLUENCE_RADIUS_DIPS;
    }
    let constrained = 95.0_f32.max(cell_size * 2.1);
    let free = 110.0_f32.max(cell_size * 2.8);
    constrained + (free - constrained) * fraction.clamp(0.0, 1.0)
}

pub fn compute_target_scale(distance: f32, radius: f32, max_scale: f32) -> f32 {
    if !max_scale.is_finite() || max_scale <= 1.0 {
        return 1.0;
    }
    1.0 + (max_scale - 1.0) * compute_falloff(distance, radius)
}

/// `c = 2 * sqrt(k)`: the fastest response without any overshoot.
pub fn critical_damping(stiffness: f32) -> f32 {
    2.0 * stiffness.max(0.0).sqrt()
}

/// `(stiffness, damping)` for the fisheye spring: crisp and critically damped
/// while the pointer tracks the strip (stepped every frame), then the shared
/// `Fluid` tuning on exit, so the arch settles back with a soft, organic ease.
pub fn fisheye_spring_params(hovering: bool) -> (f32, f32) {
    if hovering {
        (
            HOVER_SPRING_STIFFNESS,
            critical_damping(HOVER_SPRING_STIFFNESS),
        )
    } else {
        let (omega, zeta) = MotionPreset::Fluid.omega_zeta();
        (omega * omega, 2.0 * zeta * omega)
    }
}

/// Closed-form damped spring with explicit stiffness/damping. Handles the
/// under-, critically- and over-damped regimes exactly, so a critically damped
/// spring (`c = 2 * sqrt(k)`) never oscillates around the target.
#[allow(clippy::too_many_arguments)]
pub fn step_spring_with(
    current: f32,
    target: f32,
    velocity: f32,
    dt_seconds: f32,
    max_scale: f32,
    stiffness: f32,
    damping: f32,
) -> (f32, f32, bool) {
    let dt = if dt_seconds.is_finite() {
        dt_seconds.clamp(0.001, 0.05)
    } else {
        0.016
    };
    let omega = stiffness.max(1.0).sqrt();
    let eta = (damping * 0.5).max(0.0);
    let offset = current - target;
    let disc = omega * omega - eta * eta;
    let (next, next_velocity) = if disc > 1.0 {
        let omega_d = disc.sqrt();
        let decay = (-eta * dt).exp();
        let cos = (omega_d * dt).cos();
        let sin = (omega_d * dt).sin();
        let temp = (velocity + eta * offset) / omega_d;
        (
            target + decay * (offset * cos + temp * sin),
            decay * (velocity * cos - (omega_d * offset + eta * temp) * sin),
        )
    } else if disc < -1.0 {
        let s = (-disc).sqrt();
        let r1 = -eta + s;
        let r2 = -eta - s;
        let c2 = (velocity - r1 * offset) / (r2 - r1);
        let c1 = offset - c2;
        let e1 = (r1 * dt).exp();
        let e2 = (r2 * dt).exp();
        (target + c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
    } else {
        // Critically damped: x(t) = (x0 + (v0 + eta*x0) t) e^(-eta t).
        let decay = (-eta * dt).exp();
        let b = velocity + eta * offset;
        (
            target + (offset + b * dt) * decay,
            (velocity - eta * b * dt) * decay,
        )
    };
    let min_scale = target.min(1.0);
    let next = next.clamp(min_scale, max_scale.max(1.0) + 0.02);
    if (target - next).abs() < 0.004 && next_velocity.abs() < 0.02 {
        (target, 0.0, true)
    } else {
        (next, next_velocity, false)
    }
}

// ---------------------------------------------------------------------------
// General-purpose scalar spring (press, slide, auto-hide, indicators, hover).
// ---------------------------------------------------------------------------

// The spring math itself lives in `opentaskbar_ui::motion`, shared with the
// island cards and flyouts; the dock keeps its unit-specific tunings here.
use opentaskbar_ui::motion::MotionPreset;
pub use opentaskbar_ui::motion::{ScalarSpringParams, step_scalar_spring};

/// Icon squish while a button is held down.
pub const SPRING_PRESS_DOWN: ScalarSpringParams = ScalarSpringParams {
    omega: 32.0,
    zeta: 1.0,
    min_bound: 0.75,
    max_bound: 1.12,
    pos_eps: 0.002,
    vel_eps: 0.015,
};

/// Springy return to rest after a press, with a small overshoot.
pub const SPRING_PRESS_RELEASE: ScalarSpringParams = ScalarSpringParams {
    omega: 26.0,
    zeta: 0.58,
    min_bound: 0.75,
    max_bound: 1.12,
    pos_eps: 0.002,
    vel_eps: 0.015,
};

/// Neighbour slide while items are reordered, and the landing of a dropped
/// item (DIPs). The shared `Fluid` tuning gives a swap a slight, organic
/// settle; a retarget keeps the current velocity, so rapid swaps never jerk.
pub const SPRING_SLIDE: ScalarSpringParams = MotionPreset::Fluid.spring(-2000.0, 2000.0, 0.04, 0.2);

/// Auto-hide reveal progress: the shared `Fluid` tuning, so the reveal glides
/// out with the same settle as a neighbour swap or a card open.
pub const SPRING_HIDE_REVEAL: ScalarSpringParams =
    MotionPreset::Fluid.spring(0.0, 1.0, 0.0008, 0.005);

/// Auto-hide tuck progress, slower than the reveal: the shared `Gentle`
/// tuning, the same soft settle the sheen and drop fades use.
pub const SPRING_HIDE_TUCK: ScalarSpringParams =
    MotionPreset::Gentle.spring(0.0, 1.0, 0.0008, 0.005);

/// Running indicator appearing or disappearing (shared `Snappy` tuning).
pub const SPRING_INDICATOR_PRESENCE: ScalarSpringParams =
    MotionPreset::Snappy.spring(0.0, 1.0, 0.004, 0.02);

/// Running indicator morphing between the idle dot and the active pill
/// (shared `Snappy` tuning; the width bound absorbs its slight overshoot).
pub const SPRING_INDICATOR_ACTIVE: ScalarSpringParams =
    MotionPreset::Snappy.spring(0.0, 1.0, 0.004, 0.02);

/// Hover scale of the trailing (tray/bin) buttons.
pub const SPRING_TRAILING_HOVER: ScalarSpringParams = ScalarSpringParams {
    omega: 24.0,
    zeta: 0.85,
    min_bound: 0.9,
    max_bound: 1.2,
    pos_eps: 0.002,
    vel_eps: 0.015,
};

// ---------------------------------------------------------------------------
// Time-based icon hops (heights in DIPs, positive = away from the screen edge).
// ---------------------------------------------------------------------------

/// Height at `u` of a constant-gravity arc spanning `0..=1` that peaks at `peak`.
fn parabolic_arc(u: f32, peak: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    4.0 * peak * u * (1.0 - u)
}

/// Two-arc launch bounce over normalized time `tau`: a 13 DIP jump for the first
/// 62 %, then a 4.8 DIP rebound. Exactly `0.0` outside `(0, 1)` and for NaN.
pub fn launch_bounce_dips(tau: f32) -> f32 {
    if !tau.is_finite() || tau <= 0.0 || tau >= 1.0 {
        0.0
    } else if tau < 0.62 {
        parabolic_arc(tau / 0.62, 13.0)
    } else {
        parabolic_arc((tau - 0.62) / 0.38, 4.8)
    }
}

/// Single 3 DIP hop over normalized time `tau`, used when a window is restored.
/// Exactly `0.0` outside `(0, 1)` and for NaN.
pub fn restore_hop_dips(tau: f32) -> f32 {
    if !tau.is_finite() || tau <= 0.0 || tau >= 1.0 {
        0.0
    } else {
        parabolic_arc(tau, 3.0)
    }
}

/// Distributes slot expansions without ever exceeding the available budget.
#[cfg(test)]
pub fn compute_slot_extras(scales: &[f32], base_sizes: &[f32], available: f32) -> Vec<f32> {
    let count = scales.len().min(base_sizes.len());
    let mut extras: Vec<f32> = (0..count)
        .map(|index| {
            (scales[index] - 1.0).max(0.0) * base_sizes[index].max(0.0) * SLOT_EXPANSION_FACTOR
        })
        .collect();
    fit_slot_extras(&mut extras, available);
    extras
}

/// Empty means uniform cells. At rest there is no need to measure the
/// expansion budget or materialize one width per icon.
pub(crate) fn expanded_widths(
    widths: &mut Vec<f32>,
    scales: impl Iterator<Item = f32> + Clone,
    base: f32,
    available: impl FnOnce() -> f32,
) {
    widths.clear();
    if !scales.clone().any(|s| s > 1.0) {
        return;
    }
    let budget = available();
    if budget <= 0.0 {
        return;
    }
    widths.extend(scales.map(|s| (s - 1.0).max(0.0) * base.max(0.0) * SLOT_EXPANSION_FACTOR));
    fit_slot_extras(widths, budget);
    for width in widths {
        *width += base;
    }
}

#[cfg(test)]
pub fn compute_uniform_slot_extras(scales: &[f32], base: f32, available: f32) -> Vec<f32> {
    let mut extras: Vec<_> = scales
        .iter()
        .map(|s| (s - 1.0).max(0.0) * base.max(0.0) * SLOT_EXPANSION_FACTOR)
        .collect();
    fit_slot_extras(&mut extras, available);
    extras
}

fn fit_slot_extras(extras: &mut [f32], available: f32) {
    let total = extras.iter().sum::<f32>();
    if total <= 0.001 || !available.is_finite() || available <= 0.0 {
        extras.fill(0.0);
        return;
    }
    if total > available {
        let ratio = available / total;
        for extra in extras {
            *extra *= ratio;
        }
    }
}

#[cfg(test)]
pub fn compute_safe_lift(scale: f32, max_scale: f32, icon_size: f32, headroom: f32) -> f32 {
    compute_safe_lift_with(MAX_LIFT_DIPS, scale, max_scale, icon_size, headroom)
}

/// `compute_safe_lift` for a chosen full-magnification lift.
pub fn compute_safe_lift_with(
    max_lift: f32,
    scale: f32,
    max_scale: f32,
    icon_size: f32,
    headroom: f32,
) -> f32 {
    if scale <= 1.001 || max_scale <= 1.0 {
        return 0.0;
    }
    let progress = ((scale - 1.0) / (max_scale - 1.0)).clamp(0.0, 1.0);
    let desired = max_lift.max(0.0) * progress;
    let growth = icon_size.max(0.0) * (scale - 1.0);
    let remaining = (headroom - growth - 1.0).max(0.0);
    desired.min(remaining)
}

pub fn compute_preview_clearance(icon_size: f32, effective_max_scale: f32) -> f32 {
    if !icon_size.is_finite()
        || icon_size <= 0.0
        || !effective_max_scale.is_finite()
        || effective_max_scale <= 1.0
    {
        return 0.0;
    }
    let peak_growth = icon_size * (effective_max_scale - 1.0) + MAX_LIFT_DIPS;
    (peak_growth + PREVIEW_BASE_GAP_DIPS - PREVIEW_GAP_DIPS)
        .max(0.0)
        .ceil()
}

#[derive(Clone, Copy, Debug)]
pub struct ExpansionBudget {
    pub fraction: f32,
    pub effective_max_scale: f32,
}

/// `CaptureMagnificationExpansionBudget` + `_sessionMaxScale`: the peak scale is
/// capped for the whole hover session so a scroll cannot make icons jump.
pub fn capture_expansion_budget(
    cell_size: f32,
    icon_size: f32,
    configured_max: f32,
    cross_extent_dips: f32,
    used_dips: f32,
    overflow_dips: f32,
    session_max_scale: f32,
) -> ExpansionBudget {
    let permitted = if session_max_scale > 1.0 {
        configured_max.min(session_max_scale)
    } else {
        configured_max
    };
    let available = free_expansion(cross_extent_dips, used_dips, overflow_dips);
    let fraction = compute_expansion_fraction(cell_size, permitted, available);
    ExpansionBudget {
        fraction,
        effective_max_scale: compute_effective_max_scale(
            cell_size, icon_size, permitted, available,
        ),
    }
}

/// `ApplicationIconProvider.UseHoverIcon`: only swap to the hover variant when
/// one exists and the icon is actually magnified.
pub fn use_hover_icon(hovered: bool, magnified: bool, has_hover_variant: bool) -> bool {
    hovered && magnified && has_hover_variant
}

pub use opentaskbar_ui::layout::{CONTENT_EDGE_PAD_MAX_DIPS, CONTENT_EDGE_PAD_SETTING};

/// Configured end padding, clamped to `0..=CONTENT_EDGE_PAD_MAX_DIPS`;
/// [`CONTENT_EDGE_PAD_DIPS`] when unset.
pub fn configured_edge_pad(settings: &DockSettings) -> i64 {
    crate::widgets::setting_i64(
        settings,
        CONTENT_EDGE_PAD_SETTING,
        CONTENT_EDGE_PAD_DIPS as i64,
    )
    .clamp(0, CONTENT_EDGE_PAD_MAX_DIPS)
}

/// Horizontal inset from either end of a dock shell to its contents.
pub fn content_edge_pad(settings: &DockSettings) -> f32 {
    use opentaskbar_core::settings::DockCornerStyle;

    configured_edge_pad(settings) as f32
        + if settings.dock_corner_style == DockCornerStyle::Capsule {
            6.0
        } else {
            0.0
        }
}

/// Space between the last app cell and the first widget or tray cell.
pub fn island_separation(
    settings: &DockSettings,
    has_apps: bool,
    has_tray: bool,
) -> Option<(f32, f32)> {
    (has_apps
        && has_tray
        && settings.dock_shell_style == opentaskbar_core::settings::DockShellStyle::SplitIslands)
        .then_some((
            content_edge_pad(settings),
            settings.island_gap_dips.clamp(0, 200) as f32,
        ))
}

/// Width between the contents of adjacent islands, including their facing caps.
pub fn split_island_clearance(separation: Option<(f32, f32)>) -> Option<f32> {
    separation.map(|(pad, gap)| 2.0 * pad + gap)
}

pub(crate) fn split_island_capsule(settings: &DockSettings) -> bool {
    use opentaskbar_core::settings::{DockCornerStyle, DockShellStyle};

    settings.dock_shell_style == DockShellStyle::SplitIslands
        && settings.dock_corner_style == DockCornerStyle::Capsule
}

pub(crate) fn widget_strip_start(
    apps_end: f32,
    has_apps: bool,
    separation: Option<(f32, f32)>,
) -> f32 {
    apps_end + split_island_clearance(separation).unwrap_or(if has_apps { 8.0 } else { 0.0 })
}

pub(crate) fn widget_chip_rects_for_axis(
    axis: crate::dock::layout::DockAxis,
    (start_main, cross_start, cross_size): (f32, f32, f32),
    cell_cross_size: f32,
    gap: f32,
    inserted_start: Option<(usize, f32)>,
    dpi: f32,
    main_sizes: impl Iterator<Item = f32>,
) -> impl Iterator<Item = crate::dock::DipRect> {
    let cross_px = ((cross_start + (cross_size - cell_cross_size) * 0.5) * dpi).round();
    let cross_end = (cross_px + (cell_cross_size * dpi).ceil()) / dpi;
    main_sizes
        .enumerate()
        .scan(start_main, move |main, (index, main_size)| {
            if let Some((start_index, reserve)) = inserted_start
                && index == start_index
            {
                *main += reserve;
            }
            let main_px = (*main * dpi).round();
            *main += main_size + gap;
            Some(axis.rect(
                main_px / dpi,
                cross_px / dpi,
                (main_px + (main_size * dpi).ceil()) / dpi,
                cross_end,
            ))
        })
}

/// A new or trailing-aligned capsule viewport keeps its widget island in view.
pub(crate) fn split_capsule_scroll_target(previous_max: Option<f32>, max: f32, target: f32) -> f32 {
    if previous_max.is_none_or(|previous| target >= previous - 0.5) {
        max
    } else {
        target.clamp(0.0, max)
    }
}

pub fn split_island_spans(
    (left, right): (f32, f32),
    (apps_start, apps_end, tray_end): (f32, f32, f32),
    separation: Option<(f32, f32)>,
) -> ((f32, f32), Option<(f32, f32)>) {
    let Some((pad, gap)) = separation else {
        return ((left, right), None);
    };
    let apps = ((apps_start - pad).max(left), (apps_end + pad).min(right));
    let tray = (
        (apps_end + pad + gap).max(left),
        (tray_end + pad).min(right),
    );
    match (apps.0 < apps.1, tray.0 < tray.1) {
        (true, true) => (apps, Some(tray)),
        (true, false) => (apps, None),
        (false, true) => (tray, None),
        (false, false) => ((left, right), None),
    }
}

pub fn dock_separators_visible(shell: opentaskbar_core::settings::DockShellStyle) -> bool {
    shell != opentaskbar_core::settings::DockShellStyle::Bare
}

#[cfg(test)]
mod split_island_tests {
    use super::*;

    #[test]
    fn two_islands_leave_the_configured_gap() {
        let (apps, tray) =
            split_island_spans((9.0, 400.0), (18.0, 250.0, 390.0), Some((8.0, 22.0)));
        let tray = tray.unwrap();
        assert_eq!(apps, (10.0, 258.0));
        assert_eq!(tray, (280.0, 398.0));
        assert_eq!(tray.0 - apps.1, 22.0);
    }

    #[test]
    fn capsule_padding_is_reserved_on_both_ends_of_each_island() {
        use crate::dock::{
            compute_scroll_metrics_with_edge_pad, pill_viewport, pill_width_for_content,
        };
        use opentaskbar_core::settings::{DockCornerStyle, DockShellStyle};

        let shell_w = 42.0;
        let apps_w = 180.0;
        let trailing_w = 150.0;
        let gap = 22.0;
        for shell in [DockShellStyle::FloatingPill, DockShellStyle::SplitIslands] {
            let mut settings = DockSettings {
                dock_shell_style: shell,
                island_gap_dips: 22,
                ..DockSettings::default()
            };
            let layout_for = |settings: &DockSettings| {
                let pad = content_edge_pad(settings);
                let separation = island_separation(settings, true, true);
                let clearance = split_island_clearance(separation).unwrap_or(0.0);
                let right_w = clearance + trailing_w;
                let width = pill_width_for_content(content_strip_width_with_edge_pad(
                    shell_w, apps_w, right_w, 0.0, pad,
                ));
                let vp = pill_viewport(0.0, width);
                let sm = compute_scroll_metrics_with_edge_pad(
                    vp,
                    apps_w,
                    right_w,
                    shell_w,
                    0.0,
                    DockContentAlignment::Center,
                    pad,
                );
                let apps_end = sm.apps_start_x + apps_w;
                let (left, right) = split_island_spans(
                    (0.0, width),
                    (sm.shell_start_x, apps_end, sm.right_anchor_x),
                    separation,
                );
                assert_eq!(sm.max_scroll, 0.0);
                assert_eq!(sm.shell_start_x, vp.0 + pad);
                assert_eq!(sm.right_anchor_x, vp.1 - pad);
                if let Some(right) = right {
                    assert_eq!(left.1 - apps_end, pad);
                    assert_eq!(right.0 - left.1, gap);
                    assert_eq!(apps_end + clearance - right.0, pad);
                    assert_eq!(right.1 - sm.right_anchor_x, pad);
                }
                width
            };
            let original = layout_for(&settings);
            settings.dock_corner_style = DockCornerStyle::Capsule;
            let ends = if shell == DockShellStyle::SplitIslands {
                4.0
            } else {
                2.0
            };
            assert_eq!(content_edge_pad(&settings), CONTENT_EDGE_PAD_DIPS + 6.0);
            assert_eq!(layout_for(&settings) - original, ends * 6.0);
        }
    }

    #[test]
    fn bare_shell_hides_dock_separators() {
        use opentaskbar_core::settings::DockShellStyle;

        assert!(!dock_separators_visible(DockShellStyle::Bare));
        for shell in [
            DockShellStyle::FloatingPill,
            DockShellStyle::SplitIslands,
            DockShellStyle::FullWidthBar,
        ] {
            assert!(dock_separators_visible(shell));
        }
    }

    #[test]
    fn empty_tray_leaves_a_single_island() {
        let settings = DockSettings {
            dock_shell_style: opentaskbar_core::settings::DockShellStyle::SplitIslands,
            ..DockSettings::default()
        };
        let separation = island_separation(&settings, true, false);
        assert_eq!(
            split_island_spans((9.0, 400.0), (18.0, 250.0, 250.0), separation),
            ((9.0, 400.0), None)
        );
    }
}
