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
        || configured_max <= 1.0
    {
        return 1.0;
    }
    let radius = influence_radius_for_cell(cell_size, true);
    let neighbour_falloff = compute_falloff(cell_size, radius);
    let combined_slope = 0.5 * (1.0 + neighbour_falloff);
    let margin = (cell_size - MIN_NO_OVERLAP_GAP_DIPS - visual_icon_size).max(0.0);
    let safe_delta = margin / (visual_icon_size * combined_slope);
    (1.0 + safe_delta).clamp(1.08, configured_max)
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

/// Closed-form damped spring step: frame-rate independent, no oscillation.
/// `omega = sqrt(k)`, `eta = c/2`; the damped frequency is `sqrt(omega^2 - eta^2)`.
pub fn step_spring(
    current: f32,
    target: f32,
    velocity: f32,
    dt_seconds: f32,
    max_scale: f32,
) -> (f32, f32, bool) {
    step_spring_with(
        current,
        target,
        velocity,
        dt_seconds,
        max_scale,
        SPRING_STIFFNESS,
        SPRING_DAMPING,
    )
}

/// `c = 2 * sqrt(k)`: the fastest response without any overshoot.
pub fn critical_damping(stiffness: f32) -> f32 {
    2.0 * stiffness.max(0.0).sqrt()
}

