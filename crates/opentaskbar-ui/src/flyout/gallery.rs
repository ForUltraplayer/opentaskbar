//! Model and geometry for the redesigned gallery panels (weather, markets,
//! analytics, developer activity and small utility panels).
//!
//! A panel opens with [`GalleryItem::Surface`] and stacks items with an explicit
//! gap after each one. Layout, hit testing and paint all read the same
//! measurements from this module.
use opentaskbar_design::Rgb;

use super::layout::wrapped_text_rows_for;
use super::{HitTarget, rect_i32};

/// Background of a gallery panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GallerySurface {
    Neutral,
    Weather,
    Crypto,
    Currency,
    Stock,
    Analytics,
    Awake,
}

/// Text color role inside a gallery panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GalleryInk {
    Text,
    Sub,
    Tint(Rgb),
}

/// One styled text run.
#[derive(Debug, Clone, PartialEq)]
pub struct GalleryText {
    pub text: String,
    pub size: f32,
    pub semibold: bool,
    pub ink: GalleryInk,
}

impl GalleryText {
    #[must_use]
    pub fn new(text: impl Into<String>, size: f32, semibold: bool, ink: GalleryInk) -> Self {
        Self {
            text: text.into(),
            size,
            semibold,
            ink,
        }
    }
}

/// Leading mark of a [`GalleryItem::Market`] head.
#[derive(Debug, Clone, PartialEq)]
pub enum GalleryBadge {
    Coin { symbol: String, fill: Rgb, ink: Rgb },
    Glyph { glyph: u16, tone: Rgb },
}

/// Drop-down selector. Options render inline below the control while `open`.
#[derive(Debug, Clone, PartialEq)]
pub struct GallerySelect {
    pub id: u32,
    pub value: String,
    pub width: f32,
    pub options: Vec<(u32, String, bool)>,
    pub open: bool,
}

/// One secondary quote line under a market chart.
#[derive(Debug, Clone, PartialEq)]
pub struct GalleryQuote {
    pub name: String,
    pub symbol: String,
    pub price: String,
    pub change: String,
    pub change_ink: GalleryInk,
}

/// One element of a gallery panel.
#[derive(Debug, Clone, PartialEq)]
pub enum GalleryItem {
    /// Zero-height marker carrying the panel background.
    Surface(GallerySurface),
    /// Icon and title header with optional right text or selector.
    Head {
        glyph: u16,
        tone: Rgb,
        title: String,
        right: Option<String>,
        select: Option<GallerySelect>,
    },
    /// One line with a left run and an optional right-aligned run.
    Spread {
        left: GalleryText,
        right: Option<GalleryText>,
        height: f32,
    },
    /// Instrument head: badge, two-line name and a right-aligned run.
    Market {
        badge: Option<GalleryBadge>,
        title: String,
        title_size: f32,
        subtitle: String,
        right: GalleryText,
    },
    /// Low and high values with small labels, left and right aligned.
    Range {
        low_label: String,
        low: String,
        high_label: String,
        high: String,
    },
    /// Area line chart over raw samples.
    Area { values: Vec<f32>, color: Rgb },
    /// Hairline-separated secondary quotes.
    Quotes(Vec<GalleryQuote>),
    /// Amount input, unit label and converted output on one line.
    Converter {
        id: u32,
        value: String,
        unit: String,
        output: String,
    },
    /// Bar series with a two-ended axis; hovering a bar shows its label.
    Bars {
        values: Vec<f32>,
        labels: Vec<String>,
        axis: (String, String),
        id_base: u32,
    },
    /// Titled list of rows with a proportional share fill.
    Shares {
        title: String,
        rows: Vec<(String, String, f32)>,
    },
    /// Contribution map, column-major, seven rows per week.
    Heat { levels: Vec<u8> },
    /// Quoted commit: short id over the wrapped subject.
    Commit { sha: String, subject: String },
    /// Expandable message row.
    Mail {
        id: u32,
        from: String,
        time: String,
        subject: String,
        body: Option<String>,
        expanded: bool,
    },
    /// Label on the left, selector on the right.
    SelectRow {
        label: String,
        select: GallerySelect,
    },
    /// Checkbox with a label.
    Check {
        id: u32,
        label: String,
        checked: bool,
    },
    /// Full-width button; `pressed` draws the selected state with a check mark.
    Button {
        id: u32,
        label: String,
        pressed: bool,
    },
    /// Current conditions: large glyph, temperature, condition and feels-like line.
    WeatherNow {
        glyph: u16,
        temp: String,
        condition: String,
        feels: String,
    },
    /// Three labelled values between two hairlines.
    WeatherStats(Vec<(String, String)>),
    /// Daily forecast rows: glyph, day name and range.
    WeatherDays(Vec<(u16, String, String)>),
    /// Wrapped secondary message (loading, empty and error states).
    Message(String),
}

