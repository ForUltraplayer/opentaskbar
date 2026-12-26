use std::f32::consts::{FRAC_PI_2, TAU};

use opentaskbar_core::settings::AltTabStyle;
use opentaskbar_ui::direction::{self, Direction};
use windows_numerics::Matrix4x4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Move {
    Next,
    Previous,
    Up,
    Down,
    Home,
    End,
}

#[cfg(test)]
pub(super) fn select(count: usize, current: Option<usize>, step: Move) -> Option<usize> {
    select_for_style(AltTabStyle::CoverFlow, count, current, step, 1)
}

pub(super) fn select_for_style(
    style: AltTabStyle,
    count: usize,
    current: Option<usize>,
    step: Move,
    grid_cols: usize,
) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let cols = grid_cols.max(1);
    let is_grid = style == AltTabStyle::OverviewGrid;
    Some(match step {
        Move::Next => current.map_or(0, |i| (i + 1) % count),
        Move::Previous => current.filter(|&i| i > 0).map_or(last, |i| i - 1),
        Move::Up => {
            if is_grid && cols > 1 {
                let i = current.unwrap_or(0).min(last);
                if i >= cols {
                    i - cols
                } else {
                    let col = i % cols;
                    let last_row = (last / cols) * cols;
                    if last_row + col <= last {
                        last_row + col
                    } else {
                        last_row.saturating_sub(cols) + col
                    }
                }
            } else {
                current.filter(|&i| i > 0).map_or(last, |i| i - 1)
            }
        }
        Move::Down => {
            if is_grid && cols > 1 {
                let i = current.unwrap_or(0).min(last);
                if i + cols <= last { i + cols } else { i % cols }
            } else {
                current.map_or(0, |i| (i + 1) % count)
            }
        }
        Move::Home => 0,
        Move::End => last,
    })
}

/// Distance remaining to the selected slot, in items. A change of selection
/// shifts the origin, so even wrap-around transitions travel smoothly.
#[derive(Default)]
pub(super) struct Spring {
    pub offset: f32,
    velocity: f32,
}

impl Spring {
    pub fn shift(&mut self, step: Move) {
        match step {
            Move::Next | Move::Down => self.offset += 1.0,
            Move::Previous | Move::Up => self.offset -= 1.0,
            Move::Home | Move::End => *self = Self::default(),
        }
    }

    pub fn tick(&mut self, seconds: f32) {
        // Analytic solution for a critically damped spring, independent of timer jitter.
        const RATE: f32 = 24.0;
        let seconds = seconds.max(0.0);
        let decay = (-RATE * seconds).exp();
        let drift = (self.velocity + RATE * self.offset) * seconds;
        self.offset = (self.offset + drift) * decay;
        self.velocity = (self.velocity - RATE * drift) * decay;
        if self.offset.abs() < 0.001 && self.velocity.abs() < 0.025 {
            *self = Self::default();
        }
    }
}

/// Most cards the overview grid shows before it pages.
const MAX_GRID_VISIBLE: usize = 16;

