#![allow(clippy::undocumented_unsafe_blocks)]
use crate::flyout::*;

#[derive(Clone, Copy)]
pub(crate) enum TargetSpace {
    Content,
    ImageStrip,
    /// Fixed in the header: outside the scrolling viewport.
    Header,
}

#[derive(Clone, Copy)]
#[allow(clippy::struct_excessive_bools)]
pub struct HitTarget {
    pub(crate) id: u32,
    pub(crate) rect: RECT,
    pub(crate) is_slider: bool,
    /// C2 `SeekSlider`: draggable timeline emitting `LiveEvent::Seek`.
    pub(crate) is_seek: bool,
    /// C2 `TextInput`: click focuses an in-place editor.
    pub(crate) is_text: bool,
    /// Nested overlay button inside a larger card (e.g. per-card hide action);
    /// hit-tested before regular content targets while preserving Tab order.
    pub(crate) overlay: bool,
    /// Rows sharing a group can be dragged into a new order (`LiveEvent::Reorder`);
    /// their order in the target list is their order in the group.
    pub(crate) drag_group: Option<u32>,
    /// Target belongs to a horizontally scrollable `ImageStrip` block.
    pub(crate) space: TargetSpace,
}

impl HitTarget {
    pub(crate) const fn in_image_strip(&self) -> bool {
        matches!(self.space, TargetSpace::ImageStrip)
    }
    pub(crate) const fn in_header(&self) -> bool {
        matches!(self.space, TargetSpace::Header)
    }
    pub(crate) const fn click(id: u32, rect: RECT) -> Self {
        Self {
            id,
            rect,
            is_slider: false,
            is_seek: false,
            is_text: false,
            overlay: false,
            drag_group: None,
            space: TargetSpace::Content,
        }
    }

    pub(crate) const fn header_click(id: u32, rect: RECT) -> Self {
        Self {
            space: TargetSpace::Header,
            ..Self::click(id, rect)
        }
    }

    pub(crate) const fn overlay_click(id: u32, rect: RECT) -> Self {
        Self {
            overlay: true,
            ..Self::click(id, rect)
        }
    }

    pub(crate) const fn h_scroll_click(id: u32, rect: RECT) -> Self {
        Self {
            space: TargetSpace::ImageStrip,
            ..Self::click(id, rect)
        }
    }

    pub(crate) const fn slider(id: u32, rect: RECT, is_seek: bool) -> Self {
        Self {
            id,
            rect,
            is_slider: true,
            is_seek,
            is_text: false,
            overlay: false,
            drag_group: None,
            space: TargetSpace::Content,
        }
    }

    pub(crate) const fn text(id: u32, rect: RECT) -> Self {
        Self {
            id,
            rect,
            is_slider: false,
            is_seek: false,
            is_text: true,
            overlay: false,
            drag_group: None,
            space: TargetSpace::Content,
        }
    }

    pub(crate) const fn reorderable(id: u32, group: u32, rect: RECT) -> Self {
        Self {
            drag_group: Some(group),
            ..Self::click(id, rect)
        }
    }
}

pub fn matching_target_index(targets: &[HitTarget], old: HitTarget) -> Option<usize> {
    targets.iter().position(|target| {
        target.id == old.id
            && target.is_slider == old.is_slider
            && target.is_seek == old.is_seek
            && target.is_text == old.is_text
    })
}

pub fn next_keyboard_target(
    targets: &[HitTarget],
    current: Option<usize>,
    backwards: bool,
    live: bool,
) -> Option<usize> {
    let count = targets.len();
    if count == 0 {
        return None;
    }
    let mut index = current.filter(|&index| index < count);
    for _ in 0..count {
        let next = match (index, backwards) {
            (Some(index), false) => (index + 1) % count,
            (Some(index), true) => (index + count - 1) % count,
            (None, false) => 0,
            (None, true) => count - 1,
        };
        if !targets[next].is_slider || live {
            return Some(next);
        }
        index = Some(next);
    }
    None
}

#[derive(Debug, PartialEq)]
pub enum KeyboardTargetAction {
    Activate(u32),
    Edit(u32),
    Adjust { id: u32, ratio: f32, seek: bool },
}

pub fn keyboard_target_action(
    target: HitTarget,
    key: u16,
    spec: &FlyoutSpec,
    live: bool,
) -> Option<KeyboardTargetAction> {
    if target.is_slider {
        if !live {
            return None;
        }
        let delta = match key {
            VK_DOWN => -0.05,
            VK_UP => 0.05,
            VK_LEFT => {
                if target.is_seek {
                    -0.05
                } else {
                    crate::direction::horizontal_step(crate::direction::direction(), true) as f32
                        * 0.05
                }
            }
            VK_RIGHT => {
                if target.is_seek {
                    0.05
                } else {
                    crate::direction::horizontal_step(crate::direction::direction(), false) as f32
                        * 0.05
                }
            }
            _ => return None,
        };
        let ratio = if target.is_seek {
            spec.blocks.iter().find_map(|block| match block {
                FlyoutBlock::SeekSlider { id, ratio, .. } if *id == target.id => Some(*ratio),
                _ => None,
            })?
        } else {
            audio_slider_ratio(spec, target.id)?
        };
        if !ratio.is_finite() {
            return None;
        }
        return Some(KeyboardTargetAction::Adjust {
            id: target.id,
            ratio: (ratio + delta).clamp(0.0, 1.0),
            seek: target.is_seek,
        });
    }
    if target.is_text {
        return (key == VK_RETURN).then_some(KeyboardTargetAction::Edit(target.id));
    }
    if !matches!(key, VK_RETURN | VK_SPACE) {
        return None;
    }
    Some(KeyboardTargetAction::Activate(target.id))
}

/// Current ratio of the `AudioSliderSection` or supported `BrightnessSlider` whose slider id is `id`.
fn audio_slider_ratio(spec: &FlyoutSpec, id: u32) -> Option<f32> {
    spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::AudioSliderSection {
            slider_id, ratio, ..
        } if *slider_id == id => Some(*ratio),
        FlyoutBlock::BrightnessSlider {
            slider_id,
            ratio,
            supported: true,
            ..
        } if *slider_id == id => Some(*ratio),
        FlyoutBlock::InlineSlider {
            id: slider_id,
            ratio,
            enabled: true,
            ..
        } if *slider_id == id => Some(*ratio),
        _ => None,
    })
}

/// The sample to send before a slider release: the release position, unless the slider
/// already shows it (moves are sampled, so the last one can trail the pointer).
pub fn release_sample(spec: &FlyoutSpec, id: u32, ratio: f32) -> Option<LiveEvent> {
    let current = audio_slider_ratio(spec, id)?;
    ((ratio - current).abs() >= 0.005).then_some(LiveEvent::Slider { id, ratio })
}

/// Next ratio after a wheel step from a live current ratio, or `None` when the
/// value would not change (clamped at the ends).
pub fn wheel_next_ratio(current: f32, step: f32, wheel_delta: i16) -> Option<f32> {
    let current = current.clamp(0.0, 1.0);
    let next = (current + step * f32::from(wheel_delta) / 120.0).clamp(0.0, 1.0);
    (next.is_finite() && (next - current).abs() > f32::EPSILON).then_some(next)
}

/// `(top, bottom)` of each row of a drag group, in content pixels.
pub(crate) fn group_rows(targets: &[HitTarget], group: u32) -> Vec<(i32, i32)> {
    targets
        .iter()
        .filter(|target| target.drag_group == Some(group))
        .map(|target| (target.rect.top, target.rect.bottom))
        .collect()
}

/// Where row `from` lands when dropped at content `y`: the number of other rows
/// whose middle is above the pointer.
pub fn reorder_drop_index(rows: &[(i32, i32)], from: usize, y: i32) -> usize {
    rows.iter()
        .enumerate()
        .filter(|&(index, &(top, bottom))| index != from && (top + bottom) / 2 < y)
        .count()
}

/// Whether a drag group's targets form a grid (several targets share a
/// `top`) rather than a vertical list.
#[must_use]
pub fn group_is_grid(targets: &[HitTarget], group: u32) -> bool {
    let mut tops: Vec<i32> = targets
        .iter()
        .filter(|target| target.drag_group == Some(group))
        .map(|target| target.rect.top)
        .collect();
    let count = tops.len();
    tops.sort_unstable();
    tops.windows(2).any(|pair| pair[0] == pair[1]) && count > 1
}

/// Drop index for a drag at content point `(x, y)`: for grids, the index of
/// the cell under the pointer (nearest cell center when between cells);
/// for lists, the existing y-based [`reorder_drop_index`].
#[must_use]
pub fn reorder_drop_target(
    targets: &[HitTarget],
    group: u32,
    from: usize,
    x: i32,
    y: i32,
) -> usize {
    let cells: Vec<&HitTarget> = targets
        .iter()
        .filter(|target| target.drag_group == Some(group))
        .collect();
    if !group_is_grid(targets, group) {
        let rows: Vec<(i32, i32)> = cells.iter().map(|t| (t.rect.top, t.rect.bottom)).collect();
        return reorder_drop_index(&rows, from, y);
    }
    let mut best = 0usize;
    let mut best_dist = i32::MAX;
    for (index, cell) in cells.iter().enumerate() {
        let r = &cell.rect;
        if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
            return index;
        }
        let dx = (r.left + r.right) / 2 - x;
        let dy = (r.top + r.bottom) / 2 - y;
        let dist = dx * dx + dy * dy;
        if dist < best_dist {
            best_dist = dist;
            best = index;
        }
    }
    best
}

/// Content y of the line that shows where row `from` would land at index `to`;
/// `None` when it would not move.
pub fn reorder_line_y(rows: &[(i32, i32)], from: usize, to: usize, gap: i32) -> Option<i32> {
    let &(top, bottom) = rows.get(to)?;
    match to.cmp(&from) {
        std::cmp::Ordering::Less => Some(top - gap / 2),
        std::cmp::Ordering::Greater => Some(bottom + gap / 2),
        std::cmp::Ordering::Equal => None,
    }
}

/// How far a pressed row must move before it is dragged rather than clicked.
pub(crate) const ROW_DRAG_THRESHOLD_DIPS: f32 = 4.0;

/// Width of a `CheckRow`'s tick box hit area, at the row's right edge.
pub(crate) const CHECK_BOX_HIT_DIPS: f32 = 38.0;
/// Width of a `CheckRow`'s delete button hit area, just left of the tick box.
pub(crate) const CHECK_DELETE_HIT_DIPS: f32 = 30.0;
#[inline]
pub const fn rect_i32(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

/// Null-terminated, empty-safe wrapper around `user32!DrawTextW` (kept for unit test coverage).
///
/// # Safety
/// `hdc` must be a valid device context and `rc` must point to writable memory.
#[cfg(test)]
pub unsafe fn draw_gdi_text(hdc: HDC, text: &str, rc: &mut RECT, format: u32) {
    if text.is_empty() {
        return;
    }
    let mut buf: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let len = (buf.len() - 1) as i32;
    unsafe {
        DrawTextW(hdc, buf.as_mut_ptr(), len, rc, format);
    }
}

#[cfg(test)]
pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

#[cfg(test)]
pub fn blend_rgb(from: u32, to: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let a = ((from >> shift) & 0xff) as f32;
        let b = ((to >> shift) & 0xff) as f32;
        ((a + (b - a) * t.clamp(0.0, 1.0)).round() as u32) & 0xff
    };
    rgb(channel(0) as u8, channel(8) as u8, channel(16) as u8)
}

pub(crate) const PANEL_THUMB_RADIUS_DIPS: f32 = 12.0;
/// Single-pill flush slider height used by `BrightnessSlider` and V8 `AudioSliderSection`.
pub(crate) const BRIGHTNESS_SLIDER_HEIGHT_DIPS: f32 = 26.0;
/// Compact iOS-style filled pill slider height used by Quick Settings `InlineSlider`.
pub(crate) const INLINE_SLIDER_HEIGHT_DIPS: f32 = 42.0;

pub(crate) fn control_slider_bounds(pad: i32, content_w: i32, _dpi: f32) -> (i32, i32) {
    (pad, (pad + content_w).max(pad + 1))
}

/// Edge-to-edge rounded pill slider without an outer double-pill container or a 0% dot.
/// Matches the V8 `.v7-range` geometry and respects the active inline direction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_filled_pill_slider(
    d2d: &DcD2d,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    ratio: f32,
    fill: D2D1_COLOR_F,
    track: D2D1_COLOR_F,
    focus_ring: Option<D2D1_COLOR_F>,
    focus_stroke: f32,
) {
    let w = width.max(1.0);
    let h = height.max(2.0);
    let r = h * 0.5;
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if let Some(ring) = focus_ring {
        d2d.fill_rrect_bordered(left, top, left + w, top + h, r, track, ring, focus_stroke);
    } else {
        d2d.fill_rrect(left, top, left + w, top + h, r, track);
    }
    if clamped > 0.002 {
        let fw = (w * clamped).clamp(0.0, w);
        if fw >= 1.0 {
            let fr = r.min(fw * 0.5);
            let (fl, fright) = if crate::direction::direction().is_rtl() {
                (left + w - fw, left + w)
            } else {
                (left, left + fw)
            };
            d2d.fill_rrect(fl, top, fright, top + h, fr, fill);
        }
    }
}

/// Shared slider track + filled bar + halo + circular thumb painter (`AudioSliderSection` & `SeekSlider`).
///
/// `hot_t` is the animated hover/drag intensity in `0.0..=1.0`; the thumb radius interpolates
/// between the resting and hot sizes so the growth never snaps. The thumb centre comes from
/// [`thumb_geometry`], the same function used for hit-testing.
#[allow(clippy::too_many_arguments)]
pub fn draw_slider_track(
    d2d: &DcD2d,
    left: f32,
    width: f32,
    mid_y: f32,
    ratio: f32,
    hot_t: f32,
    dpi: f32,
    track_col: D2D1_COLOR_F,
    fill_col: D2D1_COLOR_F,
    ring_col: D2D1_COLOR_F,
    thumb_core: D2D1_COLOR_F,
    thumb_halo: D2D1_COLOR_F,
) {
    draw_slider_track_with_policy(
        d2d,
        left,
        width,
        mid_y,
        ratio,
        hot_t,
        dpi,
        track_col,
        fill_col,
        ring_col,
        thumb_core,
        thumb_halo,
        crate::direction::SliderDirectionPolicy::LocaleInline,
    );
}

/// Policy-aware variant of [`draw_slider_track`] so media seek timelines can
/// stay `AlwaysLtr` while scalar controls follow `LocaleInline`.
#[allow(clippy::too_many_arguments)]
pub fn draw_slider_track_with_policy(
    d2d: &DcD2d,
    left: f32,
    width: f32,
    mid_y: f32,
    ratio: f32,
    hot_t: f32,
    dpi: f32,
    track_col: D2D1_COLOR_F,
    fill_col: D2D1_COLOR_F,
    ring_col: D2D1_COLOR_F,
    thumb_core: D2D1_COLOR_F,
    thumb_halo: D2D1_COLOR_F,
    policy: crate::direction::SliderDirectionPolicy,
) {
    let mirror = policy.should_mirror();
    let sf = |v: f32| v * dpi;
    let tr_h = sf(5.0).max(4.0);
    let tr_r = tr_h * 0.5;
    d2d.fill_rrect(
        left,
        mid_y - tr_r,
        left + width,
        mid_y + tr_r,
        tr_r,
        track_col,
    );
    let fill_w = width * ratio.clamp(0.0, 1.0);
    if fill_w > sf(2.0) {
        let (fl, fr) = if mirror {
            (left + width - fill_w, left + width)
        } else {
            (left, left + fill_w)
        };
        d2d.fill_rrect(fl, mid_y - tr_r, fr, mid_y + tr_r, tr_r, fill_col);
    }
    let hot_t = if hot_t.is_finite() {
        hot_t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let thumb = thumb_geometry(ratio, width, thumb_radius_px(hot_t, dpi));
    let thumb_r = thumb.radius;
    let thumb_x = if mirror {
        left + width - thumb.center
    } else {
        left + thumb.center
    };
    if hot_t > 0.0 {
        d2d.fill_circle(thumb_x, mid_y, thumb_r + sf(3.5) * hot_t, thumb_halo);
    }
    d2d.fill_circle(thumb_x, mid_y, thumb_r, thumb_core);
    d2d.stroke_circle(thumb_x, mid_y, thumb_r, ring_col, sf(1.6).max(1.2));
}

/// Resting thumb radius (5.5 DIP) and hot thumb radius (6.5 DIP) blended by `hot_t`.
/// The DIP blend is shared with the island timeline bar so hover growth matches
/// across surfaces; this wrapper only scales it to physical pixels.
pub fn thumb_radius_px(hot_t: f32, dpi: f32) -> f32 {
    opentaskbar_widgets::media_ext::island_slider_thumb_radius(hot_t) * dpi
}

/// Thumb centre and radius for a track of `width` physical pixels. The centre follows the
/// fill edge exactly and is inset by the radius at both ends, so the painted thumb and the
/// hit-test (`slider_ratio_at`) can never diverge; a track narrower than the thumb collapses
/// to its midpoint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbGeometry {
    /// Offset of the thumb centre from the track's left edge (physical pixels).
    pub center: f32,
    pub radius: f32,
}

pub fn thumb_geometry(ratio: f32, width: f32, radius: f32) -> ThumbGeometry {
    let width = if width.is_finite() {
        width.max(0.0)
    } else {
        0.0
    };
    let radius = if radius.is_finite() {
        radius.max(0.0)
    } else {
        0.0
    };
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if width <= radius * 2.0 {
        return ThumbGeometry {
            center: width * 0.5,
            radius: radius.min(width * 0.5),
        };
    }
    ThumbGeometry {
        center: (width * ratio).clamp(radius, width - radius),
        radius,
    }
}

/// Pointer x (physical pixels, relative to the track) → ratio in `0.0..=1.0`, derived from the
/// same thumb inset the painter uses. Shared with the island timeline bar,
/// whose DIP-space twin is the identical formula.
pub fn slider_ratio_at_with_policy(
    x: f32,
    width: f32,
    radius: f32,
    policy: crate::direction::SliderDirectionPolicy,
) -> f32 {
    let raw = opentaskbar_widgets::media_ext::island_slider_ratio_at(x, width, radius);
    if policy.should_mirror() {
        1.0 - raw
    } else {
        raw
    }
}

pub fn slider_ratio_at(x: f32, width: f32, radius: f32) -> f32 {
    slider_ratio_at_with_policy(
        x,
        width,
        radius,
        crate::direction::SliderDirectionPolicy::LocaleInline,
    )
}

/// Physical resting thumb radius used for slider hit-testing (see [`thumb_geometry`]).
pub fn hover_radius_px(dpi: f32) -> f32 {
    thumb_radius_px(0.0, dpi)
}

