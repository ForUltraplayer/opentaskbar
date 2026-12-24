//! Drawable marks shared by the opt-in chip looks.
//!
//! A look turns its data into a short list of [`ChipMark`]s in left-to-right DIPs. The
//! width measurement and the painter share that list, so a chip is always as wide as what
//! it draws, and the painter only mirrors it for RTL. Vertical positions are offsets from
//! the chip centre.

use opentaskbar_design::Rgb;

use crate::chip_spec::{IslandDevIcon, WidgetIcon, format_percent};

const TRAILING_PAD: f32 = 10.0;
/// Side padding left on a chip that is narrower than its design.
const TIGHT_PAD: f32 = 7.0;
/// Smallest scale a design is drawn at before a shorter version of it takes over. It
/// covers a crowded dock, which narrows its chips to 84%.
pub(crate) const SQUEEZE_MIN: f32 = 0.82;
/// Smallest scale of the short version of a design, which has no small print left.
pub(crate) const LEAN_SQUEEZE_MIN: f32 = 0.78;
/// Size of rings, dials and columns in the shorter version of a design.
pub(crate) const LEAN_GRAPHIC: f32 = 0.75;
/// Height the natural width is measured at; shorter chips scale their graphics down.
const NOMINAL_HEIGHT: f32 = 40.0;

pub(crate) fn percent_text(ratio: f32) -> String {
    format_percent((ratio * 100.0).round() as u32)
}

/// Ink of a text or fill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MarkInk {
    Primary,
    Secondary,
    /// Colour of the provider logo, or of the service behind a [`ChipMark::Icon`].
    Brand,
    Level(Rgb),
    Tone(MarkTone),
}

/// Meaning of a colour; the painter picks the theme's ink for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkTone {
    Accent,
    Good,
    Warn,
    Alert,
    Night,
    Muted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkAlign {
    Leading,
    Center,
    Trailing,
}

/// One drawable of a styled chip.
#[derive(Clone, Debug, PartialEq)]
pub enum ChipMark {
    Logo {
        cx: f32,
        size: f32,
    },
    /// Icon font glyph.
    Glyph {
        glyph: char,
        cx: f32,
        size: f32,
        ink: MarkInk,
    },
    /// Vector icon of a developer service.
    Icon {
        icon: IslandDevIcon,
        cx: f32,
        dy: f32,
        size: f32,
        ink: MarkInk,
    },
    /// Icon of a user-created widget; an image keeps its own colours.
    Picture {
        icon: WidgetIcon,
        cx: f32,
        size: f32,
        ink: MarkInk,
    },
    /// Album cover of the current media item, or a note while it has none.
    Cover {
        cx: f32,
        size: f32,
    },
    /// Filled state dot.
    Dot {
        cx: f32,
        radius: f32,
        ink: MarkInk,
    },
    /// Tint of the chip itself, filled from the leading edge and clipped to the card
    /// corners; `None` leaves the card untouched.
    Body {
        ratio: Option<f32>,
        ink: MarkInk,
    },
    /// Vertical hairline.
    Divider {
        x: f32,
        height: f32,
    },
    Text {
        text: String,
        /// Font size in points before the user's font scale.
        size: f32,
        bold: bool,
        align: MarkAlign,
        left: f32,
        right: f32,
        dy: f32,
        ink: MarkInk,
    },
    /// Horizontal meter; `None` draws the empty track only.
    Bar {
        left: f32,
        right: f32,
        dy: f32,
        thickness: f32,
        ratio: Option<f32>,
        ink: MarkInk,
    },
    /// Vertical meter filled from the bottom.
    Column {
        left: f32,
        width: f32,
        height: f32,
        ratio: Option<f32>,
        ink: MarkInk,
    },
    /// Rounded chamber with a translucent level fill.
    Pill {
        left: f32,
        right: f32,
        height: f32,
        ratio: Option<f32>,
        ink: MarkInk,
    },
    /// Progress arc: a full ring, or the upper half when `half` is set.
    Arc {
        cx: f32,
        dy: f32,
        radius: f32,
        stroke: f32,
        half: bool,
        ratio: Option<f32>,
        ink: MarkInk,
    },
    /// Small clock face in front of a reset time.
    Clock {
        cx: f32,
        radius: f32,
    },
    /// Clock face whose hands show `minute` of the day.
    Dial {
        cx: f32,
        radius: f32,
        minute: u16,
        ink: MarkInk,
    },
    /// Line through equally spaced readings in thousandths of `height`, oldest first.
    Trend {
        left: f32,
        right: f32,
        height: f32,
        points: Vec<u16>,
        ink: MarkInk,
    },
    /// Activity of the last days as columns, oldest first. A column rises with its level
    /// from 0 to 4, so the days differ without their colour as well.
    Days {
        left: f32,
        right: f32,
        height: f32,
        levels: [u8; DAY_COLUMNS],
        ink: MarkInk,
    },
}

