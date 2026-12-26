//! Layout of the opt-in appearances of the AI usage chips (every provider except
//! OpenCode).
//!
//! [`layout`] turns the data of an existing chip spec into [`crate::chip_marks`].

use opentaskbar_core::settings::AiChipAppearance as Look;
use opentaskbar_design::{Rgb, remaining_quota_ratio};
use opentaskbar_widgets::telemetry::ai_provider_meta;

use crate::chip_marks::{
    ChipLayout, ChipMark, LEAN_GRAPHIC, LEAN_SQUEEZE_MIN, MarkAlign, MarkInk, Pen, SQUEEZE_MIN,
    fit, percent_text,
};
use crate::chip_spec::WidgetChipSpec;

/// Shown for a reading the provider did not report. Never replaced by a zero.
const MISSING: &str = "–";
const CONTENT_LEFT: f32 = 39.0;

/// One quota window as printed on the chip.
#[derive(Clone, Debug, PartialEq)]
pub struct AiStyleWindow {
    pub label: String,
    pub percent: String,
    /// Fill in `[0, 1]`; `None` while the provider has not reported the window.
    pub ratio: Option<f32>,
    pub color: Rgb,
    pub reset: String,
}

/// Provider data in the shape the styled layouts draw.
#[derive(Clone, Debug, PartialEq)]
pub enum AiStyleData {
    /// Quota windows, priority window first.
    Quota(Vec<AiStyleWindow>),
    Balance {
        name: String,
        value: String,
        ratio: Option<f32>,
    },
    /// Sign-in or availability message in place of data.
    Status(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiStyleView {
    pub provider_id: &'static str,
    pub brand: Option<Rgb>,
    pub data: AiStyleData,
}

impl AiStyleView {
    /// Reads the chip data of an AI usage spec; `None` for every other widget.
    #[must_use]
    pub fn from_spec(spec: &WidgetChipSpec) -> Option<Self> {
        match spec {
            WidgetChipSpec::AiDual {
                provider_id,
                brand_color,
                rows,
                percent,
                ..
            } => Some(Self {
                provider_id,
                brand: *brand_color,
                data: AiStyleData::Quota(
                    rows.iter()
                        .map(|(label, used, color, reset)| {
                            let ratio = used.map(|used| percent.bar_ratio(used));
                            AiStyleWindow {
                                label: label.clone(),
                                percent: ratio.map_or_else(|| MISSING.to_owned(), percent_text),
                                ratio,
                                color: *color,
                                reset: reset.clone(),
                            }
                        })
                        .collect(),
                ),
            }),
            WidgetChipSpec::AiCopilot {
                value_text,
                meta_text,
                used,
                bar_color,
            } => {
                let provider_id = "aiusage_copilot";
                let data = match used {
                    Some(used) => AiStyleData::Quota(vec![AiStyleWindow {
                        label: ai_provider_meta(provider_id)
                            .map_or_else(String::new, |meta| meta.short.to_owned()),
                        percent: value_text.clone(),
                        ratio: Some(remaining_quota_ratio(*used)),
                        color: *bar_color,
                        reset: meta_text.clone(),
                    }]),
                    None if meta_text.is_empty() => AiStyleData::Status(value_text.clone()),
                    None => AiStyleData::Status(meta_text.clone()),
                };
                Some(Self {
                    provider_id,
                    brand: None,
                    data,
                })
            }
            WidgetChipSpec::AiBalance {
                credit_ratio,
                provider_id,
                name,
                brand_color,
                value_text,
            } => Some(Self {
                provider_id,
                brand: Some(*brand_color),
                data: AiStyleData::Balance {
                    name: (*name).to_owned(),
                    value: value_text.clone(),
                    ratio: credit_ratio.map(|ratio| ratio.clamp(0.0, 1.0)),
                },
            }),
            _ => None,
        }
    }

    /// Layout actually drawn. A provider can switch data shape at runtime (Ollama reports
    /// either a balance or quota windows), so a look made for the other shape maps to its
    /// closest counterpart instead of drawing an empty chip.
    #[must_use]
    pub fn effective_look(&self, look: Look) -> Look {
        match (&self.data, look) {
            (AiStyleData::Quota(_), Look::Headline) => Look::Focus,
            (AiStyleData::Quota(_), Look::Split) => Look::Columns,
            (AiStyleData::Quota(_), Look::Badge) => Look::Capsules,
            (AiStyleData::Balance { ratio: None, .. }, Look::Rings | Look::Segments) => {
                Look::Headline
            }
            _ => look,
        }
    }
}

/// How much of a look is drawn. Narrow chips step down instead of overlapping.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Detail {
    Full,
    NoReset,
    /// Main reading inside the shape of the look, without labels.
    Compact,
    /// Logo and the main reading.
    Essential,
    /// [`Self::Essential`] in smaller type, so an amount is not cut to `$1…`.
    Tiny,
}

/// Size of the ring around the logo in the shorter version of its design.
const LEAN_RING: f32 = 0.85;

/// Lays out `view` with `look`; see [`crate::chip_marks`] for the arguments.
pub fn layout(
    view: &AiStyleView,
    look: Look,
    show_reset: bool,
    available: Option<(f32, f32)>,
    measure: &dyn Fn(&str, f32, bool) -> f32,
) -> ChipLayout {
    let look = view.effective_look(look);
    // The reset time gives way before the readings are drawn any smaller.
    let has_tail = show_reset && look != Look::Reset;
    let details = [
        (Detail::Full, if has_tail { 1.0 } else { SQUEEZE_MIN }),
        (Detail::NoReset, SQUEEZE_MIN),
        (Detail::Compact, LEAN_SQUEEZE_MIN),
        (Detail::Essential, 1.0),
        (Detail::Tiny, 1.0),
    ];
    fit(CONTENT_LEFT, available, &details, measure, |pen, detail| {
        if detail == Detail::Compact {
            // The ring still has to hold the logo.
            pen.graphic *= if look == Look::Rings {
                LEAN_RING
            } else {
                LEAN_GRAPHIC
            };
        }
        pen.draw(view, look, show_reset, detail);
    })
}

impl Pen<'_> {
    fn lead(&mut self) {
        self.marks.push(ChipMark::Logo {
            cx: 18.0,
            size: 16.0,
        });
        self.marks.push(ChipMark::Divider {
            x: 32.0,
            height: 18.0,
        });
    }