/// Linear eased progress of a hover animation: `elapsed_ms` over `duration_ms`, clamped.
pub fn hover_progress(hot: bool, current: f32, elapsed_ms: f32, duration_ms: u32) -> f32 {
    let target = if hot { 1.0 } else { 0.0 };
    let current = if current.is_finite() {
        current.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if duration_ms == 0 {
        return target;
    }
    let step = (elapsed_ms / duration_ms as f32).clamp(0.0, 1.0);
    if target > current {
        (current + step).min(target)
    } else {
        (current - step).max(target)
    }
}

/// Height (in DIPs) of a single `FlyoutBlock::QuoteRow`.
pub const QUOTE_ROW_HEIGHT_DIPS: f32 = 44.0;

/// Computes `[row_body, pin_button]` hit/paint rects for `FlyoutBlock::QuoteRow`.
/// Strictly disjoint (`body.right == pin.left`) so clicking the row switches the
/// hero view while clicking the pin button persists the dock pin independently.
pub fn quote_row_targets(left: i32, right: i32, top: i32, dpi: f32) -> [RECT; 2] {
    let pin_w = (30.0 * dpi).round() as i32;
    let bottom = top + (QUOTE_ROW_HEIGHT_DIPS * dpi).round() as i32;
    let pin_l = (right - pin_w).max(left);
    let dir = crate::direction::direction();
    let (bl, br) = crate::direction::mirror_span_i32(dir, left, right, left, pin_l);
    let (pl, pr) = crate::direction::mirror_span_i32(dir, left, right, pin_l, right);
    [
        RECT {
            left: bl,
            top,
            right: br,
            bottom,
        },
        RECT {
            left: pl,
            top,
            right: pr,
            bottom,
        },
    ]
}

/// Whether the `AudioSliderSection` header opens a device picker
/// (`Output` = 1, `Input` = 3).
#[must_use]
pub const fn audio_slider_has_picker(mute_id: u32) -> bool {
    matches!(mute_id, 1 | 3)
}

/// Height of a `ButtonBar` row (DIPs), excluding its bottom gap.
pub const BUTTON_BAR_HEIGHT_DIPS: f32 = 31.0;

/// Height and column gap (DIPs) of a `ButtonBar` inside a Team B panel.
pub const TEAM_B_BUTTON_BAR_HEIGHT_DIPS: f32 = 38.0;
pub const TEAM_B_BUTTON_BAR_GAP_DIPS: f32 = 10.0;

/// Effective height of a `ButtonBar` row (DIPs) excluding its bottom gap.
/// Single full-width buttons match the taller interactive touch/click targets of
/// the panel spec (40 DIP for outlined icon actions, 36 DIP for primary actions),
/// while all other bars preserve the stock 31 DIP height.
#[must_use]
pub fn button_bar_height_dips(buttons: &[FlyoutButton]) -> f32 {
    if let [_, action] = buttons
        && action.tone.is_some()
    {
        return 38.0;
    }
    if let [only] = buttons
        && only.full_width
    {
        if !only.primary && only.tone.is_some() {
            return 42.0;
        }
        return 38.0;
    }
    BUTTON_BAR_HEIGHT_DIPS
}

/// Shared item width for `ButtonBar` so paint and hit-test never overflow `content_w`.
#[must_use]
pub fn button_bar_item_width(content_w: i32, count: usize, gap: i32) -> i32 {
    let count = count.max(1) as i32;
    ((content_w - gap * (count - 1)) / count).max(1)
}

fn estimate_button_label_width_dips(label: &str, has_glyph: bool) -> f32 {
    let em: f32 = label
        .chars()
        .map(|c| match c {
            c if is_wide_character(c) => 1.0,
            ' ' | '.' | ',' | ':' | 'i' | 'l' | 'j' | 'I' => 0.3,
            'm' | 'w' | 'M' | 'W' => 0.85,
            c if c.is_uppercase() => 0.68,
            _ => 0.55,
        })
        .sum();
    let text_w = em * 12.0;
    if has_glyph { text_w + 20.0 } else { text_w }
}

/// Shared button width for `ButtonBar`. Single-button bars size proportionally to their
/// label (`min(content_w, max(label_w + 28.0, 124.0))` in DIPs) unless `full_width` is set;
/// multi-button bars share `content_w` evenly.
#[must_use]
pub fn button_bar_button_width(
    buttons: &[FlyoutButton],
    content_w: i32,
    gap: i32,
    dpi: f32,
) -> i32 {
    if let [only] = buttons {
        if only.full_width {
            return content_w.max(1);
        }
        let label_w = estimate_button_label_width_dips(&only.label, only.glyph.is_some());
        let preferred = ((label_w + 28.0).max(124.0) * dpi).round() as i32;
        return preferred.min(content_w).max(1);
    }
    button_bar_item_width(content_w, buttons.len(), gap)
}

/// Height of a `TransportBar` row (DIPs), including its bottom gap.
pub const TRANSPORT_BAR_HEIGHT_DIPS: f32 = 60.0;
const TRANSPORT_PRIMARY_DIPS: f32 = 48.0;
const TRANSPORT_SECONDARY_DIPS: f32 = 38.0;
const TRANSPORT_GAP_DIPS: f32 = 22.0;

/// Square button boxes `(left, top, size)` of a `TransportBar` starting at `top`,
/// centered in `content_w`; shared by paint and hit-test.
#[must_use]
pub fn transport_bar_boxes(
    primaries: &[bool],
    pad: i32,
    content_w: i32,
    top: i32,
    dpi: f32,
) -> Vec<(i32, i32, i32)> {
    let s = |v: f32| (v * dpi).round() as i32;
    let sizes: Vec<i32> = primaries
        .iter()
        .map(|primary| {
            s(if *primary {
                TRANSPORT_PRIMARY_DIPS
            } else {
                TRANSPORT_SECONDARY_DIPS
            })
        })
        .collect();
    let gap = s(TRANSPORT_GAP_DIPS);
    let total: i32 = sizes.iter().sum::<i32>() + gap * (sizes.len() as i32 - 1).max(0);
    let mut left = pad + ((content_w - total) / 2).max(0);
    let row_h = s(TRANSPORT_PRIMARY_DIPS);
    sizes
        .into_iter()
        .map(|size| {
            let item = (left, top + (row_h - size) / 2, size);
            left += size + gap;
            item
        })
        .collect()
}

/// Shared column width for `IconBar` so paint and hit-test never overflow `content_w`.
#[must_use]
pub fn icon_bar_item_width(content_w: i32, cols: u8, gap: i32) -> i32 {
    let cols = i32::from(cols.clamp(1, 4));
    ((content_w - gap * (cols - 1)) / cols).max(1)
}

/// Vertical advance (physical px) for `FlyoutBlock::Chart`. Single-series charts
/// suppress the bottom legend, so they reclaim the 16 DIP legend band instead of
/// leaving an empty gap above the next chart title.
#[must_use]
pub fn chart_height_px(series_count: usize, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    if series_count > 1 { s(80.0) } else { s(66.0) }
}

/// Vertical advance (physical px) for `FlyoutBlock::Note`, growing cleanly when
/// localized text wraps onto multiple lines.
#[must_use]
pub fn note_height_px(text: &str, dpi: f32, content_w: i32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let rows = wrapped_text_rows_for(text, dpi, content_w, 11.5, 0.0).max(1);
    if rows == 1 {
        s(24.0)
    } else {
        rows * s(16.0) + s(8.0)
    }
}

pub fn is_single_pua_glyph(s: &str) -> Option<char> {
    let mut chars = s.chars();
    let ch = chars.next()?;
    if chars.next().is_none() && (0xE000..=0xF8FF).contains(&(ch as u32)) {
        Some(ch)
    } else {
        None
    }
}

/// Column count and per-tile width for `ToggleGrid`/`IconToggleGrid`.
/// Drops from 2 columns to 1 column on narrow flyouts so tiles never overflow `content_w`.
pub fn toggle_grid_layout(content_w: i32, gap: i32, min_tile_w: i32) -> (usize, i32) {
    let two_col_w = (content_w - gap) / 2;
    if two_col_w >= min_tile_w {
        (2, two_col_w)
    } else {
        (1, content_w.max(1))
    }
}

/// Square cell, gap and icon size (DIP) of a `TrayIconGrid`. Seven cells and six
/// gaps fill the 304 DIP content width of the Background Apps flyout. Apps submit
/// 16 DIP notification icons, so any larger size would blur them.
pub const TRAY_GRID_CELL_DIPS: f32 = 40.0;
pub const TRAY_GRID_GAP_DIPS: f32 = 4.0;
pub const TRAY_GRID_ICON_DIPS: f32 = 16.0;
pub const TRAY_GRID_MAX_COLS: usize = 7;

/// Pixel geometry of a `TrayIconGrid`, shared by layout, paint and keyboard
/// navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayGridMetrics {
    pub cols: usize,
    /// Offset of the first column from the content's left edge.
    pub inset: i32,
    pub cell: i32,
    pub gap: i32,
    /// Vertical advance of the block, including its bottom gap.
    pub height: i32,
}

impl TrayGridMetrics {
    #[must_use]
    pub fn cell_rect(&self, index: usize, pad: i32, top: i32) -> RECT {
        let col =
            crate::direction::grid_col(crate::direction::direction(), index % self.cols, self.cols);
        let left = pad + self.inset + col as i32 * (self.cell + self.gap);
        let top = top + (index / self.cols) as i32 * (self.cell + self.gap);
        rect_i32(left, top, left + self.cell, top + self.cell)
    }
}

/// Columns follow the width the flyout actually got (at most
/// [`TRAY_GRID_MAX_COLS`]), so a narrow work area or a high scale drops columns.
/// The count does not depend on the number of icons: an icon keeps its cell
/// while apps after it come and go.
#[must_use]
pub fn tray_grid_metrics_px(count: usize, content_w: i32, dpi: f32) -> TrayGridMetrics {
    let s = |v: f32| (v * dpi).round() as i32;
    // One DIP of tolerance: independent rounding of the flyout width, its
    // padding and the cells must not cost a column at fractional scales.
    let fit = (content_w as f32 / dpi + TRAY_GRID_GAP_DIPS + 1.0)
        / (TRAY_GRID_CELL_DIPS + TRAY_GRID_GAP_DIPS);
    let cols = (fit as usize).clamp(1, TRAY_GRID_MAX_COLS);
    let gaps = cols as i32 - 1;
    let cell = s(TRAY_GRID_CELL_DIPS).min(content_w / cols as i32).max(1);
    let spare = (content_w - cell * cols as i32).max(0);
    let gap = if gaps > 0 {
        s(TRAY_GRID_GAP_DIPS).min(spare / gaps)
    } else {
        0
    };
    let rows = count.div_ceil(cols) as i32;
    TrayGridMetrics {
        cols,
        inset: (spare - gap * gaps) / 2,
        cell,
        gap,
        height: if rows == 0 {
            0
        } else {
            rows * cell + (rows - 1) * gap + s(6.0)
        },
    }
}

/// Cell to focus after an arrow, Home or End key in a grid of `cells` icons.
/// `None` when `key` is not a navigation key or there is nothing to focus.
#[must_use]
pub fn tray_grid_key_target(
    key: u16,
    current: Option<usize>,
    cells: usize,
    cols: usize,
) -> Option<usize> {
    if cells == 0
        || cols == 0
        || !matches!(key, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END)
    {
        return None;
    }
    let last = cells - 1;
    let Some(index) = current.filter(|&index| index <= last) else {
        return Some(if matches!(key, VK_UP | VK_END) {
            last
        } else {
            0
        });
    };
    Some(match key {
        VK_HOME => 0,
        VK_END => last,
        VK_LEFT | VK_RIGHT => {
            let delta =
                crate::direction::horizontal_step(crate::direction::direction(), key == VK_LEFT);
            if delta < 0 {
                index.saturating_sub(1)
            } else {
                (index + 1).min(last)
            }
        }
        VK_UP => index.checked_sub(cols).unwrap_or(index),
        _ if index + cols < cells => index + cols,
        // A shorter last row: land on its last icon.
        _ if index / cols < last / cols => last,
        _ => index,
    })
}

/// Top edge of the name tooltip for a grid cell spanning `cell` (client pixels)
/// in a viewport spanning `viewport`: above the visible part of the cell when
/// there is room, below it otherwise, always inside the panel. `None` when the
/// cell is scrolled out of view.
#[must_use]
pub fn tray_tooltip_top(
    cell: (f32, f32),
    viewport: (f32, f32),
    panel_height: f32,
    dpi: f32,
) -> Option<f32> {
    let top = cell.0.max(viewport.0);
    let bottom = cell.1.min(viewport.1);
    if top >= bottom {
        return None;
    }
    let edge = 4.0 * dpi;
    let above = top - 22.0 * dpi;
    let wanted = if above >= edge {
        above
    } else {
        bottom + 2.0 * dpi
    };
    Some(wanted.min(panel_height - 20.0 * dpi - edge).max(edge))
}

/// Nominal tile width (DIP) for `AppTileGrid`; the grid drops columns on
/// narrow flyouts instead of squeezing tiles below this.
pub const APP_TILE_W_DIPS: f32 = 88.0;
/// `AppTileGrid` tile height (DIP): top pad + icon + name + running dot + pad.
pub const APP_TILE_H_DIPS: f32 = 72.0;

/// Shared pixel geometry for `FlyoutBlock::AppTileGrid`: `(cols, tile_w,
/// tile_h, gap, total_h)`. Columns fit `content_w` at the nominal tile
/// width (capped at 4 and at the tile count); tiles then stretch to fill,
/// except a lone column which keeps a sane cap.
#[must_use]
pub fn app_tile_grid_metrics_px(
    tile_count: usize,
    content_w: i32,
    dpi: f32,
) -> (usize, i32, i32, i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let gap = s(8.0);
    let tile_h = s(APP_TILE_H_DIPS);
    if tile_count == 0 {
        return (1, content_w.max(1), tile_h, gap, s(6.0));
    }
    let fit = ((content_w + gap) / (s(APP_TILE_W_DIPS) + gap)).max(1) as usize;
    let cols = fit.min(4).min(tile_count);
    let mut tile_w = (content_w - (cols as i32 - 1) * gap) / cols as i32;
    if cols == 1 {
        tile_w = tile_w.min(s(96.0));
    }
    tile_w = tile_w.max(s(48.0));
    let rows = tile_count.div_ceil(cols) as i32;
    let total_h = rows * tile_h + (rows - 1).max(0) * gap + s(6.0);
    (cols, tile_w, tile_h, gap, total_h)
}

/// Computes the right-hand badge column width (in physical pixels) for
/// `FlyoutBlock::ActionRow`, clamped to `[52 DIP, content_wf * 0.44]` so
/// localized count labels (e.g. `"2 uygulama"`, `"2 applications"`,
/// `"2 aplicaciones"`) render without ellipsis while keeping the title bounded.
#[must_use]
pub fn action_row_badge_width(badge: &str, content_wf: f32, dpi: f32) -> f32 {
    let min_w = 52.0 * dpi;
    let max_w = (content_wf * 0.44).max(min_w);
    let font_px = opentaskbar_design::fonts::scaled_size(11.0 * dpi).max(9.0);
    let mut advance_em = 0.0_f32;
    for ch in badge.chars() {
        advance_em += if ch.is_ascii_whitespace() {
            0.34
        } else if matches!(
            ch,
            'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '|' | '\'' | '1'
        ) {
            0.42
        } else if matches!(ch, 'm' | 'w' | 'M' | 'W' | '@' | '%' | '—') {
            0.85
        } else if ch.is_ascii() {
            0.62
        } else if (ch as u32) >= 0x2E80 {
            1.05
        } else {
            0.66
        };
    }
    let estimated = advance_em * font_px + 10.0 * dpi;
    estimated.clamp(min_w, max_w)
}

/// Geometry tokens (DIP) for [`FlyoutBlock::ClipboardItemRow`] action buttons.
pub const CLIPBOARD_ROW_HEIGHT_DIPS: f32 = 42.0;
pub const CLIPBOARD_ACTION_W_DIPS: f32 = 26.0;

/// Disjoint hit/paint rects `(body, open, pin, delete)` for a [`FlyoutBlock::ClipboardItemRow`].
#[must_use]
pub fn clipboard_row_rects(
    pad: i32,
    content_w: i32,
    y: i32,
    has_open: bool,
    dpi: f32,
) -> (RECT, Option<RECT>, RECT, RECT) {
    let s = |v: f32| (v * dpi).round() as i32;
    let h = s(CLIPBOARD_ROW_HEIGHT_DIPS);
    let act_w = s(CLIPBOARD_ACTION_W_DIPS);
    let right = pad + content_w;
    let del_l = right - act_w;
    let pin_l = del_l - act_w;
    let (body_r, open_rc) = if has_open {
        let open_l = pin_l - act_w;
        (open_l, Some(rect_i32(open_l, y, pin_l, y + h)))
    } else {
        (pin_l, None)
    };
    let body = rect_i32(pad, y, body_r.max(pad + s(40.0)), y + h);
    let pin = rect_i32(pin_l, y, del_l, y + h);
    let del = rect_i32(del_l, y, right, y + h);
    (body, open_rc, pin, del)
}

/// Geometry tokens (DIP) for [`FlyoutBlock::ImageStrip`].
pub const IMAGE_STRIP_TILE_W_DIPS: f32 = 88.0;
pub const IMAGE_STRIP_TILE_H_DIPS: f32 = 64.0;
pub const IMAGE_STRIP_GAP_DIPS: f32 = 7.0;
pub const IMAGE_STRIP_DELETE_SIZE_DIPS: f32 = 20.0;
pub const IMAGE_STRIP_TRACK_H_DIPS: f32 = 10.0;

#[must_use]
pub fn image_strip_height_px(item_count: usize, dpi: f32) -> i32 {
    if item_count == 0 {
        return 0;
    }
    let s = |v: f32| (v * dpi).round() as i32;
    s(IMAGE_STRIP_TILE_H_DIPS) + s(IMAGE_STRIP_TRACK_H_DIPS)
}

#[must_use]
pub fn image_strip_content_width_px(item_count: usize, dpi: f32) -> i32 {
    if item_count == 0 {
        return 0;
    }
    let s = |v: f32| (v * dpi).round() as i32;
    let tile_w = s(IMAGE_STRIP_TILE_W_DIPS);
    let gap = s(IMAGE_STRIP_GAP_DIPS);
    s(6.0) + item_count as i32 * tile_w + (item_count as i32 - 1).max(0) * gap
}

#[must_use]
pub fn image_strip_tile_rects(index: usize, pad: i32, top: i32, dpi: f32) -> (RECT, RECT) {
    let s = |v: f32| (v * dpi).round() as i32;
    let tile_w = s(IMAGE_STRIP_TILE_W_DIPS);
    let tile_h = s(IMAGE_STRIP_TILE_H_DIPS);
    let gap = s(IMAGE_STRIP_GAP_DIPS);
    let del = s(IMAGE_STRIP_DELETE_SIZE_DIPS);
    let inset = s(4.0);
    let left = pad + s(3.0) + index as i32 * (tile_w + gap);
    let tile = rect_i32(left, top, left + tile_w, top + tile_h);
    let (dl, dr) = crate::direction::mirror_span_i32(
        crate::direction::direction(),
        tile.left,
        tile.right,
        tile.right - inset - del,
        tile.right - inset,
    );
    let delete = rect_i32(dl, top + inset, dr, top + inset + del);
    (tile, delete)
}