/// Days shown by [`ChipMark::Days`].
pub const DAY_COLUMNS: usize = 10;

impl ChipMark {
    /// Horizontal extent in DIPs; empty for the chip body, which follows the card.
    #[must_use]
    pub fn span(&self) -> (f32, f32) {
        match *self {
            Self::Logo { cx, size }
            | Self::Cover { cx, size }
            | Self::Glyph { cx, size, .. }
            | Self::Picture { cx, size, .. }
            | Self::Icon { cx, size, .. } => (cx - size * 0.5, cx + size * 0.5),
            Self::Body { .. } => (0.0, 0.0),
            Self::Divider { x, .. } => (x, x + 1.0),
            Self::Text { left, right, .. }
            | Self::Bar { left, right, .. }
            | Self::Trend { left, right, .. }
            | Self::Days { left, right, .. }
            | Self::Pill { left, right, .. } => (left, right),
            Self::Column { left, width, .. } => (left, left + width),
            Self::Arc {
                cx, radius, stroke, ..
            } => (cx - radius - stroke * 0.5, cx + radius + stroke * 0.5),
            Self::Clock { cx, radius }
            | Self::Dial { cx, radius, .. }
            | Self::Dot { cx, radius, .. } => (cx - radius, cx + radius),
        }
    }

    pub(crate) fn shift(&mut self, by: f32) {
        match self {
            Self::Logo { cx, .. }
            | Self::Cover { cx, .. }
            | Self::Glyph { cx, .. }
            | Self::Icon { cx, .. }
            | Self::Picture { cx, .. }
            | Self::Dot { cx, .. }
            | Self::Arc { cx, .. }
            | Self::Dial { cx, .. }
            | Self::Clock { cx, .. } => *cx += by,
            Self::Body { .. } => {}
            Self::Divider { x, .. } => *x += by,
            Self::Column { left, .. } => *left += by,
            Self::Text { left, right, .. }
            | Self::Bar { left, right, .. }
            | Self::Trend { left, right, .. }
            | Self::Days { left, right, .. }
            | Self::Pill { left, right, .. } => {
                *left += by;
                *right += by;
            }
        }
    }

    /// Moves the mark back towards the place and width of `old`, its counterpart in the
    /// state before: `1.0` is there, `0.0` is here.
    pub(crate) fn glide_from(&mut self, old: &Self, back: f32) {
        let ((old_left, old_right), (left, right)) = (old.span(), self.span());
        self.shift((old_left - left) * back);
        if let Self::Text { right: edge, .. } | Self::Bar { right: edge, .. } = self {
            *edge += (old_right - old_left - (right - left)) * back;
        }
    }

    /// Whether `next` shows the same thing in another state of an arranged chip, so the
    /// mark can glide there instead of fading.
    pub(crate) fn continues_as(&self, next: &Self) -> bool {
        match (self, next) {
            (Self::Picture { icon, .. }, Self::Picture { icon: next, .. }) => icon == next,
            (
                Self::Text {
                    text, size, ink, ..
                },
                Self::Text {
                    text: next_text,
                    size: next_size,
                    ink: next_ink,
                    ..
                },
            ) => text == next_text && size == next_size && ink == next_ink,
            // An empty track is the inline switch, which has no counterpart.
            (Self::Bar { ratio, .. }, Self::Bar { ratio: next, .. }) => {
                ratio.is_some() && next.is_some()
            }
            _ => false,
        }
    }

