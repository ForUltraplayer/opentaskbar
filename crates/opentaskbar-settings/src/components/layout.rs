use crate::components::*;

/// Computes bounded placement `(x, y, max_w, max_h, flipped_up)` so a popover never
/// overflows the viewport or slides under the titlebar even on tiny viewports.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_popover_placement_bounded(
    trigger_top: f32,
    trigger_right: f32,
    trigger_h: f32,
    menu_w: f32,
    menu_h: f32,
    vp_w: f32,
    vp_h: f32,
    gap: f32,
    margin: f32,
    top_clearance: f32,
) -> PopoverPlacement {
    let min_y = top_clearance + margin;
    let avail_w = (vp_w - margin * 2.0).max(1.0);
    let avail_h = (vp_h - top_clearance - margin * 2.0).max(1.0);
    let eff_w = menu_w.min(avail_w).max(1.0);
    let eff_h = menu_h.min(avail_h).max(1.0);

    let trigger_bottom = trigger_top + trigger_h;
    let space_below = (vp_h - trigger_bottom - margin).max(0.0);
    let space_above = (trigger_top - top_clearance - margin).max(0.0);
    let max_y = (vp_h - margin - eff_h).max(min_y);

    let opens_below = space_below >= eff_h + gap || space_below >= space_above;
    let y = if opens_below {
        trigger_bottom + gap
    } else {
        (trigger_top - gap - eff_h).max(min_y)
    };
    let y = y.min(max_y).max(min_y);

    let max_x = (vp_w - eff_w - margin).max(margin);
    let x = (trigger_right - eff_w).min(max_x).max(margin);
    PopoverPlacement {
        x,
        y,
        max_w: eff_w,
        max_h: eff_h,
        flipped_up: !opens_below,
    }
}

/// Pure placement geometry for a right-aligned popover anchored to a trigger.
///
/// Opens below the trigger when the menu fits there (or when below is still the roomier
/// side); otherwise flips above the trigger without overlapping it. The result is then
/// clamped inside the viewport, never above the titlebar (`top_clearance`) and never off
/// the left/right edges. Returns `(x, y, flipped_up)` in window coordinates.
#[allow(clippy::too_many_arguments)]
pub fn compute_popover_placement(
    trigger_top: f32,
    trigger_right: f32,
    trigger_h: f32,
    menu_w: f32,
    menu_h: f32,
    vp_w: f32,
    vp_h: f32,
    gap: f32,
    margin: f32,
    top_clearance: f32,
) -> (f32, f32, bool) {
    let p = compute_popover_placement_bounded(
        trigger_top,
        trigger_right,
        trigger_h,
        menu_w,
        menu_h,
        vp_w,
        vp_h,
        gap,
        margin,
        top_clearance,
    );
    (p.x, p.y, p.flipped_up)
}