/// `true` when `spec` uses the Team B redesigned panel layout (`HeaderBar`, `ClockHero`,
/// gallery surface, Screen Time dashboard, or Wireless Battery Layout B panel).
#[must_use]
pub fn is_team_b_panel(spec: &FlyoutSpec) -> bool {
    matches!(
        spec.blocks.first(),
        Some(
            FlyoutBlock::HeaderBar { .. }
                | FlyoutBlock::ClockHero { .. }
                | FlyoutBlock::ScreenTimePanel(_)
                | FlyoutBlock::WirelessBatteryPanel(_)
                | FlyoutBlock::Gallery {
                    item: super::GalleryItem::Surface(_),
                    ..
                }
        )
    )
}

#[must_use]
pub(crate) fn is_screen_time_panel(spec: &FlyoutSpec) -> bool {
    spec.blocks
        .iter()
        .any(|block| matches!(block, FlyoutBlock::ScreenTimePanel(_)))
}

#[must_use]
pub(crate) fn is_wireless_battery_panel(spec: &FlyoutSpec) -> bool {
    spec.blocks
        .iter()
        .any(|block| matches!(block, FlyoutBlock::WirelessBatteryPanel(_)))
}

/// Outer padding in DIPs, including the border for panels with inset headers.
#[must_use]
pub fn flyout_pad_dips(spec: &FlyoutSpec) -> f32 {
    if is_wireless_battery_panel(spec) {
        15.0
    } else if is_gallery_panel(spec) {
        21.0 // 20 DIP content inset plus the one-DIP border
    } else if is_team_b_panel(spec) {
        20.0
    } else {
        FLYOUT_PAD_DIPS
    }
}

pub(crate) fn is_gallery_panel(spec: &FlyoutSpec) -> bool {
    matches!(
        spec.blocks.first(),
        Some(FlyoutBlock::PanelHeader { .. } | FlyoutBlock::RadioHeader { .. })
    )
}

/// Only the trailing clipboard text list scrolls when the fixed controls fit.
pub(crate) fn clipboard_text_height(spec: &FlyoutSpec, dpi: f32) -> i32 {
    let count = spec
        .blocks
        .iter()
        .rev()
        .take_while(|block| matches!(block, FlyoutBlock::ClipboardItemRow { .. }))
        .count();
    count as i32 * (42.0 * dpi).round() as i32
}

pub(crate) fn panel_height_px(spec: &FlyoutSpec, full: i32, dpi: f32) -> i32 {
    let rows = clipboard_text_height(spec, dpi);
    if rows > 0 {
        let list = rows.min((266.0 * dpi).round() as i32);
        return full - rows + list;
    }
    full.min((max_panel_height(spec) * dpi).round() as i32)
}

fn max_panel_height(spec: &FlyoutSpec) -> f32 {
    if matches!(spec.blocks.first(), Some(FlyoutBlock::ClockHero { .. })) {
        // The sixth week must not clip the quick-note editor on a roomy desktop.
        return MAX_FLYOUT_H_DIPS + calendar::ROW_DIP;
    }
    if let Some(FlyoutBlock::WirelessBatteryPanel(panel)) = spec.blocks.first() {
        return match panel.view {
            // 15 pad + 38 pinned header + 318 scrollable grid viewport + 15 bottom pad.
            WirelessFlyoutView::Grid => 386.0,
            WirelessFlyoutView::Detail(_) => MAX_FLYOUT_H_DIPS,
        };
    }
    if !is_gallery_panel(spec) {
        return MAX_FLYOUT_H_DIPS;
    }
    if spec.blocks.iter().any(|b| {
        matches!(
            b,
            FlyoutBlock::ProcessTable { .. }
                | FlyoutBlock::DriveCapacity { .. }
                | FlyoutBlock::AudioSliderSection { .. }
        )
    }) {
        700.0
    } else {
        540.0
    }
}

fn flyout_content_top(spec: &FlyoutSpec, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let pad = s(flyout_pad_dips(spec));
    if is_wireless_battery_panel(spec) {
        return pad + s(WB_HEADER_TOTAL_H_DIPS);
    }
    if spec.title.is_empty() {
        return pad;
    }
    pad + s(if spec.subtitle.is_some() { 42.0 } else { 24.0 }) + s(8.0)
}

#[must_use]
pub fn image_strip_bounds(spec: &FlyoutSpec, width_px: i32, dpi: f32) -> Option<(RECT, i32)> {
    let s = |v: f32| (v * dpi).round() as i32;
    let pad = s(flyout_pad_dips(spec));
    let content_w = (width_px - pad - pad).max(s(120.0));
    let mut y = flyout_content_top(spec, dpi);
    for block in &spec.blocks {
        if let FlyoutBlock::ImageStrip(items) = block {
            if items.is_empty() {
                return None;
            }
            let h = image_strip_height_px(items.len(), dpi);
            let total_w = image_strip_content_width_px(items.len(), dpi);
            return Some((rect_i32(pad, y, pad + content_w, y + h), total_w));
        }
        y += block_height_px_for_width(block, dpi, content_w);
    }
    None
}

fn process_table_visible_rows(total: usize) -> i32 {
    total.min(PROCESS_TABLE_MAX_VISIBLE_ROWS) as i32
}

/// Fixed header plus the internally scrolling row window of the first
/// `ProcessTable`, in content coordinates. Wheel input and paint share it so
/// the scrollable area never covers the whole flyout.
#[derive(Clone, Copy)]
pub struct ProcessTableBounds {
    /// Row window below the fixed header.
    pub viewport: RECT,
    /// Height of every process row.
    pub content_h_px: i32,
    /// Height of the visible row window.
    pub visible_h_px: i32,
}

impl ProcessTableBounds {
    #[must_use]
    pub fn max_scroll_px(&self) -> i32 {
        (self.content_h_px - self.visible_h_px).max(0)
    }
}

#[must_use]
pub fn process_table_bounds(
    spec: &FlyoutSpec,
    width_px: i32,
    dpi: f32,
) -> Option<ProcessTableBounds> {
    let s = |v: f32| (v * dpi).round() as i32;
    let pad = s(flyout_pad_dips(spec));
    let content_w = (width_px - pad - pad).max(s(120.0));
    let mut y = flyout_content_top(spec, dpi);
    for block in &spec.blocks {
        if let FlyoutBlock::ProcessTable { rows, .. } = block {
            if rows.is_empty() {
                return None;
            }
            let row_h = s(PROCESS_TABLE_ROW_HEIGHT_DIPS);
            let visible_h = row_h * process_table_visible_rows(rows.len());
            return Some(ProcessTableBounds {
                viewport: rect_i32(
                    pad,
                    y + s(PROCESS_TABLE_HEADER_HEIGHT_DIPS),
                    pad + content_w,
                    y + s(PROCESS_TABLE_HEADER_HEIGHT_DIPS) + visible_h,
                ),
                content_h_px: row_h * rows.len() as i32,
                visible_h_px: visible_h,
            });
        }
        y += block_height_px_for_width(block, dpi, content_w);
    }
    None
}

/// Vertical advance (physical px) of one `FlyoutBlock` in both `layout_flyout` and `paint`.
/// Keeping layout and viewport culling on a single helper ensures culled rows stay pixel-exact.
#[must_use]
pub fn block_height_px(block: &FlyoutBlock, dpi: f32) -> i32 {
    block_height_px_for_width(block, dpi, (320.0 * dpi).round() as i32)
}

/// Vertical advance (physical px) of an `AudioSliderSection` row, shared by
/// `layout_flyout`, `paint` and `block_height_px_for_width` so scrolled/culled
/// rows stay pixel-exact with their `HitTarget` rects (V8 `.audio8` geometry).
#[must_use]
pub fn audio_slider_section_height_px(compact: bool, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    if compact {
        s(AUDIO_COMPACT_ROW_DIPS)
    } else {
        s(AUDIO_DEVICE_SECTION_DIPS)
    }
}

/// Full Output / Input device section height (DIP): 8 top + 24 head + 8 gap + 26 pill + 10 bottom.
pub const AUDIO_DEVICE_SECTION_DIPS: f32 = 76.0;
/// Device section mute button diameter (DIP), matching V8 `.audio8 .v7-mute`.
pub const AUDIO_DEVICE_MUTE_DIPS: f32 = 24.0;
/// Device section flush pill slider height (DIP), matching V8 `.audio8 .v7-range`.
pub const AUDIO_DEVICE_SLIDER_DIPS: f32 = 26.0;
/// Device section selector header top offset (DIP).
pub const AUDIO_DEVICE_HEAD_TOP_DIPS: f32 = 8.0;
/// Device section selector header height (DIP).
pub const AUDIO_DEVICE_HEAD_H_DIPS: f32 = 24.0;
/// Device section volume row top offset (DIP).
pub const AUDIO_DEVICE_ROW_TOP_DIPS: f32 = 40.0;

/// Compact per-app mixer row height (DIP), matching V8 `.v7-app`.
pub const AUDIO_COMPACT_ROW_DIPS: f32 = 38.0;
/// Compact per-app icon tile size (DIP), matching V8 `.v7-app-icon`.
pub const AUDIO_COMPACT_ICON_DIPS: f32 = 25.0;
/// Compact per-app inline mute button width (DIP).
pub const AUDIO_COMPACT_MUTE_DIPS: f32 = 20.0;
/// Compact per-app thin flush pill slider height (DIP), matching V8 `.audio8 .v7-app .v7-range`.
pub const AUDIO_COMPACT_SLIDER_DIPS: f32 = 12.0;
/// Gap between the compact row columns (DIP).
pub const AUDIO_COMPACT_GAP_DIPS: f32 = 8.0;
/// Right-aligned value pocket width (DIP) shared by compact and device rows.
/// Sized to hold `%100` and localized labels like `Sessiz` in tabular figures
/// without ellipsis clipping or layout shift as percentages change.
pub const AUDIO_OUTPUT_W_DIPS: f32 = 48.0;
/// Minimum app-name column width (DIP) for the compact row.
pub const AUDIO_APP_MIN_W_DIPS: f32 = 76.0;
/// Fraction of content width given to the app-name column in the compact row.
pub const AUDIO_APP_FRACTION: f32 = 0.42;

/// Compact per-app mixer row column bounds as physical px:
/// `(icon_l, app_l, app_r, mute_l, out_l)`. Shared by paint and hit-testing.
#[must_use]
pub fn audio_compact_row_bounds(pad: i32, content_w: i32, dpi: f32) -> (i32, i32, i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let icon_l = pad;
    let app_l = pad + s(AUDIO_COMPACT_ICON_DIPS) + s(AUDIO_COMPACT_GAP_DIPS);
    let out_l = pad + content_w - s(AUDIO_OUTPUT_W_DIPS);
    let mute_and_gap = s(AUDIO_COMPACT_MUTE_DIPS + 4.0);
    let app_w = (((out_l - app_l - mute_and_gap - s(AUDIO_COMPACT_GAP_DIPS)) as f32
        * AUDIO_APP_FRACTION) as i32)
        .max(s(AUDIO_APP_MIN_W_DIPS));
    let app_r = (app_l + app_w)
        .min(out_l - mute_and_gap - s(40.0))
        .max(app_l + s(40.0));
    (icon_l, app_l, app_r, out_l)
}

/// Inline mute button bounds `(mute_l, mute_r)` for the compact app row.
#[must_use]
pub fn audio_compact_mute_bounds(pad: i32, content_w: i32, dpi: f32) -> (i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let (_, _, app_r, _) = audio_compact_row_bounds(pad, content_w, dpi);
    let mute_l = app_r + s(AUDIO_COMPACT_GAP_DIPS);
    (mute_l, mute_l + s(AUDIO_COMPACT_MUTE_DIPS))
}

/// Inline slider track bounds `(slider_l, slider_r)` for the compact row.
#[must_use]
pub fn audio_compact_slider_bounds(pad: i32, content_w: i32, dpi: f32) -> (i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let (_, _, _, out_l) = audio_compact_row_bounds(pad, content_w, dpi);
    let (_, mute_r) = audio_compact_mute_bounds(pad, content_w, dpi);
    let slider_l = mute_r + s(4.0);
    let slider_r = (out_l - s(6.0)).max(slider_l + s(16.0));
    (slider_l, slider_r)
}

/// Inline slider track bounds `(slider_l, slider_r)` for the full device row.
#[must_use]
pub fn audio_device_slider_bounds(pad: i32, content_w: i32, dpi: f32) -> (i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let mute_sz = s(AUDIO_DEVICE_MUTE_DIPS);
    let slider_l = pad + mute_sz + s(8.0);
    let slider_r = (pad + content_w - s(AUDIO_OUTPUT_W_DIPS + 8.0)).max(slider_l + s(16.0));
    (slider_l, slider_r)
}

/// Columns of a [`FlyoutBlock::QuickSettingsGrid`].
pub const QUICK_GRID_COLS: usize = 3;
/// Height (DIP) of a quick tile's rounded button box.
pub const QUICK_TILE_BUTTON_DIPS: f32 = 52.0;
/// Height (DIP) of a quick tile's label row.
pub const QUICK_TILE_LABEL_DIPS: f32 = 19.0;
/// Gap (DIP) between a quick tile's button box and its label.
pub const QUICK_TILE_INSET_DIPS: f32 = 5.0;
/// Total height (DIP) of one quick tile (`44 + 5 + 18`).
pub const QUICK_TILE_HEIGHT_DIPS: f32 =
    QUICK_TILE_BUTTON_DIPS + QUICK_TILE_INSET_DIPS + QUICK_TILE_LABEL_DIPS;
/// Horizontal column gap (DIP) of the quick tile grid.
pub const QUICK_GRID_COL_GAP_DIPS: f32 = 6.0;
/// Row gap (DIP) of the quick tile grid.
pub const QUICK_GRID_ROW_GAP_DIPS: f32 = 6.0;
/// Bottom padding (DIP) after the last quick tile row.
pub const QUICK_GRID_BOTTOM_DIPS: f32 = 4.0;
/// Width (DIP) of the split "more" chevron half of a quick tile.
pub const QUICK_TILE_MORE_W_DIPS: f32 = 38.0;

fn quick_row_extra(tiles: &[QuickTile], tile_w: i32, dpi: f32) -> i32 {
    let lines = if tiles.iter().any(|tile| {
        estimate_button_label_width_dips(&tile.label, false) * (12.88 / 12.0) * dpi > tile_w as f32
    }) {
        2
    } else {
        1
    };
    (lines - 1) * (QUICK_TILE_LABEL_DIPS * dpi).round() as i32
}

/// Shared pixel geometry for [`FlyoutBlock::QuickSettingsGrid`]:
/// `(tile_w, total_h, col_gap)` so layout, culling and paint stay exact.
#[must_use]
pub fn quick_settings_grid_metrics_px(
    tiles: &[QuickTile],
    content_w: i32,
    dpi: f32,
) -> (i32, i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let col_gap = s(QUICK_GRID_COL_GAP_DIPS);
    let cols = QUICK_GRID_COLS as i32;
    let tile_w = ((content_w - col_gap * (cols - 1)) / cols).max(1);
    let rows = tiles.len().div_ceil(QUICK_GRID_COLS).max(1) as i32;
    let tile_h = s(QUICK_TILE_HEIGHT_DIPS);
    let row_gap = s(QUICK_GRID_ROW_GAP_DIPS);
    let extra: i32 = tiles
        .chunks(QUICK_GRID_COLS)
        .map(|row| quick_row_extra(row, tile_w, dpi))
        .sum();
    let total_h = extra + rows * tile_h + (rows - 1).max(0) * row_gap + s(QUICK_GRID_BOTTOM_DIPS);
    (tile_w, total_h, col_gap)
}

/// Top-left `(left, top)` of quick tile `index` in a grid starting at `top`.
#[must_use]
pub fn quick_tile_origin(
    tiles: &[QuickTile],
    index: usize,
    pad: i32,
    top: i32,
    tile_w: i32,
    col_gap: i32,
    dpi: f32,
) -> (i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let cols = QUICK_GRID_COLS as i32;
    let row_gap = s(QUICK_GRID_ROW_GAP_DIPS);
    let tile_h = s(QUICK_TILE_HEIGHT_DIPS);
    let col = (index as i32) % cols;
    let row = (index as i32) / cols;
    (
        pad + col * (tile_w + col_gap),
        top + row * (tile_h + row_gap)
            + tiles
                .chunks(QUICK_GRID_COLS)
                .take(row as usize)
                .map(|r| quick_row_extra(r, tile_w, dpi))
                .sum::<i32>(),
    )
}

/// Vertical advance (physical px) of a `BrightnessSlider` row, shared by
/// `layout_flyout`, `paint` and `block_height_px_for_width` so scrolled/culled
/// rows stay pixel-exact with their `HitTarget` rects.
#[must_use]
pub fn brightness_slider_height_px(supported: bool, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    if supported {
        s(28.0) + s(BRIGHTNESS_SLIDER_HEIGHT_DIPS) + s(12.0)
    } else {
        s(50.0) + s(10.0)
    }
}

/// Shared pixel geometry for `FlyoutBlock::HeatmapGrid` so layout, culling, and painting stay exact.
#[must_use]
pub fn heatmap_grid_metrics_px(
    rows: u8,
    cols: u8,
    content_w: i32,
    dpi: f32,
) -> (i32, i32, i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let pad_in = s(10.0);
    let inner_w = (content_w - pad_in * 2).max(s(64.0));
    let gap = s(3.0).max(2);
    let rows_i = i32::from(rows.max(1));
    let cols_i = i32::from(cols.max(1));
    let cell = ((inner_w - gap * (cols_i - 1)) / cols_i).clamp(s(6.0), s(16.0));
    let grid_h = rows_i * cell + (rows_i - 1).max(0) * gap;
    let card_h = pad_in + grid_h + s(8.0) + s(14.0) + pad_in;
    let total_h = s(22.0) + card_h + s(6.0);
    (cell, gap, card_h, total_h)
}

pub(crate) fn metric_tile_columns(tile_count: usize, dpi: f32, content_w: i32) -> usize {
    let s = |v: f32| (v * dpi).round() as i32;
    if tile_count == 3 && content_w >= s(310.0) {
        3
    } else {
        toggle_grid_layout(content_w, s(8.0), s(80.0)).0
    }
}

/// The panel height stays fixed when moving between four-, five- and six-week months.
#[must_use]
pub fn calendar_days_rows(_year: i32, _month: u32) -> i32 {
    calendar::ROWS
}

/// Height of [`FlyoutBlock::CalendarGrid`], matching layout and paint.
#[must_use]
pub fn calendar_grid_height_px(year: i32, month: u32, view: CalendarView, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let rows = match view {
        CalendarView::Days => calendar_days_rows(year, month),
        CalendarView::Months | CalendarView::Years => 5,
    };
    calendar::DayGrid::header_h(dpi) + rows * s(calendar::ROW_DIP) - s(4.0) + s(10.0)
}

/// Height of [`FlyoutBlock::HeaderBar`].
#[must_use]
pub fn header_bar_height_px(has_action: bool, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    s(if has_action { 34.0 } else { 24.0 }) + s(16.0)
}

/// Height of [`FlyoutBlock::NotePaperEditor`]: warm paper card around multiline editor + footer.
#[must_use]
pub fn note_paper_editor_height_px(value: &str, dpi: f32, content_w: i32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let inner_w = (content_w - s(32.0)).max(1);
    let rows = wrapped_text_rows_for(value, dpi, inner_w, 13.5, 0.0).max(4);
    let body_h = (rows * s(22.0)).max(s(104.0));
    s(12.0) + body_h + s(10.0) + s(36.0) + s(12.0) + s(16.0)
}