/// `(stiffness, damping)` for the fisheye spring: crisp and critically damped
/// while the pointer tracks the strip, softer (still critically damped) on exit.
pub fn fisheye_spring_params(hovering: bool) -> (f32, f32) {
    let k = if hovering {
        HOVER_SPRING_STIFFNESS
    } else {
        RELEASE_SPRING_STIFFNESS
    };
    (k, critical_damping(k))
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

/// Tuning of one [`step_scalar_spring`] animation channel.
#[derive(Clone, Copy, Debug)]
pub struct ScalarSpringParams {
    /// Natural angular frequency in rad/s (e.g. 22.0..32.0).
    pub omega: f32,
    /// Damping ratio: below `0.999` is under-damped, otherwise critically damped.
    pub zeta: f32,
    /// Lowest value the spring may report.
    pub min_bound: f32,
    /// Highest value the spring may report.
    pub max_bound: f32,
    /// Strict finite settle position cutoff.
    pub pos_eps: f32,
    /// Strict finite settle velocity cutoff.
    pub vel_eps: f32,
}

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

/// Neighbour slide while items are reordered (DIPs).
pub const SPRING_SLIDE: ScalarSpringParams = ScalarSpringParams {
    omega: 26.0,
    zeta: 1.0,
    min_bound: -2000.0,
    max_bound: 2000.0,
    pos_eps: 0.04,
    vel_eps: 0.2,
};

/// Auto-hide reveal progress.
pub const SPRING_HIDE_REVEAL: ScalarSpringParams = ScalarSpringParams {
    omega: 22.0,
    zeta: 1.0,
    min_bound: 0.0,
    max_bound: 1.0,
    pos_eps: 0.0008,
    vel_eps: 0.005,
};

/// Auto-hide tuck progress, slower than the reveal.
pub const SPRING_HIDE_TUCK: ScalarSpringParams = ScalarSpringParams {
    omega: 16.0,
    zeta: 1.0,
    min_bound: 0.0,
    max_bound: 1.0,
    pos_eps: 0.0008,
    vel_eps: 0.005,
};

/// Running indicator appearing or disappearing.
pub const SPRING_INDICATOR_PRESENCE: ScalarSpringParams = ScalarSpringParams {
    omega: 26.0,
    zeta: 1.0,
    min_bound: 0.0,
    max_bound: 1.0,
    pos_eps: 0.004,
    vel_eps: 0.02,
};

/// Running indicator morphing between idle and active.
pub const SPRING_INDICATOR_ACTIVE: ScalarSpringParams = ScalarSpringParams {
    omega: 28.0,
    zeta: 0.85,
    min_bound: 0.0,
    max_bound: 1.0,
    pos_eps: 0.004,
    vel_eps: 0.02,
};

/// Hover scale of the trailing (tray/bin) buttons.
pub const SPRING_TRAILING_HOVER: ScalarSpringParams = ScalarSpringParams {
    omega: 24.0,
    zeta: 0.85,
    min_bound: 0.9,
    max_bound: 1.2,
    pos_eps: 0.002,
    vel_eps: 0.015,
};

/// Advances `(value, vel)` toward `target` over `dt`, returning `true` while still moving.
/// Snaps to rest and returns `false` once within `(pos_eps, vel_eps)` or when
/// the state, target, or tuning is invalid. Non-finite frame times use 16 ms.
///
/// The step is the exact closed-form solution, so it is frame-rate independent.
/// Ratios of `0.999` and above use the critically damped form; lower ones are
/// under-damped and floored at `0.05`. A target outside the bounds is clamped to
/// them so the spring can still settle, and velocity pushing into a bound is
/// dropped on contact. A NaN `target` holds the current finite value, or uses zero
/// if the current value is also non-finite. Invalid bounds use the full finite
/// `f32` range for the snap.
pub fn step_scalar_spring(
    value: &mut f32,
    vel: &mut f32,
    target: f32,
    dt: f32,
    params: ScalarSpringParams,
) -> bool {
    let dt = if dt.is_finite() {
        dt.clamp(0.001, 0.05)
    } else {
        0.016
    };
    let valid_bounds = params.min_bound.is_finite()
        && params.max_bound.is_finite()
        && params.min_bound <= params.max_bound;
    let (min_bound, max_bound) = if valid_bounds {
        (params.min_bound, params.max_bound)
    } else {
        (f32::MIN, f32::MAX)
    };
    let bounded = |v: f32| v.clamp(min_bound, max_bound);

    let inputs_finite = [
        *value,
        *vel,
        target,
        params.omega,
        params.zeta,
        params.pos_eps,
        params.vel_eps,
    ]
    .iter()
    .all(|v| v.is_finite());
    if !valid_bounds
        || !inputs_finite
        || params.omega <= 0.0
        || params.pos_eps < 0.0
        || params.vel_eps < 0.0
    {
        let rest = if !target.is_nan() {
            target
        } else if value.is_finite() {
            *value
        } else {
            0.0
        };
        *value = bounded(rest);
        *vel = 0.0;
        return false;
    }

    let goal = bounded(target);
    let omega = params.omega;
    let offset = *value - goal;
    let velocity = *vel;
    let (next_offset, next_velocity) = if params.zeta < 0.999 {
        let zeta = params.zeta.max(0.05);
        let sigma = zeta * omega;
        let omega_d = omega * (1.0 - zeta * zeta).sqrt();
        let decay = (-sigma * dt).exp();
        let (sin, cos) = (omega_d * dt).sin_cos();
        let c = (velocity + sigma * offset) / omega_d;
        (
            decay * (offset * cos + c * sin),
            decay * (velocity * cos - (omega_d * offset + sigma * c) * sin),
        )
    } else {
        // x(t) = (x0 + (v0 + omega*x0) t) e^(-omega t).
        let decay = (-omega * dt).exp();
        let b = velocity + omega * offset;
        (
            (offset + b * dt) * decay,
            (velocity - omega * b * dt) * decay,
        )
    };

    let raw = goal + next_offset;
    // Extreme but finite inputs can still overflow the intermediate terms.
    if !raw.is_finite() || !next_velocity.is_finite() {
        *value = goal;
        *vel = 0.0;
        return false;
    }
    let next = bounded(raw);
    let into_bound = (raw > next && next_velocity > 0.0) || (raw < next && next_velocity < 0.0);
    *value = next;
    *vel = if into_bound { 0.0 } else { next_velocity };

    if (*value - goal).abs() <= params.pos_eps && vel.abs() <= params.vel_eps {
        *value = goal;
        *vel = 0.0;
        return false;
    }
    true
}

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
pub fn compute_slot_extras(scales: &[f32], base_sizes: &[f32], available: f32) -> Vec<f32> {
    let count = scales.len().min(base_sizes.len());
    let extras = (0..count)
        .map(|index| {
            (scales[index] - 1.0).max(0.0) * base_sizes[index].max(0.0) * SLOT_EXPANSION_FACTOR
        })
        .collect();
    fit_slot_extras(extras, available)
}

/// Distributes expansion when every slot has the same base size, avoiding a
/// temporary `base_sizes` allocation in dock geometry.
pub fn compute_uniform_slot_extras(scales: &[f32], base_size: f32, available: f32) -> Vec<f32> {
    let base_size = base_size.max(0.0);
    let extras = scales
        .iter()
        .map(|scale| (scale - 1.0).max(0.0) * base_size * SLOT_EXPANSION_FACTOR)
        .collect();
    fit_slot_extras(extras, available)
}

fn fit_slot_extras(mut extras: Vec<f32>, available: f32) -> Vec<f32> {
    let total = extras.iter().sum::<f32>();
    if total <= 0.001 || !available.is_finite() || available <= 0.0 {
        return vec![0.0; extras.len()];
    }
    if total > available {
        let ratio = available / total;
        for extra in &mut extras {
            *extra *= ratio;
        }
    }
    extras
}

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
    (peak_growth + 10.0 - PREVIEW_GAP_DIPS).max(0.0).ceil()
}