    /// Smaller logo without the divider.
    fn tight_lead(&mut self) {
        self.marks.push(ChipMark::Logo {
            cx: 15.0,
            size: 14.0,
        });
        self.x = 26.0;
        self.trailing = 7.0;
    }

    /// Tight logo and one reading for the narrowest chips.
    fn essential(&mut self, text: &str, detail: Detail, bold: bool, ink: MarkInk) {
        let size = if detail == Detail::Tiny { 10.0 } else { 12.0 };
        self.tight_lead();
        let right = self.x + self.text_width(text, size, bold);
        self.text(
            text,
            size,
            bold,
            MarkAlign::Leading,
            self.x,
            right,
            0.0,
            ink,
        );
        self.x = right;
    }

    fn reset_width(&self, reset: &str) -> f32 {
        // Countdowns shrink from `2h 14m` to `9m`; a floor keeps the dock from shifting.
        self.text_width(reset, 10.0, true).max(38.0 * self.font)
    }

    fn reset_tail(&mut self, reset: &str) {
        self.x += 8.0;
        self.marks.push(ChipMark::Divider {
            x: self.x,
            height: 16.0,
        });
        self.x += 8.0;
        let right = self.x + self.reset_width(reset);
        self.text(
            reset,
            10.0,
            true,
            MarkAlign::Center,
            self.x,
            right,
            0.0,
            MarkInk::Secondary,
        );
        self.x = right;
    }

    fn draw(&mut self, view: &AiStyleView, look: Look, show_reset: bool, detail: Detail) {
        let minimal = matches!(detail, Detail::Essential | Detail::Tiny);
        match &view.data {
            AiStyleData::Status(status) if minimal => {
                self.essential(status, detail, false, MarkInk::Secondary);
            }
            AiStyleData::Status(status) => {
                self.lead();
                let right = self.x + self.text_width(status, 11.0, false).min(150.0);
                self.text(
                    status,
                    11.0,
                    false,
                    MarkAlign::Leading,
                    self.x,
                    right,
                    0.0,
                    MarkInk::Secondary,
                );
                self.x = right;
            }
            AiStyleData::Balance { name, value, ratio } => {
                self.draw_balance(name, value, *ratio, look, detail);
            }
            AiStyleData::Quota(windows) => {
                let Some(first) = windows.first() else {
                    self.lead();
                    return;
                };
                if minimal {
                    self.essential(&first.percent, detail, true, MarkInk::Primary);
                    return;
                }
                let reported = !first.reset.is_empty() && first.reset != MISSING;
                if look == Look::Reset && detail != Detail::Full && reported {
                    // The countdown is the point of this look: it replaces the caption.
                    if detail == Detail::Compact {
                        self.tight_lead();
                    } else {
                        self.lead();
                    }
                    let width = self.percent_width(&first.percent, 12.0);
                    self.stack(&first.percent, width, &first.reset, 12.0);
                    return;
                }
                if detail == Detail::Compact {
                    self.compact_quota(windows, first, look);
                    return;
                }
                let has_reset = detail == Detail::Full && reported;
                self.draw_quota(windows, first, look, has_reset);
                if has_reset && show_reset && look != Look::Reset {
                    self.reset_tail(&first.reset);
                }
            }
        }
    }

    /// Ring wrapped around the provider logo, in place of the logo and divider.
    fn logo_ring(&mut self, ratio: Option<f32>, ink: MarkInk) {
        let radius = self.graphic * 0.5 - 1.5;
        let cx = 8.0 + self.graphic * 0.5;
        self.marks.push(ChipMark::Arc {
            cx,
            dy: 0.0,
            radius,
            stroke: 3.0,
            half: false,
            ratio,
            ink,
        });
        self.marks.push(ChipMark::Logo {
            cx,
            size: (radius * 0.98).min(13.0),
        });
        self.x = 8.0 + self.graphic + 7.0;
    }