fn grid_padding(dpi: f32) -> f32 {
    (18.0 * dpi).round()
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Layout {
    pub style: AltTabStyle,
    pub screen_w: f32,
    pub screen_h: f32,
    pub width: f32,
    pub height: f32,
    pub center: (f32, f32),
    pub slot: f32,
    pub strip_left: f32,
    pub strip_y: f32,
    strip_count: usize,
    strip_direction: Direction,
    pub dpi: f32,
    pub grid_cols: usize,
    grid_page_size: usize,
    pub grid_gap_x: f32,
    pub grid_gap_y: f32,
}

impl Layout {
    pub fn new(style: AltTabStyle, w: f32, h: f32, dpi: f32, count: usize) -> Self {
        let w = w.max(320.0);
        let h = h.max(240.0);
        let dpi = dpi.max(0.5).min(h / 360.0).min(w / 480.0).max(0.5);

        // Match the active monitor's aspect ratio (e.g. 16:9 -> 0.5625, 16:10 -> 0.625)
        // so full-screen/maximized windows fill the card 1:1 without zoom or letterboxing.
        let aspect = (h / w).clamp(0.5, 0.75);

        let mut grid_page_size = MAX_GRID_VISIBLE;
        let (width, height, center, grid_cols, grid_gap_x, grid_gap_y) = match style {
            AltTabStyle::OverviewGrid => {
                let visible = count.clamp(1, MAX_GRID_VISIBLE);
                let cols = match visible {
                    1 => 1,
                    2 => 2,
                    3..=6 => 3,
                    _ => 4,
                };
                let rows = visible.div_ceil(cols);
                let gap_x = (22.0 * dpi).round();
                let gap_y = (22.0 * dpi).round();
                let max_w = w * 0.84;
                let max_h = h * 0.72;
                let cell_w = ((max_w - gap_x * (cols.saturating_sub(1)) as f32) / cols as f32)
                    .clamp(120.0 * dpi, 420.0 * dpi);
                let cell_h = ((max_h - gap_y * (rows.saturating_sub(1)) as f32) / rows as f32)
                    .clamp(78.0 * dpi, 270.0 * dpi);
                let cw = cell_w.min(cell_h / aspect).round().max(96.0);
                let ch = (cw * aspect).round().max(64.0);
                // Minimum card sizes can push a full page off screen. Fit the
                // padded grid around its center and page by complete rows so
                // keyboard navigation and the projected cards use the same columns.
                let center = (w * 0.5, h * 0.46);
                let fit = |mid: f32, cell: f32, gap: f32| {
                    let available = (mid - grid_padding(dpi)) * 2.0;
                    (((available + gap) / (cell + gap)) as usize).max(1)
                };
                let cols = cols.min(fit(center.0, cw, gap_x));
                let rows = fit(center.1, ch, gap_y).min(MAX_GRID_VISIBLE / cols);
                grid_page_size = cols * rows;
                (cw, ch, center, cols, gap_x, gap_y)
            }
            AltTabStyle::ReflectiveDeck => {
                let cw = (w * 0.39).min(h * 0.74).round().max(160.0);
                let ch = (cw * aspect).round().max(100.0);
                (cw, ch, (w * 0.5, h * 0.39), 1, 0.0, 0.0)
            }
            _ => {
                let cw = (w * 0.42).min(h * 0.82).round().max(160.0);
                let ch = (cw * aspect).round().max(100.0);
                (cw, ch, (w * 0.5, h * 0.44), 1, 0.0, 0.0)
            }
        };

        let slot = (48.0 * dpi).min(w * 0.9 / count.max(1) as f32);
        let strip_left = (w - slot * count as f32) * 0.5;
        let strip_y = (center.1 + height * 0.5 + 91.0 * dpi).min(h - slot * 0.75 - 12.0 * dpi);
        Self {
            style,
            screen_w: w,
            screen_h: h,
            width,
            height,
            center,
            slot,
            strip_left,
            strip_y,
            strip_count: count,
            strip_direction: direction::direction(),
            dpi,
            grid_cols,
            grid_page_size,
            grid_gap_x,
            grid_gap_y,
        }
    }

    pub fn shows_bottom_strip(self) -> bool {
        self.style == AltTabStyle::CoverFlow
    }

    /// Card-local `(x, y, side, side)` bounds for the inline-end close (`×`) button.
    pub fn close_button_rect(self) -> (f32, f32, f32, f32) {
        let side = (26.0 * self.dpi).round().clamp(20.0, 32.0);
        let pad = (8.0 * self.dpi).round();
        let base_x = (self.width - side - pad).max(2.0);
        let x = opentaskbar_ui::direction::inline_offset(
            opentaskbar_ui::direction::direction(),
            self.width,
            side,
            base_x,
        );
        let y = pad.min((self.height - side).max(2.0));
        (x, y, side, side)
    }

    /// Cover Flow draws one icon per window, regardless of how many cards are loaded.
    /// Mirroring maps both from a window to its slot and from a slot back to a window.
    pub fn strip_column(self, index: usize) -> usize {
        direction::grid_col(self.strip_direction, index, self.strip_count)
    }

    pub fn icon_at(self, x: f32, y: f32) -> Option<usize> {
        if self.strip_count == 0 || !self.shows_bottom_strip() {
            return None;
        }
        let i = ((x - self.strip_left) / self.slot).floor();
        if i >= 0.0 && i < self.strip_count as f32 && (y - self.strip_y).abs() <= self.slot * 0.5 {
            Some(self.strip_column(i as usize))
        } else {
            None
        }
    }

    pub fn grid_window(self, count: usize, selected: usize) -> (usize, usize) {
        if count == 0 {
            return (0, 0);
        }
        let page = selected.min(count - 1) / self.grid_page_size;
        let start = page * self.grid_page_size;
        (start, (count - start).min(self.grid_page_size))
    }

    pub fn grid_cell_center(self, local_idx: usize, visible_len: usize) -> (f32, f32) {
        let cols = self.grid_cols.max(1).min(visible_len.max(1));
        let rows = visible_len.max(1).div_ceil(cols);
        let row = local_idx / cols;
        let col = local_idx % cols;
        let row_items = if row + 1 == rows {
            let rem = visible_len % cols;
            if rem == 0 { cols } else { rem }
        } else {
            cols
        };
        let cell_h = self.height;
        let row_w =
            row_items as f32 * self.width + row_items.saturating_sub(1) as f32 * self.grid_gap_x;
        let total_h = rows as f32 * cell_h + rows.saturating_sub(1) as f32 * self.grid_gap_y;
        let left = self.center.0 - row_w * 0.5;
        let top = self.center.1 - total_h * 0.5;
        let cx = left + col as f32 * (self.width + self.grid_gap_x) + self.width * 0.5;
        let cy = top + row as f32 * (cell_h + self.grid_gap_y) + self.height * 0.5;
        (cx, cy)
    }

    pub fn grid_container_rect(self, visible_len: usize) -> (f32, f32, f32, f32) {
        let cols = self.grid_cols.max(1).min(visible_len.max(1));
        let rows = visible_len.max(1).div_ceil(cols);
        let cell_h = self.height;
        let total_w = cols as f32 * self.width + cols.saturating_sub(1) as f32 * self.grid_gap_x;
        let total_h = rows as f32 * cell_h + rows.saturating_sub(1) as f32 * self.grid_gap_y;
        let pad = grid_padding(self.dpi);
        (
            self.center.0 - total_w * 0.5 - pad,
            self.center.1 - total_h * 0.5 - pad,
            total_w + pad * 2.0,
            total_h + pad * 2.0,
        )
    }

    pub fn cards(self, count: usize, selected: usize, offset: f32) -> Vec<(usize, Pose)> {
        if count == 0 || !self.style.uses_live_capture() {
            return Vec::new();
        }
        let selected = selected.min(count - 1);
        if self.style != AltTabStyle::OverviewGrid {
            return self.cards_3d(count, selected, offset);
        }
        let (start, len) = self.grid_window(count, selected);
        let focus_progress = (1.0 - offset.abs()).clamp(0.0, 1.0);
        let mut cards: Vec<(usize, Pose)> = (0..len)
            .map(|local| {
                let index = start + local;
                let (cx, cy) = self.grid_cell_center(local, len);
                let (scale, depth, lift, alpha) = if index == selected {
                    (
                        1.0 + 0.055 * focus_progress,
                        -0.04 * focus_progress,
                        -5.0 * self.dpi * focus_progress,
                        1.0,
                    )
                } else {
                    (0.96, 0.03, 0.0, 0.92)
                };
                let pose = Pose {
                    x: cx,
                    y: cy + lift,
                    depth,
                    yaw: 0.0,
                    scale,
                    alpha,
                    reflection_alpha: 0.0,
                };
                (index, pose)
            })
            .collect();
        cards.sort_by(|a, b| b.1.depth.total_cmp(&a.1.depth));
        cards
    }

    fn cards_3d(self, count: usize, selected: usize, offset: f32) -> Vec<(usize, Pose)> {
        let base = -offset.round() as isize;
        let side_cap: usize = if self.style == AltTabStyle::ReflectiveDeck {
            4
        } else {
            3
        };
        let half = (count / 2).min(side_cap) as isize;
        let max_cards = side_cap * 2 + 1;

        let mut cards = Vec::with_capacity(count.min(max_cards));
        for slot in (base - half)..=(base + half) {
            let index = (selected as isize + slot).rem_euclid(count as isize) as usize;
            let distance = slot as f32 + offset;
            if cards.len() >= max_cards || cards.iter().any(|&(i, _)| i == index) {
                continue;
            }
            if count > 1 && distance.abs() > count as f32 * 0.5 + 0.01 {
                continue;
            }
            cards.push((index, Pose::for_style(self, distance)));
        }
        // Guarantee the selected card is always present even for small counts.
        if !cards.iter().any(|&(i, _)| i == selected) {
            cards.push((selected, Pose::for_style(self, offset)));
        }
        cards.sort_by(|a, b| b.1.depth.total_cmp(&a.1.depth));
        cards
    }

    // ---- 2D & Radial styles (zero-WGC) ----

    fn icon_strip_slots(self, count: usize) -> (f32, f32, usize) {
        const MIN_SLOT: f32 = 28.0;
        let pad = (14.0 * self.dpi).round();
        let available = self.screen_w * 0.86 - pad * 2.0;
        let capacity = ((available / MIN_SLOT) as usize).max(1);
        let slot = (68.0 * self.dpi)
            .min(available / count.max(1) as f32)
            .max(MIN_SLOT);
        (pad, slot, count.min(capacity))
    }

    pub fn icon_strip_window(
        self,
        count: usize,
        first: usize,
        selected: usize,
    ) -> std::ops::Range<usize> {
        let (_, _, len) = self.icon_strip_slots(count);
        if len == 0 {
            return 0..0;
        }
        // Scroll only past an edge so hovering a visible icon never moves it
        // away from the pointer before the click.
        let selected = selected.min(count - 1);
        let first = first.clamp(
            (selected + 1).saturating_sub(len),
            selected.min(count - len),
        );
        first..first + len
    }

    pub fn icon_strip_metrics(self, count: usize) -> (f32, f32, f32, f32, f32, f32, f32) {
        let (pad, slot, len) = self.icon_strip_slots(count);
        let pill_w = slot * len.max(1) as f32 + pad * 2.0;
        let pill_h = slot + pad * 2.0;
        let pill_x = (self.screen_w - pill_w) * 0.5;
        let pill_y = self.screen_h * 0.46 - pill_h * 0.5;
        let start_x = pill_x + pad;
        let center_y = pill_y + pill_h * 0.5;
        (pill_x, pill_y, pill_w, pill_h, slot, start_x, center_y)
    }

    pub fn icon_strip_at(self, count: usize, first: usize, x: f32, y: f32) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let (_, pill_y, _, pill_h, slot, start_x, _) = self.icon_strip_metrics(count);
        if y < pill_y || y > pill_y + pill_h {
            return None;
        }
        let idx = ((x - start_x) / slot).floor();
        let (_, _, len) = self.icon_strip_slots(count);
        (idx >= 0.0 && idx < len.min(count.saturating_sub(first)) as f32)
            .then(|| first + idx as usize)
    }

    pub fn radial_window(self, count: usize, selected: usize) -> (usize, usize) {
        const MAX_SLICES: usize = 16;
        if count == 0 {
            return (0, 0);
        }
        if count <= MAX_SLICES {
            return (0, count);
        }
        let sel = selected.min(count - 1);
        let page = sel / MAX_SLICES;
        let start = page * MAX_SLICES;
        let len = (count - start).min(MAX_SLICES);
        (start, len)
    }

    pub fn radial_metrics(self, count: usize, selected: usize) -> (f32, f32, f32, f32, usize) {
        let (_, slices) = self.radial_window(count, selected);
        let r_outer = (self.screen_w.min(self.screen_h) * 0.31)
            .clamp(160.0 * self.dpi, 320.0 * self.dpi)
            .round();
        let r_inner = (r_outer * 0.42).round();
        (
            self.screen_w * 0.5,
            self.screen_h * 0.5,
            r_inner,
            r_outer,
            slices.max(1),
        )
    }

    pub fn radial_slice_center(
        self,
        count: usize,
        selected: usize,
        local_idx: usize,
    ) -> (f32, f32) {
        let (cx, cy, r_inner, r_outer, slices) = self.radial_metrics(count, selected);
        let step = TAU / slices as f32;
        let angle = -FRAC_PI_2 + local_idx as f32 * step;
        let r_mid = (r_inner + r_outer) * 0.5;
        (cx + r_mid * angle.cos(), cy + r_mid * angle.sin())
    }

    pub fn radial_slice_at(self, count: usize, selected: usize, x: f32, y: f32) -> Option<usize> {
        let (start, len) = self.radial_window(count, selected);
        if len == 0 {
            return None;
        }
        let (cx, cy, r_inner, _r_outer, slices) = self.radial_metrics(count, selected);
        let dx = x - cx;
        let dy = y - cy;
        let radius = dx.hypot(dy);
        // Only exclude the center hub dead zone; the entire outer area extending
        // from each pie wedge maps to that slice for effortless radial flicking.
        if radius < r_inner * 0.85 {
            return None;
        }
        if slices == 1 {
            return Some(start);
        }
        let step = TAU / slices as f32;
        let angle = dy.atan2(dx);
        let rel = (angle + FRAC_PI_2 + step * 0.5).rem_euclid(TAU);
        let local = ((rel / step).floor() as usize).min(len - 1);
        Some(start + local)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pose {
    pub x: f32,
    pub y: f32,
    pub depth: f32,
    pub yaw: f32,
    pub scale: f32,
    pub alpha: f32,
    pub reflection_alpha: f32,
}

impl Pose {
    pub fn for_style(layout: Layout, distance: f32) -> Self {
        let (cx, cy) = layout.center;
        let mut p = Self {
            x: cx,
            y: cy,
            depth: 0.0,
            yaw: 0.0,
            scale: 1.0,
            alpha: 1.0,
            reflection_alpha: 0.0,
        };
        let d = distance.abs();
        let w = layout.width;

        // Side cards stay nearly opaque: they sit on the live desktop, not on a
        // dark backdrop, so a strong fade would let other windows show through.
        match layout.style {
            AltTabStyle::CoverFlow => {
                let side = d.min(1.0);
                let spread = side * 0.67 + (d - 1.0).max(0.0) * 0.18;
                p.yaw = distance.clamp(-1.0, 1.0) * 46_f32.to_radians();
                p.depth = 0.14 * d;
                p.scale = 1.0 - 0.13 * side;
                p.x = cx + w * spread * distance.signum();
                p.alpha = (1.0 - 0.06 * d).max(0.75);
            }
            AltTabStyle::ReflectiveDeck => {
                let side = d.min(1.0);
                let spread = side * 0.58 + (d - 1.0).max(0.0) * 0.13;
                p.yaw = distance.clamp(-1.0, 1.0) * 62_f32.to_radians();
                p.depth = 0.16 * d;
                p.scale = (0.96 - 0.14 * side - 0.03 * (d - 1.0).max(0.0)).max(0.55);
                p.x = cx + w * spread * distance.signum();
                p.alpha = (1.0 - 0.06 * d).max(0.75);
                p.reflection_alpha = (0.45 / (1.0 + d * 0.4)).max(0.12);
            }
            AltTabStyle::OverviewGrid | AltTabStyle::IconStrip | AltTabStyle::RadialWheel => {}
        }
        p
    }

    /// DirectComposition row-vector 4x4 projection around the card center:
    /// `M = Translate(-center) * Scale * Ry(yaw) * Perspective(focal) * Translate(x, y)`.
    pub fn matrix(self, layout: Layout) -> Matrix4x4 {
        let s = self.scale.max(0.01);
        let focal = (layout.width * 1.6).max(320.0);
        let inv_f = 1.0 / focal;

        let t_neg = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [-layout.width * 0.5, -layout.height * 0.5, 0.0, 1.0],
        ];
        let scale = [
            [s, 0.0, 0.0, 0.0],
            [0.0, s, 0.0, 0.0],
            [0.0, 0.0, s, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let (sy, cy) = self.yaw.sin_cos();
        let ry = [
            [cy, 0.0, sy, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-sy, 0.0, cy, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let persp = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, inv_f],
            [0.0, 0.0, 0.0, (1.0 + self.depth).max(0.25)],
        ];
        let t_xy = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [self.x, self.y, 0.0, 1.0],
        ];

        let m = mat_mul(mat_mul(mat_mul(mat_mul(t_neg, scale), ry), persp), t_xy);

        Matrix4x4 {
            M11: m[0][0],
            M12: m[0][1],
            M13: m[0][2],
            M14: m[0][3],
            M21: m[1][0],
            M22: m[1][1],
            M23: m[1][2],
            M24: m[1][3],
            M31: m[2][0],
            M32: m[2][1],
            M33: m[2][2],
            M34: m[2][3],
            M41: m[3][0],
            M42: m[3][1],
            M43: m[3][2],
            M44: m[3][3],
        }
    }

    #[cfg(test)]
    pub fn project_point(self, layout: Layout, u: f32, v: f32) -> Option<(f32, f32)> {
        let m = self.matrix(layout);
        project_with_matrix(m, u, v)
    }

    #[cfg(test)]
    pub fn projected_center(self, layout: Layout) -> Option<(f32, f32)> {
        self.project_point(layout, layout.width * 0.5, layout.height * 0.5)
    }

    /// Exact 2D projected-quad point-in-polygon hit-testing.
    pub fn contains(self, layout: Layout, x: f32, y: f32) -> bool {
        self.contains_local_rect(layout, [0.0, 0.0, layout.width, layout.height], x, y)
    }

    /// Exact 2D projected-quad hit-testing for the card's top-right close button.
    pub fn contains_close_button(self, layout: Layout, x: f32, y: f32) -> bool {
        let (bx, by, bw, bh) = layout.close_button_rect();
        self.contains_local_rect(layout, [bx, by, bx + bw, by + bh], x, y)
    }

    fn contains_local_rect(self, layout: Layout, local: [f32; 4], x: f32, y: f32) -> bool {
        let [u0, v0, u1, v1] = local;
        let m = self.matrix(layout);
        let (Some(p0), Some(p1), Some(p2), Some(p3)) = (
            project_with_matrix(m, u0, v0),
            project_with_matrix(m, u1, v0),
            project_with_matrix(m, u1, v1),
            project_with_matrix(m, u0, v1),
        ) else {
            return false;
        };
        let quad = [p0, p1, p2, p3];
        let mut has_pos = false;
        let mut has_neg = false;
        let mut area2 = 0.0f32;
        for i in 0..4 {
            let a = quad[i];
            let b = quad[(i + 1) % 4];
            area2 += a.0 * b.1 - b.0 * a.1;
            let cross = (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0);
            if cross > 1e-4 {
                has_pos = true;
            } else if cross < -1e-4 {
                has_neg = true;
            }
        }
        area2.abs() > 1.0 && !(has_pos && has_neg)
    }
}

fn mat_mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0f32; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            out[r][c] =
                a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c] + a[r][3] * b[3][c];
        }
    }
    out
}