/// Month-grid visual: leading blanks + day cells laid out 7 per row.
#[must_use]
pub fn period_month_rows(leading_blanks: u8, days_in_month: u8) -> usize {
    (usize::from(leading_blanks) + usize::from(days_in_month))
        .div_ceil(7)
        .max(1)
}

/// Year-dot matrix layout shared by height and paint: `(rows, dot_px, step_px)`.
#[must_use]
pub fn period_year_dots_metrics(days_in_year: u16, content_w: i32, dpi: f32) -> (usize, f32, f32) {
    let cols = 31i32;
    let gap = 4.0 * dpi;
    let content_wf = content_w as f32;
    let dot = ((content_wf - 30.0 * gap) / cols as f32).max(3.0 * dpi);
    let step = dot + gap;
    let rows = (usize::from(days_in_year)).div_ceil(31);
    (rows, dot, step)
}

/// Vertical advance of a [`PeriodVisual`], matching its paint layout.
#[must_use]
pub fn period_visual_height_px(visual: &PeriodVisual, dpi: f32, content_w: i32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    match visual {
        PeriodVisual::DayArc { .. } => {
            let arc_h = ((content_w as f32) * (104.0 / 300.0)).round() as i32;
            s(22.0) + s(14.0) + arc_h + s(4.0) + s(18.0) + s(16.0)
        }
        PeriodVisual::WeekBars { .. } => {
            s(28.0) + s(16.0) + s(18.0) + s(6.0) + s(64.0) + s(6.0) + s(20.0) + s(16.0)
        }
        PeriodVisual::MonthGrid {
            leading_blanks,
            days_in_month,
            ..
        } => {
            let rows = period_month_rows(*leading_blanks, *days_in_month) as i32;
            s(28.0)
                + s(16.0)
                + s(20.0)
                + s(4.0)
                + rows * s(28.0)
                + (rows - 1).max(0) * s(4.0)
                + s(16.0)
        }
        PeriodVisual::YearDots { days_in_year, .. } => {
            let (rows, dot, step) = period_year_dots_metrics(*days_in_year, content_w, dpi);
            let grid_h = if rows == 0 {
                0
            } else {
                (((rows - 1) as f32) * step + dot).round() as i32
            };
            s(28.0) + s(16.0) + grid_h + s(16.0)
        }
    }
}

/// Height of a [`FlyoutBlock::LapTable`] summary table.
#[must_use]
pub fn lap_table_height_px(row_count: usize, has_summary: bool, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let visible = row_count.min(6) as i32;
    s(32.0) + s(32.0) * visible + if has_summary { s(14.0) + s(20.0) } else { 0 }
}

/// Height of a [`FlyoutBlock::DayEntryRow`]: wrapped text over an optional meta line.
#[must_use]
pub fn day_entry_row_height_px(text: &str, has_meta: bool, dpi: f32, content_w: i32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let text_w = (content_w - s(14.0) - s(36.0)).max(1);
    let lines = wrapped_text_rows_for(text, dpi, text_w, 10.6, 0.0).max(1) as f32;
    let body = (lines * 20.0 + 14.0).max(34.0);
    (body * dpi).round() as i32 + if has_meta { s(16.0) } else { 0 } + s(14.0)
}

/// Height of a [`FlyoutBlock::TaskRow`]: wrapped text over the row controls.
#[must_use]
pub fn task_row_height_px(text: &str, dpi: f32, content_w: i32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let text_w = (content_w - s(28.0) - s(30.0)).max(1);
    let lines = wrapped_text_rows_for(text, dpi, text_w, 13.5, 0.0).max(1) as f32;
    let body = (lines * 20.0 + 14.0).max(43.0);
    (body * dpi).round() as i32
}

/// Height of a [`FlyoutBlock::PrayerGrid`]: two columns, 38 DIP rows.
#[must_use]
pub fn prayer_grid_height_px(item_count: usize, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let rows = item_count.div_ceil(2) as i32;
    rows * s(45.0)
}

/// Shared pixel metrics for [`FlyoutBlock::ScreenTimePanel`] so layout, hit
/// testing, and Direct2D painting stay pixel-locked across all DPI scales.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScreenTimeLayoutMetrics {
    pub header_top: i32,
    pub header_h: i32,
    pub hero_top: i32,
    pub hero_h: i32,
    pub divider_y: i32,
    pub day_header_top: i32,
    pub day_header_h: i32,
    pub rows_top: i32,
    pub row_h: i32,
    pub rows_h: i32,
    pub chart_top: i32,
    pub chart_h: i32,
    pub footer_top: i32,
    pub footer_h: i32,
    pub total_h: i32,
}

#[must_use]
pub(crate) fn screen_time_layout_metrics(
    panel: &ScreenTimePanelSpec,
    dpi: f32,
    content_w: i32,
) -> ScreenTimeLayoutMetrics {
    let s = |v: f32| (v * dpi).round() as i32;
    let header_top = 0;
    let header_h = s(18.0);
    let hero_top = header_top + header_h + s(6.0);
    let hero_h = s(58.0);
    let divider_y = hero_top + hero_h + s(6.0);
    let day_header_top = divider_y + s(7.0);
    let day_header_h = s(20.0);
    let rows_top = day_header_top + day_header_h + s(6.0);
    let row_h = s(35.0);
    let rows_h = row_h * 5;
    let chart_top = rows_top + rows_h + s(10.0);
    let chart_h = s(98.0);
    let footer_top = chart_top + chart_h + s(10.0);
    let footer_rows = wrapped_text_rows_for(&panel.footer, dpi, content_w, 11.0, 0.0).max(2);
    let footer_h = footer_rows * s(15.0) + s(4.0);
    let total_h = footer_top + footer_h;
    ScreenTimeLayoutMetrics {
        header_top,
        header_h,
        hero_top,
        hero_h,
        divider_y,
        day_header_top,
        day_header_h,
        rows_top,
        row_h,
        rows_h,
        chart_top,
        chart_h,
        footer_top,
        footer_h,
        total_h,
    }
}

/// Horizontal column bounds `(left, right)` for day `index` (`0..7`) in the
/// 7-day Screen Time bar chart.
#[must_use]
pub(crate) fn screen_time_day_column_x(
    index: usize,
    pad: i32,
    content_w: i32,
    dpi: f32,
) -> (i32, i32) {
    let s = |v: f32| (v * dpi).round() as i32;
    let inset = s(8.0);
    let inner_l = pad + inset;
    let inner_r = (pad + content_w - inset).max(inner_l + 7);
    let inner_w = inner_r - inner_l;
    let vis_idx = crate::direction::grid_col(crate::direction::direction(), index, 7) as i32;
    let left = inner_l + (inner_w * vis_idx) / 7;
    let right = if vis_idx == 6 {
        inner_r
    } else {
        inner_l + (inner_w * (vis_idx + 1)) / 7
    };
    (left, right)
}

/// Pinned header height + bottom gap for [`FlyoutBlock::WirelessBatteryPanel`].
pub(crate) const WB_HEADER_H_DIPS: f32 = 28.0;
pub(crate) const WB_HEADER_GAP_DIPS: f32 = 10.0;
pub(crate) const WB_HEADER_TOTAL_H_DIPS: f32 = WB_HEADER_H_DIPS + WB_HEADER_GAP_DIPS;

/// Pinned header geometry for [`FlyoutBlock::WirelessBatteryPanel`] in client pixels.
#[derive(Clone, Copy)]
pub(crate) struct WirelessHeaderRects {
    pub header_rect: RECT,
    pub bt_settings_btn: RECT,
    pub back_btn: RECT,
    pub detail_hide_btn: RECT,
    pub refresh_btn: RECT,
    pub settings_btn: RECT,
    pub title_left: i32,
    pub actions_left: i32,
}

#[must_use]
pub(crate) fn wireless_battery_header_rects(
    panel: &WirelessBatteryPanelSpec,
    pad: i32,
    content_w: i32,
    dpi: f32,
) -> WirelessHeaderRects {
    let s = |v: f32| (v * dpi).round() as i32;
    let top = (pad - s(2.0)).max(s(4.0));
    let h = s(WB_HEADER_H_DIPS);
    let bot = top + h;
    let right = pad + content_w;
    let btn = s(28.0);
    let gap = s(2.0);
    let settings_btn = rect_i32(right - btn, top, right, bot);
    let refresh_btn = rect_i32(
        settings_btn.left - gap - btn,
        top,
        settings_btn.left - gap,
        bot,
    );
    let detail_hide_btn = rect_i32(
        refresh_btn.left - gap - btn,
        top,
        refresh_btn.left - gap,
        bot,
    );
    let actions_left = match panel.view {
        WirelessFlyoutView::Grid => refresh_btn.left,
        WirelessFlyoutView::Detail(_) => detail_hide_btn.left,
    };
    let bt_settings_btn = rect_i32(pad - s(3.0), top, pad + s(21.0), bot);
    let back_w = (s(46.0)
        + (estimate_button_label_width_dips(&panel.back_label, false) * dpi).round() as i32)
        .clamp(s(100.0), (actions_left - pad - s(8.0)).max(s(100.0)));
    let back_btn = rect_i32(pad - s(4.0), top, pad - s(4.0) + back_w, bot);
    WirelessHeaderRects {
        header_rect: rect_i32(pad, top, right, bot),
        bt_settings_btn,
        back_btn,
        detail_hide_btn,
        refresh_btn,
        settings_btn,
        title_left: pad + s(23.0),
        actions_left,
    }
}

/// Detail-view geometry for [`FlyoutBlock::WirelessBatteryPanel`] relative to `body_top`.
#[derive(Clone, Copy)]
pub(crate) struct WirelessDetailRects {
    pub hero: RECT,
    pub bud_tabs: [RECT; 3],
    pub bud_count: usize,
    pub chart_card: RECT,
    pub chart_meta: RECT,
    pub chart_well: RECT,
    pub chart_plot: (f32, f32, f32, f32),
    pub chart_axis: RECT,
    pub toast: Option<(RECT, RECT)>,
    pub total_h: i32,
}

#[must_use]
pub(crate) fn wireless_battery_detail_rects(
    panel: &WirelessBatteryPanelSpec,
    body_top: i32,
    pad: i32,
    content_w: i32,
    dpi: f32,
) -> WirelessDetailRects {
    let s = |v: f32| (v * dpi).round() as i32;
    let sf = |v: f32| v * dpi;
    let right = pad + content_w;
    let mut y = body_top;

    let has_secondary = match panel.view {
        WirelessFlyoutView::Detail(idx) => panel
            .devices
            .get(idx)
            .is_some_and(|d| d.secondary_level.is_some()),
        WirelessFlyoutView::Grid => false,
    };
    let hero_h = s(if has_secondary { 118.0 } else { 98.0 });
    let hero = rect_i32(pad, y, right, y + hero_h);
    y += hero_h + s(10.0);

    let bud_count = match panel.view {
        WirelessFlyoutView::Detail(idx) => panel
            .devices
            .get(idx)
            .and_then(|d| d.earbuds.as_ref())
            .map_or(0, |parts| parts.len().min(3)),
        WirelessFlyoutView::Grid => 0,
    };
    let mut bud_tabs = [rect_i32(0, 0, 0, 0); 3];
    if bud_count > 0 {
        let gap = s(6.0);
        let tab_h = s(46.0);
        let cols = bud_count as i32;
        let tab_w = ((content_w - gap * (cols - 1)) / cols).max(1);
        for (i, slot) in bud_tabs.iter_mut().take(bud_count).enumerate() {
            let l = pad + i as i32 * (tab_w + gap);
            let r = if i + 1 == bud_count { right } else { l + tab_w };
            *slot = rect_i32(l, y, r, y + tab_h);
        }
        y += tab_h + s(10.0);
    }

    let chart_card_h = s(178.0);
    let chart_card = rect_i32(pad, y, right, y + chart_card_h);
    let card_pad_x = s(10.0);
    let meta_top = y + s(9.0);
    let chart_meta = rect_i32(
        pad + card_pad_x,
        meta_top,
        right - card_pad_x,
        meta_top + s(18.0),
    );
    let well_top = chart_meta.bottom + s(6.0);
    let well_bot = chart_card.bottom - s(8.0);
    let chart_well = rect_i32(pad + card_pad_x, well_top, right - card_pad_x, well_bot);
    let axis_h = s(16.0);
    let chart_axis = rect_i32(
        chart_well.left + s(6.0),
        chart_well.bottom - s(5.0) - axis_h,
        chart_well.right - s(6.0),
        chart_well.bottom - s(4.0),
    );
    let plot_l = chart_well.left as f32 + sf(30.0);
    let plot_r = (chart_well.right as f32 - sf(12.0)).max(plot_l + sf(40.0));
    let plot_t = chart_well.top as f32 + sf(14.0);
    let plot_b = (chart_axis.top as f32 - sf(6.0)).max(plot_t + sf(40.0));
    y += chart_card_h;

    let toast = if panel.toast.is_some() {
        let t_top = y + s(9.0);
        let t_h = s(34.0);
        let t_rect = rect_i32(pad, t_top, right, t_top + t_h);
        let undo_w = s(76.0).min(content_w / 3);
        let undo_rect = rect_i32(
            t_rect.right - s(6.0) - undo_w,
            t_top + s(4.0),
            t_rect.right - s(6.0),
            t_rect.bottom - s(4.0),
        );
        y = t_rect.bottom;
        Some((t_rect, undo_rect))
    } else {
        None
    };

    WirelessDetailRects {
        hero,
        bud_tabs,
        bud_count,
        chart_card,
        chart_meta,
        chart_well,
        chart_plot: (plot_l, plot_t, plot_r, plot_b),
        chart_axis,
        toast,
        total_h: (y - body_top).max(s(64.0)),
    }
}

/// Grid card rect and nested hide-button rect for device `idx` in `Grid` view.
#[derive(Clone, Copy)]
pub(crate) struct WirelessCardLayout {
    pub card: RECT,
    pub hide_btn: RECT,
    pub is_feature: bool,
    pub is_span: bool,
}

#[must_use]
#[allow(clippy::type_complexity)]
pub(crate) fn wireless_battery_grid_layout(
    panel: &WirelessBatteryPanelSpec,
    body_top: i32,
    pad: i32,
    content_w: i32,
    dpi: f32,
) -> (
    Vec<WirelessCardLayout>,
    Option<(RECT, RECT)>,
    Option<(RECT, RECT)>,
    i32,
) {
    let s = |v: f32| (v * dpi).round() as i32;
    let right = pad + content_w;
    let count = panel.devices.len().min(32);

    if count == 0 {
        let empty_h = s(142.0);
        let btn_h = s(30.0);
        let btn_top = body_top + s(92.0);
        let primary_w = (s(34.0)
            + (estimate_button_label_width_dips(&panel.empty_action_label, true) * dpi).round()
                as i32)
            .clamp(s(88.0), s(148.0));
        let bt_w = (s(24.0)
            + (estimate_button_label_width_dips(&panel.empty_bt_settings_label, false) * dpi)
                .round() as i32)
            .clamp(s(96.0), s(162.0));
        let gap = s(8.0);
        let total_btn_w = primary_w + gap + bt_w;
        let (primary_rc, bt_rc) = if total_btn_w <= content_w {
            let start_x = pad + (content_w - total_btn_w) / 2;
            (
                rect_i32(start_x, btn_top, start_x + primary_w, btn_top + btn_h),
                rect_i32(
                    start_x + primary_w + gap,
                    btn_top,
                    start_x + total_btn_w,
                    btn_top + btn_h,
                ),
            )
        } else {
            let start_x = pad + (content_w - primary_w) / 2;
            (
                rect_i32(start_x, btn_top, start_x + primary_w, btn_top + btn_h),
                rect_i32(
                    start_x,
                    btn_top + btn_h + s(6.0),
                    start_x + primary_w,
                    btn_top + btn_h * 2 + s(6.0),
                ),
            )
        };
        let mut y = body_top + empty_h.max(bt_rc.bottom - body_top + s(12.0));
        let toast = layout_wb_toast(panel, pad, right, &mut y, dpi);
        return (Vec::new(), Some((primary_rc, bt_rc)), toast, y - body_top);
    }

    let gap = s(8.0);
    let col_w = ((content_w - gap) / 2).max(s(80.0));
    let single = count == 1;
    let mut cards = Vec::with_capacity(count);
    let mut y = body_top;

    let make_hide = |card: RECT| {
        let hw = s(20.0);
        let hh = s(18.0);
        rect_i32(
            card.right - s(8.0) - hw,
            card.bottom - s(7.0) - hh,
            card.right - s(8.0),
            card.bottom - s(7.0),
        )
    };

    if single {
        let is_buds = panel.devices[0].earbuds.is_some()
            && !matches!(
                panel.devices[0].state,
                crate::chip_spec::WirelessChipState::Disconnected
                    | crate::chip_spec::WirelessChipState::Sleeping
            );
        let h = if is_buds { s(84.0) } else { s(92.0) };
        let card = rect_i32(pad, y, right, y + h);
        cards.push(WirelessCardLayout {
            card,
            hide_btn: make_hide(card),
            is_feature: !is_buds,
            is_span: true,
        });
        y += h;
    } else {
        let pair_h = s(100.0);
        let span_h = s(74.0);
        let mut idx = 0;
        while idx < count {
            if idx > 0 {
                y += gap;
            }
            if idx + 1 == count {
                // Odd trailing card spans both columns.
                let card = rect_i32(pad, y, right, y + span_h);
                cards.push(WirelessCardLayout {
                    card,
                    hide_btn: make_hide(card),
                    is_feature: false,
                    is_span: true,
                });
                y += span_h;
                idx += 1;
            } else {
                let left_card = rect_i32(pad, y, pad + col_w, y + pair_h);
                let right_card = rect_i32(pad + col_w + gap, y, right, y + pair_h);
                cards.push(WirelessCardLayout {
                    card: left_card,
                    hide_btn: make_hide(left_card),
                    is_feature: false,
                    is_span: false,
                });
                cards.push(WirelessCardLayout {
                    card: right_card,
                    hide_btn: make_hide(right_card),
                    is_feature: false,
                    is_span: false,
                });
                y += pair_h;
                idx += 2;
            }
        }
    }

    if count > 6 {
        y += s(14.0);
    }

    let toast = layout_wb_toast(panel, pad, right, &mut y, dpi);
    (cards, None, toast, (y - body_top).max(s(48.0)))
}

fn layout_wb_toast(
    panel: &WirelessBatteryPanelSpec,
    pad: i32,
    right: i32,
    y: &mut i32,
    dpi: f32,
) -> Option<(RECT, RECT)> {
    panel.toast.as_ref()?;
    let s = |v: f32| (v * dpi).round() as i32;
    let t_top = *y + s(9.0);
    let t_h = s(34.0);
    let t_rect = rect_i32(pad, t_top, right, t_top + t_h);
    let undo_w = s(76.0).min((right - pad) / 3);
    let undo_rect = rect_i32(
        t_rect.right - s(6.0) - undo_w,
        t_top + s(4.0),
        t_rect.right - s(6.0),
        t_rect.bottom - s(4.0),
    );
    *y = t_rect.bottom;
    Some((t_rect, undo_rect))
}

