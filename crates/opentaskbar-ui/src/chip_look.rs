//! Layout of the opt-in chip looks.
//!
//! [`ChipLookData`] is what the chip knows at the moment it is drawn. A share that the
//! widget cannot report stays `None` and draws an empty track, never a made-up value.

use opentaskbar_core::settings::ChipLook as Look;

use crate::chip_marks::{
    ChipLayout, ChipMark, DAY_COLUMNS, MarkAlign, MarkInk, MarkTone, Pen, fit,
};
use crate::chip_spec::{IslandDevIcon, WidgetIcon, quick_settings_layout};

mod developer;
mod personal;
mod services;
mod social;

pub use personal::{ItemKind, ItemState};

const CONTENT_LEFT: f32 = 12.0;
/// Longest city or prayer name before it is trimmed.
const NAME_MAX: f32 = 120.0;

const GLYPH_SUN: char = '\u{E706}';
const GLYPH_MOON: char = '\u{E708}';
const GLYPH_GLOBE: char = '\u{E774}';
const GLYPH_STOPWATCH: char = '\u{E916}';
const GLYPH_COUNTDOWN: char = '\u{EA8F}';
const GLYPH_FOCUS: char = '\u{E7C8}';
const GLYPH_KEYBOARD: char = '\u{E765}';
const GLYPH_AWAKE: char = '\u{EC32}';
const GLYPH_CHEVRON: char = '\u{E70D}';
const GLYPH_UP: char = '\u{E74A}';
const GLYPH_DOWN: char = '\u{E74B}';
const GLYPH_FLAT: char = '\u{E738}';
/// Wi-Fi, Bluetooth and Night light.
const CONTROL_GLYPHS: [char; 3] = ['\u{E701}', '\u{E702}', GLYPH_MOON];
/// Region, window and full screen capture.
const CAPTURE_GLYPHS: [char; 3] = ['\u{E7A8}', '\u{E737}', '\u{E7F4}'];
/// Natural width of the Quick Settings chip in every look.
const CONTROLS_WIDTH: f32 = 216.0;
/// Longest capture mode name in the three-name look before it is trimmed.
const CAPTURE_NAME_MAX: f32 = 66.0;
/// Room kept for the inline Keep Awake switch at any chip height.
const SWITCH_RESERVE: f32 = 45.0;

/// Horizontal padding of the Keep Awake chip.
#[must_use]
pub fn awake_side_pad(height: f32) -> f32 {
    if height <= 42.0 { 10.0 } else { 12.0 }
}

/// Width of the inline Keep Awake switch shown in the OFF state.
#[must_use]
pub fn awake_switch_width(height: f32) -> f32 {
    if height <= 42.0 { 24.0 } else { 26.0 }
}

/// Click and paint bounds of the inline Keep Awake switch. A chip as narrow as its icon
/// has no switch.
#[must_use]
pub fn awake_switch_bounds(width: f32, height: f32) -> Option<(f32, f32, f32, f32)> {
    if width < 56.0 {
        return None;
    }
    let h = if height <= 42.0 { 14.0 } else { 16.0 };
    let right = width - awake_side_pad(height);
    let left = right - awake_switch_width(height);
    Some((left, (height - h) * 0.5, right, (height + h) * 0.5))
}

/// Click zones of the Screenshot chip: region, window and full screen capture. A mode the
/// look does not offer has an empty zone.
fn capture_zones(look: Look, width: f32) -> [(f32, f32); 3] {
    match look {
        Look::Single => [(0.0, width), (width, width), (width, width)],
        Look::Split => {
            let side = (width * 0.2).min(30.0);
            let (window, full) = (width - side * 2.0 - 4.0, width - side - 4.0);
            [(0.0, window), (window, full), (full, width)]
        }
        _ => {
            let third = width / 3.0;
            [(0.0, third), (third, third * 2.0), (third * 2.0, width)]
        }
    }
}

/// Capture mode under `x` on the Screenshot chip.
#[must_use]
pub fn capture_zone(look: Look, x: f32, width: f32) -> u8 {
    if !x.is_finite() || width <= 0.0 {
        return 0;
    }
    capture_zones(look, width)
        .iter()
        .rposition(|&(left, right)| right > left && x >= left)
        .unwrap_or(0) as u8
}

/// Horizontal bounds of an inline control, for its hover highlight.
#[must_use]
pub fn control_bounds(data: &ChipLookData, look: Look, width: f32, zone: u8) -> Option<(f32, f32)> {
    let zone = usize::from(zone);
    match data {
        ChipLookData::Controls { .. } => quick_settings_layout(width).zones.get(zone).copied(),
        ChipLookData::Capture(_) => capture_zones(look, width)
            .get(zone)
            .map(|&(left, right)| (left.max(4.0), right.min(width - 4.0))),
        _ => None,
    }
    .filter(|(left, right)| right > left)
}

/// Share in thousandths, so equal chips compare equal and share one cached surface.
#[must_use]
pub fn permille(ratio: f32) -> u16 {
    (ratio.clamp(0.0, 1.0) * 1000.0).round() as u16
}

/// Most points of a trend line; longer histories are thinned out.
const TREND_POINTS_MAX: usize = 24;

/// Known readings of a price history scaled between their lowest and highest value.
/// Fewer than two readings make no line, so the result is empty.
#[must_use]
pub fn trend_points(history: impl IntoIterator<Item = f64>) -> Vec<u16> {
    let known: Vec<f64> = history.into_iter().filter(|v| v.is_finite()).collect();
    if known.len() < 2 {
        return Vec::new();
    }
    let low = known.iter().copied().fold(f64::INFINITY, f64::min);
    let range = known.iter().copied().fold(f64::NEG_INFINITY, f64::max) - low;
    let count = known.len().min(TREND_POINTS_MAX);
    (0..count)
        .map(|index| known[index * (known.len() - 1) / (count - 1)])
        .map(|value| {
            if range > 0.0 {
                permille(((value - low) / range) as f32)
            } else {
                500
            }
        })
        .collect()
}

/// Direction of a price change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuoteMove {
    Up,
    Down,
    /// No change at the displayed precision.
    Flat,
    /// The source reports no change, or the user hides it.
    Unknown,
}