#[derive(Clone, Copy, Debug)]
pub struct ExpansionBudget {
    pub available_dips: f32,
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
        available_dips: available,
        fraction,
        effective_max_scale: compute_effective_max_scale(
            cell_size, icon_size, permitted, available,
        ),
    }
}

/// The headroom strip and trailing shell group must never start a magnification arch.
pub fn is_pointer_over_non_magnified_zone(
    edge: DockEdge,
    cross_position: f32,
    strip_start: f32,
    strip_end: f32,
) -> bool {
    let _ = edge;
    cross_position < strip_start || cross_position > strip_end
}

pub fn is_native_shell_button(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "start" | "search" | "taskview" | "tray" | "bin"
    )
}

#[cfg(test)]
/// True when the pointer's main-axis coordinate is inside the non-magnified rest span.
pub fn is_axis_in_non_magnified_rest_span(
    edge: DockEdge,
    axis_position: f32,
    viewport_start: f32,
    viewport_end: f32,
    rest_start: f32,
    rest_end: f32,
) -> bool {
    if axis_position < viewport_start || axis_position > viewport_end {
        return true;
    }
    let _ = edge;
    axis_position < rest_start || axis_position > rest_end
}

/// `ApplicationIconProvider.UseHoverIcon`: only swap to the hover variant when
/// one exists and the icon is actually magnified.
pub fn use_hover_icon(hovered: bool, magnified: bool, has_hover_variant: bool) -> bool {
    hovered && magnified && has_hover_variant
}

/// Settings key of the user-adjustable end padding, in DIPs.
pub const CONTENT_EDGE_PAD_SETTING: &str = "DockContentEdgePad";
/// Largest end padding the setting accepts.
pub const CONTENT_EDGE_PAD_MAX_DIPS: i64 = 24;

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

