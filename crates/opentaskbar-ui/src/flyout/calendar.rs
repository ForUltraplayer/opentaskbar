//! A clock flyout shows six consecutive weeks. While a row is sliding out
//! the next one is already visible, so it also needs dates, dots and hits.
use super::{FlyoutBlock, FlyoutSpec, HitTarget, RECT, flyout_pad_dips, rect_i32};
use opentaskbar_core::{civil_from_days, days_from_civil};

pub(super) const ROWS: i32 = 6;
pub(super) const ROW_DIP: f32 = 40.0;
pub(super) const DAYS: u32 = ROWS as u32 * 7;
const FIRST_YEAR: i32 = 1970;
const LAST_YEAR: i32 = 2100;

/// The first displayed week, aligned to the system's first weekday.
/// Civil day arithmetic avoids skipping or repeating a day at DST changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarWeeks {
    first: i32,
}

impl CalendarWeeks {
    /// Includes the incoming row clipped at the bottom during a scroll.
    pub const CELLS: u32 = DAYS + 7;

    #[must_use]
    pub fn for_month(year: i32, month: u32, first_weekday: u32) -> Self {
        let year = year.clamp(FIRST_YEAR, LAST_YEAR);
        let day = days_from_civil(year.into(), month.clamp(1, 12).into(), 1) as i32;
        // Day zero (1970-01-01) was Thursday, weekday 4.
        let leading = (day + 4 - (first_weekday % 7) as i32).rem_euclid(7);
        Self {
            first: day - leading,
        }
        .shifted(0)
    }

    #[must_use]
    pub fn first_weekday(self) -> u32 {
        (self.first + 4).rem_euclid(7) as u32
    }

    #[must_use]
    pub fn shifted(self, weeks: i32) -> Self {
        // At either end retain the entire week containing the last valid day.
        let start = (self.first + 6).rem_euclid(7) - 6;
        let last = days_from_civil(LAST_YEAR.into(), 12, 31) as i32;
        let end = last - (last - start).rem_euclid(7) - (ROWS - 1) * 7;
        let first = self.first.saturating_add(weeks.saturating_mul(7));
        Self {
            first: first.clamp(start, end),
        }
    }

    fn civil_day(self, cell: u32) -> (i32, u32, u32) {
        let (y, m, d) = civil_from_days(i64::from(self.first) + i64::from(cell));
        (y as i32, m as u32, d as u32)
    }

    #[must_use]
    pub fn date(self, cell: u32) -> Option<(i32, u32, u32)> {
        if cell >= Self::CELLS {
            return None;
        }
        let date = self.civil_day(cell);
        (FIRST_YEAR..=LAST_YEAR).contains(&date.0).then_some(date)
    }

    /// Follow the middle of the viewport, independently of the notes selection.
    #[must_use]
    pub fn month(self) -> (i32, u32) {
        let (year, month, _) = self.civil_day(DAYS / 2);
        (year, month)
    }

    /// Month arrows and the painted title share the same midpoint during motion.
    pub(super) fn nearest(self, offset: i32, row_height: i32) -> Self {
        if offset * 2 >= row_height {
            self.shifted(1)
        } else {
            self
        }
    }
}

/// Layout and hit testing share the same rounded dimensions at fractional DPI.
#[derive(Clone, Copy)]
pub(super) struct DayGrid {
    pub(super) weeks: CalendarWeeks,
    pub(super) bounds: RECT,
    pub(super) row_h: i32,
    pub(super) cell_w: i32,
    base: u32,
    inset: i32,
    hit_h: i32,
}

impl DayGrid {
    pub(super) fn new(
        weeks: CalendarWeeks,
        base: u32,
        left: i32,
        top: i32,
        width: i32,
        dpi: f32,
    ) -> Self {
        let row_h = ((ROW_DIP * dpi).round() as i32).max(1);
        Self {
            weeks,
            base,
            bounds: rect_i32(left, top, left + width, top + ROWS * row_h),
            row_h,
            cell_w: (width / 7).max(1),
            inset: (2.0 * dpi).round() as i32,
            hit_h: (36.0 * dpi).round() as i32,
        }
    }

    pub(super) fn target(self, cell: u32, offset: i32) -> Option<HitTarget> {
        self.weeks.date(cell)?;
        let x = self.bounds.left + (cell % 7) as i32 * self.cell_w;
        let y = self.bounds.top + (cell / 7) as i32 * self.row_h - offset;
        let top = y.max(self.bounds.top);
        let bottom = (y + self.hit_h).min(self.bounds.bottom);
        (top < bottom).then(|| {
            HitTarget::click(
                self.base + cell,
                rect_i32(x + self.inset, top, x + self.cell_w - self.inset, bottom),
            )
        })
    }