impl QuoteMove {
    /// Direction of a change shown with two decimals.
    #[must_use]
    pub fn from_percent(percent: Option<f64>) -> Self {
        match percent.filter(|percent| percent.is_finite()) {
            None => Self::Unknown,
            Some(percent) if format!("{:.2}", percent.abs()) == "0.00" => Self::Flat,
            Some(percent) if percent > 0.0 => Self::Up,
            Some(_) => Self::Down,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerKind {
    Stopwatch,
    Countdown,
    Focus,
    Break,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerState {
    /// Not started.
    Ready,
    Running,
    Paused,
    /// Running, with a minute or less to go.
    Ending,
    Done,
}

/// Values a look can draw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChipLookData {
    /// Day, week, month or year progress.
    Period {
        percent: String,
        /// Localized period name.
        unit: String,
        /// Localized time left.
        left: String,
        share: u16,
    },
    City {
        code: String,
        city: String,
        time: String,
        utc: String,
        night: bool,
    },
    Prayer {
        name: String,
        time: String,
        countdown: String,
        city: String,
        /// Elapsed share of the current period, when its start is known.
        share: Option<u16>,
        soon: bool,
    },
    /// Message shown while the prayer times are not available.
    Notice(String),
    Timer {
        kind: TimerKind,
        state: TimerState,
        time: String,
        /// Full length of the countdown or focus phase, when there is one.
        total: Option<String>,
        /// Share of `total` still left.
        share: Option<u16>,
        /// Localized state, or the phase of a focus session.
        label: String,
    },
    /// Battery charge, volume or screen brightness.
    Level {
        glyph: char,
        /// Percentage or state; empty while the widget hides its value.
        value: String,
        /// Charging state, or the number of displays.
        caption: String,
        share: Option<u16>,
        tone: MarkTone,
    },
    /// Quick Settings: Wi-Fi, Bluetooth and Night light.
    Controls {
        on: [bool; 3],
        labels: [String; 3],
    },
    Layout {
        code: String,
        name: String,
    },
    Awake {
        active: bool,
        /// Time left while active, otherwise the widget's name.
        value: String,
        /// Localized on or off.
        status: String,
        detail: String,
        tone: MarkTone,
    },
    /// Names of the region, window and full screen capture modes.
    Capture([String; 3]),
    /// Exchange rate, crypto or stock price.
    Quote {
        glyph: char,
        symbol: String,
        /// Localized price; `None` while there is none, which shows `status` instead.
        price: Option<String>,
        /// Localized change; `None` when it is unknown or hidden.
        change: Option<String>,
        movement: QuoteMove,
        /// Recent prices from [`trend_points`]; empty when the source has no history.
        trend: Vec<u16>,
        /// The price is older than its source promises.
        stale: bool,
        status: String,
    },
    /// Open pull requests and issues.
    Pulls {
        /// Repository or account the counts belong to.
        title: String,
        /// `None` while the count is unknown, which draws a dash and never a zero.
        pulls: Option<String>,
        issues: Option<String>,
        /// Both counts together, when both are known.
        total: Option<String>,
        /// At least one pull request or issue is open.
        open: bool,
        stale: bool,
    },
    /// Practice of the last days: contributions or solved problems.
    Contributions {
        icon: IslandDevIcon,
        /// Contributions of today, or every solved problem.
        count: String,
        /// Localized name of the current day, or the name of the service.
        label: String,
        /// Something was contributed or submitted today.
        active: bool,
        /// Localized length of the streak.
        streak: String,
        /// Levels of the last days from 0 to 4, oldest first.
        days: [u8; DAY_COLUMNS],
        stale: bool,
    },
    Stars {
        stars: String,
        /// Stars gained in `period`.
        growth: String,
        growing: bool,
        /// Localized name of the period.
        period: String,
        stale: bool,
    },
    Repo {
        name: String,
        /// `None` when it is detached or the user hides it.
        branch: Option<String>,
        /// Commits ahead and behind; `None` when even or without an upstream.
        sync: Option<String>,
        /// Localized number of changed files; `None` when the user hides it.
        changes: Option<String>,
        /// Whether the working tree has no changes; `None` when the user hides them.
        clean: Option<bool>,
        /// Short ID of the last commit.
        commit: Option<String>,
        tone: MarkTone,
        stale: bool,
    },
    /// Main count of a hosted service with one detail.
    Service {
        icon: IslandDevIcon,
        /// Main count, or the state of a service that reports none.
        value: String,
        /// What `value` counts.
        caption: String,
        /// Detail beside the value; `None` when the service reports none.
        badge: Option<String>,
        /// Both lines of the two-line look.
        lines: [String; 2],
        tone: MarkTone,
        /// Something needs attention: bounced emails, urgent issues or an unhealthy project.
        attention: bool,
        /// Part of the chip its capsule fills; `None` leaves it empty.
        fill: Option<u16>,
        stale: bool,
    },
    /// Visitors or clicks of a period.
    Traffic {
        icon: IslandDevIcon,
        name: String,
        /// Localized period the count covers.
        period: String,
        count: String,
        /// Localized change from the period before; `None` when the source reports none.
        change: Option<String>,
        movement: QuoteMove,
        /// Daily counts from [`trend_points`]; empty when the source reports fewer than two.
        trend: Vec<u16>,
        /// The period has any traffic.
        active: bool,
        stale: bool,
    },
    /// Live state of the watched channels.
    Stream {
        icon: IslandDevIcon,
        /// The channel the values belong to, or the platform when they cover several.
        name: String,
        /// Localized live or offline state, or the number of live channels.
        status: String,
        live: bool,
        /// Number of live channels.
        count: String,
        /// Viewers of every live channel; `None` while offline or when one is unreported.
        viewers: Option<String>,
        stale: bool,
    },
    /// Subscribers or followers of one account.
    Audience {
        icon: IslandDevIcon,
        name: String,
        /// Main count; a dash when the account hides it.
        count: String,
        /// Localized name of `count`.
        label: String,
        /// Followed accounts and their localized name; `None` on platforms without one.
        following: Option<(String, String)>,
        stale: bool,
    },
    /// Notes, tasks, shelved files, clips or unread emails. Clipboard contents, file paths
    /// and email addresses never get here.
    Items {
        kind: ItemKind,
        state: ItemState,
        glyph: char,
        /// Latest or next item, or the widget's name while there is none to show.
        title: String,
        /// `None` when it is unknown.
        count: Option<String>,
        /// Localized count, or the state in words.
        summary: String,
        /// Types of the shelved files.
        tags: Vec<String>,
    },
    /// Chip of a user-created widget.
    Custom {
        label: String,
        value: String,
        /// Level the widget reports; `None` when it reports none.
        share: Option<u16>,
        icon: WidgetIcon,
        tone: MarkTone,
    },
    /// Developer or social widget without data: a placeholder and the reason for it.
    Waiting {
        icon: IslandDevIcon,
        placeholder: String,
        status: String,
    },
}

/// How much of a look is drawn on a narrowing chip.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Detail {
    Full,
    /// Main value with its shortest marker.
    Lean,
    /// Main value only, in smaller type.
    Tiny,
}

/// Lays out `data` with `look`; see [`crate::chip_marks`] for the arguments.
pub fn layout(
    data: &ChipLookData,
    look: Look,
    available: Option<(f32, f32)>,
    measure: &dyn Fn(&str, f32, bool) -> f32,
) -> ChipLayout {
    if let ChipLookData::Controls { .. } | ChipLookData::Capture(_) = data {
        // Inline controls sit in their click zones, which follow the chip's own width.
        let mut chip = fit(0.0, available, &[()], measure, |pen, ()| {
            let width = available.map(|(width, _)| width);
            pen.x = match data {
                ChipLookData::Controls { on, labels } => {
                    pen.draw_controls(*on, labels, look, width.unwrap_or(CONTROLS_WIDTH))
                }
                ChipLookData::Capture(names) => pen.draw_capture(names, look, width),
                _ => return,
            };
            pen.trailing = 0.0;
        });
        chip.mirrored = false;
        return chip;
    }
    let details = [Detail::Full, Detail::Lean, Detail::Tiny];
    let switch = matches!(data, ChipLookData::Awake { active: false, .. })
        && available.map_or(look != Look::Icon, |(width, _)| width >= 56.0);
    let mut chip = fit(CONTENT_LEFT, available, &details, measure, |pen, detail| {
        pen.x = if detail == Detail::Tiny {
            7.0
        } else {
            CONTENT_LEFT
        };
        pen.trailing = if switch { SWITCH_RESERVE } else { pen.x };
        pen.draw_look(data, look, detail);
    });
    if matches!(data, ChipLookData::Awake { .. }) {
        chip.mirrored = false;
    }
    let height = available.map_or(40.0, |(_, height)| height);
    if switch && let Some(bounds) = awake_switch_bounds(chip.width, height) {
        push_switch(&mut chip, bounds);
    }
    chip
}

/// Inline Keep Awake switch in its OFF position, exactly over its click target.
fn push_switch(chip: &mut ChipLayout, (left, top, right, bottom): (f32, f32, f32, f32)) {
    for mark in &mut chip.marks {
        if let ChipMark::Text {
            left: l, right: r, ..
        }
        | ChipMark::Pill {
            left: l, right: r, ..
        } = mark
        {
            *r = r.min(left - 4.0).max(*l);
        }
    }
    let height = bottom - top;
    chip.marks.push(ChipMark::Bar {
        left,
        right,
        dy: 0.0,
        thickness: height,
        ratio: None,
        ink: MarkInk::Secondary,
    });
    chip.marks.push(ChipMark::Dot {
        cx: left + height * 0.5,
        radius: height * 0.5 - 3.0,
        ink: MarkInk::Secondary,
    });
}

fn ratio(share: u16) -> f32 {
    f32::from(share) / 1000.0
}

/// `time` with every digit widened, so a running timer never resizes its chip.
fn steady(time: &str) -> String {
    time.chars()
        .map(|ch| if ch.is_ascii_digit() { '0' } else { ch })
        .collect()
}

impl Pen<'_> {
    fn draw_look(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        match data {
            ChipLookData::Period {
                percent,
                unit,
                left,
                share,
            } => self.draw_period((percent, unit, left), ratio(*share), look, detail),
            ChipLookData::City {
                code,
                city,
                time,
                utc,
                night,
            } => self.draw_city((code, city, time, utc), *night, look, detail),
            ChipLookData::Prayer {
                name,
                time,
                countdown,
                city,
                share,
                soon,
            } => {
                let tone = if *soon {
                    MarkTone::Warn
                } else {
                    MarkTone::Good
                };
                self.draw_prayer(
                    (name, time, countdown, city),
                    share.map(ratio),
                    MarkInk::Tone(tone),
                    look,
                    detail,
                );
            }
            ChipLookData::Notice(text) => {
                if detail != Detail::Tiny {
                    self.glyph(GLYPH_MOON, MarkInk::Secondary);
                }
                let width = self.text_width(text, 11.0, false).min(150.0);
                self.run(text, 11.0, false, width, MarkInk::Primary);
            }
            ChipLookData::Timer {
                kind,
                state,
                time,
                total,
                share,
                label,
            } => self.draw_timer(
                *kind,
                *state,
                (time, total.as_deref(), label),
                share.map(ratio),
                look,
                detail,
            ),
            ChipLookData::Level {
                glyph,
                value,
                caption,
                share,
                tone,
            } => self.draw_level(
                *glyph,
                (value, caption),
                share.map(ratio),
                MarkInk::Tone(*tone),
                look,
                detail,
            ),
            ChipLookData::Layout { code, name } => self.draw_keyboard(code, name, look, detail),
            ChipLookData::Awake {
                active,
                value,
                status,
                detail: caption,
                tone,
            } => self.draw_awake(
                *active,
                (value, status, caption),
                MarkInk::Tone(*tone),
                look,
                detail,
            ),
            ChipLookData::Quote { .. } => self.draw_quote(data, look, detail),
            ChipLookData::Pulls { .. }
            | ChipLookData::Contributions { .. }
            | ChipLookData::Stars { .. }
            | ChipLookData::Repo { .. }
            | ChipLookData::Service { .. }
            | ChipLookData::Traffic { .. }
            | ChipLookData::Stream { .. }
            | ChipLookData::Audience { .. }
            | ChipLookData::Waiting { .. } => self.draw_developer(data, look, detail),
            ChipLookData::Items { .. } => self.draw_items(data, look, detail),
            ChipLookData::Custom { .. } => self.draw_custom(data, look, detail),
            ChipLookData::Controls { .. } | ChipLookData::Capture(_) => {}
        }
    }

    /// State stripe at the leading edge; unlit it is an empty track.
    fn stripe(&mut self, lit: bool, ink: MarkInk) {
        self.marks.push(ChipMark::Column {
            left: self.x,
            width: 3.0,
            height: self.graphic - 8.0,
            ratio: lit.then_some(1.0),
            ink,
        });
        self.x += 10.0;
    }

    fn clock_mark(&mut self) {
        self.marks.push(ChipMark::Clock {
            cx: self.x + 6.0,
            radius: 6.0,
        });
        self.x += 19.0;
    }

    fn move_mark(&mut self, movement: QuoteMove, ink: MarkInk) {
        match movement {
            QuoteMove::Up => self.glyph(GLYPH_UP, ink),
            QuoteMove::Down => self.glyph(GLYPH_DOWN, ink),
            QuoteMove::Flat => self.glyph(GLYPH_FLAT, ink),
            QuoteMove::Unknown => self.dot(ink),
        }
    }

    fn draw_quote(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Quote {
            glyph,
            symbol,
            price,
            change,
            movement,
            trend,
            stale,
            status,
        } = data
        else {
            return;
        };
        let (movement, stale) = (*movement, *stale);
        let tone = |movement| {
            MarkInk::Tone(match movement {
                _ if stale => MarkTone::Warn,
                QuoteMove::Up => MarkTone::Good,
                QuoteMove::Down => MarkTone::Alert,
                QuoteMove::Flat | QuoteMove::Unknown => MarkTone::Muted,
            })
        };
        let ink = tone(movement);
        let full = detail == Detail::Full;
        let Some(price) = price else {
            let size = if detail == Detail::Tiny { 10.5 } else { 12.0 };
            if !symbol.is_empty() {
                let width = self.text_width(symbol, size, true).min(NAME_MAX);
                self.value_only(symbol, size, width);
                self.x += 7.0;
            }
            if full || symbol.is_empty() {
                self.caption(status);
            } else {
                self.x -= 7.0;
            }
            return;
        };
        match detail {
            Detail::Tiny => {
                // A smaller price is still exact; a shortened one is not.
                let width = self.time_width(price, 10.5);
                let room = self.available.map_or(width, |chip| chip - self.x * 2.0);
                let size = 10.5 * (room / width).clamp(0.72, 1.0);
                let width = self.time_width(price, size);
                return self.value_only(price, size, width);
            }
            Detail::Lean => {
                if stale {
                    self.clock_mark();
                } else if look != Look::Minimal && movement != QuoteMove::Unknown {
                    self.move_mark(movement, ink);
                }
                return self.time(price, 12.0);
            }
            Detail::Full => {}
        }
        if stale {
            // Tells an old price apart without its colour as well.
            self.clock_mark();
        }
        match look {
            Look::Stacked => {
                self.glyph(*glyph, MarkInk::Tone(MarkTone::Accent));
                let change = change.as_deref().unwrap_or_default();
                let symbol_width = self.text_width(symbol, 9.5, false).min(NAME_MAX);
                let change_width = if change.is_empty() {
                    0.0
                } else {
                    self.time_width(change, 9.5)
                };
                let left = self.x;
                let right =
                    left + (symbol_width + 7.0 + change_width).max(self.time_width(price, 12.5));
                let lead = MarkAlign::Leading;
                self.text(
                    symbol,
                    9.5,
                    false,
                    lead,
                    left,
                    left + symbol_width,
                    -7.0,
                    MarkInk::Secondary,
                );
                self.text(
                    change,
                    9.5,
                    true,
                    MarkAlign::Trailing,
                    right - change_width,
                    right,
                    -7.0,
                    ink,
                );
                self.text(price, 12.5, true, lead, left, right, 6.0, MarkInk::Primary);
                self.x = right;
            }
            Look::Arrow => {
                self.move_mark(movement, ink);
                self.time(price, 13.0);
                self.x += 7.0;
                self.caption(symbol);
            }
            _ => {
                self.caption(symbol);
                self.x += 6.0;
                self.time(price, if look == Look::Minimal { 14.0 } else { 13.0 });
                match (look, change) {
                    (Look::Badge, Some(change)) => {
                        self.x += 8.0;
                        self.badge(change, ink);
                    }
                    (Look::Trend, _) if trend.len() > 1 => {
                        self.x += 9.0;
                        let direction = match trend[trend.len() - 1].cmp(&trend[0]) {
                            std::cmp::Ordering::Greater => QuoteMove::Up,
                            std::cmp::Ordering::Less => QuoteMove::Down,
                            std::cmp::Ordering::Equal => QuoteMove::Flat,
                        };
                        self.marks.push(ChipMark::Trend {
                            left: self.x,
                            right: self.x + 44.0,
                            height: self.graphic * 0.55,
                            points: trend.clone(),
                            ink: tone(direction),
                        });
                        self.x += 44.0;
                    }
                    // Without a history the reported change takes the place of the line.
                    (Look::Trend, Some(change)) => {
                        self.x += 7.0;
                        let width = self.time_width(change, 11.0);
                        self.run(change, 11.0, true, width, ink);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Chip with nothing but its icon.
    fn lone_glyph(&mut self, glyph: char, ink: MarkInk, detail: Detail) {
        let pad = if detail == Detail::Tiny { 7.0 } else { 15.0 };
        self.x = pad;
        self.glyph(glyph, ink);
        self.x -= 6.0;
        self.trailing = self.trailing.max(pad);
    }

    /// Value over a small caption of limited length.
    fn detailed(&mut self, value: &str, caption: &str, size: f32) {
        let width = self
            .text_width(caption, 9.0, false)
            .max(self.text_width(value, size, true))
            .min(NAME_MAX);
        let (left, right, lead) = (self.x, self.x + width, MarkAlign::Leading);
        self.text(value, size, true, lead, left, right, -5.5, MarkInk::Primary);
        self.text(
            caption,
            9.0,
            false,
            lead,
            left,
            right,
            7.5,
            MarkInk::Secondary,
        );
        self.x = right;
    }

    fn draw_level(
        &mut self,
        glyph: char,
        (value, caption): (&str, &str),
        share: Option<f32>,
        ink: MarkInk,
        look: Look,
        detail: Detail,
    ) {
        if look == Look::Capsule {
            self.body(share, ink);
        }
        let full = detail == Detail::Full;
        if look == Look::Icon || (value.is_empty() && !full) {
            return self.lone_glyph(glyph, ink, detail);
        }
        if detail == Detail::Tiny {
            let width = self.percent_width(value, 10.5);
            return self.value_only(value, 10.5, width);
        }
        if look == Look::Ring {
            self.ring(share, ink);
        } else {
            self.glyph(glyph, ink);
        }
        match look {
            Look::Slider if full => {
                self.bar(self.x, self.x + 44.0, 0.0, 4.0, share, ink);
                self.x += 52.0;
            }
            Look::Levels if full => {
                let lit = share.map_or(0, |share| (share * 5.0).ceil() as u8);
                for step in 0..5_u8 {
                    self.marks.push(ChipMark::Column {
                        left: self.x,
                        width: 3.0,
                        height: (6.0 + f32::from(step) * 3.0) * self.scale,
                        ratio: (step < lit).then_some(1.0),
                        ink,
                    });
                    self.x += 5.0;
                }
                self.x += 5.0;
            }
            Look::Bar if full => {
                let right = self.x + self.percent_width(value, 12.0).max(44.0);
                return self.over_bar(value, right, share, ink);
            }
            Look::Stacked if full => return self.detailed(value, caption, 12.5),
            _ => {}
        }
        if value.is_empty() {
            // Drop the gap that led to the value.
            self.x -= 6.0;
        } else {
            let width = self.percent_width(value, 13.0);
            self.value_only(value, 13.0, width);
        }
        if look == Look::Badge && full && !caption.is_empty() {
            self.x += 8.0;
            self.badge(caption, ink);
        }
    }

    fn draw_keyboard(&mut self, code: &str, name: &str, look: Look, detail: Detail) {
        match (look, detail) {
            (_, Detail::Tiny) => self.tiny(code),
            (Look::Keycap, _) => {
                let width = self.text_width(code, 12.0, true).max(18.0);
                self.marks.push(ChipMark::Pill {
                    left: self.x,
                    right: self.x + width + 16.0,
                    height: 24.0 * self.font * self.scale,
                    ratio: Some(1.0),
                    ink: MarkInk::Tone(MarkTone::Muted),
                });
                let left = self.x + 8.0;
                self.text(
                    code,
                    12.0,
                    true,
                    MarkAlign::Center,
                    left,
                    left + width,
                    0.0,
                    MarkInk::Primary,
                );
                self.x = left + width + 8.0;
            }
            (Look::Name, _) => {
                self.glyph(GLYPH_KEYBOARD, MarkInk::Tone(MarkTone::Accent));
                let text = if detail == Detail::Full { name } else { code };
                let width = self.text_width(text, 12.0, true).min(NAME_MAX + 20.0);
                self.value_only(text, 12.0, width);
            }
            (_, Detail::Full) => self.detailed(code, name, 12.5),
            _ => {
                let width = self.text_width(code, 12.5, true);
                self.value_only(code, 12.5, width);
            }
        }
    }

    fn draw_awake(
        &mut self,
        active: bool,
        (value, status, caption): (&str, &str, &str),
        ink: MarkInk,
        look: Look,
        detail: Detail,
    ) {
        if look == Look::Capsule {
            self.body(active.then_some(1.0), ink);
        }
        if look == Look::Icon {
            return self.lone_glyph(GLYPH_AWAKE, ink, detail);
        }
        if detail == Detail::Tiny {
            return self.tiny(value);
        }
        if look == Look::Stripe {
            self.stripe(true, ink);
        } else {
            self.glyph(GLYPH_AWAKE, ink);
        }
        let full = detail == Detail::Full;
        match look {
            Look::Stacked if full => return self.detailed(value, caption, 12.0),
            Look::Badge if full => {
                self.badge(status, ink);
                if !active {
                    return;
                }
                self.x += 8.0;
            }
            _ => {}
        }
        let width = self.time_width(value, 12.5).min(NAME_MAX);
        self.value_only(value, 12.5, width);
        if look == Look::Stripe && full {
            self.x += 7.0;
            self.caption(caption);
        }
    }

    /// Small icon at the middle of a click zone.
    fn zone_glyph(&mut self, glyph: char, (left, right): (f32, f32), size: f32, ink: MarkInk) {
        self.marks.push(ChipMark::Glyph {
            glyph,
            cx: (left + right) * 0.5,
            size,
            ink,
        });
    }

    /// Text centred in a click zone, set smaller when the zone is narrower than it.
    fn zone_text(&mut self, text: &str, (left, right): (f32, f32), size: f32, ink: MarkInk) {
        let room = (right - left).max(1.0);
        let fitted = size * (room / self.text_width(text, size, true)).clamp(0.72, 1.0);
        self.text(text, fitted, true, MarkAlign::Center, left, right, 0.0, ink);
    }

    /// Draws the Quick Settings controls into their click zones and returns the width.
    fn draw_controls(
        &mut self,
        on: [bool; 3],
        labels: &[String; 3],
        look: Look,
        width: f32,
    ) -> f32 {
        let layout = quick_settings_layout(width);
        let (zones, scale) = (layout.zones, layout.scale);
        let accent = MarkInk::Tone(MarkTone::Accent);
        let muted = MarkInk::Tone(MarkTone::Muted);
        // Wi-Fi and Bluetooth reach over their picker arrow.
        let groups = [(zones[0].0, zones[1].1), (zones[2].0, zones[3].1), zones[4]];
        if look == Look::Joined {
            self.marks.push(ChipMark::Pill {
                left: zones[0].0 - 4.0 * scale,
                right: zones[5].1 + 4.0 * scale,
                height: self.graphic.min(26.0),
                ratio: None,
                ink: muted,
            });
            for (before, after) in [(1, 2), (3, 4), (4, 5)] {
                self.marks.push(ChipMark::Divider {
                    x: (zones[before].1 + zones[after].0) * 0.5,
                    height: self.graphic * 0.5,
                });
            }
        }
        for (index, active) in on.into_iter().enumerate() {
            let zone = zones[index * 2];
            let ink = match (active, look) {
                // The dot below already carries the accent.
                (true, Look::Dot) => MarkInk::Primary,
                (true, _) => accent,
                (false, _) => muted,
            };
            match look {
                Look::Labels => {
                    self.marks.push(ChipMark::Pill {
                        left: groups[index].0,
                        right: groups[index].1,
                        height: self.graphic.min(26.0),
                        ratio: active.then_some(1.0),
                        ink: accent,
                    });
                    let text = if active {
                        MarkInk::Primary
                    } else {
                        MarkInk::Secondary
                    };
                    let inner = (zone.0 + 3.0 * scale, zone.1 - scale);
                    self.zone_text(&labels[index], inner, 10.0, text);
                }
                Look::Active if !active => self.marks.push(ChipMark::Dot {
                    cx: (zone.0 + zone.1) * 0.5,
                    radius: 2.0,
                    ink,
                }),
                _ => self.zone_glyph(CONTROL_GLYPHS[index], zone, 15.0 * scale, ink),
            }
            if look == Look::Dot {
                let cx = (zone.0 + zone.1) * 0.5;
                let lit = active.then_some(1.0);
                self.bar(cx - 2.5, cx + 2.5, 12.5, 4.0, lit, accent);
            }
        }
        for zone in [zones[1], zones[3]] {
            self.zone_glyph(GLYPH_CHEVRON, zone, 8.0 * scale, MarkInk::Secondary);
        }
        if look == Look::Count {
            let count = on.into_iter().filter(|on| *on).count();
            let text = format!("{count}/3");
            self.zone_text(&text, zones[5], 11.0, MarkInk::Primary);
        } else {
            self.zone_glyph(GLYPH_CHEVRON, zones[5], 11.0 * scale, MarkInk::Secondary);
        }
        width
    }

    /// Draws the capture modes into their click zones and returns the width.
    fn draw_capture(&mut self, names: &[String; 3], look: Look, width: Option<f32>) -> f32 {
        let accent = MarkInk::Tone(MarkTone::Accent);
        if look == Look::Labels {
            let width = width.unwrap_or_else(|| {
                let name = |name: &String| self.text_width(name, 11.0, true);
                let widest = names.iter().map(name).fold(24.0, f32::max);
                ((widest.min(CAPTURE_NAME_MAX) + 14.0) * 3.0).ceil()
            });
            for (index, (left, right)) in capture_zones(look, width).into_iter().enumerate() {
                if index > 0 {
                    let height = self.graphic * 0.5;
                    self.marks.push(ChipMark::Divider { x: left, height });
                }
                let zone = (left + 7.0, right - 7.0);
                self.zone_text(&names[index], zone, 11.0, MarkInk::Primary);
            }
            return width;
        }
        let split = look == Look::Split;
        let width = width.unwrap_or_else(|| {
            let name = self.text_width(&names[0], 12.0, true).min(NAME_MAX);
            let side = if split { 72.0 } else { CONTENT_LEFT };
            (CONTENT_LEFT + 20.0 + name + side).ceil().max(56.0)
        });
        let zones = capture_zones(look, width);
        self.x = CONTENT_LEFT.min(width * 0.12);
        self.glyph(CAPTURE_GLYPHS[0], accent);
        let right = zones[0].1 - if split { 8.0 } else { 7.0 };
        let zone = (self.x, right.max(self.x));
        let size =
            12.0 * ((zone.1 - zone.0) / self.text_width(&names[0], 12.0, true)).clamp(0.8, 1.0);
        self.text(
            &names[0],
            size,
            true,
            MarkAlign::Leading,
            zone.0,
            zone.1,
            0.0,
            MarkInk::Primary,
        );
        if split {
            let height = self.graphic * 0.5;
            self.marks.push(ChipMark::Divider {
                x: zones[1].0,
                height,
            });
            for index in [1, 2] {
                let zone = zones[index];
                let size = 14.0_f32.min(zone.1 - zone.0);
                self.zone_glyph(CAPTURE_GLYPHS[index], zone, size, MarkInk::Secondary);
            }
        }
        width
    }

    /// One centred text run, advancing past it.
    fn run(&mut self, text: &str, size: f32, bold: bool, width: f32, ink: MarkInk) {
        let right = self.x + width;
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

    fn caption(&mut self, text: &str) {
        let width = self.text_width(text, 11.0, false).min(NAME_MAX);
        self.run(text, 11.0, false, width, MarkInk::Secondary);
    }

    fn time_width(&self, time: &str, size: f32) -> f32 {
        self.text_width(&steady(time), size, true)
    }

    fn time(&mut self, time: &str, size: f32) {
        let width = self.time_width(time, size);
        self.value_only(time, size, width);
    }

    fn glyph(&mut self, glyph: char, ink: MarkInk) {
        self.marks.push(ChipMark::Glyph {
            glyph,
            cx: self.x + 7.0,
            size: 14.0,
            ink,
        });
        self.x += 20.0;
    }

    fn dot(&mut self, ink: MarkInk) {
        self.marks.push(ChipMark::Dot {
            cx: self.x + 3.5,
            radius: 3.5,
            ink,
        });
        self.x += 13.0;
    }

    fn ring(&mut self, ratio: Option<f32>, ink: MarkInk) {
        self.x -= 3.0;
        self.marks.push(ChipMark::Arc {
            cx: self.x + self.graphic * 0.5,
            dy: 0.0,
            radius: self.graphic * 0.5 - 3.0,
            stroke: 3.0,
            half: false,
            ratio,
            ink,
        });
        self.x += self.graphic + 5.0;
    }

    fn body(&mut self, ratio: Option<f32>, ink: MarkInk) {
        self.marks.push(ChipMark::Body { ratio, ink });
    }

    fn badge(&mut self, text: &str, ink: MarkInk) {
        let right = self.x + self.text_width(text, 10.0, true).min(NAME_MAX) + 14.0;
        self.marks.push(ChipMark::Pill {
            left: self.x,
            right,
            height: 20.0 * self.font * self.scale,
            ratio: Some(1.0),
            ink,
        });
        self.text(
            text,
            10.0,
            true,
            MarkAlign::Center,
            self.x + 6.0,
            right - 6.0,
            0.0,
            MarkInk::Primary,
        );
        self.x = right;
    }

    /// Small details over the main value.
    fn captioned_time(&mut self, caption: &str, time: &str) {
        let width = self
            .text_width(caption, 9.5, false)
            .min(NAME_MAX + 40.0)
            .max(self.time_width(time, 12.5));
        let (left, right, lead) = (self.x, self.x + width, MarkAlign::Leading);
        self.text(
            caption,
            9.5,
            false,
            lead,
            left,
            right,
            -7.0,
            MarkInk::Secondary,
        );
        self.text(time, 12.5, true, lead, left, right, 6.0, MarkInk::Primary);
        self.x = right;
    }

    fn tiny(&mut self, text: &str) {
        let width = self.time_width(text, 10.5);
        self.value_only(text, 10.5, width);
    }

    fn draw_period(
        &mut self,
        (percent, unit, left): (&str, &str, &str),
        share: f32,
        look: Look,
        detail: Detail,
    ) {
        let (share, ink) = (Some(share), MarkInk::Tone(MarkTone::Accent));
        let value = if look == Look::Remaining {
            left
        } else {
            percent
        };
        if detail == Detail::Tiny {
            self.tiny(value);
            return;
        }
        let full = detail == Detail::Full;
        match look {
            Look::Ring => {
                self.ring(share, ink);
                let width = self.percent_width(percent, 13.0);
                self.value_only(percent, 13.0, width);
                if full {
                    self.x += 6.0;
                    self.caption(unit);
                }
            }
            Look::Segments => {
                let value_width = self.percent_width(percent, 12.0);
                let left_width = if full {
                    self.text_width(left, 9.5, false)
                } else {
                    0.0
                };
                let right = self.x + (value_width + left_width + 8.0).max(64.0);
                let lead = MarkAlign::Leading;
                let value_right = self.x + value_width;
                self.text(
                    percent,
                    12.0,
                    true,
                    lead,
                    self.x,
                    value_right,
                    -5.0,
                    MarkInk::Primary,
                );
                if full {
                    self.text(
                        left,
                        9.5,
                        false,
                        MarkAlign::Trailing,
                        right - left_width,
                        right,
                        -5.0,
                        MarkInk::Secondary,
                    );
                }
                self.segments(6, right, share, ink);
                self.x = right;
            }
            Look::Remaining => {
                if full {
                    self.marks.push(ChipMark::Clock {
                        cx: self.x + 6.0,
                        radius: 6.0,
                    });
                    self.x += 19.0;
                }
                let right = self.x + self.time_width(left, 12.0).max(48.0);
                self.over_bar(left, right, share, ink);
            }
            Look::Capsule => {
                self.body(share, ink);
                let width = self.percent_width(percent, 13.0);
                self.value_only(percent, 13.0, width);
                if full {
                    self.x += 6.0;
                    self.caption(unit);
                }
            }
            _ => {
                let width = self.percent_width(percent, 14.0);
                self.value_only(percent, 14.0, width);
            }
        }
    }

    /// Main value from the pen to `right` over a thin progress bar.
    fn over_bar(&mut self, value: &str, right: f32, share: Option<f32>, ink: MarkInk) {
        let lead = MarkAlign::Leading;
        self.text(
            value,
            12.0,
            true,
            lead,
            self.x,
            right,
            -4.0,
            MarkInk::Primary,
        );
        self.bar(self.x, right, 9.0, 3.0, share, ink);
        self.x = right;
    }

    fn draw_city(
        &mut self,
        (code, city, time, utc): (&str, &str, &str, &str),
        night: bool,
        look: Look,
        detail: Detail,
    ) {
        let (glyph, tone) = if night {
            (GLYPH_MOON, MarkTone::Night)
        } else {
            (GLYPH_SUN, MarkTone::Warn)
        };
        let sky = MarkInk::Tone(tone);
        match detail {
            Detail::Tiny => return self.tiny(time),
            Detail::Lean => {
                if look == Look::DayNight {
                    self.body(Some(1.0), sky);
                }
                self.caption(code);
                self.x += 6.0;
                self.time(time, 12.0);
                return;
            }
            Detail::Full => {}
        }
        match look {
            Look::City => {
                self.glyph(GLYPH_GLOBE, MarkInk::Tone(MarkTone::Accent));
                self.caption(city);
                self.x += 7.0;
                self.time(time, 13.0);
            }
            Look::UtcBadge => {
                self.time(time, 13.0);
                self.x += 8.0;
                self.badge(utc, MarkInk::Tone(MarkTone::Accent));
            }
            Look::Stacked => {
                self.glyph(glyph, sky);
                self.captioned_time(&format!("{city} · {utc}"), time);
            }
            Look::DayNight => {
                self.body(Some(1.0), sky);
                self.glyph(glyph, sky);
                let width = self.text_width(code, 12.0, true);
                self.value_only(code, 12.0, width);
                self.x += 7.0;
                self.time(time, 13.0);
            }
            _ => {
                self.caption(code);
                self.x += 6.0;
                self.time(time, 14.0);
            }
        }
    }

    fn draw_prayer(
        &mut self,
        (name, time, countdown, city): (&str, &str, &str, &str),
        share: Option<f32>,
        ink: MarkInk,
        look: Look,
        detail: Detail,
    ) {
        let main = if matches!(look, Look::Remaining | Look::Capsule) {
            countdown
        } else {
            time
        };
        match detail {
            Detail::Tiny => return self.tiny(main),
            Detail::Lean => {
                if look == Look::Capsule {
                    self.body(share, ink);
                }
                self.glyph(GLYPH_MOON, ink);
                return self.time(main, 12.0);
            }
            Detail::Full => {}
        }
        let name_width = self.text_width(name, 12.0, true).min(NAME_MAX);
        match look {
            Look::Remaining => {
                self.glyph(GLYPH_MOON, ink);
                self.time(countdown, 13.0);
                self.x += 7.0;
                self.caption(name);
            }
            Look::Stacked => {
                self.glyph(GLYPH_MOON, ink);
                self.captioned_time(&format!("{name} · {city}"), time);
            }
            Look::Bar => {
                self.glyph(GLYPH_MOON, ink);
                let time_left = self.x + name_width + 7.0;
                let right = time_left + self.time_width(time, 11.0);
                self.text(
                    time,
                    11.0,
                    true,
                    MarkAlign::Trailing,
                    time_left,
                    right,
                    -4.0,
                    MarkInk::Secondary,
                );
                self.text(
                    name,
                    12.0,
                    true,
                    MarkAlign::Leading,
                    self.x,
                    self.x + name_width,
                    -4.0,
                    MarkInk::Primary,
                );
                self.bar(self.x, right, 9.0, 3.0, share, ink);
                self.x = right;
            }
            Look::Capsule => {
                self.body(share, ink);
                self.glyph(GLYPH_MOON, ink);
                self.value_only(name, 12.0, name_width);
                self.x += 7.0;
                self.caption(countdown);
            }
            _ => {
                self.value_only(name, 12.0, name_width);
                self.x += 7.0;
                let width = self.time_width(time, 12.0);
                self.run(time, 12.0, true, width, MarkInk::Secondary);
            }
        }
    }

    fn draw_timer(
        &mut self,
        kind: TimerKind,
        state: TimerState,
        (time, total, label): (&str, Option<&str>, &str),
        share: Option<f32>,
        look: Look,
        detail: Detail,
    ) {
        let tone = match (state, kind) {
            (TimerState::Ready, _) => MarkTone::Muted,
            (TimerState::Paused, _) => MarkTone::Warn,
            (TimerState::Ending, _) => MarkTone::Alert,
            (TimerState::Done, _) => MarkTone::Good,
            (TimerState::Running, TimerKind::Countdown) => MarkTone::Accent,
            (TimerState::Running, TimerKind::Focus) => MarkTone::Alert,
            (TimerState::Running, TimerKind::Stopwatch | TimerKind::Break) => MarkTone::Good,
        };
        let ink = MarkInk::Tone(tone);
        let glyph = match kind {
            TimerKind::Stopwatch => GLYPH_STOPWATCH,
            TimerKind::Countdown => GLYPH_COUNTDOWN,
            TimerKind::Focus => GLYPH_FOCUS,
            TimerKind::Break => GLYPH_MOON,
        };
        // A stopwatch has no end to fill towards: the tint only tells that it is running.
        let fill = if kind == TimerKind::Stopwatch {
            (state == TimerState::Running).then_some(1.0)
        } else {
            share
        };
        // Reserve the full length, so the chip does not shrink when hours run out.
        let width = |pen: &Self, size: f32| {
            total
                .map_or(0.0, |total| pen.time_width(total, size))
                .max(pen.time_width(time, size))
        };
        if look == Look::Capsule {
            self.body(fill, ink);
        }
        match detail {
            Detail::Tiny => {
                let width = width(self, 10.5);
                return self.value_only(time, 10.5, width);
            }
            Detail::Lean => {
                self.dot(ink);
                let width = width(self, 12.0);
                return self.value_only(time, 12.0, width);
            }
            Detail::Full => {}
        }
        let time_width = width(self, 13.0);
        match look {
            Look::Ring => {
                self.ring(share, ink);
                self.value_only(time, 13.0, time_width);
            }
            Look::Capsule => {
                self.glyph(glyph, ink);
                self.value_only(time, 13.0, time_width);
            }
            Look::Badge if matches!(kind, TimerKind::Focus | TimerKind::Break) => {
                self.badge(label, ink);
                self.x += 8.0;
                self.value_only(time, 13.0, time_width);
            }
            Look::Badge => {
                self.value_only(time, 13.0, time_width);
                self.x += 8.0;
                self.badge(label, ink);
            }
            Look::Stacked if kind == TimerKind::Countdown => {
                self.glyph(glyph, ink);
                let total = total.map_or_else(|| label.to_owned(), |total| format!("/ {total}"));
                let width = width(self, 12.0);
                self.stack(time, width, &total, 12.0);
            }
            Look::Stacked => {
                self.glyph(glyph, ink);
                self.captioned_time(label, time);
            }
            Look::Stripe => {
                self.stripe(true, ink);
                self.value_only(time, 13.0, time_width);
                self.x += 7.0;
                self.caption(label);
            }
            Look::Minimal if kind == TimerKind::Stopwatch || kind == TimerKind::Countdown => {
                let width = width(self, 14.0);
                self.value_only(time, 14.0, width);
            }
            _ => {
                self.dot(ink);
                self.value_only(time, 13.0, time_width);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::ChipLookFamily as Family;

    pub(super) fn measure(text: &str, size: f32, _bold: bool) -> f32 {
        text.chars().count() as f32 * size * 0.56
    }

    fn timer(kind: TimerKind, state: TimerState, time: &str, share: Option<u16>) -> ChipLookData {
        ChipLookData::Timer {
            kind,
            state,
            time: time.into(),
            total: share.map(|_| "25:00".into()),
            share,
            label: "Running".into(),
        }
    }

    fn samples() -> Vec<(Family, ChipLookData)> {
        let period = |percent: &str, share| ChipLookData::Period {
            percent: percent.into(),
            unit: "month".into(),
            left: "9d left".into(),
            share,
        };
        let city = |city: &str, night| ChipLookData::City {
            code: "TYO".into(),
            city: city.into(),
            time: "14:25".into(),
            utc: "UTC+5:30".into(),
            night,
        };
        let prayer = |name: &str, share| ChipLookData::Prayer {
            name: name.into(),
            time: "16:12".into(),
            countdown: "in 78 min".into(),
            city: "Istanbul".into(),
            share,
            soon: share == Some(920),
        };
        let mut samples = vec![
            (Family::Progress, period("0%", 0)),
            (Family::Progress, period("71%", 710)),
            (Family::Progress, period("100%", 1000)),
            (Family::WorldClock, city("Tokyo", false)),
            (
                Family::WorldClock,
                city("A city with a very long name", true),
            ),
            (Family::Prayer, prayer("Asr", Some(540))),
            (
                Family::Prayer,
                prayer("A long localized prayer name", Some(920)),
            ),
            (Family::Prayer, prayer("Fajr", None)),
            (Family::Prayer, ChipLookData::Notice("Choose a city".into())),
        ];
        for state in [
            TimerState::Ready,
            TimerState::Running,
            TimerState::Paused,
            TimerState::Ending,
            TimerState::Done,
        ] {
            for (family, kind, time, share) in [
                (Family::Stopwatch, TimerKind::Stopwatch, "104:18.42", None),
                (Family::Countdown, TimerKind::Countdown, "12:40", Some(510)),
                (Family::Countdown, TimerKind::Countdown, "00:00", None),
                (Family::Focus, TimerKind::Focus, "18:45", Some(750)),
                (Family::Focus, TimerKind::Break, "04:10", Some(830)),
            ] {
                samples.push((family, timer(kind, state, time, share)));
            }
        }
        let level = |value: &str, caption: &str, share| ChipLookData::Level {
            glyph: GLYPH_SUN,
            value: value.into(),
            caption: caption.into(),
            share,
            tone: MarkTone::Good,
        };
        samples.extend([
            (Family::Battery, level("78%", "On battery", Some(780))),
            (Family::Battery, level("AC", "No battery", None)),
            (Family::Audio, level("68%", "", Some(680))),
            (Family::Audio, level("Muted by the system", "", Some(0))),
            (Family::Brightness, level("100%", "2 · Linked", Some(1000))),
            (Family::Brightness, level("", "3 displays", Some(500))),
            (Family::Brightness, level("—", "", None)),
            (Family::QuickSettings, controls([true, false, true])),
            (Family::QuickSettings, controls([false; 3])),
            (
                Family::Keyboard,
                ChipLookData::Layout {
                    code: "ENG".into(),
                    name: "English with a long layout name".into(),
                },
            ),
            (Family::Awake, awake(true)),
            (Family::Screenshot, capture()),
            (Family::Quote, quote(Some("$96,420"), Some("+2.84%"), 2.84)),
            (
                Family::Quote,
                quote(Some("0.00001234"), Some("−1.62%"), -1.62),
            ),
            (Family::Quote, quote(Some("42.1875"), Some("0.00%"), 0.0)),
            (Family::Quote, quote(Some("₺1,234,567.89"), None, f64::NAN)),
            (Family::Quote, quote(None, None, f64::NAN)),
        ]);
        let mut stale = quote(Some("42.1875"), Some("+0.38%"), 0.38);
        if let ChipLookData::Quote { stale, trend, .. } = &mut stale {
            *stale = true;
            trend.clear();
        }
        samples.push((Family::Quote, stale));
        samples.extend(developer::tests::samples());
        samples.extend(services::tests::samples());
        samples.extend(social::tests::samples());
        samples.extend(personal::tests::samples());
        samples
    }

    fn quote(price: Option<&str>, change: Option<&str>, percent: f64) -> ChipLookData {
        ChipLookData::Quote {
            glyph: GLYPH_SUN,
            symbol: "USD/TRY".into(),
            price: price.map(Into::into),
            change: change.map(Into::into),
            movement: QuoteMove::from_percent(Some(percent)),
            trend: vec![0, 400, 1000],
            stale: false,
            status: "Loading reference rates".into(),
        }
    }

    fn controls(on: [bool; 3]) -> ChipLookData {
        ChipLookData::Controls {
            on,
            labels: ["Wi-Fi", "BT", "Night"].map(Into::into),
        }
    }

    fn capture() -> ChipLookData {
        ChipLookData::Capture(["Region", "Window", "Entire desktop area"].map(Into::into))
    }

    fn awake(active: bool) -> ChipLookData {
        ChipLookData::Awake {
            active,
            value: if active { "1h 30m" } else { "Awake" }.into(),
            status: if active { "On" } else { "Off" }.into(),
            detail: "Display on".into(),
            tone: MarkTone::Warn,
        }
    }

    pub(super) fn texts(layout: &ChipLayout) -> Vec<&str> {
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
    fn trend_points_hold_only_known_readings() {
        assert_eq!(trend_points([1.0, f64::NAN, 3.0, 2.0]), [0, 1000, 500]);
        assert_eq!(trend_points([5.0, 5.0]), [500, 500]);
        assert_eq!(trend_points([]), [0; 0]);
        assert_eq!(trend_points([7.0]), [0; 0], "one reading is no trend");
        // Tiny prices keep their shape, and long histories keep both ends.
        assert_eq!(trend_points([1.1e-7, 1.3e-7, 1.2e-7])[1], 1000);
        let long = trend_points((0..500).map(f64::from));
        assert_eq!((long.len(), long[0], long[23]), (24, 0, 1000));
    }

    #[test]
    fn quote_looks_never_shorten_a_price_or_invent_a_change() {
        let price = "0.00001234";
        for &look in &Family::Quote.looks()[1..] {
            let data = quote(Some(price), None, f64::NAN);
            for width in [None, Some((90.0, 40.0)), Some((62.0, 30.0))] {
                let chip = layout(&data, look, width, &measure);
                let context = format!("{look:?} {width:?}");
                assert!(texts(&chip).contains(&price), "{context}");
                assert!(!texts(&chip).iter().any(|text| text.contains('%')));
                let arrow = chip.marks.iter().any(|mark| {
                    matches!(mark, ChipMark::Glyph { glyph, .. }
                        if [GLYPH_UP, GLYPH_DOWN, GLYPH_FLAT].contains(glyph))
                });
                assert!(!arrow, "{context} shows a direction it does not know");
                for mark in &chip.marks {
                    if let ChipMark::Text {
                        text,
                        size,
                        left,
                        right,
                        ..
                    } = mark
                        && text == price
                    {
                        let needed = measure(text, *size, true) * chip.scale;
                        assert!(right - left >= needed, "{context} trims the price");
                    }
                }
            }
        }
    }

    #[test]
    fn a_quote_without_history_shows_its_change_instead_of_a_line() {
        let line = |data: &ChipLookData| {
            layout(data, Look::Trend, None, &measure)
                .marks
                .iter()
                .any(|mark| matches!(mark, ChipMark::Trend { .. }))
        };
        let mut data = quote(Some("42.18"), Some("+0.38%"), 0.38);
        assert!(line(&data));
        if let ChipLookData::Quote { trend, .. } = &mut data {
            trend.clear();
        }
        assert!(!line(&data));
        let chip = layout(&data, Look::Trend, None, &measure);
        assert!(texts(&chip).contains(&"+0.38%"));
    }

    #[test]
    fn natural_layouts_fit_their_width_and_keep_marks_apart() {
        for (family, data) in samples() {
            for &look in &family.looks()[1..] {
                let layout = layout(&data, look, None, &measure);
                let context = format!("{look:?} {data:?}");
                let ring = layout.marks.iter().find_map(|mark| match mark {
                    ChipMark::Arc { cx, .. } => Some(*cx),
                    _ => None,
                });
                let mut boxes: Vec<(f32, f32, f32)> = Vec::new();
                for mark in &layout.marks {
                    let (left, right) = mark.span();
                    let dy = match mark {
                        ChipMark::Body { .. } | ChipMark::Pill { .. } => continue,
                        // Drawn inside its ring on purpose.
                        ChipMark::Picture { cx, .. } if ring == Some(*cx) => continue,
                        ChipMark::Text { dy, .. }
                        | ChipMark::Bar { dy, .. }
                        | ChipMark::Icon { dy, .. } => *dy,
                        _ => 0.0,
                    };
                    assert!(
                        left >= 7.0 && right <= layout.width - 7.0,
                        "{context}: {mark:?}"
                    );
                    for (other_left, other_right, other_dy) in &boxes {
                        let same_line = (dy - other_dy).abs() < 8.0;
                        let apart = left >= *other_right || right <= *other_left;
                        assert!(!same_line || apart, "{context}: overlap at {mark:?}");
                    }
                    boxes.push((left, right, dy));
                }
            }
        }
    }

    #[test]
    fn narrow_and_short_chips_stay_inside_and_keep_a_value() {
        for (family, data) in samples() {
            for &look in &family.looks()[1..] {
                let natural = layout(&data, look, None, &measure).width;
                for (width, height) in [(natural * 0.8, 40.0), (natural, 26.0), (52.0, 26.0)] {
                    let fitted = layout(&data, look, Some((width, height)), &measure);
                    for mark in &fitted.marks {
                        let (left, right) = mark.span();
                        assert!(
                            left >= 0.0 && right <= width + 0.5,
                            "{look:?} {width}x{height}: {mark:?}"
                        );
                    }
                    // Icon chips and inline controls may have no text to keep.
                    let icons = look == Look::Icon
                        || matches!(&data, ChipLookData::Controls { .. })
                        || matches!(&data, ChipLookData::Level { value, .. } if value.is_empty());
                    let kept = if icons {
                        !fitted.marks.is_empty()
                    } else {
                        !texts(&fitted).is_empty()
                    };
                    assert!(kept, "{look:?} {data:?}");
                }
            }
        }
    }

    #[test]
    fn the_awake_switch_is_drawn_exactly_over_its_click_target() {
        for &look in &Family::Awake.looks()[1..] {
            let natural = layout(&awake(false), look, None, &measure).width;
            for (width, height) in [
                (natural, 40.0),
                (natural, 28.0),
                (natural, 52.0),
                (natural + 30.0, 48.0),
                (70.0, 40.0),
                (44.0, 40.0),
            ] {
                let context = format!("{look:?} {width}x{height}");
                let chip = layout(&awake(false), look, Some((width, height)), &measure);
                assert!(!chip.mirrored, "{context}");
                let target = awake_switch_bounds(width, height);
                let drawn = chip.marks.iter().find_map(|mark| match mark {
                    ChipMark::Bar {
                        left,
                        right,
                        thickness,
                        ..
                    } => Some((*left, *right, *thickness)),
                    _ => None,
                });
                let expected = target.map(|(l, t, r, b)| (l, r, b - t));
                assert_eq!(drawn, expected, "{context}");
                if let Some((left, ..)) = drawn {
                    for mark in &chip.marks {
                        if matches!(mark, ChipMark::Text { .. } | ChipMark::Glyph { .. }) {
                            assert!(mark.span().1 <= left, "{context}: {mark:?}");
                        }
                    }
                }
                let active = layout(&awake(true), look, Some((width, height)), &measure);
                assert!(
                    !active
                        .marks
                        .iter()
                        .any(|mark| matches!(mark, ChipMark::Bar { .. })),
                    "{context}: a running session has no switch"
                );
            }
        }
    }

    #[test]
    fn quick_settings_looks_keep_the_original_width_and_a_mark_in_every_zone() {
        for on in [[true, false, true], [false; 3], [true; 3]] {
            for &look in &Family::QuickSettings.looks()[1..] {
                assert_eq!(layout(&controls(on), look, None, &measure).width, 216.0);
                for width in [216.0, 177.12, 80.0] {
                    let chip = layout(&controls(on), look, Some((width, 40.0)), &measure);
                    assert!(!chip.mirrored);
                    for (zone, (left, right)) in
                        quick_settings_layout(width).zones.into_iter().enumerate()
                    {
                        let marked = chip.marks.iter().any(|mark| {
                            let (l, r) = mark.span();
                            let center = (l + r) * 0.5;
                            (left..=right).contains(&center)
                                && !matches!(mark, ChipMark::Pill { .. })
                        });
                        assert!(marked, "{look:?} {width}: zone {zone} is empty");
                    }
                }
            }
        }
    }

    #[test]
    fn capture_looks_draw_each_mode_inside_its_click_zone() {
        for (look, modes) in [(Look::Labels, 3), (Look::Single, 1), (Look::Split, 3)] {
            let chip = layout(&capture(), look, None, &measure);
            assert!(!chip.mirrored);
            let mut seen = [false; 3];
            for mark in &chip.marks {
                if matches!(mark, ChipMark::Text { .. } | ChipMark::Glyph { .. }) {
                    let (left, right) = mark.span();
                    let zone = capture_zone(look, left, chip.width);
                    assert_eq!(zone, capture_zone(look, right, chip.width), "{look:?}");
                    seen[usize::from(zone)] = true;
                }
            }
            assert_eq!(seen.iter().filter(|seen| **seen).count(), modes, "{look:?}");
        }
    }

    #[test]
    fn running_values_never_resize_the_chip() {
        for &look in &Family::Countdown.looks()[1..] {
            let width = |time: &str| {
                let mut data = timer(TimerKind::Countdown, TimerState::Running, time, Some(300));
                if let ChipLookData::Timer { total, .. } = &mut data {
                    *total = Some("01:30:00".into());
                }
                layout(&data, look, None, &|text, size, _| {
                    text.chars()
                        .map(|c| if c == '1' { 0.3 } else { 0.6 })
                        .sum::<f32>()
                        * size
                })
                .width
            };
            assert_eq!(width("01:11:11"), width("58:47"), "{look:?}");
        }
    }

    #[test]
    fn an_unknown_share_is_never_drawn_as_a_reading() {
        let filled = |data: &ChipLookData, look| {
            layout(data, look, None, &measure).marks.iter().any(|mark| {
                matches!(
                    mark,
                    ChipMark::Bar { ratio: Some(_), .. }
                        | ChipMark::Arc { ratio: Some(_), .. }
                        | ChipMark::Body { ratio: Some(_), .. }
                )
            })
        };
        let empty = timer(TimerKind::Countdown, TimerState::Ready, "00:00", None);
        let set = timer(TimerKind::Countdown, TimerState::Ready, "25:00", Some(1000));
        for look in [Look::Ring, Look::Capsule] {
            assert!(!filled(&empty, look) && filled(&set, look), "{look:?}");
        }
        let stopped = timer(TimerKind::Stopwatch, TimerState::Paused, "04:18.42", None);
        let running = timer(TimerKind::Stopwatch, TimerState::Running, "04:18.42", None);
        assert!(!filled(&stopped, Look::Capsule) && filled(&running, Look::Capsule));
    }
}
