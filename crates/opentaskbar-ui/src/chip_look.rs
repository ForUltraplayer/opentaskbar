//! Layout of the opt-in chip looks.
//!
//! [`ChipLookData`] is what the chip knows at the moment it is drawn. A share that the
//! widget cannot report stays `None` and draws an empty track, never a made-up value.

use opentaskbar_core::settings::{ChipLook as Look, QuickSettingsOrder};

use crate::chip_marks::{
    ChipLayout, ChipMark, DAY_COLUMNS, LEAN_GRAPHIC, LEAN_SQUEEZE_MIN, MarkAlign, MarkInk,
    MarkTone, Pen, SQUEEZE_MIN, fit,
};
use crate::chip_spec::{
    IslandDevIcon, WidgetIcon, quick_settings_drawn_zones, quick_settings_layout,
};

mod composed;
mod developer;
mod personal;
mod services;
mod social;

pub use composed::{
    ChipTail, ComposedChip, ComposedControls, ComposedMediaZones, ComposedMetric, ComposedTween,
    MAX_COMPOSED_DETAILS, MAX_COMPOSED_METRICS, MediaContent, TailAction, composed_media_zones,
    composed_transport_at, composed_transport_zones, composed_tween,
};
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
const GLYPH_CHARGING: char = '\u{E945}';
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
/// Knob of the small switches in the Quick Settings chip.
const SWITCH_KNOB: f32 = 4.0;
/// Cells of the drawn battery.
const BATTERY_CELLS: u8 = 5;
/// Longest row of focus sessions, one step each.
const SESSION_STEPS_MAX: u8 = 8;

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
    if let ChipLookData::Extended(tail) = data {
        return TailAction::from_zone(zone).and_then(|action| tail.action_bounds(action, width));
    }
    let zone = usize::from(zone);
    match data {
        ChipLookData::Controls { order, .. } => {
            quick_settings_layout(width, order).zones.get(zone).copied()
        }
        ChipLookData::Capture(_) => capture_zones(look, width)
            .get(zone)
            .map(|&(left, right)| (left.max(4.0), right.min(width - 4.0))),
        ChipLookData::Composed(ComposedChip {
            controls: ComposedControls::Transport { has_media, .. },
            ..
        }) => composed_transport_zones(width, *has_media)
            .get(zone)
            .copied()
            .flatten(),
        ChipLookData::Composed(ComposedChip {
            controls: ComposedControls::Capture,
            ..
        }) => capture_zones(Look::Original, width)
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

/// Next round number above `count`: 1, 2 or 5 times a power of ten. A follower or star
/// count always has one ahead, so a level towards it needs no goal from the user.
#[must_use]
pub fn next_milestone(count: u64) -> u64 {
    let mut decade = 10_u64;
    loop {
        for step in [1, 2, 5] {
            let goal = decade.saturating_mul(step);
            if goal > count || goal == u64::MAX {
                return goal;
            }
        }
        decade = decade.saturating_mul(10);
    }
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

    /// Direction between both ends of a trend line.
    fn along(trend: &[u16]) -> Self {
        match (trend.first(), trend.last()) {
            (Some(first), Some(last)) if last > first => Self::Up,
            (Some(first), Some(last)) if last < first => Self::Down,
            (Some(_), Some(_)) => Self::Flat,
            _ => Self::Unknown,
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
        /// Minute of the city's day, for the hands of a clock face.
        minute: Option<u16>,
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
        /// Share of `total` still left. A stopwatch has no total: it reports the elapsed
        /// part of the current minute.
        share: Option<u16>,
        /// Localized state, or the phase of a focus session.
        label: String,
        /// Localized number of laps; empty while there are none.
        laps: String,
        /// Finished and planned focus sessions of the current round.
        sessions: Option<(u8, u8)>,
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
        /// The level is a charge, which its capsule shows as the cells of a battery.
        battery: bool,
    },
    /// Quick Settings: Wi-Fi, Bluetooth and Night light.
    Controls {
        on: [bool; 3],
        labels: [String; 3],
        /// Button groups from left to right.
        order: QuickSettingsOrder,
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
        /// Localized time at which a timed session ends.
        until: Option<String>,
        /// Share of a timed session that is left, in thousandths.
        share: Option<u16>,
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
        /// Pull requests among both counts; `None` when one is unknown or nothing is open.
        share: Option<u16>,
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
        /// Growth over the period from [`trend_points`]; empty when it is not reported.
        trend: Vec<u16>,
        /// The [`next_milestone`] and the part of it already reached.
        goal: (String, u16),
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
        /// This period and the one before it as shares of the larger one; `None` without a
        /// reported change.
        periods: Option<(u16, u16)>,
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
        /// The [`next_milestone`] and the part of it already reached; `None` while the
        /// account hides its count.
        goal: Option<(String, u16)>,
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
        /// Finished tasks out of all of them, in words and as a share.
        done: Option<(String, u16)>,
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
    /// User-composed chip with custom part order, visibility and optional hover details.
    Composed(ComposedChip),
    /// Details and buttons placed after the widget's own, unchanged chip (`base`).
    Extended(ChipTail),
}

/// How much of a look is drawn on a narrowing chip.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Detail {
    Full,
    /// Main value in the shape that names the look, without captions.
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
    let (mut chip, switch) = layout_beside_switch(data, look, available, measure);
    let height = available.map_or(40.0, |(_, height)| height);
    if switch && let Some(bounds) = awake_switch_bounds(chip.width, height) {
        push_switch(&mut chip, bounds);
    }
    chip
}

/// [`layout`] without the inline Keep Awake switch, and whether the chip has one.
fn layout_beside_switch(
    data: &ChipLookData,
    look: Look,
    available: Option<(f32, f32)>,
    measure: &dyn Fn(&str, f32, bool) -> f32,
) -> (ChipLayout, bool) {
    if let ChipLookData::Extended(tail) = data {
        if tail.is_empty() {
            let empty = ChipLayout {
                width: 0.0,
                scale: 1.0,
                mirrored: false,
                marks: Vec::new(),
            };
            return (empty, false);
        }
        let mut chip = fit(0.0, available, &[((), 1.0)], measure, |pen, ()| {
            pen.draw_tail(tail);
        });
        chip.mirrored = false;
        return (chip, false);
    }
    if let ChipLookData::Controls { .. }
    | ChipLookData::Capture(_)
    | ChipLookData::Composed(ComposedChip {
        controls: ComposedControls::Capture | ComposedControls::Transport { .. },
        ..
    }) = data
    {
        // Inline controls sit in their click zones, which follow the chip's own width.
        let mut chip = fit(0.0, available, &[((), 1.0)], measure, |pen, ()| {
            let width = available.map(|(width, _)| width);
            let drawn = match data {
                ChipLookData::Controls { on, labels, order } => {
                    let width = width.unwrap_or(CONTROLS_WIDTH);
                    pen.draw_controls(*on, labels, order, look, width)
                }
                ChipLookData::Capture(names) => pen.draw_capture(names, look, width),
                ChipLookData::Composed(chip) => match chip.controls {
                    ComposedControls::Transport { has_media, playing } => {
                        pen.draw_composed_media(chip, (has_media, playing), available)
                    }
                    _ => pen.draw_composed_capture(chip, width),
                },
                _ => return,
            };
            // A width between two DIPs must not count as too wide: squeezing or centring the
            // marks would move them off their zones.
            pen.x = if width.is_some() {
                drawn.floor()
            } else {
                drawn
            };
            pen.trailing = 0.0;
        });
        chip.mirrored = false;
        return (chip, false);
    }
    let details = [
        (Detail::Full, SQUEEZE_MIN),
        (Detail::Lean, LEAN_SQUEEZE_MIN),
        (Detail::Tiny, 1.0),
    ];
    let switch = matches!(data, ChipLookData::Awake { active: false, .. })
        && available.map_or(look != Look::Icon, |(width, _)| width >= 56.0)
        || matches!(
            data,
            ChipLookData::Composed(ComposedChip {
                controls: ComposedControls::Switch { off: true },
                ..
            })
        ) && available.is_none_or(|(width, _)| width >= 56.0);
    let reserve = if switch { SWITCH_RESERVE } else { 0.0 };
    let mut chip = fit(CONTENT_LEFT, available, &details, measure, |pen, detail| {
        pen.x = if detail == Detail::Tiny {
            7.0
        } else {
            CONTENT_LEFT
        };
        if detail == Detail::Lean {
            pen.graphic *= LEAN_GRAPHIC;
        }
        pen.reserve = reserve;
        pen.trailing = pen.x.max(pen.reserve);
        pen.draw_look(data, look, detail);
    });
    if matches!(
        data,
        ChipLookData::Awake { .. }
            | ChipLookData::Composed(ComposedChip {
                controls: ComposedControls::Switch { .. },
                ..
            })
    ) {
        chip.mirrored = false;
    }
    if available.is_none()
        && matches!(
            data,
            ChipLookData::Composed(ComposedChip {
                controls: ComposedControls::Switch { off: true },
                ..
            })
        )
    {
        chip.width = chip.width.max(56.0);
    }
    (chip, switch)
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
                minute,
            } => self.draw_city((code, city, time, utc), (*night, *minute), look, detail),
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
            ChipLookData::Timer { .. } => self.draw_timer(data, look, detail),
            ChipLookData::Level {
                glyph,
                value,
                caption,
                share,
                tone,
                battery,
            } => {
                let (share, ink) = (share.map(ratio), MarkInk::Tone(*tone));
                if *battery && look == Look::Capsule {
                    self.draw_cells(*glyph, value, share, ink, detail);
                } else {
                    self.draw_level(*glyph, (value, caption), share, ink, look, detail);
                }
            }
            ChipLookData::Layout { code, name } => self.draw_keyboard(code, name, look, detail),
            ChipLookData::Awake {
                active,
                value,
                status,
                detail: caption,
                until,
                share,
                tone,
            } => self.draw_awake(
                // A session without an end is always whole.
                active.then(|| share.map_or(1.0, ratio)),
                (value, status, caption, until.as_deref()),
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
            ChipLookData::Composed(chip) => self.draw_composed(chip, detail),
            ChipLookData::Controls { .. }
            | ChipLookData::Capture(_)
            | ChipLookData::Extended(_) => {}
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
                }
                let known = movement != QuoteMove::Unknown;
                match look {
                    Look::Stacked => return self.captioned_time(symbol, price),
                    Look::Badge if known && self.text_width(price, 10.0, true) <= NAME_MAX => {
                        return self.badge(price, ink);
                    }
                    Look::Trend if trend.len() > 1 => {
                        self.time(price, 12.0);
                        self.x += 7.0;
                        return self.trend(trend, 28.0, tone(QuoteMove::along(trend)));
                    }
                    Look::Minimal => {}
                    _ if known && !stale => self.move_mark(movement, ink),
                    _ => {}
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
                        self.trend(trend, 44.0, tone(QuoteMove::along(trend)));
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
        if look == Look::Capsule && glyph == GLYPH_SUN {
            // The fill grows from the value towards the sun, like a slider.
            let width = self.percent_width(value, 13.0);
            self.value_only(value, 13.0, width);
            self.x += if full { 22.0 } else { 8.0 };
            self.glyph(glyph, ink);
            self.x -= 6.0;
            return;
        }
        if look == Look::Ring {
            self.ring(share, ink);
        } else if (full && look != Look::Bar)
            || matches!(look, Look::Capsule | Look::Minimal | Look::Badge)
        {
            self.glyph(glyph, ink);
        }
        match look {
            Look::Slider => {
                let length = if full { 44.0 } else { 26.0 };
                self.bar(self.x, self.x + length, 0.0, 4.0, share, ink);
                self.x += length + 8.0;
            }
            Look::Levels => {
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
            Look::Bar => {
                let length = if full { 44.0 } else { 34.0 };
                let right = self.x + self.percent_width(value, 12.0).max(length);
                self.over_bar(value, right, share, ink);
                if full {
                    // The level leads and the state icon follows it.
                    self.x += 8.0;
                    self.glyph(glyph, ink);
                    self.x -= 6.0;
                }
                return;
            }
            Look::Stacked => return self.detailed(value, caption, 12.5),
            Look::Badge if !full && !value.is_empty() => return self.badge(value, ink),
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

    /// Charge as the cells of a battery, so it can be counted without its colour.
    fn draw_cells(
        &mut self,
        glyph: char,
        value: &str,
        share: Option<f32>,
        ink: MarkInk,
        detail: Detail,
    ) {
        const CELL: f32 = 5.0;
        const GAP: f32 = 2.0;
        if detail == Detail::Tiny {
            let width = self.percent_width(value, 10.5);
            return self.value_only(value, 10.5, width);
        }
        let height = 20.0 * self.scale;
        let cells = f32::from(BATTERY_CELLS);
        let right = self.x + cells * CELL + (cells - 1.0) * GAP + 7.0;
        self.marks.push(ChipMark::Pill {
            left: self.x,
            right,
            height,
            ratio: None,
            ink,
        });
        let lit = share.map_or(0, |share| (share * cells).ceil() as u8);
        for cell in 0..BATTERY_CELLS {
            self.marks.push(ChipMark::Column {
                left: self.x + 3.5 + f32::from(cell) * (CELL + GAP),
                width: CELL,
                height: (height - 6.0).max(6.0),
                ratio: (cell < lit).then_some(1.0),
                ink,
            });
        }
        self.marks.push(ChipMark::Column {
            left: right + 1.5,
            width: 2.5,
            height: height * 0.42,
            ratio: Some(1.0),
            ink: MarkInk::Tone(MarkTone::Muted),
        });
        self.x = right + 10.0;
        let size = if detail == Detail::Full { 13.0 } else { 12.0 };
        let width = self.percent_width(value, size);
        self.value_only(value, size, width);
        if glyph == GLYPH_CHARGING && detail == Detail::Full {
            // A full battery on power looks like one off it without this.
            self.x += 6.0;
            self.glyph(glyph, ink);
            self.x -= 6.0;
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
                // The key alone would be the plain code in a frame: name its language.
                let language = name.split('(').next().unwrap_or_default().trim();
                if detail == Detail::Full && !language.is_empty() && language != code {
                    self.x += 8.0;
                    self.caption(language);
                }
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
        left: Option<f32>,
        (value, status, caption, until): (&str, &str, &str, Option<&str>),
        ink: MarkInk,
        look: Look,
        detail: Detail,
    ) {
        if look == Look::Capsule {
            self.body(left, ink);
        }
        if look == Look::Icon {
            return self.lone_glyph(GLYPH_AWAKE, ink, detail);
        }
        if detail == Detail::Tiny {
            return self.tiny(value);
        }
        let full = detail == Detail::Full;
        if look == Look::Badge && !full {
            return self.badge(value, ink);
        }
        if look == Look::Stripe {
            self.stripe(true, ink);
        } else if look != Look::Stacked || full {
            self.glyph(GLYPH_AWAKE, ink);
        }
        match look {
            Look::Stacked => return self.detailed(value, caption, 12.0),
            Look::Badge if full => {
                self.badge(status, ink);
                if left.is_none() {
                    return;
                }
                self.x += 8.0;
            }
            _ => {}
        }
        let width = self.time_width(value, 12.5).min(NAME_MAX);
        self.value_only(value, 12.5, width);
        if look == Look::Stripe && full {
            self.x += 9.0;
            if let Some(until) = until {
                // The clock tells the end of the session apart from the time left.
                self.clock_mark();
                let width = self.time_width(until, 12.0);
                self.run(until, 12.0, true, width, MarkInk::Secondary);
            } else {
                self.caption(caption);
            }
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
        order: &QuickSettingsOrder,
        look: Look,
        width: f32,
    ) -> f32 {
        let layout = quick_settings_layout(width, order);
        let (zones, scale) = (layout.zones, layout.scale);
        let drawn = quick_settings_drawn_zones(order).map(usize::from);
        let accent = MarkInk::Tone(MarkTone::Accent);
        let muted = MarkInk::Tone(MarkTone::Muted);
        // Wi-Fi and Bluetooth reach over their picker arrow.
        let groups = [(zones[0].0, zones[1].1), (zones[2].0, zones[3].1), zones[4]];
        if look == Look::Joined {
            self.marks.push(ChipMark::Pill {
                left: zones[drawn[0]].0 - 4.0 * scale,
                right: zones[drawn[5]].1 + 4.0 * scale,
                height: self.graphic.min(26.0),
                ratio: None,
                ink: muted,
            });
            for pair in drawn.windows(2) {
                // A picker arrow belongs to the radio before it.
                if !matches!(pair[1], 1 | 3) {
                    self.marks.push(ChipMark::Divider {
                        x: (zones[pair[0]].1 + zones[pair[1]].0) * 0.5,
                        height: self.graphic * 0.5,
                    });
                }
            }
        }
        if look == Look::Joined {
            // Filled segments of the shared bar are the switched-on ones.
            for (index, group) in groups.into_iter().enumerate() {
                if on[index] {
                    self.marks.push(ChipMark::Pill {
                        left: group.0 - 2.0 * scale,
                        right: group.1 + 2.0 * scale,
                        height: self.graphic.min(26.0) - 4.0,
                        ratio: Some(1.0),
                        ink: accent,
                    });
                }
            }
        }
        for (index, active) in on.into_iter().enumerate() {
            let zone = zones[index * 2];
            let ink = match (active, look) {
                // The switch or segment already carries the accent.
                (true, Look::Dot | Look::Joined) => MarkInk::Primary,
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
                // A small switch: the side of its knob tells the state without a colour.
                let half = ((zone.1 - zone.0) * 0.5).min(7.0);
                let cx = (zone.0 + zone.1) * 0.5;
                let lit = active.then_some(1.0);
                self.bar(cx - half, cx + half, 12.0, 6.0, lit, accent);
                let knob = if active {
                    cx + half - 5.0
                } else {
                    cx - half + 1.0
                };
                let ink = if active { MarkInk::Primary } else { muted };
                self.bar(knob, knob + 4.0, 12.0, SWITCH_KNOB, Some(1.0), ink);
            }
        }
        for zone in [zones[1], zones[3]] {
            self.zone_glyph(GLYPH_CHEVRON, zone, 8.0 * scale, MarkInk::Secondary);
        }
        if look == Look::Count {
            let count = on.into_iter().filter(|on| *on).count();
            let (left, right) = zones[5];
            let text = format!("{count}/3");
            let at = self.marks.len();
            self.zone_text(&text, (left, right), 11.0, MarkInk::Primary);
            if let Some(ChipMark::Text { dy, .. }) = self.marks.get_mut(at) {
                *dy = -4.0 * self.font * self.scale;
            }
            // One step for every control that is on, whichever it is.
            let step = ((right - left - 4.0) / 3.0).max(2.0);
            for index in 0..3 {
                let left = left + index as f32 * (step + 2.0);
                let lit = (index < count).then_some(1.0);
                self.bar(left, left + step, 8.0, 4.0, lit, accent);
            }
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
        let right = zones[0].1 - if split { 5.0 } else { 7.0 };
        let zone = (self.x, right.max(self.x));
        let size =
            12.0 * ((zone.1 - zone.0) / self.text_width(&names[0], 12.0, true)).clamp(0.75, 1.0);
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

    fn trend(&mut self, points: &[u16], width: f32, ink: MarkInk) {
        self.marks.push(ChipMark::Trend {
            left: self.x,
            right: self.x + width,
            height: self.graphic * 0.55,
            points: points.to_vec(),
            ink,
        });
        self.x += width;
    }

    /// Value with the goal it moves towards over a bar of the way there.
    fn towards_goal(
        &mut self,
        value: &str,
        goal: Option<(&str, f32)>,
        ink: MarkInk,
        detail: Detail,
    ) {
        let full = detail == Detail::Full;
        let left = self.x;
        let value_right = left + self.time_width(value, 12.5);
        let caption = goal
            .filter(|_| full)
            .map(|(goal, _)| format!("/ {goal}"))
            .unwrap_or_default();
        let caption_width = if caption.is_empty() {
            0.0
        } else {
            self.text_width(&caption, 9.5, false) + 6.0
        };
        let floor = if full { 56.0 } else { 34.0 };
        let right = (value_right + caption_width).max(left + floor);
        self.text(
            value,
            12.5,
            true,
            MarkAlign::Leading,
            left,
            value_right,
            -4.0,
            MarkInk::Primary,
        );
        self.text(
            &caption,
            9.5,
            false,
            MarkAlign::Trailing,
            value_right,
            right,
            -3.0,
            MarkInk::Secondary,
        );
        self.bar(left, right, 9.0, 3.0, goal.map(|(_, share)| share), ink);
        self.x = right;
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
        (night, minute): (bool, Option<u16>),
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
                match look {
                    Look::City => self.dial(minute, sky),
                    Look::UtcBadge => {
                        let width = self.time_width(time, 12.0);
                        return self.stack(time, width, utc, 12.0);
                    }
                    Look::Stacked => self.glyph(glyph, sky),
                    _ => {
                        if look == Look::DayNight {
                            self.body(Some(1.0), sky);
                        }
                        self.caption(code);
                        self.x += 6.0;
                    }
                }
                return self.time(time, 12.0);
            }
            Detail::Full => {}
        }
        match look {
            Look::City => {
                self.dial(minute, sky);
                self.time(time, 13.0);
                self.x += 7.0;
                self.caption(city);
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

    /// Clock face with the hands of the city's own time.
    fn dial(&mut self, minute: Option<u16>, ink: MarkInk) {
        let Some(minute) = minute else {
            return self.glyph(GLYPH_GLOBE, ink);
        };
        let radius = self.graphic * 0.5 - 2.5;
        self.x -= 2.0;
        self.marks.push(ChipMark::Dial {
            cx: self.x + radius,
            radius,
            minute,
            ink,
        });
        self.x += radius * 2.0 + 8.0;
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
                match look {
                    Look::Stacked => return self.captioned_time(name, time),
                    Look::Bar => {
                        let right = self.x + self.time_width(time, 12.0).max(38.0);
                        return self.over_bar(time, right, share, ink);
                    }
                    Look::Capsule => self.body(share, ink),
                    Look::Minimal => return self.time(time, 12.0),
                    _ => {}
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

    fn draw_timer(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Timer {
            kind,
            state,
            time,
            total,
            share,
            label,
            laps,
            sessions,
        } = data
        else {
            return;
        };
        let (kind, state, total) = (*kind, *state, total.as_deref());
        let share = share.map(ratio);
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
        let stopwatch = kind == TimerKind::Stopwatch;
        // Reserve the full length, so the chip does not shrink when hours run out.
        let width = |pen: &Self, size: f32| {
            total
                .map_or(0.0, |total| pen.time_width(total, size))
                .max(pen.time_width(time, size))
        };
        if look == Look::Capsule {
            // A stopwatch has no end to fill towards: it fills once a minute.
            self.body(share, ink);
        }
        if detail == Detail::Tiny {
            let width = width(self, 10.5);
            return self.value_only(time, 10.5, width);
        }
        let full = detail == Detail::Full;
        let size = if full { 13.0 } else { 12.0 };
        let time_width = width(self, size);
        match look {
            Look::Ring => {
                self.ring(share, ink);
                self.value_only(time, size, time_width);
            }
            // The ring turns once a minute, so the fast digits are left out beside it.
            Look::Dot if stopwatch => {
                self.ring(share, ink);
                self.time(whole_seconds(time).0, size + 1.0);
            }
            Look::Capsule => {
                self.glyph(glyph, ink);
                self.value_only(time, size, time_width);
            }
            Look::Badge if !full => {
                self.dot(ink);
                self.value_only(time, size, time_width);
            }
            Look::Badge if matches!(kind, TimerKind::Focus | TimerKind::Break) => {
                self.badge(label, ink);
                self.x += 8.0;
                self.value_only(time, size, time_width);
            }
            Look::Badge => {
                self.value_only(time, size, time_width);
                self.x += 8.0;
                self.badge(label, ink);
            }
            Look::Stacked if !full => {
                self.glyph(glyph, ink);
                self.value_only(time, size, time_width);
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
                if !full {
                    return self.time(whole_seconds(time).0, size);
                }
                let caption = if laps.is_empty() {
                    label.clone()
                } else {
                    format!("{label} · {laps}")
                };
                let left = self.x;
                let caption_width = self.text_width(&caption, 9.5, false).min(NAME_MAX);
                self.text(
                    &caption,
                    9.5,
                    false,
                    MarkAlign::Leading,
                    left,
                    left + caption_width,
                    -7.0,
                    MarkInk::Secondary,
                );
                self.split_seconds(time, 13.0, 6.0);
                self.x = self.x.max(left + caption_width);
            }
            Look::Minimal if stopwatch && full => self.split_seconds(time, 17.0, 0.0),
            Look::Minimal if matches!(kind, TimerKind::Stopwatch | TimerKind::Countdown) => {
                let size = if full { 14.0 } else { size };
                let width = width(self, size);
                self.value_only(time, size, width);
            }
            _ => match *sessions {
                Some((done, target)) if target > 0 => {
                    let left = share.filter(|_| kind == TimerKind::Focus);
                    let current = left.map(|left| 1.0 - left);
                    self.over_sessions((time, size, time_width), (done, target), current, ink);
                }
                _ => {
                    self.dot(ink);
                    self.value_only(time, size, time_width);
                }
            },
        }
    }

    /// Time with its hundredths in small type, so the seconds stay easy to read.
    fn split_seconds(&mut self, time: &str, size: f32, dy: f32) {
        let (whole, rest) = whole_seconds(time);
        let lead = MarkAlign::Leading;
        let middle = self.x + self.time_width(whole, size);
        self.text(
            whole,
            size,
            true,
            lead,
            self.x,
            middle,
            dy,
            MarkInk::Primary,
        );
        self.x = middle;
        if !rest.is_empty() {
            let small = size * 0.68;
            let right = middle + self.time_width(rest, small);
            let ink = MarkInk::Secondary;
            self.text(rest, small, true, lead, middle, right, dy + 1.5, ink);
            self.x = right;
        }
    }

    /// Time over one step for every planned session. `current` is the elapsed part of the
    /// running one and is missing during a break.
    fn over_sessions(
        &mut self,
        (time, size, time_width): (&str, f32, f32),
        (done, target): (u8, u8),
        current: Option<f32>,
        ink: MarkInk,
    ) {
        const GAP: f32 = 3.0;
        let steps = target.min(SESSION_STEPS_MAX);
        let done = done.min(steps);
        let count = f32::from(steps);
        let right = self.x + time_width.max(count * 9.0 + (count - 1.0) * GAP);
        let step = (right - self.x - (count - 1.0) * GAP) / count;
        self.text(
            time,
            size,
            true,
            MarkAlign::Center,
            self.x,
            right,
            -4.0,
            MarkInk::Primary,
        );
        for index in 0..steps {
            let left = self.x + f32::from(index) * (step + GAP);
            let fill = match index.cmp(&done) {
                std::cmp::Ordering::Less => Some(1.0),
                std::cmp::Ordering::Equal => current,
                std::cmp::Ordering::Greater => None,
            };
            self.bar(left, left + step, 9.0, 4.0, fill, ink);
        }
        self.x = right;
    }
}

/// Splits `04:18.42` into its whole seconds and the hundredths behind them.
fn whole_seconds(time: &str) -> (&str, &str) {
    time.rfind(['.', ','])
        .map_or((time, ""), |at| time.split_at(at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::{ChipLookFamily as Family, QuickSettingsGroup};

    pub(super) fn measure(text: &str, size: f32, _bold: bool) -> f32 {
        text.chars().count() as f32 * size * 0.56
    }

    fn timer(kind: TimerKind, state: TimerState, time: &str, share: Option<u16>) -> ChipLookData {
        ChipLookData::Timer {
            kind,
            state,
            time: time.into(),
            total: share.map(|_| "25:00".into()),
            share: match kind {
                TimerKind::Stopwatch => Some(300),
                _ => share,
            },
            label: "Running".into(),
            laps: String::new(),
            sessions: matches!(kind, TimerKind::Focus | TimerKind::Break).then_some((1, 4)),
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
            minute: Some(865),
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
            battery: false,
        };
        let battery = |value: &str, caption: &str, share, glyph| ChipLookData::Level {
            glyph,
            value: value.into(),
            caption: caption.into(),
            share,
            tone: MarkTone::Good,
            battery: true,
        };
        samples.extend([
            (
                Family::Battery,
                battery("78%", "On battery", Some(780), GLYPH_SUN),
            ),
            (
                Family::Battery,
                battery("100%", "Charging", Some(1000), GLYPH_CHARGING),
            ),
            (
                Family::Battery,
                battery("AC", "No battery", None, GLYPH_SUN),
            ),
            (Family::Audio, level("68%", "", Some(680))),
            (Family::Audio, level("Muted by the system", "", Some(0))),
            (Family::Brightness, level("100%", "2 · Linked", Some(1000))),
            (Family::Brightness, level("", "3 displays", Some(500))),
            (Family::Brightness, level("–", "", None)),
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
            order: QuickSettingsGroup::ALL,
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
            until: active.then(|| "16:45".into()),
            share: active.then_some(620),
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
                let mut boxes: Vec<(f32, f32, f32, f32)> = Vec::new();
                for mark in &layout.marks {
                    let (left, right) = mark.span();
                    let half = match mark {
                        ChipMark::Bar { thickness, .. } => thickness * 0.5,
                        _ => 4.0,
                    };
                    let dy = match mark {
                        ChipMark::Body { .. } | ChipMark::Pill { .. } => continue,
                        // Drawn inside its ring on purpose.
                        ChipMark::Picture { cx, .. } | ChipMark::Icon { cx, .. }
                            if ring == Some(*cx) =>
                        {
                            continue;
                        }
                        ChipMark::Bar {
                            thickness: SWITCH_KNOB,
                            ..
                        } if matches!(data, ChipLookData::Controls { .. }) => continue,
                        ChipMark::Text { dy, .. }
                        | ChipMark::Bar { dy, .. }
                        | ChipMark::Icon { dy, .. } => *dy,
                        _ => 0.0,
                    };
                    assert!(
                        left >= 7.0 && right <= layout.width - 7.0,
                        "{context}: {mark:?}"
                    );
                    for (other_left, other_right, other_dy, other_half) in &boxes {
                        let same_line = (dy - other_dy).abs() < half + other_half;
                        let apart = left >= *other_right || right <= *other_left;
                        assert!(!same_line || apart, "{context}: overlap at {mark:?}");
                    }
                    boxes.push((left, right, dy, half));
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
                        quick_settings_layout(width, &QuickSettingsGroup::ALL)
                            .zones
                            .into_iter()
                            .enumerate()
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
    fn reordered_quick_settings_look_the_same_group_by_group() {
        use QuickSettingsGroup::{Bluetooth, NightLight, Panel, WiFi};
        let order = [Panel, Bluetooth, NightLight, WiFi];
        let reorder = |data: ChipLookData| match data {
            ChipLookData::Controls { on, labels, .. } => {
                ChipLookData::Controls { on, labels, order }
            }
            other => other,
        };
        let on = [true, false, true];
        for &look in &Family::QuickSettings.looks()[1..] {
            for width in [216.0, 120.0] {
                let size = Some((width, 40.0));
                let usual = layout(&controls(on), look, size, &measure);
                let moved = layout(&reorder(controls(on)), look, size, &measure);
                assert_eq!(moved.marks.len(), usual.marks.len(), "{look:?} {width}");
                // Every glyph and label moves along with its button.
                let from = quick_settings_layout(width, &QuickSettingsGroup::ALL).zones;
                let to = quick_settings_layout(width, &order).zones;
                for (zone, (from, to)) in from.into_iter().zip(to).enumerate() {
                    let inside = |chip: &ChipLayout, (left, right): (f32, f32)| {
                        let mut found: Vec<String> = chip
                            .marks
                            .iter()
                            .filter(|mark| {
                                matches!(mark, ChipMark::Glyph { .. } | ChipMark::Text { .. })
                            })
                            .filter(|mark| {
                                let (l, r) = mark.span();
                                (left..=right).contains(&((l + r) * 0.5))
                            })
                            .map(|mark| match mark {
                                ChipMark::Glyph { glyph, .. } => glyph.to_string(),
                                ChipMark::Text { text, .. } => text.clone(),
                                _ => String::new(),
                            })
                            .collect();
                        found.sort();
                        found
                    };
                    assert_eq!(
                        inside(&usual, from),
                        inside(&moved, to),
                        "{look:?} zone {zone}"
                    );
                }
                assert_eq!(
                    control_bounds(&reorder(controls(on)), look, width, 5),
                    Some(to[5]),
                    "the highlight follows the button"
                );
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

    /// Shapes and texts of a layout without their colours, sizes and places.
    fn outline(chip: &ChipLayout) -> String {
        chip.marks
            .iter()
            .map(|mark| match mark {
                ChipMark::Text { text, .. } => format!("text {text};"),
                ChipMark::Glyph { glyph, .. } => format!("glyph {:x};", *glyph as u32),
                mark => {
                    let shape = format!("{mark:?}");
                    let name = shape.split([' ', '{']).next().unwrap_or_default();
                    format!("{name};")
                }
            })
            .collect()
    }

    /// One ordinary reading for every family.
    fn everyday() -> Vec<(Family, ChipLookData)> {
        let mut seen = Vec::new();
        samples()
            .into_iter()
            .filter(|(family, data)| {
                let ordinary = match data {
                    ChipLookData::Period { share, .. } => *share == 710,
                    ChipLookData::Timer { state, .. } => *state == TimerState::Running,
                    ChipLookData::Custom { share, value, .. } => {
                        *share == Some(725) && value == "72.5%"
                    }
                    _ => true,
                };
                let first = ordinary && !seen.contains(family);
                if first {
                    seen.push(*family);
                }
                first
            })
            .collect()
    }

    #[test]
    fn looks_of_a_widget_differ_by_their_shape_on_every_dock() {
        let everyday = everyday();
        assert_eq!(everyday.len(), 33, "a family has no everyday reading");
        for (family, data) in everyday {
            // The two inline controls keep one mark per click zone at any width.
            for share in [1.0, 0.84, 0.72] {
                let mut seen: Vec<(Look, String)> = Vec::new();
                for &look in &family.looks()[1..] {
                    let natural = layout(&data, look, None, &measure).width;
                    let size = Some((natural * share, 40.0));
                    let outline = outline(&layout(&data, look, size, &measure));
                    let twin = seen.iter().find(|(_, other)| *other == outline);
                    assert!(
                        twin.is_none(),
                        "{family:?} at {share}: {look:?} looks like {twin:?}"
                    );
                    seen.push((look, outline));
                }
            }
        }
    }

    #[test]
    fn a_crowded_dock_keeps_every_part_of_a_look() {
        // The dock narrows its chips to 84% before it hides any of them.
        for (family, data) in everyday() {
            for &look in &family.looks()[1..] {
                let natural = layout(&data, look, None, &measure);
                let narrow = layout(&data, look, Some((natural.width * 0.84, 40.0)), &measure);
                assert_eq!(
                    outline(&narrow),
                    outline(&natural),
                    "{family:?} {look:?} loses a part"
                );
                assert!(narrow.scale >= SQUEEZE_MIN, "{family:?} {look:?}");
                if family == Family::Screenshot {
                    // Names are set smaller inside their click zones instead.
                    continue;
                }
                for mark in &narrow.marks {
                    if let ChipMark::Text {
                        text,
                        size,
                        bold,
                        left,
                        right,
                        ..
                    } = mark
                    {
                        let needed = measure(text, *size, *bold) * narrow.scale;
                        let trimmed = needed > NAME_MAX * narrow.scale;
                        assert!(
                            trimmed || right - left >= needed - 0.5,
                            "{family:?} {look:?} trims {text}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn milestones_are_round_and_always_ahead() {
        for (count, goal) in [
            (0, 10),
            (9, 10),
            (10, 20),
            (34, 50),
            (1_240, 2_000),
            (99_999, 100_000),
            (134_500, 200_000),
        ] {
            assert_eq!(next_milestone(count), goal, "{count}");
        }
        assert_eq!(next_milestone(u64::MAX), u64::MAX);
    }

    #[test]
    fn a_battery_is_counted_in_cells() {
        let cells = |share| {
            let data = ChipLookData::Level {
                glyph: GLYPH_SUN,
                value: "50%".into(),
                caption: String::new(),
                share,
                tone: MarkTone::Good,
                battery: true,
            };
            layout(&data, Look::Capsule, None, &measure)
                .marks
                .iter()
                .filter(|mark| {
                    matches!(
                        mark,
                        ChipMark::Column {
                            ratio: Some(_),
                            ink: MarkInk::Tone(MarkTone::Good),
                            ..
                        }
                    )
                })
                .count()
        };
        assert_eq!(
            [None, Some(0), Some(10), Some(500), Some(1000)].map(cells),
            [0, 0, 1, 3, 5]
        );
    }

    #[test]
    fn focus_steps_show_finished_and_running_sessions() {
        let steps = |kind, sessions| {
            let mut data = timer(kind, TimerState::Running, "18:45", Some(750));
            if let ChipLookData::Timer { sessions: slot, .. } = &mut data {
                *slot = sessions;
            }
            layout(&data, Look::Minimal, None, &measure)
                .marks
                .iter()
                .filter_map(|mark| match mark {
                    ChipMark::Bar { ratio, .. } => Some(*ratio),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            steps(TimerKind::Focus, Some((2, 4))),
            [Some(1.0), Some(1.0), Some(0.25), None]
        );
        assert_eq!(
            steps(TimerKind::Break, Some((2, 4))),
            [Some(1.0), Some(1.0), None, None]
        );
        assert_eq!(steps(TimerKind::Focus, Some((9, 40))).len(), 8);
        assert_eq!(steps(TimerKind::Focus, None), [None::<f32>; 0]);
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
        // A stopwatch has no end: its capsule fills with the current minute.
        let mut unknown = timer(TimerKind::Stopwatch, TimerState::Ready, "00:00.00", None);
        if let ChipLookData::Timer { share, .. } = &mut unknown {
            *share = None;
        }
        let running = timer(
            TimerKind::Stopwatch,
            TimerState::Running,
            "04:18.42",
            Some(307),
        );
        assert!(!filled(&unknown, Look::Capsule) && filled(&running, Look::Capsule));
    }
}