    /// The priority window in the shape of its look: a narrow chip loses the labels
    /// before the ring, columns, capsule, dial or meter that name the look.
    fn compact_quota(&mut self, windows: &[AiStyleWindow], first: &AiStyleWindow, look: Look) {
        let ink = MarkInk::Level(first.color);
        let percent = first.percent.as_str();
        if look == Look::Rings {
            self.logo_ring(first.ratio, ink);
            self.trailing = 7.0;
            let width = self.percent_width(percent, 11.0);
            return self.value_only(percent, 11.0, width);
        }
        self.tight_lead();
        match look {
            Look::Columns => {
                for window in windows.iter().take(2) {
                    self.marks.push(ChipMark::Column {
                        left: self.x,
                        width: 5.0,
                        height: self.graphic - 4.0,
                        ratio: window.ratio,
                        ink: MarkInk::Level(window.color),
                    });
                    self.x += 8.0;
                }
                self.x += 1.0;
                let width = self.percent_width(percent, 12.0);
                self.value_only(percent, 12.0, width);
            }
            Look::Capsules => {
                let width = self.percent_width(percent, 11.0);
                let right = self.x + width + 16.0;
                self.reading_pill(percent, right, first.ratio, ink);
            }
            Look::Gauge => {
                self.half_dial(first.ratio, ink);
                let width = self.percent_width(percent, 11.0);
                self.value_only(percent, 11.0, width);
            }
            Look::Segments => {
                let right = self.x + self.percent_width(percent, 12.0).max(38.0);
                self.over_segments(percent, right, first.ratio, ink, 5);
            }
            _ => {
                let right = self.x + self.percent_width(percent, 12.0).max(34.0);
                self.text(
                    percent,
                    12.0,
                    true,
                    MarkAlign::Leading,
                    self.x,
                    right,
                    -4.0,
                    MarkInk::Primary,
                );
                self.bar(self.x, right, 8.0, 4.0, first.ratio, ink);
                self.x = right;
            }
        }
    }

    /// Reading centred in a pill that fills with it.
    fn reading_pill(&mut self, value: &str, right: f32, ratio: Option<f32>, ink: MarkInk) {
        self.marks.push(ChipMark::Pill {
            left: self.x,
            right,
            height: 20.0 * self.font * self.scale,
            ratio,
            ink,
        });
        self.text(
            value,
            11.0,
            true,
            MarkAlign::Center,
            self.x + 7.0,
            right - 7.0,
            0.0,
            MarkInk::Primary,
        );
        self.x = right;
    }

    fn half_dial(&mut self, ratio: Option<f32>, ink: MarkInk) {
        let radius = 14.0 * self.graphic / 28.0;
        self.marks.push(ChipMark::Arc {
            cx: self.x + radius + 1.5,
            dy: radius * 0.5,
            radius,
            stroke: 3.5,
            half: true,
            ratio,
            ink,
        });
        self.x += radius * 2.0 + 10.0;
    }

    /// Reading over a stepped meter that reaches from the pen to `right`.
    fn over_segments(
        &mut self,
        value: &str,
        right: f32,
        ratio: Option<f32>,
        ink: MarkInk,
        steps: usize,
    ) {
        self.text(
            value,
            12.0,
            true,
            MarkAlign::Leading,
            self.x,
            right,
            -5.0,
            MarkInk::Primary,
        );
        self.segments(steps, right, ratio, ink);
        self.x = right;
    }