/// Height (physical px) of the scrollable body of [`FlyoutBlock::WirelessBatteryPanel`].
#[must_use]
pub(crate) fn wireless_battery_panel_height_px(
    panel: &WirelessBatteryPanelSpec,
    dpi: f32,
    content_w: i32,
) -> i32 {
    match panel.view {
        WirelessFlyoutView::Grid => wireless_battery_grid_layout(panel, 0, 0, content_w, dpi).3,
        WirelessFlyoutView::Detail(_) => {
            wireless_battery_detail_rects(panel, 0, 0, content_w, dpi).total_h
        }
    }
}

/// Maps a client-space pointer point to the nearest 24-hour chart bucket (`0..=48`)
/// when inside the active Detail view's chart well.
#[must_use]
pub(crate) fn wireless_battery_chart_index_at(
    spec: &FlyoutSpec,
    width_px: i32,
    dpi: f32,
    scroll_y: i32,
    pt: (f32, f32),
) -> Option<u8> {
    let FlyoutBlock::WirelessBatteryPanel(panel) = spec.blocks.first()? else {
        return None;
    };
    if !matches!(panel.view, WirelessFlyoutView::Detail(_)) {
        return None;
    }
    let s = |v: f32| (v * dpi).round() as i32;
    let pad = s(flyout_pad_dips(spec));
    let content_w = (width_px - pad - pad).max(s(120.0));
    let content_top = flyout_content_top(spec, dpi);
    let rects = wireless_battery_detail_rects(panel, content_top - scroll_y, pad, content_w, dpi);
    let (px, py) = pt;
    if px < rects.chart_well.left as f32
        || px > rects.chart_well.right as f32
        || py < rects.chart_well.top as f32
        || py > rects.chart_well.bottom as f32
    {
        return None;
    }
    let (plot_l, _, plot_r, _) = rects.chart_plot;
    let ratio = ((px - plot_l) / (plot_r - plot_l).max(1.0)).clamp(0.0, 1.0);
    Some((ratio * 48.0).round().clamp(0.0, 48.0) as u8)
}

#[must_use]
pub fn block_height_px_for_width(block: &FlyoutBlock, dpi: f32, content_w: i32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    match block {
        FlyoutBlock::Gallery { item, gap } => {
            super::gallery::item_height_px(item, dpi, content_w) + s(*gap)
        }
        FlyoutBlock::Hero { caption, large, .. } => {
            let val_h = if *large { s(46.0) } else { s(34.0) };
            val_h + if caption.is_some() { s(22.0) } else { s(6.0) }
        }
        FlyoutBlock::HeroHeader { .. } => s(52.0),
        FlyoutBlock::CalendarGrid {
            year, month, view, ..
        } => calendar_grid_height_px(*year, *month, *view, dpi),
        FlyoutBlock::AudioSliderSection { compact, .. } => {
            audio_slider_section_height_px(*compact, dpi)
        }
        FlyoutBlock::BrightnessSlider { supported, .. } => {
            brightness_slider_height_px(*supported, dpi)
        }
        FlyoutBlock::AppTileGrid(tiles) => app_tile_grid_metrics_px(tiles.len(), content_w, dpi).4,
        FlyoutBlock::TrayIconGrid(cells) => {
            tray_grid_metrics_px(cells.len(), content_w, dpi).height
        }
        FlyoutBlock::MetricTiles(tiles) => {
            let cols = metric_tile_columns(tiles.len(), dpi, content_w);
            let rows = tiles.len().div_ceil(cols) as i32;
            rows * s(48.0) + (rows - 1).max(0) * s(8.0) + s(6.0)
        }
        FlyoutBlock::MetricColumns(_) => s(72.0),
        FlyoutBlock::IconMetricTiles(tiles) => {
            let rows = tiles.len().div_ceil(2) as i32;
            rows * s(50.0) + (rows - 1).max(0) * s(8.0) + s(6.0)
        }
        FlyoutBlock::SparkCardGrid(cards) => {
            let rows = cards.len().div_ceil(2) as i32;
            rows * s(98.0) + (rows - 1).max(0) * s(8.0) + s(6.0)
        }
        FlyoutBlock::HeatmapGrid { rows, cols, .. } => {
            heatmap_grid_metrics_px(*rows, *cols, content_w, dpi).3
        }
        FlyoutBlock::BadgeRow { .. } => s(38.0) + s(4.0),
        FlyoutBlock::CheckRow { text, .. } => check_row_height_px(text, dpi, content_w) + s(4.0),
        FlyoutBlock::StatusHeader { .. } => s(28.0) + s(6.0),
        FlyoutBlock::ToggleGrid(tiles) => {
            let (cols, _) = toggle_grid_layout(content_w, s(8.0), s(80.0));
            let rows = tiles.len().div_ceil(cols) as i32;
            rows * s(52.0) + (rows - 1).max(0) * s(8.0) + s(6.0)
        }
        FlyoutBlock::IconToggleGrid(tiles) => {
            let (cols, _) = toggle_grid_layout(content_w, s(8.0), s(80.0));
            let rows = tiles.len().div_ceil(cols) as i32;
            rows * s(56.0) + (rows - 1).max(0) * s(8.0) + s(6.0)
        }
        FlyoutBlock::GlyphStatRow { .. } => s(30.0),
        FlyoutBlock::ProcessTable { rows, .. } => {
            s(PROCESS_TABLE_HEADER_HEIGHT_DIPS)
                + s(PROCESS_TABLE_ROW_HEIGHT_DIPS) * process_table_visible_rows(rows.len())
                - if rows.is_empty() { 0 } else { s(9.0) }
        }
        FlyoutBlock::GlyphActionRow { subtitle, .. } => {
            (if subtitle.is_some() { s(44.0) } else { s(38.0) }) + s(5.0)
        }
        FlyoutBlock::WifiNetworkRow {
            detail, connected, ..
        } => s(if *connected {
            69.0
        } else if detail.is_some() {
            65.0
        } else {
            44.0
        }),
        FlyoutBlock::BluetoothPeerRow { device_type, .. } => {
            s(if device_type.is_some() { 65.0 } else { 44.0 })
        }
        FlyoutBlock::QuickSettingsGrid(tiles) => {
            quick_settings_grid_metrics_px(tiles, content_w, dpi).1
        }
        FlyoutBlock::InlineSlider { .. } => s(24.0) + s(INLINE_SLIDER_HEIGHT_DIPS) + s(4.0),
        FlyoutBlock::RadioHeader { .. } => s(52.0),
        FlyoutBlock::EmptyState { detail, .. } => {
            if detail.is_some() {
                s(98.0)
            } else {
                s(84.0)
            }
        }
        FlyoutBlock::ClipboardItemRow { .. } => s(42.0),
        FlyoutBlock::StatRow { .. } => s(24.0),
        FlyoutBlock::ProgressBar {
            label, value_text, ..
        } => {
            if label.is_empty() && value_text.is_empty() {
                s(16.0)
            } else {
                s(34.0)
            }
        }
        FlyoutBlock::MiniProgressBar { .. } => s(18.0),
        FlyoutBlock::ActionRow { subtitle, .. } => {
            (if subtitle.is_some() { s(42.0) } else { s(34.0) }) + s(4.0)
        }
        FlyoutBlock::QuoteRow { .. } => s(QUOTE_ROW_HEIGHT_DIPS),
        FlyoutBlock::ButtonBar(buttons) => s(button_bar_height_dips(buttons)) + s(6.0),
        FlyoutBlock::FullWidthButton { .. } => s(38.0),
        FlyoutBlock::TransportBar(_) => s(TRANSPORT_BAR_HEIGHT_DIPS),
        FlyoutBlock::SeekSlider { .. } => s(44.0),
        FlyoutBlock::TextInput { label, .. } => {
            if label.starts_with('\u{E721}') {
                s(50.0)
            } else {
                s(56.0)
            }
        }
        FlyoutBlock::TextArea { value, .. } => text_area_height_px(value, dpi, content_w),
        FlyoutBlock::DropZone { .. } => s(122.0),
        FlyoutBlock::FileReferenceRow { .. } => s(52.0),
        FlyoutBlock::Chart { series, .. } => chart_height_px(series.len(), dpi),
        FlyoutBlock::HistoryChart { .. } | FlyoutBlock::CandlestickChart { .. } => s(80.0),
        FlyoutBlock::Image { size_dips, .. } => s(image_size_dips(*size_dips)) + s(8.0),
        FlyoutBlock::ImageStrip(items) => image_strip_height_px(items.len(), dpi),
        FlyoutBlock::ClipboardPreview(icon) => {
            let height = content_w as f32 * icon.height as f32 / icon.width.max(1) as f32;
            height.round().clamp(1.0, 380.0 * dpi) as i32
        }
        FlyoutBlock::IconBar { buttons, columns } => {
            if buttons.is_empty() {
                0
            } else {
                let cols = i32::from((*columns).clamp(1, 4));
                let rows = buttons.len().div_ceil(cols as usize) as i32;
                rows * s(56.0) + (rows - 1).max(0) * s(6.0) + s(6.0)
            }
        }
        FlyoutBlock::PanelHeader {
            subtitle,
            action_id,
            ..
        } => s(if subtitle.is_some() {
            48.0
        } else if action_id.is_some() {
            50.0
        } else {
            39.0
        }),
        FlyoutBlock::MetricTabs(_) => s(82.0),
        FlyoutBlock::InteractiveAreaPlot { .. } => s(156.0),
        FlyoutBlock::TrafficSplit { left, right } => {
            let plot = if left.has_graph() || right.has_graph() {
                56.0
            } else {
                0.0
            };
            let totals = if left.total.is_empty() && right.total.is_empty() {
                0.0
            } else {
                24.0
            };
            s(49.0 + plot + totals)
        }
        FlyoutBlock::DriveCapacity { media_type, .. } => {
            s(if media_type.is_some() { 104.0 } else { 86.0 })
        }
        FlyoutBlock::CleanupCheckbox { .. } => s(38.0),
        FlyoutBlock::DriveSelectorRow { .. } => s(46.0),
        FlyoutBlock::SectionHeading(text) => {
            let rows = wrapped_text_rows_for(text, dpi, content_w, 13.5, 0.0).max(1);
            if rows == 1 {
                s(24.0)
            } else {
                rows * s(18.0) + s(6.0)
            }
        }
        FlyoutBlock::Separator => s(14.0),
        FlyoutBlock::Spacer(height) => s(*height),
        FlyoutBlock::Note(text) => note_height_px(text, dpi, content_w),
        FlyoutBlock::Paragraph(text) => paragraph_height_px(text, dpi, content_w),
        FlyoutBlock::BlankRows(rows) => s(30.0) * *rows as i32,
        FlyoutBlock::StateBanner { detail, .. } => state_banner_height_px(detail.is_some(), dpi),
        FlyoutBlock::HourlyStrip(items) => hourly_strip_height_px(items, dpi),
        FlyoutBlock::GalleryHeader { .. } => s(32.0),
        FlyoutBlock::WeatherSummary { .. } => s(187.0),
        FlyoutBlock::WeatherForecastRow { .. } => s(46.0),
        FlyoutBlock::DailyRangeRow { .. } => s(32.0),
        FlyoutBlock::BarChart { label, .. } => bar_chart_height_px(!label.is_empty(), dpi),
        FlyoutBlock::ShareBarRow { .. } => s(30.0) + s(4.0),
        FlyoutBlock::Callout { body, .. } => callout_height_px(body, dpi, content_w),
        FlyoutBlock::DisclosureRow { body, expanded, .. } => {
            disclosure_row_height_px(body.as_deref(), *expanded, dpi, content_w)
        }
        // ---- Redesign surface blocks ----
        FlyoutBlock::HeaderBar { action_id, .. } => header_bar_height_px(action_id.is_some(), dpi),
        FlyoutBlock::EditableTitle { .. } => s(36.0),
        FlyoutBlock::ClockHero { .. } => s(62.0) + s(16.0),
        FlyoutBlock::StopwatchHero { .. } => s(78.0) + s(16.0),
        FlyoutBlock::PomodoroHero { .. } => s(56.0) + s(9.0) + s(18.0) + s(16.0),
        FlyoutBlock::NotePaperEditor { value, .. } => {
            note_paper_editor_height_px(value, dpi, content_w)
        }
        FlyoutBlock::SegmentedTabs { .. } => s(40.0) + s(16.0),
        FlyoutBlock::RadialCountdown { status, .. } => {
            s(174.0) + if status.is_some() { s(26.0) } else { 0 } + s(16.0)
        }
        FlyoutBlock::StageProgress { .. } => s(6.0) + s(16.0),
        FlyoutBlock::InlineNumberInput { .. } => s(36.0) + s(16.0),
        FlyoutBlock::LapTable { rows, summary, .. } => {
            lap_table_height_px(rows.len(), summary.is_some(), dpi)
        }
        FlyoutBlock::DayEntryRow { text, meta, .. } => {
            day_entry_row_height_px(text, meta.is_some(), dpi, content_w)
        }
        FlyoutBlock::InlineAddRow { .. } => s(38.0) + s(19.0),
        FlyoutBlock::NoteListRow { .. } => s(44.0),
        FlyoutBlock::TaskRow { text, .. } => task_row_height_px(text, dpi, content_w),
        FlyoutBlock::DisclosureHeader { .. } => s(36.0) + s(4.0),
        FlyoutBlock::PrayerHero { .. } => s(66.0) + s(10.0),
        FlyoutBlock::PrayerGrid { items, .. } => prayer_grid_height_px(items.len(), dpi),
        FlyoutBlock::PeriodVisual(visual) => period_visual_height_px(visual, dpi, content_w),
        FlyoutBlock::PeriodFooter { .. } => s(54.0),
        FlyoutBlock::ScreenTimePanel(panel) => {
            screen_time_layout_metrics(panel, dpi, content_w).total_h
        }
        FlyoutBlock::PowerModePanel(panel) => power_mode_panel_height_px(panel, content_w, dpi),
        FlyoutBlock::WirelessBatteryPanel(panel) => {
            wireless_battery_panel_height_px(panel, dpi, content_w)
        }
    }
}

pub(crate) fn state_banner_height_px(has_detail: bool, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    (if has_detail { s(54.0) } else { s(42.0) }) + s(6.0)
}

pub(crate) fn state_banner_action_rect(
    pad: i32,
    content_w: i32,
    top: i32,
    box_h: i32,
    dpi: f32,
) -> RECT {
    let s = |v: f32| (v * dpi).round() as i32;
    let btn_w = s(86.0).min((content_w / 3).max(s(60.0)));
    let btn_h = s(26.0);
    let right = pad + content_w - s(8.0);
    let left = (right - btn_w).max(pad + s(40.0));
    let btn_top = top + ((box_h - btn_h) / 2).max(0);
    rect_i32(left, btn_top, right, btn_top + btn_h)
}

pub(crate) fn hourly_strip_height_px(items: &[HourlyForecastItem], dpi: f32) -> i32 {
    if items.is_empty() {
        return 0;
    }
    let s = |v: f32| (v * dpi).round() as i32;
    let has_precip = items
        .iter()
        .take(6)
        .any(|item| item.precip_pct.is_some_and(|pct| pct > 0));
    (if has_precip { s(88.0) } else { s(74.0) }) + s(6.0)
}

pub(crate) fn bar_chart_height_px(has_label: bool, dpi: f32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    (if has_label { s(18.0) } else { 0 }) + s(88.0) + s(20.0) + s(6.0)
}

pub(crate) fn callout_height_px(body: &str, dpi: f32, content_w: i32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let body_w = (content_w - s(14.0)).max(s(80.0));
    let body_h = if body.is_empty() {
        0
    } else {
        paragraph_height_px(body, dpi, body_w)
    };
    s(20.0) + body_h + s(8.0)
}

pub(crate) fn disclosure_row_header_height_px(dpi: f32) -> i32 {
    (46.0 * dpi).round() as i32
}

pub(crate) fn disclosure_row_height_px(
    body: Option<&str>,
    expanded: bool,
    dpi: f32,
    content_w: i32,
) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    let header_h = disclosure_row_header_height_px(dpi);
    let body_h = if expanded {
        body.filter(|text| !text.trim().is_empty())
            .map_or(0, |text| {
                let inner_w = (content_w - s(16.0)).max(s(80.0));
                paragraph_height_px(text, dpi, inner_w) + s(8.0)
            })
    } else {
        0
    };
    header_h + body_h + s(4.0)
}

pub(crate) fn text_area_height_px(text: &str, dpi: f32, content_w: i32) -> i32 {
    let s = |value: f32| (value * dpi).round() as i32;
    // Account for TextArea's 18 DIP horizontal inner padding and 12 DIP body font.
    let rows = wrapped_text_rows_for(text, dpi, content_w, 12.0, 18.0).max(4);
    s(18.0) + s(8.0) + rows * s(16.0) + s(12.0)
}

pub(crate) fn paragraph_height_px(text: &str, dpi: f32, content_w: i32) -> i32 {
    let s = |value: f32| (value * dpi).round() as i32;
    let rows = wrapped_text_rows_for(text, dpi, content_w, 11.5, 0.0).max(1);
    rows * s(17.0) + s(4.0)
}

pub(super) fn wrapped_text_rows_for(
    text: &str,
    dpi: f32,
    content_w: i32,
    font_dips: f32,
    horizontal_pad_dips: f32,
) -> i32 {
    let width_dips = ((content_w as f32 / dpi.max(0.5)) - horizontal_pad_dips).max(40.0);
    let units_per_row = (width_dips / (font_dips * 0.56)).max(6.0);
    text.split('\n')
        .map(|line| {
            let units: f32 = line
                .chars()
                .map(|character| {
                    if is_wide_character(character) {
                        2.0
                    } else {
                        1.0
                    }
                })
                .sum();
            (units / units_per_row).ceil().max(1.0) as i32
        })
        .sum::<i32>()
        .max(1)
}

fn is_wide_character(character: char) -> bool {
    matches!(
        character as u32,
        0x1100..=0x11FF
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
    )
}

/// Text size of a `CheckRow`.
pub const CHECK_TEXT_DIPS: f32 = 12.5;
/// Line height of a `CheckRow`.
pub const CHECK_LINE_DIPS: f32 = CHECK_TEXT_DIPS * 1.38;
/// Room left of a `CheckRow`'s text for its drag handle.
pub(crate) const CHECK_HANDLE_DIPS: f32 = 30.0;

/// Width of a `CheckRow`'s text column: the row minus the drag handle on the
/// left and the delete button and tick box on the right.
#[must_use]
pub fn check_row_text_width_px(content_w: i32, dpi: f32) -> i32 {
    let reserved = CHECK_HANDLE_DIPS + CHECK_DELETE_HIT_DIPS + CHECK_BOX_HIT_DIPS;
    (content_w - (reserved * dpi).round() as i32).max(1)
}

/// Wrapped line count for a `CheckRow`'s text column.
#[must_use]
pub fn check_row_wrapped_lines(text: &str, dpi: f32, content_w: i32) -> i32 {
    let text_w = check_row_text_width_px(content_w, dpi);
    wrapped_text_rows_for(text, dpi, text_w, CHECK_TEXT_DIPS, 0.0).max(1)
}