    /// Scales the mark about the leading edge and the chip centre. Glyphs, icons and
    /// texts keep their nominal size, which the painter multiplies by the layout scale.
    fn squeeze(&mut self, by: f32) {
        match self {
            Self::Logo { cx, size } | Self::Cover { cx, size } => {
                *cx *= by;
                *size *= by;
            }
            Self::Glyph { cx, .. } | Self::Picture { cx, .. } => *cx *= by,
            Self::Icon { cx, dy, .. } => {
                *cx *= by;
                *dy *= by;
            }
            Self::Dot { cx, radius, .. }
            | Self::Clock { cx, radius }
            | Self::Dial { cx, radius, .. } => {
                *cx *= by;
                *radius *= by;
            }
            Self::Body { .. } => {}
            Self::Divider { x, height } => {
                *x *= by;
                *height *= by;
            }
            Self::Text {
                left, right, dy, ..
            } => {
                *left *= by;
                *right *= by;
                *dy *= by;
            }
            Self::Bar {
                left,
                right,
                dy,
                thickness,
                ..
            } => {
                *left *= by;
                *right *= by;
                *dy *= by;
                *thickness *= by;
            }
            Self::Column {
                left,
                width,
                height,
                ..
            } => {
                *left *= by;
                *width *= by;
                *height *= by;
            }
            Self::Pill {
                left,
                right,
                height,
                ..
            }
            | Self::Trend {
                left,
                right,
                height,
                ..
            }
            | Self::Days {
                left,
                right,
                height,
                ..
            } => {
                *left *= by;
                *right *= by;
                *height *= by;
            }
            Self::Arc {
                cx,
                dy,
                radius,
                stroke,
                ..
            } => {
                *cx *= by;
                *dy *= by;
                *radius *= by;
                *stroke *= by;
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChipLayout {
    pub width: f32,
    /// Scale of text sizes and vertical offsets on a chip too short for the nominal stack.
    pub scale: f32,
    /// Whether the painter mirrors the marks for right-to-left languages. Chips with inline
    /// controls keep one order, like their original chip and its click zones.
    pub mirrored: bool,
    pub marks: Vec<ChipMark>,
}

/// Lays out a chip whose content starts at `left`, drawing the first of `details` that
/// fits. Every detail names the smallest scale it may be drawn at: a design a little wider
/// than the chip is drawn smaller as a whole, so its alternatives stay apart on a crowded
/// dock, and only then steps down to the next detail.
///
/// `available` is the chip's `(width, height)`; `None` returns the natural layout.
/// `measure(text, size, bold)` returns the text width at the user's font scale.
pub(crate) fn fit<D: Copy>(
    left: f32,
    available: Option<(f32, f32)>,
    details: &[(D, f32)],
    measure: &dyn Fn(&str, f32, bool) -> f32,
    draw: impl Fn(&mut Pen<'_>, D),
) -> ChipLayout {
    let font = opentaskbar_design::fonts::scaled_size(1.0).max(1.0);
    let height = available.map_or(NOMINAL_HEIGHT, |(_, height)| height);
    let scale = ((height - 6.0) / (28.0 * font)).clamp(0.5, 1.0);
    let build = |detail: D| {
        let mut pen = Pen {
            marks: Vec::with_capacity(12),
            x: left,
            trailing: TRAILING_PAD,
            reserve: 0.0,
            font,
            scale,
            graphic: (height - 10.0).clamp(14.0, 28.0),
            available: available.map(|(width, _)| width),
            measure,
        };
        draw(&mut pen, detail);
        let reserve = pen.reserve;
        (pen.finish(), reserve)
    };
    let (mut chosen, mut reserve) = build(details[0].0);
    let Some((width, _)) = available else {
        return chosen;
    };
    let mut squeezed = false;
    for (index, &(detail, smallest)) in details.iter().enumerate() {
        if index > 0 {
            (chosen, reserve) = build(detail);
        }
        if chosen.width <= width + 0.5 {
            break;
        }
        squeezed = squeeze(&mut chosen, width - reserve.max(TIGHT_PAD), smallest);
        if squeezed {
            break;
        }
    }
    // Centre a layout that is smaller than the chip after dropping a part or scaling.
    let spare = width - chosen.width;
    if spare > 1.0 && !squeezed {
        for mark in &mut chosen.marks {
            mark.shift(spare * 0.5);
        }
    }
    // Last resort: texts are trimmed at the chip's own padding.
    let limit = (width - 6.0).max(0.0);
    for mark in &mut chosen.marks {
        if let ChipMark::Text { left, right, .. } | ChipMark::Pill { left, right, .. } = mark {
            *right = right.min(limit).max(*left);
        }
    }
    chosen.width = width;
    chosen
}

/// Scales the whole content into the room up to `end` when that takes no less than
/// `smallest`.
fn squeeze(chip: &mut ChipLayout, end: f32, smallest: f32) -> bool {
    let (from, to) = chip
        .marks
        .iter()
        .filter(|mark| !matches!(mark, ChipMark::Body { .. }))
        .map(ChipMark::span)
        .fold((f32::INFINITY, 0.0_f32), |(from, to), (left, right)| {
            (from.min(left), to.max(right))
        });
    if to <= from {
        return false;
    }
    let by = ((end - TIGHT_PAD) / (to - from)).min(1.0);
    if by < smallest {
        return false;
    }
    let shift = TIGHT_PAD + (end - TIGHT_PAD - (to - from) * by) * 0.5 - from * by;
    for mark in &mut chip.marks {
        mark.squeeze(by);
        mark.shift(shift);
    }
    chip.scale *= by;
    true
}

pub(crate) struct Pen<'a> {
    pub(crate) marks: Vec<ChipMark>,
    pub(crate) x: f32,
    pub(crate) trailing: f32,
    /// Trailing room that never shrinks, such as the target of an inline switch.
    pub(crate) reserve: f32,
    pub(crate) font: f32,
    pub(crate) scale: f32,
    /// Height available to rings, columns and dials.
    pub(crate) graphic: f32,
    /// Width of the chip being fitted; `None` while its natural width is measured.
    pub(crate) available: Option<f32>,
    pub(crate) measure: &'a dyn Fn(&str, f32, bool) -> f32,
}

impl Pen<'_> {
    pub(crate) fn finish(self) -> ChipLayout {
        ChipLayout {
            width: (self.x + self.trailing).ceil(),
            scale: self.scale,
            mirrored: true,
            marks: self.marks,
        }
    }

    pub(crate) fn text_width(&self, text: &str, size: f32, bold: bool) -> f32 {
        ((self.measure)(text, size, bold) * self.scale).ceil() + 1.0
    }

    /// Percent column width that also fits `100%`, so the chip keeps its width while the
    /// reading changes.
    pub(crate) fn percent_width(&self, text: &str, size: f32) -> f32 {
        self.text_width(text, size, true)
            .max(self.text_width(&format_percent(100), size, true))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn text(
        &mut self,
        text: &str,
        size: f32,
        bold: bool,
        align: MarkAlign,
        left: f32,
        right: f32,
        dy: f32,
        ink: MarkInk,
    ) {
        if !text.is_empty() {
            self.marks.push(ChipMark::Text {
                text: text.to_owned(),
                size,
                bold,
                align,
                left,
                right,
                dy: dy * self.font * self.scale,
                ink,
            });
        }
    }

    /// Value over a small caption, advancing past both.
    pub(crate) fn stack(&mut self, value: &str, value_width: f32, caption: &str, size: f32) {
        let caption_width = self.text_width(caption, 9.0, true);
        let right = self.x + value_width.max(caption_width);
        let lead = MarkAlign::Leading;
        self.text(
            value,
            size,
            true,
            lead,
            self.x,
            right,
            -5.5,
            MarkInk::Primary,
        );
        self.text(
            caption,
            9.0,
            true,
            lead,
            self.x,
            right,
            7.5,
            MarkInk::Secondary,
        );
        self.x = right;
    }

    pub(crate) fn value_only(&mut self, value: &str, size: f32, width: f32) {
        let right = self.x + width;
        self.text(
            value,
            size,
            true,
            MarkAlign::Leading,
            self.x,
            right,
            0.0,
            MarkInk::Primary,
        );
        self.x = right;
    }

    pub(crate) fn bar(
        &mut self,
        left: f32,
        right: f32,
        dy: f32,
        thickness: f32,
        ratio: Option<f32>,
        ink: MarkInk,
    ) {
        self.marks.push(ChipMark::Bar {
            left,
            right,
            dy: dy * self.font * self.scale,
            thickness,
            ratio,
            ink,
        });
    }

    /// Stepped meter from the pen to `right`; the last lit step fills partially.
    pub(crate) fn segments(&mut self, steps: usize, right: f32, ratio: Option<f32>, ink: MarkInk) {
        const GAP: f32 = 2.0;
        let step = (right - self.x - GAP * (steps - 1) as f32) / steps as f32;
        for index in 0..steps {
            let left = self.x + index as f32 * (step + GAP);
            let fill = ratio.map(|ratio| (ratio * steps as f32 - index as f32).clamp(0.0, 1.0));
            self.bar(left, left + step, 8.0, 5.0, fill, ink);
        }
    }
}