fn project_with_matrix(m: Matrix4x4, u: f32, v: f32) -> Option<(f32, f32)> {
    let w = u * m.M14 + v * m.M24 + m.M44;
    if !w.is_finite() || w <= 0.05 {
        return None;
    }
    let px = (u * m.M11 + v * m.M21 + m.M41) / w;
    let py = (u * m.M12 + v * m.M22 + m.M42) / w;
    (px.is_finite() && py.is_finite()).then_some((px, py))
}

#[cfg(test)]
fn matrix_is_finite(m: Matrix4x4) -> bool {
    [
        m.M11, m.M12, m.M13, m.M14, m.M21, m.M22, m.M23, m.M24, m.M31, m.M32, m.M33, m.M34, m.M41,
        m.M42, m.M43, m.M44,
    ]
    .iter()
    .all(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_and_empty_or_single_windows() {
        for step in [
            Move::Next,
            Move::Previous,
            Move::Up,
            Move::Down,
            Move::Home,
            Move::End,
        ] {
            assert_eq!(select(0, None, step), None);
            assert_eq!(select(1, Some(0), step), Some(0));
        }
        assert_eq!(select(4, Some(3), Move::Next), Some(0));
        assert_eq!(select(4, Some(0), Move::Previous), Some(3));
        assert_eq!(select(4, None, Move::Next), Some(0));
        assert_eq!(select(4, None, Move::Previous), Some(3));
    }

    #[test]
    fn grid_up_down_stepping_wraps_by_column() {
        let style = AltTabStyle::OverviewGrid;
        // 10 items in 4 columns:
        // row 0: 0 1 2 3
        // row 1: 4 5 6 7
        // row 2: 8 9
        assert_eq!(select_for_style(style, 10, Some(0), Move::Down, 4), Some(4));
        assert_eq!(select_for_style(style, 10, Some(4), Move::Down, 4), Some(8));
        assert_eq!(select_for_style(style, 10, Some(8), Move::Down, 4), Some(0));
        assert_eq!(select_for_style(style, 10, Some(6), Move::Down, 4), Some(2));
        assert_eq!(select_for_style(style, 10, Some(2), Move::Up, 4), Some(6));
        assert_eq!(select_for_style(style, 10, Some(0), Move::Up, 4), Some(8));
        assert_eq!(select_for_style(style, 10, Some(5), Move::Up, 4), Some(1));
    }

    #[test]
    fn overview_pages_keep_focused_cards_and_close_buttons_on_screen() {
        let count = 33;
        let style = AltTabStyle::OverviewGrid;
        for (w, h, dpi) in [
            (1024.0, 768.0, 2.0),
            (768.0, 1024.0, 1.5),
            (320.0, 240.0, 1.0),
        ] {
            let l = Layout::new(style, w, h, dpi, count);
            for selected in 0..count {
                let (start, len) = l.grid_window(count, selected);
                assert_eq!(start % l.grid_cols, 0);
                assert!((start..start + len).contains(&selected));
                let cards = l.cards(count, selected, 0.0);
                assert_eq!(cards.len(), len);
                let (_, pose) = cards.iter().find(|(i, _)| *i == selected).unwrap();
                for u in [0.0, l.width] {
                    for v in [0.0, l.height] {
                        let (x, y) = pose.project_point(l, u, v).unwrap();
                        assert!((0.0..=w).contains(&x) && (0.0..=h).contains(&y), "{x}, {y}");
                    }
                }
                let (x, y, bw, bh) = l.close_button_rect();
                let (cx, cy) = pose.project_point(l, x + bw * 0.5, y + bh * 0.5).unwrap();
                assert!(pose.contains_close_button(l, cx, cy));
            }
        }

        let roomy = Layout::new(style, 1920.0, 1080.0, 1.0, count);
        assert_eq!(roomy.grid_window(count, 15), (0, 16));
        assert_eq!(roomy.grid_window(count, 16), (16, 16));
        assert_eq!(roomy.grid_window(count, 32), (32, 1));
    }

    #[test]
    fn perspective_is_symmetric_and_hit_testing_uses_the_projection() {
        let l = Layout::new(AltTabStyle::CoverFlow, 1920.0, 1080.0, 1.0, 7);
        let mut previous = Pose::for_style(l, 0.0);
        assert_eq!(previous.yaw, 0.0);
        assert!((previous.matrix(l).M44 - 1.0).abs() < 1e-5);
        for d in [1.0, 2.0, 3.0] {
            let left = Pose::for_style(l, -d);
            let right = Pose::for_style(l, d);
            assert_eq!(left.yaw, -right.yaw);
            assert!((38.0..=52.0).contains(&right.yaw.to_degrees()));
            assert!(right.depth > previous.depth && right.alpha < previous.alpha);
            assert!(right.contains(l, right.x, l.center.1));
            assert!(!right.contains(l, l.center.0, l.center.1));
            assert!((right.matrix(l).M14 + left.matrix(l).M14).abs() < 1e-6);
            previous = right;
        }
    }

    #[test]
    fn cover_flow_focus_and_hit_testing_use_the_entire_mirrored_strip() {
        let count = 10;
        let mut l = Layout::new(AltTabStyle::CoverFlow, 1920.0, 1080.0, 1.0, count);
        assert_eq!(l.cards(count, 8, 0.0).len(), 7);
        for dir in [Direction::Ltr, Direction::Rtl] {
            l.strip_direction = dir;
            for i in 0..count {
                let col = if dir.is_rtl() { count - 1 - i } else { i };
                assert_eq!(l.strip_column(i), col);
                let left = l.strip_left + col as f32 * l.slot;
                assert_eq!(l.icon_at(left + l.slot * 0.5, l.strip_y), Some(i));
            }
        }
    }

    #[test]
    fn strip_and_visible_stack_are_bounded() {
        for count in [0, 1, 2, 6, 7, 200] {
            let mut l = Layout::new(AltTabStyle::CoverFlow, 1280.0, 720.0, 1.5, count);
            l.strip_direction = Direction::Ltr;
            let cards = l.cards(count, 0, 0.0);
            assert_eq!(cards.len(), count.min(7));
            for i in 0..count {
                let x = l.strip_left + (i as f32 + 0.5) * l.slot;
                assert_eq!(l.icon_at(x, l.strip_y), Some(i));
            }
            assert_eq!(l.icon_at(0.0, l.strip_y), None);
        }
    }

    #[test]
    fn long_icon_strip_keeps_clickable_icons_on_screen() {
        let count = 40;
        let layout = Layout::new(AltTabStyle::IconStrip, 1024.0, 768.0, 1.0, count);
        let (left, _, width, _, slot, start_x, cy) = layout.icon_strip_metrics(count);
        assert!(left >= 0.0 && left + width <= layout.screen_w);
        assert!(slot >= 28.0);
        assert_eq!(
            layout.icon_strip_at(count, 0, start_x + slot * 0.5, cy),
            Some(0)
        );
        assert_eq!(layout.icon_strip_at(count, 0, start_x - 1.0, cy), None);
        assert_eq!(layout.icon_strip_window(0, 0, 0), 0..0);

        let mut first = 0;
        for selected in [0, 29, 30, 39, 22, 9, 0, 39] {
            let visible = layout.icon_strip_window(count, first, selected);
            assert!(visible.contains(&selected));
            assert_eq!(visible.len(), 30);
            first = visible.start;
            let right = start_x + slot * visible.len() as f32;
            assert!(right <= layout.screen_w);
            assert_eq!(layout.icon_strip_at(count, first, right, cy), None);
            for (local, index) in visible.clone().enumerate() {
                let x = start_x + (local as f32 + 0.5) * slot;
                assert_eq!(layout.icon_strip_at(count, first, x, cy), Some(index));
                assert_eq!(layout.icon_strip_window(count, first, index), visible);
            }
        }
    }

    #[test]
    fn every_style_has_finite_matrices_bounded_counts_and_center_hit_tests() {
        for style in AltTabStyle::ALL {
            for count in [0usize, 1, 2, 7, 30] {
                let layout = Layout::new(style, 1920.0, 1080.0, 1.25, count);
                let selected = if count == 0 { 0 } else { count / 2 };
                if style.uses_live_capture() {
                    for offset in [0.0f32, 0.45, -0.45] {
                        let cards = layout.cards(count, selected, offset);
                        if count == 0 {
                            assert!(
                                cards.is_empty(),
                                "{style:?} should yield 0 cards for count=0"
                            );
                            continue;
                        }
                        assert!(
                            !cards.is_empty() && cards.len() <= 20,
                            "{style:?} count={count} yielded unbounded cards={}",
                            cards.len()
                        );
                        for &(_, pose) in &cards {
                            let m = pose.matrix(layout);
                            assert!(
                                matrix_is_finite(m),
                                "{style:?} produced non-finite matrix for count={count} offset={offset}"
                            );
                        }
                        if offset == 0.0 {
                            let (_, active_pose) = cards
                                .iter()
                                .copied()
                                .find(|&(idx, _)| idx == selected)
                                .unwrap_or_else(|| {
                                    panic!(
                                        "{style:?} missing selected={selected} for count={count}"
                                    )
                                });
                            let (px, py) =
                                active_pose.projected_center(layout).unwrap_or_else(|| {
                                    panic!("{style:?} active card failed projection")
                                });
                            assert!(
                                active_pose.contains(layout, px, py),
                                "{style:?} active card center ({px}, {py}) failed hit-test"
                            );
                            if style == AltTabStyle::ReflectiveDeck {
                                assert!(active_pose.reflection_alpha > 0.1);
                            } else {
                                assert_eq!(active_pose.reflection_alpha, 0.0);
                            }
                        }
                    }
                } else {
                    assert!(
                        layout.cards(count, selected, 0.0).is_empty(),
                        "non-capture style {style:?} must not emit live-capture cards"
                    );
                    if count > 0 {
                        match style {
                            AltTabStyle::IconStrip => {
                                let (_, _, _, _, slot, start_x, cy) =
                                    layout.icon_strip_metrics(count);
                                let hit = layout.icon_strip_at(
                                    count,
                                    0,
                                    start_x + (selected as f32 + 0.5) * slot,
                                    cy,
                                );
                                assert_eq!(hit, Some(selected));
                            }
                            AltTabStyle::RadialWheel => {
                                let (start, len) = layout.radial_window(count, selected);
                                assert!(len <= 16);
                                let (cx, cy, _, _, _) = layout.radial_metrics(count, selected);
                                // Center hub must not report a slice.
                                assert_eq!(layout.radial_slice_at(count, selected, cx, cy), None);
                                for local in 0..len {
                                    let (sx, sy) =
                                        layout.radial_slice_center(count, selected, local);
                                    assert_eq!(
                                        layout.radial_slice_at(count, selected, sx, sy),
                                        Some(start + local)
                                    );
                                }
                            }
                            _ => unreachable!(),
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn spring_converges_independently_of_frame_rate() {
        let mut a = Spring::default();
        let mut b = Spring::default();
        a.shift(Move::Next);
        b.shift(Move::Next);
        a.tick(0.1);
        for _ in 0..12 {
            b.tick(1.0 / 120.0);
        }
        assert!((a.offset - b.offset).abs() < 0.0001);
        b.shift(Move::Previous);
        b.tick(1.0);
        assert_eq!(b.offset, 0.0);
    }
}