/// Height of a `CheckRow`: 38 DIPs for one line, growing with each wrapped line
/// so the whole item stays readable.
#[must_use]
pub fn check_row_height_px(text: &str, dpi: f32, content_w: i32) -> i32 {
    let lines = check_row_wrapped_lines(text, dpi, content_w);
    let dips = (lines as f32 * CHECK_LINE_DIPS + 18.0).max(38.0);
    (dips * dpi).round() as i32
}

/// Returns `true` when a block spanning `[block_top, block_bottom)` overlaps the
/// visible scroll clip `[clip_top, clip_bottom)`. Offscreen rows are skipped during paint.
#[must_use]
pub fn block_intersects_viewport(
    block_top: i32,
    block_bottom: i32,
    clip_top: i32,
    clip_bottom: i32,
) -> bool {
    block_bottom > clip_top && block_top < clip_bottom
}

/// Computes the layout height and content-space hit targets for `spec`.
pub fn layout_flyout(spec: &FlyoutSpec, width_px: i32, dpi: f32) -> (i32, i32, Vec<HitTarget>) {
    let s = |v: f32| (v * dpi).round() as i32;
    let pad = s(flyout_pad_dips(spec));
    let content_right_pad = pad;
    let content_top_px = flyout_content_top(spec, dpi);
    let mut y = content_top_px;
    let mut targets = Vec::new();
    let content_w = (width_px - pad - content_right_pad).max(s(120.0));

    for block in &spec.blocks {
        match block {
            FlyoutBlock::Hero { caption, large, .. } => {
                let val_h = if *large { s(46.0) } else { s(34.0) };
                y += val_h + if caption.is_some() { s(22.0) } else { s(6.0) };
            }
            FlyoutBlock::HeroHeader { .. } => {
                y += s(52.0);
            }
            FlyoutBlock::CalendarGrid {
                weeks,
                view,
                prev_month_id,
                title_id,
                next_month_id,
                day_id_base,
                ..
            } => {
                let nav_h = s(34.0);
                let btn_w = s(34.0);
                let left = pad;
                let right = pad + content_w;
                for (id, bl, br) in [
                    (*prev_month_id, left, left + btn_w),
                    (*title_id, left + btn_w + s(4.0), right - btn_w - s(4.0)),
                    (*next_month_id, right - btn_w, right),
                ] {
                    targets.push(HitTarget::click(id, rect_i32(bl, y, br, y + nav_h)));
                }
                y += nav_h + s(16.0);
                match view {
                    CalendarView::Days => {
                        y += s(32.0);
                        let grid =
                            calendar::DayGrid::new(*weeks, *day_id_base, pad, y, content_w, dpi);
                        targets.extend((0..calendar::DAYS).filter_map(|cell| grid.target(cell, 0)));
                        y = grid.bounds.bottom - s(4.0) + s(10.0);
                    }
                    CalendarView::Months | CalendarView::Years => {
                        let total_h = s(32.0) + 5 * s(40.0) - s(4.0);
                        let tile_w = content_w / 4;
                        let tile_h = total_h / 3;
                        for idx in 0..12i32 {
                            let cx = pad + (idx % 4) * tile_w;
                            let cy = y + (idx / 4) * tile_h;
                            targets.push(HitTarget::click(
                                day_id_base + idx as u32,
                                rect_i32(
                                    cx + s(4.0),
                                    cy + s(4.0),
                                    cx + tile_w - s(4.0),
                                    cy + tile_h - s(4.0),
                                ),
                            ));
                        }
                        y += total_h + s(14.0);
                    }
                }
            }
            FlyoutBlock::AudioSliderSection {
                mute_id,
                slider_id,
                compact,
                ..
            } => {
                if *compact {
                    let (mute_l, mute_r) = audio_compact_mute_bounds(pad, content_w, dpi);
                    let mute_h = s(24.0);
                    let mute_top = y + (s(AUDIO_COMPACT_ROW_DIPS) - mute_h) / 2;
                    targets.push(HitTarget::click(
                        *mute_id,
                        rect_i32(mute_l, mute_top, mute_r, mute_top + mute_h),
                    ));
                    let (slider_l, slider_r) = audio_compact_slider_bounds(pad, content_w, dpi);
                    targets.push(HitTarget::slider(
                        *slider_id,
                        rect_i32(slider_l, y, slider_r, y + s(AUDIO_COMPACT_ROW_DIPS)),
                        false,
                    ));
                    y += audio_slider_section_height_px(true, dpi);
                } else {
                    if audio_slider_has_picker(*mute_id) {
                        let head_top = y + s(AUDIO_DEVICE_HEAD_TOP_DIPS);
                        let head_h = s(AUDIO_DEVICE_HEAD_H_DIPS);
                        targets.push(HitTarget::click(
                            if *mute_id == 1 { 6 } else { 7 },
                            rect_i32(pad, head_top, pad + content_w, head_top + head_h),
                        ));
                    }
                    let row_top = y + s(AUDIO_DEVICE_ROW_TOP_DIPS);
                    let row_h = s(AUDIO_DEVICE_SLIDER_DIPS);
                    let mute_sz = s(AUDIO_DEVICE_MUTE_DIPS);
                    let mute_top = row_top + (row_h - mute_sz) / 2;
                    targets.push(HitTarget::click(
                        *mute_id,
                        rect_i32(pad, mute_top, pad + mute_sz, mute_top + mute_sz),
                    ));
                    let (slider_l, slider_r) = audio_device_slider_bounds(pad, content_w, dpi);
                    targets.push(HitTarget::slider(
                        *slider_id,
                        rect_i32(slider_l, row_top, slider_r, row_top + row_h),
                        false,
                    ));
                    y += audio_slider_section_height_px(false, dpi);
                }
            }
            FlyoutBlock::BrightnessSlider {
                slider_id,
                supported,
                ..
            } => {
                if *supported {
                    let row_top = y + s(28.0);
                    let (slider_l, slider_r) = control_slider_bounds(pad, content_w, dpi);
                    targets.push(HitTarget::slider(
                        *slider_id,
                        rect_i32(
                            slider_l,
                            row_top,
                            slider_r,
                            row_top + s(BRIGHTNESS_SLIDER_HEIGHT_DIPS),
                        ),
                        false,
                    ));
                }
                y += brightness_slider_height_px(*supported, dpi);
            }
            FlyoutBlock::AppTileGrid(tiles) => {
                let (cols, tile_w, tile_h, gap, total_h) =
                    app_tile_grid_metrics_px(tiles.len(), content_w, dpi);
                for (i, tile) in tiles.iter().enumerate() {
                    let left = pad + (i % cols) as i32 * (tile_w + gap);
                    let top = y + (i / cols) as i32 * (tile_h + gap);
                    targets.push(HitTarget::reorderable(
                        tile.id,
                        APP_TILE_GRID_GROUP,
                        rect_i32(left, top, left + tile_w, top + tile_h),
                    ));
                }
                y += total_h;
            }
            FlyoutBlock::TrayIconGrid(cells) => {
                let grid = tray_grid_metrics_px(cells.len(), content_w, dpi);
                for (index, cell) in cells.iter().enumerate() {
                    targets.push(HitTarget::click(cell.id, grid.cell_rect(index, pad, y)));
                }
                y += grid.height;
            }
            FlyoutBlock::MetricTiles(_) => {
                y += block_height_px_for_width(block, dpi, content_w);
            }
            FlyoutBlock::MetricColumns(_) => y += s(72.0),
            FlyoutBlock::IconMetricTiles(tiles) => {
                let rows = tiles.len().div_ceil(2) as i32;
                let tile_h = s(50.0);
                let gap = s(8.0);
                y += rows * tile_h + (rows - 1).max(0) * gap + s(6.0);
            }
            FlyoutBlock::SparkCardGrid(cards) => {
                let rows = cards.len().div_ceil(2) as i32;
                let card_h = s(98.0);
                let gap = s(8.0);
                y += rows * card_h + (rows - 1).max(0) * gap + s(6.0);
            }
            FlyoutBlock::HeatmapGrid { rows, cols, .. } => {
                y += heatmap_grid_metrics_px(*rows, *cols, content_w, dpi).3;
            }
            FlyoutBlock::BadgeRow { id, .. } => {
                let h = s(38.0);
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + h),
                ));
                y += h + s(4.0);
            }
            FlyoutBlock::CheckRow {
                id,
                check_id,
                delete_id,
                group,
                text,
                ..
            } => {
                let h = check_row_height_px(text, dpi, content_w);
                // The tick box and delete button come first so they win the hit
                // test over the row.
                let right = pad + content_w;
                let box_l = right - s(CHECK_BOX_HIT_DIPS);
                let delete_l = box_l - s(CHECK_DELETE_HIT_DIPS);
                let dir = crate::direction::direction();
                let (cl, cr) = crate::direction::mirror_span_i32(dir, pad, right, box_l, right);
                let (dl, dr) = crate::direction::mirror_span_i32(dir, pad, right, delete_l, box_l);
                let (rl, rr) = crate::direction::mirror_span_i32(dir, pad, right, pad, delete_l);
                targets.push(HitTarget::click(*check_id, rect_i32(cl, y, cr, y + h)));
                targets.push(HitTarget::click(*delete_id, rect_i32(dl, y, dr, y + h)));
                targets.push(HitTarget::reorderable(
                    *id,
                    *group,
                    rect_i32(rl, y, rr, y + h),
                ));
                y += h + s(4.0);
            }
            FlyoutBlock::StatusHeader { action_id, .. } => {
                let h = s(28.0);
                if let Some(id) = *action_id {
                    let bw = s(64.0);
                    targets.push(HitTarget::click(
                        id,
                        rect_i32(pad + content_w - bw, y, pad + content_w, y + h),
                    ));
                }
                y += h + s(6.0);
            }
            FlyoutBlock::ToggleGrid(tiles) => {
                let tile_h = s(52.0);
                let gap = s(8.0);
                let (cols, tw) = toggle_grid_layout(content_w, gap, s(80.0));
                let rows = tiles.len().div_ceil(cols) as i32;
                for (i, (id, _, _, _)) in tiles.iter().enumerate() {
                    let left = pad + (i % cols) as i32 * (tw + gap);
                    let top = y + (i / cols) as i32 * (tile_h + gap);
                    targets.push(HitTarget::click(
                        *id,
                        rect_i32(left, top, left + tw, top + tile_h),
                    ));
                }
                y += rows * tile_h + (rows - 1).max(0) * gap + s(6.0);
            }
            FlyoutBlock::IconToggleGrid(tiles) => {
                let tile_h = s(56.0);
                let gap = s(8.0);
                let (cols, tw) = toggle_grid_layout(content_w, gap, s(80.0));
                let rows = tiles.len().div_ceil(cols) as i32;
                for (i, (id, _, _, _, _)) in tiles.iter().enumerate() {
                    let left = pad + (i % cols) as i32 * (tw + gap);
                    let top = y + (i / cols) as i32 * (tile_h + gap);
                    targets.push(HitTarget::click(
                        *id,
                        rect_i32(left, top, left + tw, top + tile_h),
                    ));
                }
                y += rows * tile_h + (rows - 1).max(0) * gap + s(6.0);
            }
            FlyoutBlock::GlyphStatRow { .. } => y += s(30.0),
            FlyoutBlock::ProcessTable {
                name_header_id,
                cpu_header_id,
                gpu_header_id,
                memory_header_id,
                gpu_header,
                rows,
                ..
            } => {
                let header_h = s(PROCESS_TABLE_HEADER_HEIGHT_DIPS);
                let cpu_w = s(PROCESS_TABLE_CPU_WIDTH_DIPS);
                let gpu_w = if gpu_header.is_some() {
                    s(PROCESS_TABLE_GPU_WIDTH_DIPS)
                } else {
                    0
                };
                let mem_w = s(PROCESS_TABLE_MEMORY_WIDTH_DIPS);
                let name_w = (content_w - cpu_w - gpu_w - mem_w).max(s(40.0));
                // One wide Name target covers the icon/gutter area too.
                targets.push(HitTarget::click(
                    *name_header_id,
                    rect_i32(pad, y, pad + name_w, y + header_h),
                ));
                targets.push(HitTarget::click(
                    *cpu_header_id,
                    rect_i32(pad + name_w, y, pad + name_w + cpu_w, y + header_h),
                ));
                if gpu_header.is_some() {
                    targets.push(HitTarget::click(
                        *gpu_header_id,
                        rect_i32(
                            pad + name_w + cpu_w,
                            y,
                            pad + name_w + cpu_w + gpu_w,
                            y + header_h,
                        ),
                    ));
                }
                targets.push(HitTarget::click(
                    *memory_header_id,
                    rect_i32(
                        pad + name_w + cpu_w + gpu_w,
                        y,
                        pad + name_w + cpu_w + gpu_w + mem_w,
                        y + header_h,
                    ),
                ));
                y += header_h
                    + s(PROCESS_TABLE_ROW_HEIGHT_DIPS) * process_table_visible_rows(rows.len())
                    - if rows.is_empty() { 0 } else { s(9.0) };
            }
            FlyoutBlock::GlyphActionRow { id, subtitle, .. } => {
                let h = if subtitle.is_some() { s(44.0) } else { s(38.0) };
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + h),
                ));
                y += h + s(5.0);
            }
            FlyoutBlock::WifiNetworkRow { id, .. } | FlyoutBlock::BluetoothPeerRow { id, .. } => {
                let h = block_height_px_for_width(block, dpi, content_w);
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + h),
                ));
                y += h;
            }
            FlyoutBlock::QuickSettingsGrid(tiles) => {
                let (tile_w, total_h, col_gap) =
                    quick_settings_grid_metrics_px(tiles, content_w, dpi);
                let more_w = s(QUICK_TILE_MORE_W_DIPS);
                for (index, tile) in tiles.iter().enumerate() {
                    let (left, top) = quick_tile_origin(tiles, index, pad, y, tile_w, col_gap, dpi);
                    let button_bottom = top + s(QUICK_TILE_BUTTON_DIPS);
                    match tile.more_id {
                        Some(more) => {
                            let split = (left + tile_w - more_w).max(left);
                            targets.push(HitTarget::click(
                                tile.id,
                                rect_i32(left, top, split, button_bottom),
                            ));
                            targets.push(HitTarget::click(
                                more,
                                rect_i32(split, top, left + tile_w, button_bottom),
                            ));
                        }
                        None => {
                            targets.push(HitTarget::click(
                                tile.id,
                                rect_i32(left, top, left + tile_w, top + s(QUICK_TILE_HEIGHT_DIPS)),
                            ));
                        }
                    }
                }
                y += total_h;
            }
            FlyoutBlock::InlineSlider { id, enabled, .. } => {
                if *enabled {
                    let row_top = y + s(24.0);
                    targets.push(HitTarget::slider(
                        *id,
                        rect_i32(
                            pad,
                            row_top,
                            pad + content_w,
                            row_top + s(INLINE_SLIDER_HEIGHT_DIPS),
                        ),
                        false,
                    ));
                }
                y += block_height_px_for_width(block, dpi, content_w);
            }
            FlyoutBlock::RadioHeader {
                back_id, toggle_id, ..
            } => {
                if let Some(back) = *back_id {
                    targets.push(HitTarget::click(
                        back,
                        rect_i32(pad, y, pad + s(34.0), y + s(34.0)),
                    ));
                }
                let tw = s(44.0);
                targets.push(HitTarget::click(
                    *toggle_id,
                    rect_i32(pad + content_w - tw, y, pad + content_w, y + s(34.0)),
                ));
                y += s(52.0);
            }
            FlyoutBlock::EmptyState { detail, .. } => {
                y += if detail.is_some() { s(98.0) } else { s(84.0) };
            }
            FlyoutBlock::ClipboardItemRow {
                id,
                pin_id,
                delete_id,
                open_id,
                ..
            } => {
                let h = s(42.0);
                let (body, open_rc, pin_rc, del_rc) =
                    clipboard_row_rects(pad, content_w, y, open_id.is_some(), dpi);
                targets.push(HitTarget::click(*id, body));
                if let (Some(oid), Some(rc)) = (*open_id, open_rc) {
                    targets.push(HitTarget::click(oid, rc));
                }
                targets.push(HitTarget::click(*pin_id, pin_rc));
                targets.push(HitTarget::click(*delete_id, del_rc));
                y += h;
            }
            FlyoutBlock::StatRow { .. } => y += s(24.0),
            FlyoutBlock::ProgressBar {
                label, value_text, ..
            } => {
                y += if label.is_empty() && value_text.is_empty() {
                    s(16.0)
                } else {
                    s(34.0)
                };
            }
            FlyoutBlock::MiniProgressBar { .. } => y += s(18.0),
            FlyoutBlock::ActionRow { id, subtitle, .. } => {
                let h = if subtitle.is_some() { s(42.0) } else { s(34.0) };
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + h),
                ));
                y += h + s(4.0);
            }
            FlyoutBlock::QuoteRow { id, pin_id, .. } => {
                let [body, pin] = quote_row_targets(pad, pad + content_w, y, dpi);
                targets.push(HitTarget::click(*id, body));
                targets.push(HitTarget::click(*pin_id, pin));
                y += s(QUOTE_ROW_HEIGHT_DIPS);
            }
            FlyoutBlock::ButtonBar(buttons) => {
                let (h, gap) = if is_team_b_panel(spec) {
                    (
                        s(TEAM_B_BUTTON_BAR_HEIGHT_DIPS),
                        s(TEAM_B_BUTTON_BAR_GAP_DIPS),
                    )
                } else {
                    (s(button_bar_height_dips(buttons)), s(6.0))
                };
                let bw = button_bar_button_width(buttons, content_w, gap, dpi);
                for (i, FlyoutButton { id, disabled, .. }) in buttons.iter().enumerate() {
                    if *disabled {
                        continue;
                    }
                    let left = pad + i as i32 * (bw + gap);
                    targets.push(HitTarget::click(*id, rect_i32(left, y, left + bw, y + h)));
                }
                y += h + s(6.0);
            }
            FlyoutBlock::FullWidthButton { id, .. } => {
                let h = s(38.0);
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + h),
                ));
                y += h;
            }
            FlyoutBlock::TransportBar(buttons) => {
                let primaries: Vec<bool> = buttons.iter().map(|b| b.2).collect();
                for ((id, _, _), (left, top, size)) in buttons
                    .iter()
                    .zip(transport_bar_boxes(&primaries, pad, content_w, y, dpi))
                {
                    targets.push(HitTarget::click(
                        *id,
                        rect_i32(left, top, left + size, top + size),
                    ));
                }
                y += s(TRANSPORT_BAR_HEIGHT_DIPS);
            }
            // ---- C2 blocks ----
            FlyoutBlock::SeekSlider { id, .. } => {
                let track_top = y + s(20.0);
                targets.push(HitTarget::slider(
                    *id,
                    rect_i32(pad, track_top, pad + content_w, track_top + s(18.0)),
                    true,
                ));
                y += s(44.0);
            }
            FlyoutBlock::TextInput { id, label, .. } => {
                let inline_search = label.starts_with('\u{E721}');
                let box_top = y + if inline_search || label.is_empty() {
                    s(2.0)
                } else {
                    s(18.0)
                };
                targets.push(HitTarget::text(
                    *id,
                    rect_i32(
                        pad,
                        box_top,
                        pad + content_w,
                        box_top + s(if inline_search { 38.0 } else { 32.0 }),
                    ),
                ));
                y += if inline_search { s(50.0) } else { s(56.0) };
            }
            FlyoutBlock::TextArea {
                id, label, value, ..
            } => {
                let height = text_area_height_px(value, dpi, content_w);
                let box_top = y + if label.is_empty() { s(2.0) } else { s(26.0) };
                targets.push(HitTarget::text(
                    *id,
                    rect_i32(pad, box_top, pad + content_w, y + height),
                ));
                y += height;
            }
            FlyoutBlock::DropZone { id, .. } => {
                let h = s(122.0);
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + h),
                ));
                y += h;
            }
            FlyoutBlock::FileReferenceRow {
                id,
                remove_id,
                remove_label,
                ..
            } => {
                let h = s(44.0);
                let remove_w = if remove_label.is_some() {
                    s(68.0)
                } else {
                    s(32.0)
                };
                let right = pad + content_w;
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, right - remove_w, y + h),
                ));
                targets.push(HitTarget::click(
                    *remove_id,
                    rect_i32(right - remove_w, y, right, y + h),
                ));
                y += s(52.0);
            }
            FlyoutBlock::Chart { series, .. } => y += chart_height_px(series.len(), dpi),
            FlyoutBlock::HistoryChart { .. } | FlyoutBlock::CandlestickChart { .. } => {
                y += s(80.0);
            }
            FlyoutBlock::Image { size_dips, .. } => y += s(image_size_dips(*size_dips)) + s(8.0),
            FlyoutBlock::ClipboardPreview(_) => {
                y += block_height_px_for_width(block, dpi, content_w);
            }
            FlyoutBlock::ImageStrip(items) => {
                if !items.is_empty() {
                    for (index, item) in items.iter().enumerate() {
                        let (tile_rect, del_rect) = image_strip_tile_rects(index, pad, y, dpi);
                        targets.push(HitTarget::h_scroll_click(item.delete_id, del_rect));
                        targets.push(HitTarget::h_scroll_click(item.id, tile_rect));
                    }
                    y += image_strip_height_px(items.len(), dpi);
                }
            }
            FlyoutBlock::IconBar { buttons, columns } => {
                if !buttons.is_empty() {
                    let cols = i32::from((*columns).clamp(1, 4));
                    let gap = s(6.0);
                    let bw = icon_bar_item_width(content_w, *columns, gap);
                    let bh = s(56.0);
                    for (i, (id, _, _, _)) in buttons.iter().enumerate() {
                        let left = pad + (i as i32 % cols) * (bw + gap);
                        let top = y + (i as i32 / cols) * (bh + gap);
                        targets.push(HitTarget::click(
                            *id,
                            rect_i32(left, top, left + bw, top + bh),
                        ));
                    }
                    let rows = buttons.len().div_ceil(cols as usize) as i32;
                    y += rows * bh + (rows - 1).max(0) * gap + s(6.0);
                }
            }
            FlyoutBlock::PanelHeader { action_id, .. } => {
                let h = block_height_px_for_width(block, dpi, content_w);
                if let Some(action_id) = action_id {
                    let btn = s(34.0);
                    let right = pad + content_w;
                    let left = right - btn;
                    let top = y;
                    targets.push(HitTarget::click(
                        *action_id,
                        rect_i32(left, top, right, top + btn),
                    ));
                }
                y += h;
            }
            FlyoutBlock::MetricTabs(tabs) => {
                if !tabs.is_empty() {
                    let cols = (tabs.len() as i32).clamp(1, 4);
                    let gap = s(6.0);
                    let card_h = s(66.0);
                    let col_w = ((content_w - gap * (cols - 1)) / cols).max(s(24.0));
                    for (i, tab) in tabs.iter().enumerate() {
                        let left = pad + (i as i32) * (col_w + gap);
                        targets.push(HitTarget::click(
                            tab.id,
                            rect_i32(left, y, left + col_w, y + card_h),
                        ));
                    }
                }
                y += block_height_px_for_width(block, dpi, content_w);
            }
            FlyoutBlock::InteractiveAreaPlot { .. } | FlyoutBlock::TrafficSplit { .. } => {
                y += block_height_px_for_width(block, dpi, content_w);
            }
            FlyoutBlock::DriveCapacity { id, .. } => {
                let h = block_height_px_for_width(block, dpi, content_w);
                if let Some(id) = id {
                    targets.push(HitTarget::click(
                        *id,
                        rect_i32(pad, y, pad + content_w, y + h - s(16.0)),
                    ));
                }
                y += h;
            }
            FlyoutBlock::CleanupCheckbox { id, .. } => {
                let h = s(38.0);
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + h),
                ));
                y += h;
            }
            FlyoutBlock::DriveSelectorRow {
                selector_id,
                multiple,
                ..
            } => {
                if *multiple {
                    let pill_w = s(64.0).min(content_w / 2);
                    let pill_h = s(34.0);
                    let right = pad + content_w;
                    targets.push(HitTarget::click(
                        *selector_id,
                        rect_i32(right - pill_w, y + s(2.0), right, y + s(2.0) + pill_h),
                    ));
                }
                y += s(46.0);
            }
            FlyoutBlock::SectionHeading(text) => {
                let rows = wrapped_text_rows_for(text, dpi, content_w, 13.5, 0.0).max(1);
                y += if rows == 1 {
                    s(24.0)
                } else {
                    rows * s(18.0) + s(6.0)
                };
            }
            FlyoutBlock::Separator => y += s(14.0),
            FlyoutBlock::Spacer(height) => y += s(*height),
            FlyoutBlock::Note(text) => y += note_height_px(text, dpi, content_w),
            FlyoutBlock::Paragraph(text) => y += paragraph_height_px(text, dpi, content_w),
            FlyoutBlock::BlankRows(rows) => y += s(30.0) * *rows as i32,
            FlyoutBlock::StateBanner {
                detail,
                action_id,
                action_label,
                ..
            } => {
                let total_h = state_banner_height_px(detail.is_some(), dpi);
                let box_h = total_h - s(6.0);
                if let (Some(id), Some(lbl)) = (*action_id, action_label.as_deref())
                    && !lbl.is_empty()
                {
                    targets.push(HitTarget::click(
                        id,
                        state_banner_action_rect(pad, content_w, y, box_h, dpi),
                    ));
                }
                y += total_h;
            }
            // ---- Redesign surface blocks ----
            FlyoutBlock::EditableTitle { id, edit_id, .. } => {
                let h = s(36.0);
                let button_w = s(34.0);
                let right = pad + content_w;
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, right - button_w, y + h),
                ));
                targets.push(HitTarget::click(
                    *edit_id,
                    rect_i32(right - button_w, y, right, y + h),
                ));
                y += h;
            }
            FlyoutBlock::HeaderBar { action_id, .. } => {
                let row_h = s(if action_id.is_some() { 34.0 } else { 24.0 });
                if let Some(id) = *action_id {
                    let sz = s(34.0);
                    let right = pad + content_w;
                    let top = y + (row_h - sz) / 2;
                    targets.push(HitTarget::click(
                        id,
                        rect_i32(right - sz, top, right, top + sz),
                    ));
                }
                y += header_bar_height_px(action_id.is_some(), dpi);
            }
            FlyoutBlock::ClockHero { today_id, .. } => {
                let h = s(62.0);
                let bw = s(68.0);
                let bh = s(36.0);
                let right = pad + content_w;
                let top = y + (h - bh) / 2;
                targets.push(HitTarget::click(
                    *today_id,
                    rect_i32(right - bw, top, right, top + bh),
                ));
                y += h + s(16.0);
            }
            FlyoutBlock::StopwatchHero { .. } => y += s(78.0) + s(16.0),
            FlyoutBlock::PomodoroHero { .. } => y += s(56.0) + s(9.0) + s(18.0) + s(16.0),
            FlyoutBlock::NotePaperEditor {
                id,
                value,
                save_id,
                save_disabled,
                ..
            } => {
                let total_h = note_paper_editor_height_px(value, dpi, content_w);
                let card_h = total_h - s(16.0);
                let inner_l = pad + s(12.0);
                let inner_r = pad + content_w - s(12.0);
                let footer_h = s(36.0);
                let footer_top = y + card_h - s(12.0) - footer_h;
                let body_top = y + s(12.0);
                let body_bottom = (footer_top - s(10.0)).max(body_top + s(40.0));
                targets.push(HitTarget::text(
                    *id,
                    rect_i32(inner_l, body_top, inner_r, body_bottom),
                ));
                if !*save_disabled {
                    let btn_w = s(72.0);
                    targets.push(HitTarget::click(
                        *save_id,
                        rect_i32(inner_r - btn_w, footer_top, inner_r, footer_top + footer_h),
                    ));
                }
                y += total_h;
            }
            FlyoutBlock::Gallery { item, gap } => {
                super::gallery::push_item_targets(item, pad, y, content_w, dpi, &mut targets);
                y += super::gallery::item_height_px(item, dpi, content_w) + s(*gap);
            }
            FlyoutBlock::HourlyStrip(items) => y += hourly_strip_height_px(items, dpi),
            FlyoutBlock::GalleryHeader { .. } => y += s(32.0),
            FlyoutBlock::WeatherSummary { .. } => y += s(187.0),
            FlyoutBlock::WeatherForecastRow { .. } => y += s(46.0),
            FlyoutBlock::DailyRangeRow { .. } => y += s(32.0),
            FlyoutBlock::BarChart { label, .. } => {
                y += bar_chart_height_px(!label.is_empty(), dpi);
            }
            FlyoutBlock::ShareBarRow { .. } => y += s(30.0) + s(4.0),
            FlyoutBlock::Callout { body, .. } => y += callout_height_px(body, dpi, content_w),
            FlyoutBlock::DisclosureRow {
                id, body, expanded, ..
            } => {
                let header_h = disclosure_row_header_height_px(dpi);
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + header_h),
                ));
                y += disclosure_row_height_px(body.as_deref(), *expanded, dpi, content_w);
            }
            FlyoutBlock::SegmentedTabs { items, disabled } => {
                if !*disabled && !items.is_empty() {
                    let well_top = y + s(4.0);
                    let well_bottom = y + s(40.0) - s(4.0);
                    let left = pad + s(4.0);
                    let right = pad + content_w - s(4.0);
                    let total = (right - left).max(1);
                    let gap = s(4.0);
                    let n = items.len() as i32;
                    let item_w = ((total - gap * (n - 1).max(0)) / n).max(1);
                    for (i, (id, _, _)) in items.iter().enumerate() {
                        let il = left + i as i32 * (item_w + gap);
                        let ir = if i + 1 == items.len() {
                            right
                        } else {
                            il + item_w
                        };
                        targets.push(HitTarget::click(
                            *id,
                            rect_i32(il, well_top, ir, well_bottom),
                        ));
                    }
                }
                y += s(40.0) + s(16.0);
            }
            FlyoutBlock::RadialCountdown { status, .. } => {
                y += s(174.0) + if status.is_some() { s(26.0) } else { 0 } + s(16.0);
            }
            FlyoutBlock::StageProgress { .. } => y += s(6.0) + s(16.0),
            FlyoutBlock::InlineNumberInput { id, disabled, .. } => {
                if !*disabled {
                    let box_w = s(74.0);
                    let right = pad + content_w;
                    let box_top = y;
                    targets.push(HitTarget::text(
                        *id,
                        rect_i32(right - box_w, box_top, right, box_top + s(36.0)),
                    ));
                }
                y += s(36.0) + s(16.0);
            }
            FlyoutBlock::LapTable { rows, summary, .. } => {
                y += lap_table_height_px(rows.len(), summary.is_some(), dpi);
            }
            FlyoutBlock::DayEntryRow {
                text,
                meta,
                delete_id,
                ..
            } => {
                let h = day_entry_row_height_px(text, meta.is_some(), dpi, content_w);
                let sz = s(34.0);
                let right = pad + content_w;
                let top = y + ((h - s(14.0)) - sz).max(0) / 2;
                targets.push(HitTarget::click(
                    *delete_id,
                    rect_i32(right - sz, top, right, top + sz),
                ));
                y += h;
            }
            FlyoutBlock::InlineAddRow {
                input_id,
                button_id,
                button_label,
                ..
            } => {
                let btn_w = if button_label.is_empty() {
                    s(40.0)
                } else {
                    s(64.0)
                };
                let gap = s(10.0);
                let right = pad + content_w;
                let btn_left = right - btn_w;
                let btn = rect_i32(btn_left, y, right, y + s(38.0));
                let input = rect_i32(pad, y, (btn_left - gap).max(pad), y + s(38.0));
                targets.push(HitTarget::text(*input_id, input));
                targets.push(HitTarget::click(*button_id, btn));
                y += s(38.0) + s(19.0);
            }
            FlyoutBlock::NoteListRow { id, pin_id, .. } => {
                let h = s(44.0);
                let pin_sz = s(34.0);
                let pin_top = y + (h - pin_sz) / 2;
                targets.push(HitTarget::click(
                    *pin_id,
                    rect_i32(pad, pin_top, pad + pin_sz, pin_top + pin_sz),
                ));
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad + pin_sz + s(4.0), y, pad + content_w, y + h),
                ));
                y += h;
            }
            FlyoutBlock::TaskRow {
                check_id,
                delete_id,
                text,
                ..
            } => {
                let h = task_row_height_px(text, dpi, content_w);
                let del_w = s(28.0);
                let right = pad + content_w;
                targets.push(HitTarget::click(
                    *check_id,
                    rect_i32(pad, y, right - del_w, y + h),
                ));
                targets.push(HitTarget::click(
                    *delete_id,
                    rect_i32(right - del_w, y, right, y + h),
                ));
                y += h;
            }
            FlyoutBlock::DisclosureHeader { id, .. } => {
                let h = s(36.0);
                targets.push(HitTarget::click(
                    *id,
                    rect_i32(pad, y, pad + content_w, y + h),
                ));
                y += h + s(4.0);
            }
            FlyoutBlock::PrayerHero { .. } => y += s(66.0) + s(10.0),
            FlyoutBlock::PrayerGrid { items, .. } => y += prayer_grid_height_px(items.len(), dpi),
            FlyoutBlock::PeriodVisual(visual) => {
                y += period_visual_height_px(visual, dpi, content_w);
            }
            FlyoutBlock::PeriodFooter { .. } => y += s(54.0),
            FlyoutBlock::ScreenTimePanel(panel) => {
                let m = screen_time_layout_metrics(panel, dpi, content_w);
                let chart_hit_top = y + m.chart_top + s(4.0);
                let chart_hit_bot = y + m.chart_top + m.chart_h - s(4.0);
                for day_idx in 0..7 {
                    let (col_l, col_r) = screen_time_day_column_x(day_idx, pad, content_w, dpi);
                    targets.push(HitTarget::click(
                        SCREEN_TIME_DAY_BASE + day_idx as u32,
                        rect_i32(col_l, chart_hit_top, col_r, chart_hit_bot),
                    ));
                }
                let row_count = panel.apps.len().min(5);
                for row_idx in 0..row_count {
                    let top = y + m.rows_top + row_idx as i32 * m.row_h;
                    targets.push(HitTarget::click(
                        SCREEN_TIME_ROW_BASE + row_idx as u32,
                        rect_i32(pad, top, pad + content_w, top + m.row_h),
                    ));
                }
                y += m.total_h;
            }
            FlyoutBlock::PowerModePanel(panel) => {
                y += layout_power_mode_panel(panel, pad, content_w, y, dpi, &mut targets);
            }
            FlyoutBlock::WirelessBatteryPanel(panel) => {
                let hdr = wireless_battery_header_rects(panel, pad, content_w, dpi);
                match panel.view {
                    WirelessFlyoutView::Grid => {
                        targets.push(HitTarget::header_click(
                            WIRELESS_BATTERY_BT_SETTINGS_ID,
                            hdr.bt_settings_btn,
                        ));
                    }
                    WirelessFlyoutView::Detail(_) => {
                        targets.push(HitTarget::header_click(
                            WIRELESS_BATTERY_BACK_ID,
                            hdr.back_btn,
                        ));
                        targets.push(HitTarget::header_click(
                            WIRELESS_BATTERY_DETAIL_HIDE_ID,
                            hdr.detail_hide_btn,
                        ));
                    }
                }
                targets.push(HitTarget::header_click(
                    WIRELESS_BATTERY_REFRESH_ID,
                    hdr.refresh_btn,
                ));
                targets.push(HitTarget::header_click(
                    WIRELESS_BATTERY_SETTINGS_ID,
                    hdr.settings_btn,
                ));

                match panel.view {
                    WirelessFlyoutView::Grid => {
                        let (cards, empty_btns, toast, total_h) =
                            wireless_battery_grid_layout(panel, y, pad, content_w, dpi);
                        if let Some((primary_rc, bt_rc)) = empty_btns {
                            targets.push(HitTarget::click(
                                WIRELESS_BATTERY_EMPTY_ACTION_ID,
                                primary_rc,
                            ));
                            targets.push(HitTarget::click(
                                WIRELESS_BATTERY_EMPTY_BT_SETTINGS_ID,
                                bt_rc,
                            ));
                        } else {
                            for (i, card) in cards.iter().enumerate() {
                                targets.push(HitTarget::click(
                                    WIRELESS_BATTERY_CARD_BASE + i as u32,
                                    card.card,
                                ));
                                targets.push(HitTarget::overlay_click(
                                    WIRELESS_BATTERY_HIDE_BASE + i as u32,
                                    card.hide_btn,
                                ));
                            }
                        }
                        if let Some((_, undo_rc)) = toast {
                            targets.push(HitTarget::click(WIRELESS_BATTERY_UNDO_HIDE_ID, undo_rc));
                        }
                        y += total_h;
                    }
                    WirelessFlyoutView::Detail(_) => {
                        let rects = wireless_battery_detail_rects(panel, y, pad, content_w, dpi);
                        for (i, &tab) in rects.bud_tabs.iter().take(rects.bud_count).enumerate() {
                            targets.push(HitTarget::click(
                                WIRELESS_BATTERY_BUD_TAB_BASE + i as u32,
                                tab,
                            ));
                        }
                        targets.push(HitTarget::click(
                            WIRELESS_BATTERY_CHART_ID,
                            rects.chart_well,
                        ));
                        if let Some((_, undo_rc)) = rects.toast {
                            targets.push(HitTarget::click(WIRELESS_BATTERY_UNDO_HIDE_ID, undo_rc));
                        }
                        y += rects.total_h;
                    }
                }
            }
        }
    }
    // A trailing button bar, icon grid or inline add row sits on the outer padding, so drop its inter-block gap
    // to keep the footer padding equal to the header/side padding.
    match spec.blocks.last() {
        Some(FlyoutBlock::ButtonBar(_)) => y -= s(6.0),
        Some(FlyoutBlock::TrayIconGrid(cells)) if !cells.is_empty() => y -= s(6.0),
        Some(FlyoutBlock::InlineAddRow { .. }) => y -= s(19.0),
        Some(FlyoutBlock::NotePaperEditor { .. }) => y -= s(16.0),
        _ => {}
    }
    (content_top_px, (y - content_top_px).max(s(24.0)), targets)
}