    /// Also covers the gaps between targets, so the wheel never leaks through
    /// to the notes panel as the pointer passes over a gap.
    pub(super) fn contains(self, x: i32, y: i32) -> bool {
        super::pt_in_rect(&self.bounds, x, y)
    }

    pub(super) fn hit(self, x: i32, y: i32, offset: i32) -> Option<HitTarget> {
        if !self.contains(x, y) {
            return None;
        }
        let col = (x - self.bounds.left) / self.cell_w;
        let row = (y - self.bounds.top + offset) / self.row_h;
        if col >= 7 {
            return None;
        }
        self.target((row * 7 + col) as u32, offset)
            .filter(|t| super::pt_in_rect(&t.rect, x, y))
    }

    pub(super) fn for_clock(spec: &FlyoutSpec, top: i32, width: i32, dpi: f32) -> Option<Self> {
        let [
            hero @ FlyoutBlock::ClockHero { .. },
            FlyoutBlock::CalendarGrid {
                weeks,
                day_id_base,
                view: super::CalendarView::Days,
                ..
            },
            ..,
        ] = spec.blocks.as_slice()
        else {
            return None;
        };
        let s = |v: f32| (v * dpi).round() as i32;
        let pad = s(flyout_pad_dips(spec));
        let width = (width - 2 * pad).max(s(120.0));
        let y = top + super::block_height_px_for_width(hero, dpi, width) + Self::header_h(dpi);
        Some(Self::new(*weeks, *day_id_base, pad, y, width, dpi))
    }

    pub(super) fn header_h(dpi: f32) -> i32 {
        let s = |v: f32| (v * dpi).round() as i32;
        s(34.0) + s(16.0) + s(32.0)
    }
}

/// Pixel motion is local to one row. The widget receives a new range only
/// when the leading week actually changes, never on every animation frame.
#[derive(Default)]
pub(crate) struct CalendarScroll {
    remainder: i32,
    pending: i32,
    position: f32,
    /// Touch begins over the dates, then stays with them until release.
    pub(super) touch_y: Option<f32>,
}

impl CalendarScroll {
    pub(super) fn offset(&self) -> i32 {
        self.position.round() as i32
    }

    pub(super) fn moving(&self) -> bool {
        self.touch_y.is_none() && (self.pending != 0 || self.position != 0.0)
    }

    /// Positive Win32 wheel deltas reveal earlier dates. Retain partial
    /// detents from precision wheels and touchpads, including on reversal.
    pub(super) fn wheel(&mut self, weeks: CalendarWeeks, delta: i32) {
        const DETENT: i32 = 120;
        self.remainder -= delta;
        let requested = self.pending + self.remainder / DETENT;
        self.remainder %= DETENT;
        self.pending = (weeks.shifted(requested).first - weeks.first) / 7;
        if self.pending != requested {
            self.remainder = 0;
        }
    }

    /// Follow a finger directly, then settle to the nearest week when it lifts.
    pub(super) fn pan(&mut self, grid: DayGrid, dy: f32) -> CalendarWeeks {
        self.remainder = 0;
        self.position -= dy * grid.row_h as f32 / ROW_DIP;
        let crossed = self.offset().div_euclid(grid.row_h);
        let weeks = grid.weeks.shifted(crossed);
        self.position -= (crossed * grid.row_h) as f32;
        if (weeks.first - grid.weeks.first) / 7 != crossed || weeks.shifted(1) == weeks {
            self.position = 0.0;
        }
        self.pending = i32::from(self.offset() * 2 >= grid.row_h);
        weeks
    }

    pub(super) fn step(&mut self, grid: DayGrid, dt: Option<f32>) -> CalendarWeeks {
        let target = (self.pending * grid.row_h) as f32;
        let px = if let Some(dt) = dt {
            super::input::step_smooth_scroll(&mut self.position, target, dt).0
        } else {
            self.position = target;
            self.offset()
        };
        // For a partial step upwards the preceding week is visible immediately.
        let crossed = px.div_euclid(grid.row_h);
        self.position -= (crossed * grid.row_h) as f32;
        self.pending -= crossed;
        grid.weeks.shifted(crossed)
    }
}
