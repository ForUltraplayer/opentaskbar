use windows_numerics::Matrix4x4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Move {
    Next,
    Previous,
    Home,
    End,
}

pub(super) fn select(count: usize, current: Option<usize>, step: Move) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match step {
        Move::Next => current.map_or(0, |i| (i + 1) % count),
        Move::Previous => current.filter(|&i| i > 0).map_or(last, |i| i - 1),
        Move::Home => 0,
        Move::End => last,
    })
}

/// Distance remaining to the selected slot, in cards. A change of selection
/// shifts the origin, so even the last-to-first transition travels one slot.
#[derive(Default)]
pub(super) struct Spring {
    pub offset: f32,
    velocity: f32,
}

impl Spring {
    pub fn shift(&mut self, step: Move) {
        match step {
            Move::Next => self.offset += 1.0,
            Move::Previous => self.offset -= 1.0,
            Move::Home | Move::End => *self = Self::default(),
        }
    }

    pub fn tick(&mut self, seconds: f32) {
        // Analytic solution for a critically damped spring, independent of timer jitter.
        const RATE: f32 = 24.0;
        let decay = (-RATE * seconds).exp();
        let drift = (self.velocity + RATE * self.offset) * seconds;
        self.offset = (self.offset + drift) * decay;
        self.velocity = (self.velocity - RATE * drift) * decay;
        if self.offset.abs() < 0.001 && self.velocity.abs() < 0.025 {
            *self = Self::default();
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub width: f32,
    pub height: f32,
    pub center: (f32, f32),
    pub slot: f32,
    pub strip_left: f32,
    pub strip_y: f32,
    pub dpi: f32,
}

impl Layout {
    pub fn new(w: f32, h: f32, dpi: f32, count: usize) -> Self {
        let dpi = dpi.min(h / 360.0).min(w / 480.0);
        let width = (w * 0.42).min(h * 0.82).round();
        let height = (width * 0.625).round();
        let center = (w * 0.5, h * 0.44);
        let slot = (48.0 * dpi).min(w * 0.9 / count.max(1) as f32);
        Self {
            width,
            height,
            center,
            slot,
            dpi,
            strip_left: (w - slot * count as f32) * 0.5,
            strip_y: center.1 + height * 0.5 + 91.0 * dpi,
        }
    }

    pub fn icon_at(self, count: usize, x: f32, y: f32) -> Option<usize> {
        let i = ((x - self.strip_left) / self.slot).floor();
        (i >= 0.0 && i < count as f32 && (y - self.strip_y).abs() <= self.slot * 0.5)
            .then_some(i as usize)
    }

    pub fn cards(self, count: usize, selected: usize, offset: f32) -> Vec<(usize, Pose)> {
        let mut cards = Vec::with_capacity(count.min(7));
        if count == 0 {
            return cards;
        }
        let base = -offset.round() as isize;
        let half = (count / 2).min(3) as isize;
        for slot in base - half..=base + half {
            let index = (selected as isize + slot).rem_euclid(count as isize) as usize;
            let distance = slot as f32 + offset;
            if distance.abs() > count as f32 * 0.5 || cards.iter().any(|&(i, _)| i == index) {
                continue;
            }
            cards.push((index, Pose::new(self, distance)));
        }
        cards.sort_by(|a, b| b.1.depth.total_cmp(&a.1.depth));
        cards
    }
}

#[derive(Clone, Copy)]
pub(super) struct Pose {
    yaw: f32,
    depth: f32,
    scale: f32,
    x: f32,
    pub alpha: f32,
}

impl Pose {
    fn new(layout: Layout, distance: f32) -> Self {
        let d = distance.abs();
        let side = d.min(1.0);
        let spread = side * 0.67 + (d - 1.0).max(0.0) * 0.18;
        Self {
            yaw: distance.clamp(-1.0, 1.0) * 46_f32.to_radians(),
            depth: 0.14 * d,
            scale: 1.0 - 0.13 * side,
            x: layout.center.0 + layout.width * spread * distance.signum(),
            alpha: 1.0 / (1.0 + d * 0.48),
        }
    }

    /// Rotate about the card centre, then project with w = 1 + z / focal_length.
    /// DirectComposition uses row vectors. The last column carries perspective.
    pub fn matrix(self, layout: Layout) -> Matrix4x4 {
        let a = self.scale * self.yaw.cos();
        let p = self.scale * self.yaw.sin() / (layout.width * 1.6);
        let w = 1.0 + self.depth - p * layout.width * 0.5;
        let y = layout.center.1;
        Matrix4x4 {
            M11: a + self.x * p,
            M12: y * p,
            M14: p,
            M22: self.scale,
            M33: 1.0,
            M41: self.x * w - a * layout.width * 0.5,
            M42: y * w - self.scale * layout.height * 0.5,
            M44: w,
            ..Matrix4x4::default()
        }
    }

    pub fn contains(self, layout: Layout, x: f32, y: f32) -> bool {
        let m = self.matrix(layout);
        let u = (x * m.M44 - m.M41) / (m.M11 - x * m.M14);
        let v = (y * (u * m.M14 + m.M44) - u * m.M12 - m.M42) / m.M22;
        (0.0..=layout.width).contains(&u) && (0.0..=layout.height).contains(&v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_and_empty_or_single_windows() {
        for step in [Move::Next, Move::Previous, Move::Home, Move::End] {
            assert_eq!(select(0, None, step), None);
            assert_eq!(select(1, Some(0), step), Some(0));
        }
        assert_eq!(select(4, Some(3), Move::Next), Some(0));
        assert_eq!(select(4, Some(0), Move::Previous), Some(3));
        assert_eq!(select(4, None, Move::Next), Some(0));
        assert_eq!(select(4, None, Move::Previous), Some(3));
    }

    #[test]
    fn perspective_is_symmetric_and_hit_testing_uses_the_projection() {
        let l = Layout::new(1920.0, 1080.0, 1.0, 7);
        let mut previous = Pose::new(l, 0.0);
        assert_eq!(previous.yaw, 0.0);
        assert_eq!(previous.matrix(l).M44, 1.0);
        for d in [1.0, 2.0, 3.0] {
            let left = Pose::new(l, -d);
            let right = Pose::new(l, d);
            assert_eq!(left.yaw, -right.yaw);
            assert!((38.0..=52.0).contains(&right.yaw.to_degrees()));
            assert!(right.depth > previous.depth && right.alpha < previous.alpha);
            assert!(right.contains(l, right.x, l.center.1));
            assert!(!right.contains(l, l.center.0, l.center.1));
            assert_eq!(right.matrix(l).M14, -left.matrix(l).M14);
            previous = right;
        }
    }

    #[test]
    fn strip_and_visible_stack_are_bounded() {
        for count in [0, 1, 2, 6, 7, 200] {
            let l = Layout::new(1280.0, 720.0, 1.5, count);
            let cards = l.cards(count, 0, 0.0);
            assert_eq!(cards.len(), count.min(7));
            for i in 0..count {
                let x = l.strip_left + (i as f32 + 0.5) * l.slot;
                assert_eq!(l.icon_at(count, x, l.strip_y), Some(i));
            }
            assert_eq!(l.icon_at(count, 0.0, l.strip_y), None);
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