    fn draw_quota(
        &mut self,
        windows: &[AiStyleWindow],
        first: &AiStyleWindow,
        look: Look,
        has_reset: bool,
    ) {
        let ink = MarkInk::Level(first.color);
        match look {
            Look::Rings if windows.len() == 1 => {
                self.logo_ring(first.ratio, ink);
                let width = self.percent_width(&first.percent, 12.0);
                self.stack(&first.percent, width, &first.label, 12.0);
            }
            Look::Rings => {
                self.lead();
                let cx = self.x + self.graphic * 0.5;
                let step = 4.6 * self.graphic / 28.0;
                for (index, window) in windows.iter().take(2).enumerate() {
                    self.marks.push(ChipMark::Arc {
                        cx,
                        dy: 0.0,
                        radius: self.graphic * 0.5 - 1.5 - index as f32 * step,
                        stroke: 3.0 * self.graphic / 28.0,
                        half: false,
                        ratio: window.ratio,
                        ink: MarkInk::Level(window.color),
                    });
                }
                self.x += self.graphic + 7.0;
                let labels = self.max_width(windows, |pen, window| {
                    pen.text_width(&window.label, 9.0, true)
                });
                let values = self.max_width(windows, |pen, window| {
                    pen.percent_width(&window.percent, 11.0)
                });
                let value_left = self.x + labels + 4.0;
                for (index, window) in windows.iter().take(2).enumerate() {
                    let dy = if index == 0 { -6.5 } else { 6.5 };
                    let lead = MarkAlign::Leading;
                    self.text(
                        &window.label,
                        9.0,
                        true,
                        lead,
                        self.x,
                        self.x + labels,
                        dy,
                        MarkInk::Secondary,
                    );
                    self.text(
                        &window.percent,
                        11.0,
                        true,
                        lead,
                        value_left,
                        value_left + values,
                        dy,
                        MarkInk::Primary,
                    );
                }
                self.x = value_left + values;
            }
            Look::Columns => {
                self.lead();
                for (index, window) in windows.iter().take(2).enumerate() {
                    if index > 0 {
                        self.x += 14.0;
                    }
                    self.marks.push(ChipMark::Column {
                        left: self.x,
                        width: 5.5,
                        height: self.graphic - 4.0,
                        ratio: window.ratio,
                        ink: MarkInk::Level(window.color),
                    });
                    self.x += 11.0;
                    let width = self.percent_width(&window.percent, 12.0);
                    self.stack(&window.percent, width, &window.label, 12.0);
                }
            }
            Look::Capsules => {
                self.lead();
                let min = if windows.len() == 1 { 84.0 } else { 50.0 };
                for (index, window) in windows.iter().take(2).enumerate() {
                    if index > 0 {
                        self.x += 5.0;
                    }
                    self.capsule(window, min);
                }
            }
            Look::Reset => {
                self.lead();
                let width = self.percent_width(&first.percent, 12.0);
                self.stack(&first.percent, width, &first.label, 12.0);
                if has_reset {
                    self.x += 8.0;
                    let text_left = self.x + 20.0;
                    let text_right = text_left + self.reset_width(&first.reset);
                    self.marks.push(ChipMark::Pill {
                        left: self.x,
                        right: text_right + 8.0,
                        height: 20.0 * self.font * self.scale,
                        ratio: None,
                        ink: MarkInk::Secondary,
                    });
                    self.marks.push(ChipMark::Clock {
                        cx: self.x + 12.0,
                        radius: 4.5,
                    });
                    self.text(
                        &first.reset,
                        10.0,
                        true,
                        MarkAlign::Leading,
                        text_left,
                        text_right,
                        0.0,
                        MarkInk::Primary,
                    );
                    self.x = text_right + 8.0;
                }
            }
            Look::Gauge => {
                self.lead();
                self.half_dial(first.ratio, ink);
                let width = self.percent_width(&first.percent, 12.0);
                self.stack(&first.percent, width, &first.label, 12.0);
            }
            Look::Segments => {
                self.lead();
                let label = self.text_width(&first.label, 9.0, true);
                let value = self.percent_width(&first.percent, 12.0);
                let right = self.x + (label + value + 6.0).max(64.0);
                self.text(
                    &first.percent,
                    12.0,
                    true,
                    MarkAlign::Leading,
                    self.x,
                    self.x + value,
                    -5.0,
                    MarkInk::Primary,
                );
                self.text(
                    &first.label,
                    9.0,
                    true,
                    MarkAlign::Trailing,
                    right - label,
                    right,
                    -5.0,
                    MarkInk::Secondary,
                );
                self.segments(10, right, first.ratio, ink);
                self.x = right;
            }
            _ => {
                // Focus: the priority window alone, in large type over one bar.
                self.lead();
                let label = self.text_width(&first.label, 10.0, true);
                let value = self.percent_width(&first.percent, 13.0);
                let right = self.x + (label + value + 6.0).max(60.0);
                self.text(
                    &first.label,
                    10.0,
                    true,
                    MarkAlign::Leading,
                    self.x,
                    self.x + label,
                    -4.5,
                    MarkInk::Secondary,
                );
                self.text(
                    &first.percent,
                    13.0,
                    true,
                    MarkAlign::Trailing,
                    right - value,
                    right,
                    -4.5,
                    MarkInk::Primary,
                );
                self.bar(self.x, right, 8.0, 4.0, first.ratio, ink);
                self.x = right;
            }
        }
    }

    fn draw_balance(
        &mut self,
        name: &str,
        value: &str,
        ratio: Option<f32>,
        look: Look,
        detail: Detail,
    ) {
        // Balances are provider text: long currencies are trimmed, not allowed to sprawl.
        let width_of = |pen: &Self, size: f32| pen.text_width(value, size, true).min(130.0);
        if matches!(detail, Detail::Essential | Detail::Tiny) {
            self.essential(value, detail, true, MarkInk::Primary);
            return;
        }
        // Balances have no reset time to drop.
        let compact = detail == Detail::Compact;
        if look == Look::Rings {
            self.logo_ring(ratio, MarkInk::Brand);
            let width = width_of(self, 12.0);
            if compact {
                self.trailing = 7.0;
                let width = width_of(self, 11.0);
                return self.value_only(value, 11.0, width);
            }
            let caption = ratio.map_or_else(|| name.to_owned(), percent_text);
            return self.stack(value, width, &caption, 12.0);
        }
        if compact {
            self.tight_lead();
        } else {
            self.lead();
        }
        match look {
            Look::Headline | Look::Split if value == MISSING => self.missing_balance(compact),
            Look::Segments => {
                let (floor, steps) = if compact { (38.0, 5) } else { (64.0, 10) };
                let right = self.x + width_of(self, 12.0).max(floor);
                self.over_segments(value, right, ratio, MarkInk::Brand, steps);
            }
            Look::Split => self.split_balance(value, compact),
            Look::Badge => {
                if !compact {
                    let right = self.x + self.text_width(name, 10.0, true);
                    self.text(
                        name,
                        10.0,
                        true,
                        MarkAlign::Leading,
                        self.x,
                        right,
                        0.0,
                        MarkInk::Secondary,
                    );
                    self.x = right + 7.0;
                }
                let right = self.x + width_of(self, 11.0) + 16.0;
                let level = (value != MISSING).then(|| ratio.unwrap_or(1.0));
                self.reading_pill(value, right, level, MarkInk::Brand);
            }
            _ => {
                let size = if compact { 12.0 } else { 14.0 };
                let width = width_of(self, size);
                self.value_only(value, size, width);
            }
        }
    }