#[cfg(test)]
mod height_parity_tests {
    use super::*;

    fn audio_block(id_base: u32, compact: bool) -> FlyoutBlock {
        FlyoutBlock::AudioSliderSection {
            label: "Speakers".to_owned(),
            device_name: "Output".to_owned(),
            value_text: "50%".to_owned(),
            ratio: 0.5,
            muted: false,
            mute_id: id_base,
            slider_id: id_base + 1,
            icon: None,
            icon_glyph: 0,
            compact,
        }
    }

    #[test]
    fn capsule_sliders_align_and_exclude_disabled_targets_at_fractional_dpi() {
        let inline = |id, enabled| FlyoutBlock::InlineSlider {
            id,
            glyph: 0xe706,
            label: String::new(),
            value_text: String::new(),
            ratio: 0.5,
            enabled,
        };
        let spec = FlyoutSpec {
            atmosphere: None,
            title: "".into(),
            subtitle: None,
            width_dips: 320.0,
            blocks: vec![
                inline(1, true),
                inline(2, false),
                FlyoutBlock::BrightnessSlider {
                    slider_id: 3,
                    name: String::new(),
                    badge: None,
                    value_text: String::new(),
                    ratio: 0.5,
                    is_internal: true,
                    supported: true,
                    unavailable_hint: None,
                },
            ],
        };
        for dpi in [1.0_f32, 1.25, 1.5, 2.0] {
            let (_, _, targets) = layout_flyout(&spec, (320.0 * dpi).round() as i32, dpi);
            assert_eq!(targets.len(), 2);
            assert_eq!((targets[0].id, targets[1].id), (1, 3));
            let (a, b) = (targets[0].rect, targets[1].rect);
            assert_eq!(a.left, b.left);
            assert_eq!(a.right, b.right);
            assert!(a.bottom < b.top);
            assert_eq!(
                a.bottom - a.top,
                (INLINE_SLIDER_HEIGHT_DIPS * dpi).round() as i32
            );
            assert_eq!(
                b.bottom - b.top,
                (BRIGHTNESS_SLIDER_HEIGHT_DIPS * dpi).round() as i32
            );
            for rect in [a, b] {
                let width = (rect.right - rect.left) as f32;
                assert!((slider_ratio_at(width / 2.0, width, 0.0) - 0.5).abs() < 0.001);
            }
        }
    }