pub(crate) const HEAD_HEIGHT: f32 = 23.0;
pub(crate) const SELECT_HEIGHT: f32 = 39.0;
pub(crate) const OPTION_HEIGHT: f32 = 32.0;
pub(crate) const MENU_GAP: f32 = 4.0;
pub(crate) const MENU_PAD: f32 = 4.0;
pub(crate) const AREA_HEIGHT: f32 = 74.0;
pub(crate) const BARS_PLOT_HEIGHT: f32 = 106.0;
pub(crate) const BARS_AXIS_GAP: f32 = 16.0;
pub(crate) const BARS_AXIS_HEIGHT: f32 = 17.7;
pub(crate) const SHARE_ROW_HEIGHT: f32 = 34.3;
pub(crate) const SHARE_TITLE_HEIGHT: f32 = 29.3;
pub(crate) const LINE_HEIGHT: f32 = 20.3;
pub(crate) const HEAT_WEEKS: i32 = 20;
pub(crate) const HEAT_GAP: f32 = 3.0;
pub(crate) const COMMIT_INSET: f32 = 16.0;
pub(crate) const COMMIT_LINE_HEIGHT: f32 = 21.7;
pub(crate) const MAIL_HEADER_HEIGHT: f32 = 67.6;
pub(crate) const BUTTON_HEIGHT: f32 = 38.3;

fn menu_height(select: &GallerySelect) -> f32 {
    if select.open {
        MENU_GAP + MENU_PAD * 2.0 + select.options.len() as f32 * OPTION_HEIGHT
    } else {
        0.0
    }
}

/// Height of one quote row, matching a hairline list whose last row has no bottom padding.
pub(crate) fn quote_row_height(index: usize, count: usize) -> f32 {
    let top = if index == 0 { 10.0 } else { 11.0 };
    let bottom = if index + 1 == count { 0.0 } else { 10.0 };
    top + LINE_HEIGHT + bottom
}

pub(crate) fn converter_input_width(content_w: f32, dpi: f32) -> f32 {
    (183.0 * dpi).min(content_w * 0.6)
}

/// Height in physical pixels of `item`, without its trailing gap.
#[must_use]
pub(crate) fn item_height_px(item: &GalleryItem, dpi: f32, content_w: i32) -> i32 {
    let s = |v: f32| (v * dpi).round() as i32;
    match item {
        GalleryItem::Surface(_) => 0,
        GalleryItem::Head { select, .. } => match select {
            Some(select) => s(SELECT_HEIGHT + menu_height(select)),
            None => s(HEAD_HEIGHT),
        },
        GalleryItem::Spread { height, .. } => s(*height),
        GalleryItem::Market { badge, .. } => {
            if matches!(badge, Some(GalleryBadge::Coin { .. })) {
                s(43.0)
            } else {
                s(40.6)
            }
        }
        GalleryItem::Range { .. } => s(40.6),
        GalleryItem::Area { .. } => s(AREA_HEIGHT),
        GalleryItem::Quotes(rows) => s((0..rows.len())
            .map(|i| quote_row_height(i, rows.len()))
            .sum::<f32>()),
        GalleryItem::Converter { .. } => s(BUTTON_HEIGHT),
        GalleryItem::Bars { .. } => s(BARS_PLOT_HEIGHT + BARS_AXIS_GAP + BARS_AXIS_HEIGHT),
        GalleryItem::Shares { title, rows } => {
            let head = if title.is_empty() {
                0.0
            } else {
                SHARE_TITLE_HEIGHT
            };
            s(head + rows.len() as f32 * SHARE_ROW_HEIGHT)
        }
        GalleryItem::Heat { .. } => {
            let gap = HEAT_GAP * dpi;
            let cell = (content_w as f32 - gap * (HEAT_WEEKS - 1) as f32) / HEAT_WEEKS as f32;
            (cell * 7.0 + gap * 6.0).round() as i32
        }
        GalleryItem::Commit { subject, .. } => {
            let rows = wrapped_text_rows_for(subject, dpi, content_w - s(COMMIT_INSET), 14.0, 0.0)
                .clamp(1, 8);
            s(24.6 + rows as f32 * COMMIT_LINE_HEIGHT)
        }
        GalleryItem::Mail { body, expanded, .. } => {
            let body_h = match body.as_deref().filter(|b| *expanded && !b.is_empty()) {
                Some(body) => {
                    let rows = wrapped_text_rows_for(body, dpi, content_w, 14.0, 0.0).clamp(1, 10);
                    8.0 + rows as f32 * LINE_HEIGHT
                }
                None => 0.0,
            };
            s(MAIL_HEADER_HEIGHT + body_h)
        }
        GalleryItem::SelectRow { select, .. } => s(SELECT_HEIGHT + menu_height(select)),
        GalleryItem::Check { .. } => s(LINE_HEIGHT),
        GalleryItem::Button { .. } => s(BUTTON_HEIGHT),
        GalleryItem::WeatherNow { .. } => s(59.5),
        GalleryItem::WeatherStats(_) => s(74.6),
        GalleryItem::WeatherDays(rows) => s(46.0 * rows.len() as f32),
        GalleryItem::Message(text) => {
            let rows = wrapped_text_rows_for(text, dpi, content_w, 14.0, 0.0).clamp(1, 8);
            s(rows as f32 * LINE_HEIGHT)
        }
    }
}