/// Use the chip surface's pixel origin and allocation for drawing, hits and anchors.
pub(crate) fn widget_chip_rects(
    (start_x, pill_top, pill_h): (f32, f32, f32),
    height: f32,
    gap: f32,
    inserted_start: Option<(usize, f32)>,
    dpi: f32,
    widths: impl Iterator<Item = f32>,
) -> impl Iterator<Item = crate::dock::DipRect> {
    widget_chip_rects_for_axis(
        crate::dock::layout::DockAxis::Horizontal,
        (start_x, pill_top, pill_h),
        height,
        gap,
        inserted_start,
        dpi,
        widths,
    )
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
    fn liquid_glass_capsule_fits_full_widgets_in_its_trailing_viewport() {
        use crate::dock::{
            DockState, compute_scroll_metrics_with_edge_pad, pill_viewport, pill_width_for_content,
            scroll_chevron_insets,
        };
        use opentaskbar_core::settings::{
            ClockDateStyle, DockCornerStyle, DockShellStyle, SurfaceBackground,
        };

        // The SplitIslands capsule look formerly supplied by a shell preset.
        let settings = DockSettings {
            clock_24_hour: true,
            clock_show_seconds: false,
            date_style: ClockDateStyle::DayAndShortDate,
            dock_shell_style: DockShellStyle::SplitIslands,
            dock_corner_style: DockCornerStyle::Capsule,
            island_gap_dips: 22,
            dock_background: SurfaceBackground::Glass,
            ..DockSettings::default()
        };
        assert!(split_island_capsule(&settings));

        let pad = content_edge_pad(&settings);
        let separation = island_separation(&settings, true, true);
        let clearance = split_island_clearance(separation).unwrap();
        let (shell_w, apps_w, tray_w) = (144.0, 262.0, 98.0);
        let gap = widget_gap(&settings);
        let widths = [
            crate::widgets::clock_width_dips(&settings),
            196.0,
            102.0,
            138.0,
        ];
        let widgets_w = widths.iter().map(|width| width + gap).sum::<f32>();
        let right_w = clearance + widgets_w + tray_w;
        let natural = pill_width_for_content(content_strip_width_with_edge_pad(
            shell_w, apps_w, right_w, 0.0, pad,
        ));
        let pill_w = 1108.0;
        let vp = pill_viewport(8.0, pill_w);
        let metrics = |offset| {
            compute_scroll_metrics_with_edge_pad(
                vp,
                apps_w,
                right_w,
                shell_w,
                offset,
                DockContentAlignment::Center,
                pad,
            )
        };
        let max = metrics(0.0).max_scroll;
        assert!(max > 0.5);
        assert_eq!(max, natural - pill_w);
        let sm = metrics(split_capsule_scroll_target(None, max, 0.0));
        assert!(!sm.can_scroll_right);
        assert!(sm.can_scroll_left);
        assert_eq!(split_capsule_scroll_target(Some(max), max + 8.0, 0.0), 0.0);
        let apps_end = sm.apps_start_x + apps_w;
        let (_, right_island) = split_island_spans(
            (8.0, 8.0 + pill_w),
            (sm.shell_start_x, apps_end, sm.right_anchor_x),
            separation,
        );
        let (island_left, island_right) = right_island.unwrap();
        let widget_start = widget_strip_start(apps_end, true, separation);
        assert_eq!(widget_start - island_left, pad);
        assert_eq!(island_right - sm.right_anchor_x, pad);
        let (clip_left, clip_right) =
            scroll_chevron_insets(sm.can_scroll_left, sm.can_scroll_right);

        let dpi = 1.25;
        let rects = widget_chip_rects(
            (widget_start, 32.0, 48.0),
            38.0,
            gap,
            None,
            dpi,
            widths.into_iter(),
        );
        let mut x = widget_start;
        for ((left, top, right, bottom), width) in rects.zip(widths) {
            // Hit/anchor edges map back to exactly the pixels allocated by the renderer.
            let surface_left = (x * dpi).round();
            let surface_width = (width * dpi).ceil();
            assert_eq!((left * dpi).round(), surface_left);
            assert_eq!((right * dpi).round(), surface_left + surface_width);
            assert_eq!((top * dpi).round(), 46.0);
            assert_eq!((bottom * dpi).round(), 94.0);
            assert!(left > island_left && right <= sm.right_anchor_x - tray_w);
            assert!(left > sm.vp_left + clip_left && right < sm.vp_right - clip_right);
            let rect = Some((left, top, right, bottom));
            let mid_y = (top + bottom) * 0.5;
            assert!(DockState::hit_rect_in_viewport(
                &sm,
                crate::dock::layout::DockAxis::Horizontal,
                rect,
                left,
                mid_y
            ));
            assert!(DockState::hit_rect_in_viewport(
                &sm,
                crate::dock::layout::DockAxis::Horizontal,
                rect,
                right - 1.0 / dpi,
                mid_y
            ));
            assert!(!DockState::hit_rect_in_viewport(
                &sm,
                crate::dock::layout::DockAxis::Horizontal,
                rect,
                left - 1.0 / dpi,
                mid_y
            ));
            x += width + gap;
        }
        assert_eq!(x, sm.right_anchor_x - tray_w);
    }

    #[test]
    fn widget_height_matches_app_cell_across_profiles_and_dpi() {
        for size in [DockSize::Compact, DockSize::Medium, DockSize::Large] {
            for dock_scale in [0.75, 1.0, 1.5] {
                let settings = DockSettings {
                    size,
                    dock_scale,
                    ..DockSettings::default()
                };
                let profile = size_profile(&settings);
                for dpi in [1.0, 1.25, 1.5, 2.0] {
                    let rect = widget_chip_rects(
                        (0.0, 0.0, profile.shelf),
                        profile.cell,
                        6.0,
                        None,
                        dpi,
                        std::iter::once(80.0),
                    )
                    .next()
                    .expect("widget rect");
                    assert_eq!(
                        ((rect.3 - rect.1) * dpi).round(),
                        (profile.cell * dpi).ceil()
                    );
                }
            }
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