    #[test]
    fn audio_slider_height_matches_layout_for_compact_and_full() {
        for dpi in [1.0_f32, 1.25, 1.5, 2.0] {
            let s = |v: f32| (v * dpi).round() as i32;
            for compact in [true, false] {
                let expected = if compact {
                    s(AUDIO_COMPACT_ROW_DIPS)
                } else {
                    s(AUDIO_DEVICE_SECTION_DIPS)
                };
                assert_eq!(audio_slider_section_height_px(compact, dpi), expected);
                let block = audio_block(10, compact);
                let width_px = (314.0 * dpi).round() as i32;
                let pad = s(FLYOUT_PAD_DIPS);
                let content_w = (width_px - pad - pad).max(s(120.0));
                assert_eq!(
                    block_height_px_for_width(&block, dpi, content_w),
                    expected,
                    "compact={compact} dpi={dpi}"
                );
                let spec = FlyoutSpec {
                    atmosphere: None,
                    title: std::borrow::Cow::Borrowed(""),
                    subtitle: None,
                    width_dips: 314.0,
                    blocks: vec![block],
                };
                let (_, content_h, _) = layout_flyout(&spec, width_px, dpi);
                assert_eq!(content_h, expected, "compact={compact} dpi={dpi}");
            }
        }
    }

    #[test]
    fn layout_content_height_equals_block_height_sum_for_every_block_kind() {
        let dpi = 1.5_f32;
        let s = |v: f32| (v * dpi).round() as i32;
        let width_px = (314.0 * dpi).round() as i32;
        let pad = s(FLYOUT_PAD_DIPS);
        let content_w = (width_px - pad - pad).max(s(120.0));
        let blocks = vec![
            FlyoutBlock::Hero {
                value: "00:13.45".to_owned(),
                caption: Some("caption".to_owned()),
                centered: true,
                large: true,
                right_meta: Some("meta".to_owned()),
            },
            FlyoutBlock::HeroHeader {
                glyph: 0xE7F5,
                glyph_color: (10, 10, 10),
                title: std::borrow::Cow::Borrowed("header"),
                subtitle: Some("sub".to_owned()),
                right_value: Some("42".to_owned()),
            },
            FlyoutBlock::MetricTiles(vec![
                ("a".to_owned(), "1".to_owned()),
                ("b".to_owned(), "2".to_owned()),
                ("c".to_owned(), "3".to_owned()),
            ]),
            FlyoutBlock::BadgeRow {
                id: 1,
                code: "EN".to_owned(),
                title: "English".to_owned(),
                active: true,
            },
            FlyoutBlock::StatusHeader {
                title: std::borrow::Cow::Borrowed("status"),
                status_label: "ok".to_owned(),
                status_color: (1, 2, 3),
                action_id: Some(2),
                action_label: Some("go".to_owned()),
            },
            FlyoutBlock::ToggleGrid(vec![
                (3, "t1".to_owned(), "on".to_owned(), true),
                (4, "t2".to_owned(), "off".to_owned(), false),
                (5, "t3".to_owned(), "off".to_owned(), false),
            ]),
            FlyoutBlock::IconToggleGrid(vec![
                (6, 0xE713, "i1".to_owned(), "on".to_owned(), true),
                (7, 0xE714, "i2".to_owned(), "off".to_owned(), false),
            ]),
            FlyoutBlock::GlyphStatRow {
                glyph: 0xE706,
                glyph_color: (5, 5, 5),
                icon: None,
                label: "label".to_owned(),
                detail: Some("detail".to_owned()),
                value: "value".to_owned(),
            },
            FlyoutBlock::GlyphActionRow {
                id: 8,
                glyph: 0xE8B7,
                glyph_color: (6, 6, 6),
                title: "title".to_owned(),
                subtitle: Some("sub".to_owned()),
                badge: Some("badge".to_owned()),
            },
            FlyoutBlock::StatRow {
                label: std::borrow::Cow::Borrowed("label"),
                value: "value".to_owned(),
            },
            FlyoutBlock::ProgressBar {
                label: "progress".to_owned(),
                value_text: "10%".to_owned(),
                ratio: 0.1,
                tone: BarTone::Accent,
            },
            FlyoutBlock::MiniProgressBar {
                label: "mini".to_owned(),
                value_text: "42%".to_owned(),
                ratio: 0.42,
                tone: BarTone::Accent,
            },
            FlyoutBlock::ActionRow {
                id: 9,
                title: "action".to_owned(),
                subtitle: None,
                badge: None,
                icon: None,
                destructive: false,
            },
            FlyoutBlock::QuoteRow {
                id: 100,
                pin_id: 200,
                monogram: "BT".to_owned(),
                color_rgb: 0x00C2_590A,
                name: "Bitcoin".to_owned(),
                ticker: "BTC/USD".to_owned(),
                price: "$92,480".to_owned(),
                change: "+2.31%".to_owned(),
                change_positive: Some(true),
                pinned: true,
                selected: true,
            },
            // A non-trailing ButtonBar keeps its inter-block gap.
            FlyoutBlock::ButtonBar(vec![FlyoutButton::new(14, "ok".to_owned(), true)]),
            FlyoutBlock::SeekSlider {
                id: 15,
                label: "seek".to_owned(),
                position_secs: 10,
                duration_secs: 60,
                ratio: 0.2,
            },
            FlyoutBlock::TextInput {
                id: 16,
                label: std::borrow::Cow::Borrowed("input"),
                value: "42".to_owned(),
                numeric: true,
                password: false,
                min: 0.0,
                max: 10.0,
            },
            FlyoutBlock::Chart {
                label: "chart".to_owned(),
                series: vec![("series".to_owned(), vec![1.0, 2.0])],
                accent: (7, 7, 7),
            },
            FlyoutBlock::SparkCardGrid(vec![
                SparkCard {
                    title: "CPU".to_owned(),
                    value: "12%".to_owned(),
                    subtitle: Some("Ryzen 7".to_owned()),
                    badge: None,
                    series: vec![0.1, 0.2, 0.15],
                    accent: (7, 7, 7),
                },
                SparkCard {
                    title: "GPU".to_owned(),
                    value: "8%".to_owned(),
                    subtitle: Some("RTX 3060".to_owned()),
                    badge: Some("52°C".to_owned()),
                    series: vec![0.05, 0.08],
                    accent: (7, 7, 7),
                },
            ]),
            FlyoutBlock::Image {
                glyph: 0xE9AA,
                path: None,
                pixels: None,
                size_dips: 48.0,
                centered: false,
            },
            FlyoutBlock::ImageStrip(vec![ImageStripItem {
                id: 100,
                delete_id: 200,
                label: "shot".to_owned(),
                thumbnail: None,
            }]),
            FlyoutBlock::IconBar {
                buttons: vec![
                    (17, "b1".to_owned(), 0xE71D, true),
                    (18, "b2".to_owned(), 0xE71E, false),
                    (19, "b3".to_owned(), 0xE71F, false),
                    (20, "b4".to_owned(), 0xE720, false),
                    (21, "b5".to_owned(), 0xE721, false),
                ],
                columns: 4,
            },
            FlyoutBlock::Separator,
            FlyoutBlock::Note(std::borrow::Cow::Borrowed("note")),
            audio_block(30, true),
            audio_block(32, false),
            FlyoutBlock::QuickSettingsGrid(vec![
                QuickTile {
                    id: 40,
                    more_id: Some(41),
                    glyph: 0xE701,
                    label: std::borrow::Cow::Borrowed("Wi-Fi"),
                    active: true,
                },
                QuickTile {
                    id: 42,
                    more_id: None,
                    glyph: 0xE708,
                    label: std::borrow::Cow::Borrowed("Night"),
                    active: false,
                },
                QuickTile {
                    id: 43,
                    more_id: None,
                    glyph: 0xE709,
                    label: std::borrow::Cow::Borrowed("Flight"),
                    active: false,
                },
                QuickTile {
                    id: 44,
                    more_id: Some(45),
                    glyph: 0xE702,
                    label: std::borrow::Cow::Borrowed("Bluetooth"),
                    active: false,
                },
            ]),
            FlyoutBlock::RadioHeader {
                back_id: Some(46),
                glyph: 0xE701,
                glyph_color: (0x74, 0xe2, 0xc4),
                title: "Wi-Fi".to_owned(),
                toggle_id: 47,
                enabled: true,
                accent: (0x74, 0xe2, 0xc4),
            },
            FlyoutBlock::EmptyState {
                glyph: 0xE702,
                label: std::borrow::Cow::Borrowed("Bluetooth off"),
                detail: Some("Turn it on to connect".to_owned()),
            },
            FlyoutBlock::WifiNetworkRow {
                id: 48,
                ssid: "Studio".to_owned(),
                signal_bars: 4,
                secured: true,
                connected: true,
                detail: Some("5 GHz".to_owned()),
                expanded: false,
            },
            FlyoutBlock::BluetoothPeerRow {
                id: 49,
                name: "Headphones".to_owned(),
                battery: Some(78),
                glyph: 0xE995,
                device_type: Some("Audio".to_owned()),
                connected: true,
                expanded: true,
            },
            FlyoutBlock::ClipboardItemRow {
                id: 50,
                pin_id: 51,
                delete_id: 52,
                open_id: Some(53),
                kind: ClipboardItemKind::Code,
                text: "cargo fmt".to_owned(),
                meta: Some("just now".to_owned()),
                pinned: true,
                copied_feedback: false,
            },
            FlyoutBlock::ClipboardItemRow {
                id: 54,
                pin_id: 55,
                delete_id: 56,
                open_id: None,
                kind: ClipboardItemKind::Text,
                text: "note".to_owned(),
                meta: None,
                pinned: false,
                copied_feedback: true,
            },
            FlyoutBlock::DropZone {
                id: 57,
                label: "Drop files".to_owned(),
            },
            FlyoutBlock::FileReferenceRow {
                entry: opentaskbar_core::local_widget_data::FileDropEntry {
                    id: 1,
                    path: "C:/file.txt".to_owned(),
                    added_at_unix_ms: 0,
                },
                id: 58,
                remove_id: 59,
                title: "file.txt".to_owned(),
                size_label: Some("2.4 KB".to_owned()),
                remove_label: Some("Remove".to_owned()),
            },
            FlyoutBlock::FullWidthButton {
                id: 60,
                label: std::borrow::Cow::Borrowed("Open mixer"),
                primary: false,
            },
        ];
        let spec = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed("Title"),
            subtitle: None,
            width_dips: 314.0,
            blocks,
        };
        let (_, content_h, _) = layout_flyout(&spec, width_px, dpi);
        let summed: i32 = spec
            .blocks
            .iter()
            .map(|block| block_height_px_for_width(block, dpi, content_w))
            .sum();
        assert_eq!(summed, content_h);
    }

    #[test]
    fn audio_rows_keep_hit_targets_aligned_with_cumulative_heights() {
        let dpi = 1.25_f32;
        let s = |v: f32| (v * dpi).round() as i32;
        let width_px = (314.0 * dpi).round() as i32;
        let pad = s(FLYOUT_PAD_DIPS);
        let content_w = (width_px - pad - pad).max(s(120.0));
        let header = FlyoutBlock::StatusHeader {
            title: std::borrow::Cow::Borrowed("Mixer"),
            status_label: "ok".to_owned(),
            status_color: (1, 2, 3),
            action_id: None,
            action_label: None,
        };
        let blocks = vec![
            header,
            audio_block(40, true),
            audio_block(42, true),
            audio_block(44, false),
            audio_block(46, true),
            FlyoutBlock::BadgeRow {
                id: 99,
                code: "X".to_owned(),
                title: "last row".to_owned(),
                active: false,
            },
        ];
        let spec = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed(""),
            subtitle: None,
            width_dips: 314.0,
            blocks: blocks.clone(),
        };
        let (content_top, content_h, targets) = layout_flyout(&spec, width_px, dpi);
        let heights: Vec<i32> = blocks
            .iter()
            .map(|block| block_height_px_for_width(block, dpi, content_w))
            .collect();
        let summed: i32 = heights.iter().sum();
        assert_eq!(summed, content_h);
        // The trailing BadgeRow hit target must start exactly after the four
        // audio cards: this rect is what `hit_at` matches once the flyout is
        // scrolled to the bottom, so paint and hit-testing stay in lockstep.
        let expected_top = content_top + heights.iter().take(5).sum::<i32>();
        match targets.iter().find(|target| target.id == 99) {
            Some(badge) => assert_eq!(badge.rect.top, expected_top),
            None => panic!("badge hit target missing"),
        }
    }

    #[test]
    fn app_tile_grid_columns_drop_on_narrow_widths_and_tile_targets_align() {
        let dpi = 1.0_f32;
        let s = |v: f32| (v * dpi).round() as i32;
        // Wide: four 88-wide tiles fit; narrow: columns drop instead of squeezing.
        let (cols, _w, _h, _g, _t) = app_tile_grid_metrics_px(9, s(400.0), dpi);
        assert_eq!(cols, 4);
        let (cols, _w, _h, _g, _t) = app_tile_grid_metrics_px(9, s(200.0), dpi);
        assert_eq!(cols, 2);
        let (cols, _w, _h, _g, _t) = app_tile_grid_metrics_px(9, s(120.0), dpi);
        assert_eq!(cols, 1);
        let (cols, _w, _h, _g, _t) = app_tile_grid_metrics_px(2, s(400.0), dpi);
        assert_eq!(cols, 2, "never more columns than tiles");

        let tiles: Vec<AppTile> = (0..5)
            .map(|i| AppTile {
                id: 100 + i as u32,
                title: format!("App {i}"),
                icon: None,
                running: i % 2 == 0,
            })
            .collect();
        let spec = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed(""),
            subtitle: None,
            width_dips: 400.0,
            blocks: vec![FlyoutBlock::AppTileGrid(tiles)],
        };
        let width_px = s(400.0);
        let (content_top, content_h, targets) = layout_flyout(&spec, width_px, dpi);
        let pad = s(FLYOUT_PAD_DIPS);
        let content_w = width_px - pad - pad;
        assert_eq!(
            content_h,
            block_height_px_for_width(&spec.blocks[0], dpi, content_w)
        );
        assert_eq!(targets.len(), 5);
        let first = targets.iter().find(|t| t.id == 100).expect("first tile");
        assert_eq!((first.rect.left, first.rect.top), (pad, content_top));
        // Tiles past the first row wrap under earlier columns.
        let (cols, tile_w, tile_h, gap, _) = app_tile_grid_metrics_px(5, content_w, dpi);
        let fifth = targets.iter().find(|t| t.id == 104).expect("fifth tile");
        let fifth_col = 4 % cols;
        let fifth_row = 4 / cols;
        assert_eq!(fifth.rect.left, pad + fifth_col as i32 * (tile_w + gap));
        assert_eq!(
            fifth.rect.top,
            content_top + fifth_row as i32 * (tile_h + gap)
        );
        assert!(targets.iter().all(|t| t.rect.right <= pad + content_w));
    }

    #[test]
    fn editable_title_separates_name_click_from_the_edit_button() {
        let spec = FlyoutSpec {
            atmosphere: None,
            title: std::borrow::Cow::Borrowed(""),
            subtitle: None,
            width_dips: 264.0,
            blocks: vec![FlyoutBlock::EditableTitle {
                id: 98,
                edit_id: 99,
                title: "Tools".to_owned(),
                glyph_color: (80, 160, 240),
            }],
        };
        let (_, _, targets) = layout_flyout(&spec, 264, 1.0);
        let title = targets
            .iter()
            .find(|target| target.id == 98)
            .expect("title target");
        let edit = targets
            .iter()
            .find(|target| target.id == 99)
            .expect("edit target");
        assert!(title.rect.right <= edit.rect.left);
        assert_eq!(title.rect.top, edit.rect.top);
        assert_eq!(title.rect.bottom, edit.rect.bottom);
    }

    #[test]
    fn grid_drop_target_resolves_the_cell_under_the_pointer() {
        // 2x2 grid of 80x70 cells at pitch (88, 78), group 7.
        let targets: Vec<HitTarget> = (0..4u32)
            .map(|i| {
                let col = (i % 2) as i32;
                let row = (i / 2) as i32;
                HitTarget::reorderable(
                    100 + i,
                    7,
                    rect_i32(col * 88, row * 78, col * 88 + 80, row * 78 + 70),
                )
            })
            .collect();
        assert!(group_is_grid(&targets, 7));
        // Pointer over cell 2 (bottom-left) while dragging cell 0.
        assert_eq!(reorder_drop_target(&targets, 7, 0, 10, 100), 2);
        // Pointer over cell 3.
        assert_eq!(reorder_drop_target(&targets, 7, 0, 120, 100), 3);
        // Pointer in the gap snaps to the nearest cell center.
        assert_eq!(reorder_drop_target(&targets, 7, 0, 86, 10), 1);
        // List groups keep the y-based semantics.
        let list: Vec<HitTarget> = (0..3u32)
            .map(|i| {
                HitTarget::reorderable(
                    200 + i,
                    9,
                    rect_i32(0, (i * 40) as i32, 200, (i * 40 + 36) as i32),
                )
            })
            .collect();
        assert!(!group_is_grid(&list, 9));
        assert_eq!(reorder_drop_target(&list, 9, 0, 500, 100), 2);
    }
}