fn push_select_targets(
    select: &GallerySelect,
    right: i32,
    y: i32,
    dpi: f32,
    targets: &mut Vec<HitTarget>,
) {
    let s = |v: f32| (v * dpi).round() as i32;
    let left = right - s(select.width);
    targets.push(HitTarget::click(
        select.id,
        rect_i32(left, y, right, y + s(SELECT_HEIGHT)),
    ));
    if select.open {
        let top = y + s(SELECT_HEIGHT + MENU_GAP + MENU_PAD);
        let menu_left = right - s(select.width.max(150.0));
        for (index, (id, _, _)) in select.options.iter().enumerate() {
            let row_top = top + s(index as f32 * OPTION_HEIGHT);
            targets.push(HitTarget::click(
                *id,
                rect_i32(menu_left, row_top, right, row_top + s(OPTION_HEIGHT)),
            ));
        }
    }
}

/// Appends the content-space hit targets of `item` placed at `(pad, y)`.
pub(crate) fn push_item_targets(
    item: &GalleryItem,
    pad: i32,
    y: i32,
    content_w: i32,
    dpi: f32,
    targets: &mut Vec<HitTarget>,
) {
    let s = |v: f32| (v * dpi).round() as i32;
    let right = pad + content_w;
    match item {
        GalleryItem::Head {
            select: Some(select),
            ..
        }
        | GalleryItem::SelectRow { select, .. } => {
            push_select_targets(select, right, y, dpi, targets);
        }
        GalleryItem::Converter { id, .. } => {
            let width = converter_input_width(content_w as f32, dpi).round() as i32;
            targets.push(HitTarget::text(
                *id,
                rect_i32(pad, y, pad + width, y + s(BUTTON_HEIGHT)),
            ));
        }
        GalleryItem::Bars {
            values, id_base, ..
        } => {
            let count = values.len() as i32;
            for index in 0..count {
                let left = pad + content_w * index / count;
                let next = pad + content_w * (index + 1) / count;
                targets.push(HitTarget::click(
                    id_base + index as u32,
                    rect_i32(left, y, next, y + s(BARS_PLOT_HEIGHT)),
                ));
            }
        }
        GalleryItem::Mail { id, .. } => {
            targets.push(HitTarget::click(
                *id,
                rect_i32(pad, y, right, y + s(MAIL_HEADER_HEIGHT)),
            ));
        }
        GalleryItem::Check { id, .. } => {
            targets.push(HitTarget::click(
                *id,
                rect_i32(pad, y, right, y + s(LINE_HEIGHT)),
            ));
        }
        GalleryItem::Button { id, .. } => {
            targets.push(HitTarget::click(
                *id,
                rect_i32(pad, y, right, y + s(BUTTON_HEIGHT)),
            ));
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn select(open: bool) -> GallerySelect {
        GallerySelect {
            id: 1,
            value: "a".to_owned(),
            width: 100.0,
            options: vec![(2, "a".to_owned(), true), (3, "b".to_owned(), false)],
            open,
        }
    }

    #[test]
    fn select_options_are_clickable_only_while_open() {
        for (open, expected) in [(false, 1), (true, 3)] {
            let mut targets = Vec::new();
            let item = GalleryItem::SelectRow {
                label: String::new(),
                select: select(open),
            };
            push_item_targets(&item, 20, 0, 318, 1.0, &mut targets);
            assert_eq!(targets.len(), expected);
        }
    }

    #[test]
    fn contribution_map_fits_twenty_weeks() {
        let item = GalleryItem::Heat {
            levels: vec![0; 140],
        };
        assert_eq!(item_height_px(&item, 1.0, 318), 109);
    }

    #[test]
    fn quote_list_matches_the_hairline_list_height() {
        let row = GalleryQuote {
            name: String::new(),
            symbol: String::new(),
            price: String::new(),
            change: String::new(),
            change_ink: GalleryInk::Text,
        };
        let item = GalleryItem::Quotes(vec![row.clone(), row]);
        assert_eq!(item_height_px(&item, 1.0, 302), 72);
    }
}