    /// Centred in the room of a short amount, so the chip is never narrower than its
    /// neighbours.
    fn missing_balance(&mut self, compact: bool) {
        let size = if compact { 12.0 } else { 14.0 };
        let right = self.x + self.text_width("$0", size, true);
        self.text(
            MISSING,
            size,
            true,
            MarkAlign::Center,
            self.x,
            right,
            0.0,
            MarkInk::Primary,
        );
        self.x = right;
    }

    /// Currency in a tile of its own, then the whole amount with small decimals.
    fn split_balance(&mut self, value: &str, compact: bool) {
        let (symbol, amount) = split_currency(value);
        let (whole_size, rest_size) = if compact { (13.0, 9.0) } else { (16.0, 10.0) };
        if let Some(symbol) = symbol {
            let side = 22.0 * self.font * self.scale;
            let width = (self.text_width(symbol, 11.0, true) + 10.0).max(side);
            self.marks.push(ChipMark::Pill {
                left: self.x,
                right: self.x + width,
                height: side,
                ratio: Some(1.0),
                ink: MarkInk::Brand,
            });
            self.text(
                symbol,
                11.0,
                true,
                MarkAlign::Center,
                self.x + 2.0,
                self.x + width - 2.0,
                0.0,
                MarkInk::Primary,
            );
            self.x += width + 7.0;
        }
        let (whole, rest) = split_amount(amount);
        let whole_width = self.text_width(whole, whole_size, true).min(130.0);
        self.value_only(whole, whole_size, whole_width);
        if !rest.is_empty() {
            let right = self.x + self.text_width(rest, rest_size, true).min(70.0);
            self.text(
                rest,
                rest_size,
                true,
                MarkAlign::Leading,
                self.x,
                right,
                2.5,
                MarkInk::Secondary,
            );
            self.x = right;
        }
    }

    fn max_width(
        &self,
        windows: &[AiStyleWindow],
        width: impl Fn(&Self, &AiStyleWindow) -> f32,
    ) -> f32 {
        windows
            .iter()
            .take(2)
            .map(|window| width(self, window))
            .fold(0.0, f32::max)
    }

    fn capsule(&mut self, window: &AiStyleWindow, min: f32) {
        let label = self.text_width(&window.label, 9.0, true);
        let value = self.percent_width(&window.percent, 11.0);
        let right = self.x + (label + value + 20.0).max(min);
        self.marks.push(ChipMark::Pill {
            left: self.x,
            right,
            height: 22.0 * self.font * self.scale,
            ratio: window.ratio,
            ink: MarkInk::Level(window.color),
        });
        self.text(
            &window.label,
            9.0,
            true,
            MarkAlign::Leading,
            self.x + 8.0,
            self.x + 8.0 + label,
            0.0,
            MarkInk::Primary,
        );
        self.text(
            &window.percent,
            11.0,
            true,
            MarkAlign::Trailing,
            right - 8.0 - value,
            right - 8.0,
            0.0,
            MarkInk::Primary,
        );
        self.x = right;
    }
}

/// Splits `$12.50` or `12.50 CNY` into its currency and amount. A value that is not one
/// plain amount keeps its text whole.
fn split_currency(value: &str) -> (Option<&str>, &str) {
    let digit = |c: char| c.is_ascii_digit();
    let (Some(from), Some(to)) = (value.find(digit), value.rfind(digit)) else {
        return (None, value);
    };
    let (before, after) = (value[..from].trim(), value[to + 1..].trim());
    let currency = |text: &str| {
        (1..=3).contains(&text.chars().count())
            && !text.contains(|c: char| c == '-' || c == '−' || c == '%' || c.is_whitespace())
    };
    match (before, after) {
        (symbol, "") if currency(symbol) => (Some(symbol), &value[from..=to]),
        ("", code) if currency(code) => (Some(code), &value[from..=to]),
        _ => (None, value),
    }
}

/// Splits `$12.50` into `$12` and `.50`; amounts without decimals stay whole.
fn split_amount(value: &str) -> (&str, &str) {
    match value.rfind('.') {
        Some(at) if value[at + 1..].starts_with(|c: char| c.is_ascii_digit()) => value.split_at(at),
        _ => (value, ""),
    }
}

/// Appends everything the styled painter reads, quantized to what is visible.
pub(crate) fn write_cache_key(
    base: &WidgetChipSpec,
    look: Look,
    show_reset: bool,
    out: &mut String,
) {
    use std::fmt::Write as _;
    let Some(view) = AiStyleView::from_spec(base) else {
        base.write_cache_key(out);
        return;
    };
    let look = view.effective_look(look);
    let permille = |ratio: Option<f32>| ratio.map_or(-1, |ratio| (ratio * 1000.0).round() as i32);
    let _ = write!(
        out,
        "AiStyled|{look:?}|{}|{:?}",
        view.provider_id, view.brand
    );
    match &view.data {
        AiStyleData::Quota(windows) => {
            let shown = match look {
                Look::Rings | Look::Columns | Look::Capsules => 2,
                _ => 1,
            };
            for (index, window) in windows.iter().take(shown).enumerate() {
                let _ = write!(
                    out,
                    "|{}:{}:{}:{:?}",
                    window.label,
                    window.percent,
                    permille(window.ratio),
                    window.color
                );
                if index == 0 && (show_reset || look == Look::Reset) {
                    let _ = write!(out, ":{}", window.reset);
                }
            }
        }
        AiStyleData::Balance { name, value, ratio } => {
            let _ = write!(out, "|{name}|{value}|{}", permille(*ratio));
        }
        AiStyleData::Status(status) => {
            let _ = write!(out, "|{status}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::AiWidgetFamily;
    use opentaskbar_widgets::telemetry::AiPercentMode;

    fn measure(text: &str, size: f32, _bold: bool) -> f32 {
        text.chars().count() as f32 * size * 0.56
    }

    fn quota(provider_id: &'static str, used: &[Option<f32>]) -> WidgetChipSpec {
        WidgetChipSpec::AiDual {
            provider_id,
            brand_color: Some((200, 120, 90)),
            rows: used
                .iter()
                .zip(["5h", "7d"])
                .map(|(used, label)| {
                    let reset = if used.is_some() { "2h 14m" } else { "–" };
                    (label.to_owned(), *used, (10, 200, 90), reset.to_owned())
                })
                .collect(),
            session_row: 0,
            percent: AiPercentMode::Off,
        }
    }

    fn copilot(used: Option<f32>) -> WidgetChipSpec {
        WidgetChipSpec::AiCopilot {
            value_text: used.map_or("–".into(), |used| percent_text(1.0 - used)),
            meta_text: if used.is_some() { "01-04" } else { "Sign in" }.into(),
            used,
            bar_color: (10, 200, 90),
        }
    }

    fn balance(
        provider_id: &'static str,
        name: &'static str,
        value: &str,
        credit_ratio: Option<f32>,
    ) -> WidgetChipSpec {
        WidgetChipSpec::AiBalance {
            credit_ratio,
            provider_id,
            name,
            brand_color: (80, 110, 250),
            value_text: value.to_owned(),
        }
    }

    /// Every provider with regular, full, empty and missing data.
    fn samples() -> Vec<(&'static str, WidgetChipSpec)> {
        let mut samples = Vec::new();
        for id in ["aiusage_claude", "aiusage_codex", "aiusage_ollama"] {
            for used in [
                [Some(0.42), Some(0.1)],
                [Some(0.0), Some(1.0)],
                [None, None],
            ] {
                samples.push((id, quota(id, &used)));
            }
        }
        for used in [Some(0.42), Some(0.0), Some(1.0), None] {
            samples.push(("aiusage_cursor", quota("aiusage_cursor", &[used])));
            samples.push(("aiusage_copilot", copilot(used)));
        }
        for (id, name) in [
            ("aiusage_openrouter", "OpenRouter"),
            ("aiusage_ollama", "Ollama"),
            ("aiusage_deepseek", "DeepSeek"),
            ("aiusage_kimi", "Kimi"),
        ] {
            let ratio = matches!(id, "aiusage_openrouter" | "aiusage_ollama").then_some(0.62);
            samples.push((id, balance(id, name, "$12.50", ratio)));
            samples.push((id, balance(id, name, "104250.75 CNY", ratio)));
            samples.push((id, balance(id, name, "–", None)));
        }
        samples
    }

    fn texts(layout: &ChipLayout) -> Vec<&str> {
        layout
            .marks
            .iter()
            .filter_map(|mark| match mark {
                ChipMark::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn natural_layouts_fit_their_width_and_keep_texts_apart() {
        for (id, spec) in samples() {
            let view = AiStyleView::from_spec(&spec).expect("AI spec");
            let family = AiWidgetFamily::for_widget(id).expect("family");
            for &look in &family.appearances()[1..] {
                for show_reset in [false, true] {
                    let layout = layout(&view, look, show_reset, None, &measure);
                    let context = format!("{id} {look:?} {:?}", view.data);
                    let mut boxes: Vec<(f32, f32, f32)> = Vec::new();
                    for mark in &layout.marks {
                        let (left, right) = mark.span();
                        assert!(left >= 7.0 && right <= layout.width - 7.0, "{context}");
                        if let ChipMark::Text {
                            left, right, dy, ..
                        } = mark
                        {
                            for (other_left, other_right, other_dy) in &boxes {
                                let same_line = (dy - other_dy).abs() < 8.0;
                                let apart = left >= other_right || right <= other_left;
                                assert!(!same_line || apart, "{context}: overlap");
                            }
                            boxes.push((*left, *right, *dy));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_chips_stay_inside_and_keep_the_primary_reading() {
        for (id, spec) in samples() {
            let view = AiStyleView::from_spec(&spec).expect("AI spec");
            let family = AiWidgetFamily::for_widget(id).expect("family");
            for &look in &family.appearances()[1..] {
                let natural = layout(&view, look, true, None, &measure).width;
                for (width, height) in [(natural * 0.82, 40.0), (76.0, 26.0)] {
                    let fitted = layout(&view, look, true, Some((width, height)), &measure);
                    for mark in &fitted.marks {
                        let (left, right) = mark.span();
                        assert!(
                            left >= 0.0 && right <= width + 0.5,
                            "{id} {look:?} {width}x{height}: {mark:?}"
                        );
                    }
                    assert!(!texts(&fitted).is_empty(), "{id} {look:?}");
                }
            }
        }
    }

    #[test]
    fn compact_chips_keep_whole_amounts_and_the_reset_countdown() {
        let amount = balance("aiusage_ollama", "Ollama", "$6.20", Some(0.3));
        let amount = AiStyleView::from_spec(&amount).unwrap();
        for &look in &AiWidgetFamily::CreditBalance.appearances()[1..] {
            let natural = layout(&amount, look, true, None, &measure).width;
            let fitted = layout(&amount, look, true, Some((natural * 0.82, 40.0)), &measure);
            for mark in &fitted.marks {
                if let ChipMark::Text {
                    text,
                    size,
                    left,
                    right,
                    ..
                } = mark
                {
                    let needed = measure(text, *size, true) * fitted.scale;
                    assert!(right - left >= needed, "{look:?} trims {text}");
                }
            }
            assert!(texts(&fitted).concat().contains("$6.20"), "{look:?}");
        }
        let quota = AiStyleView::from_spec(&quota("aiusage_claude", &[Some(0.4); 2])).unwrap();
        let natural = layout(&quota, Look::Reset, true, None, &measure).width;
        let fitted = layout(
            &quota,
            Look::Reset,
            true,
            Some((natural * 0.82, 40.0)),
            &measure,
        );
        assert!(texts(&fitted).contains(&"2h 14m"));
    }

    /// Shapes and texts of a layout without their colours, sizes and places.
    fn outline(layout: &ChipLayout) -> String {
        layout
            .marks
            .iter()
            .map(|mark| match mark {
                ChipMark::Text { text, .. } => format!("text {text};"),
                ChipMark::Arc { half, .. } => format!("arc {half};"),
                mark => {
                    let shape = format!("{mark:?}");
                    let name = shape.split([' ', '{']).next().unwrap_or_default();
                    format!("{name};")
                }
            })
            .collect()
    }

    #[test]
    fn looks_of_a_provider_keep_their_own_shape_on_a_narrow_chip() {
        for (id, spec) in [
            ("aiusage_claude", quota("aiusage_claude", &[Some(0.36); 2])),
            ("aiusage_cursor", quota("aiusage_cursor", &[Some(0.36)])),
            (
                "aiusage_openrouter",
                balance("aiusage_openrouter", "OpenRouter", "$12.50", Some(0.62)),
            ),
            (
                "aiusage_kimi",
                balance("aiusage_kimi", "Kimi", "$12.50", None),
            ),
        ] {
            let view = AiStyleView::from_spec(&spec).unwrap();
            let family = AiWidgetFamily::for_widget(id).unwrap();
            for share in [1.0, 0.84, 0.72] {
                let mut seen: Vec<(Look, String)> = Vec::new();
                for &look in &family.appearances()[1..] {
                    let natural = layout(&view, look, false, None, &measure).width;
                    let size = Some((natural * share, 40.0));
                    let outline = outline(&layout(&view, look, false, size, &measure));
                    let twin = seen.iter().find(|(_, other)| *other == outline);
                    assert!(twin.is_none(), "{id} {share}: {look:?} looks like {twin:?}");
                    seen.push((look, outline));
                }
            }
        }
    }

    #[test]
    fn a_crowded_dock_drops_the_reset_time_and_keeps_the_design() {
        let view = AiStyleView::from_spec(&quota("aiusage_claude", &[Some(0.36); 2])).unwrap();
        for &look in &AiWidgetFamily::DualQuota.appearances()[1..] {
            let natural = layout(&view, look, true, None, &measure).width;
            let narrow = layout(&view, look, true, Some((natural * 0.84, 40.0)), &measure);
            let plain = layout(&view, look, false, None, &measure);
            assert_eq!(
                outline(&narrow),
                outline(&plain),
                "{look:?} loses more than its reset time"
            );
        }
    }

    #[test]
    fn missing_data_differs_from_an_exhausted_quota() {
        let missing = AiStyleView::from_spec(&quota("aiusage_claude", &[None, None])).unwrap();
        let exhausted =
            AiStyleView::from_spec(&quota("aiusage_claude", &[Some(1.0), Some(1.0)])).unwrap();
        for &look in &AiWidgetFamily::DualQuota.appearances()[1..] {
            let missing = layout(&missing, look, true, None, &measure);
            let exhausted = layout(&exhausted, look, true, None, &measure);
            assert!(texts(&missing).contains(&"–"), "{look:?}");
            assert!(!texts(&missing).contains(&percent_text(0.0).as_str()));
            assert!(texts(&exhausted).contains(&percent_text(0.0).as_str()));
            assert!(missing.marks.iter().all(|mark| !matches!(
                mark,
                ChipMark::Bar { ratio: Some(_), .. }
                    | ChipMark::Column { ratio: Some(_), .. }
                    | ChipMark::Pill { ratio: Some(_), .. }
                    | ChipMark::Arc { ratio: Some(_), .. }
            )));
        }
    }

    #[test]
    fn width_does_not_change_between_one_and_three_digit_percentages() {
        for &look in &AiWidgetFamily::DualQuota.appearances()[1..] {
            let width = |used: f32| {
                let view = AiStyleView::from_spec(&quota("aiusage_claude", &[Some(used); 2]));
                layout(&view.unwrap(), look, true, None, &measure).width
            };
            assert_eq!(width(0.0), width(0.95), "{look:?}");
        }
    }

    #[test]
    fn looks_follow_the_data_shape_a_provider_currently_reports() {
        let windows = quota("aiusage_ollama", &[Some(0.4), Some(0.2)]);
        let windows = AiStyleView::from_spec(&windows).unwrap();
        assert_eq!(windows.effective_look(Look::Headline), Look::Focus);
        assert_eq!(windows.effective_look(Look::Rings), Look::Rings);
        let plain = balance("aiusage_openrouter", "OpenRouter", "$5.00", None);
        let plain = AiStyleView::from_spec(&plain).unwrap();
        assert_eq!(plain.effective_look(Look::Segments), Look::Headline);
        assert_eq!(plain.effective_look(Look::Badge), Look::Badge);
    }

    #[test]
    fn used_percent_mode_flips_text_and_fill_together() {
        let mut spec = quota("aiusage_codex", &[Some(0.3), Some(0.2)]);
        if let WidgetChipSpec::AiDual { percent, .. } = &mut spec {
            *percent = AiPercentMode::Used;
        }
        let AiStyleData::Quota(windows) = AiStyleView::from_spec(&spec).unwrap().data else {
            panic!("expected quota windows");
        };
        assert_eq!(windows[0].ratio, Some(0.3));
        assert_eq!(windows[0].percent, percent_text(0.3));
    }

    #[test]
    fn cache_key_tracks_only_what_the_look_paints() {
        let key = |spec: &WidgetChipSpec, look, show_reset| {
            let mut out = String::new();
            write_cache_key(spec, look, show_reset, &mut out);
            out
        };
        let base = quota("aiusage_claude", &[Some(0.42), Some(0.1)]);
        let mut ticked = base.clone();
        if let WidgetChipSpec::AiDual { rows, .. } = &mut ticked {
            "2h 13m".clone_into(&mut rows[0].3);
        }
        assert_eq!(
            key(&base, Look::Rings, false),
            key(&ticked, Look::Rings, false)
        );
        assert_ne!(
            key(&base, Look::Rings, true),
            key(&ticked, Look::Rings, true)
        );
        assert_ne!(
            key(&base, Look::Reset, false),
            key(&ticked, Look::Reset, false)
        );
        let other_week = quota("aiusage_claude", &[Some(0.42), Some(0.9)]);
        assert_eq!(
            key(&base, Look::Focus, false),
            key(&other_week, Look::Focus, false)
        );
        assert_ne!(
            key(&base, Look::Columns, false),
            key(&other_week, Look::Columns, false)
        );
    }

    #[test]
    fn currencies_leave_an_amount_whole_when_they_are_not_one() {
        assert_eq!(split_currency("$12.50"), (Some("$"), "12.50"));
        assert_eq!(split_currency("104.20 CNY"), (Some("CNY"), "104.20"));
        for whole in ["12.50", "-$3.10", "–", "", "62% left", "$5 / $10 left"] {
            assert_eq!(split_currency(whole), (None, whole));
        }
    }

    #[test]
    fn amounts_split_only_at_decimals() {
        assert_eq!(split_amount("$12.50"), ("$12", ".50"));
        assert_eq!(split_amount("104.20 CNY"), ("104", ".20 CNY"));
        assert_eq!(split_amount("$12"), ("$12", ""));
        assert_eq!(split_amount("–"), ("–", ""));
    }
}
