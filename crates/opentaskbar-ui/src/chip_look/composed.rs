//! User-composed chip layout: arbitrary part order/visibility and hover-expanded details.

use opentaskbar_core::settings::ChipPart;

use super::*;

/// Maximum number of metrics drawn in a single composed chip.
pub const MAX_COMPOSED_METRICS: usize = 4;
/// Maximum number of detail columns drawn while a composed chip is expanded.
pub const MAX_COMPOSED_DETAILS: usize = 3;

const ICON_SIZE: f32 = 14.0;
const PART_GAP_FULL: f32 = 7.0;
const PART_GAP_LEAN: f32 = 5.0;
const METRIC_GAP_FULL: f32 = 10.0;
const METRIC_GAP_LEAN: f32 = 7.0;
const GRAPH_WIDTH_FULL: f32 = 34.0;
const GRAPH_WIDTH_LEAN: f32 = 26.0;
const GRAPH_WIDTH_TINY: f32 = 22.0;
const DETAIL_GAP: f32 = 10.0;
/// Click width of a button after the details.
const TAIL_BUTTON: f32 = 28.0;
const TAIL_BUTTON_PAD: f32 = 5.0;
const FALLBACK_DASH: &str = "—";
const CAPTURE_GROUP_GAP: f32 = 5.0;
const TRANSPORT_BUTTON: f32 = 22.0;
const TRANSPORT_GAP: f32 = 2.0;
const TRANSPORT_RIGHT_PAD: f32 = 7.0;
const TRANSPORT_CONTENT_GAP: f32 = 6.0;
const TRANSPORT_ONE_MIN_WIDTH: f32 = 56.0;
const TRANSPORT_THREE_MIN_WIDTH: f32 = 114.0;
const MEDIA_LEFT: f32 = 8.0;
const TIMELINE_MIN: f32 = 36.0;
const TIMELINE_MAX: f32 = 64.0;
/// Part of the room beside the cover the timeline takes next to a title or an artist.
const TIMELINE_SHARE: f32 = 0.3;
const MEDIA_TEXT_MIN: f32 = 28.0;
const MEDIA_TEXT_MAX: f32 = 120.0;
/// Widest title and artist together.
const MEDIA_TEXTS_MAX: f32 = 180.0;
/// Part of the text room the artist takes next to the title.
const ARTIST_SHARE: f32 = 0.4;
/// A press this far beside the cover or the timeline still counts, as on the original chip.
const MEDIA_HIT_SLOP: f32 = 3.0;
/// Half height of the band around the timeline a press can seek on. A press above or below
/// it moves the chip like everywhere else.
const SEEK_HALF_BAND: f32 = 9.0;
const GLYPH_PREV: char = '\u{E892}';
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_NEXT: char = '\u{E893}';

/// Button after the chip of a widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailAction {
    /// Opens the details of a closed chip.
    Expand,
    /// Copies the last screenshot again.
    CopyScreenshot,
    OpenScreenshotFolder,
}

impl TailAction {
    const ALL: [Self; 3] = [
        Self::Expand,
        Self::CopyScreenshot,
        Self::OpenScreenshotFolder,
    ];
    /// Hover zones of the buttons start here, clear of the zones of the chip itself.
    const FIRST_ZONE: u8 = 100;

    /// Hover zone of the button.
    #[must_use]
    pub const fn zone(self) -> u8 {
        Self::FIRST_ZONE + self as u8
    }

    #[must_use]
    pub fn from_zone(zone: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.zone() == zone)
    }

    const fn glyph(self) -> char {
        match self {
            Self::Expand => '\u{E76C}',
            Self::CopyScreenshot => '\u{E8C8}',
            Self::OpenScreenshotFolder => '\u{E8B7}',
        }
    }
}

/// What follows the unchanged chip of a widget: its details while it is expanded, then
/// buttons at the trailing edge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChipTail {
    pub details: Vec<(String, String)>,
    pub actions: Vec<TailAction>,
}

impl ChipTail {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty() && detail_columns(&self.details).next().is_none()
    }

    /// Left and right edge of a button in a tail `width` wide.
    #[must_use]
    pub fn action_bounds(&self, action: TailAction, width: f32) -> Option<(f32, f32)> {
        let index = self.actions.iter().position(|known| *known == action)?;
        let after = (self.actions.len() - 1 - index) as f32;
        let right = width - TAIL_BUTTON_PAD - after * TAIL_BUTTON;
        Some((right - TAIL_BUTTON, right))
    }

    /// Button under `x` in a tail `width` wide.
    #[must_use]
    pub fn action_at(&self, x: f32, width: f32) -> Option<TailAction> {
        self.actions.iter().copied().find(|action| {
            self.action_bounds(*action, width)
                .is_some_and(|(left, right)| (left..right).contains(&x))
        })
    }
}

/// Inline controls a composed chip keeps at their fixed place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComposedControls {
    #[default]
    None,
    /// Keep Awake switch; drawn and clickable only while the session is `off`.
    Switch { off: bool },
    /// Previous, play/pause and next at the trailing edge.
    Transport { has_media: bool, playing: bool },
    /// Three capture buttons in equal thirds; `metrics[i].text` names button `i`.
    Capture,
}

/// Previous, play/pause and next of a composed media chip, by hover index 0..=2.
#[must_use]
pub fn composed_transport_zones(width: f32, has_media: bool) -> [Option<(f32, f32)>; 3] {
    if !width.is_finite() || width < TRANSPORT_ONE_MIN_WIDTH {
        return [None; 3];
    }
    let last_right = width - TRANSPORT_RIGHT_PAD;
    if has_media && width >= TRANSPORT_THREE_MIN_WIDTH {
        let next = (last_right - TRANSPORT_BUTTON, last_right);
        let play_right = next.0 - TRANSPORT_GAP;
        let play = (play_right - TRANSPORT_BUTTON, play_right);
        let prev_right = play.0 - TRANSPORT_GAP;
        let prev = (prev_right - TRANSPORT_BUTTON, prev_right);
        [Some(prev), Some(play), Some(next)]
    } else {
        let play = (last_right - TRANSPORT_BUTTON, last_right);
        [None, Some(play), None]
    }
}

/// Transport button under `x`.
#[must_use]
pub fn composed_transport_at(width: f32, has_media: bool, x: f32) -> Option<u8> {
    if !x.is_finite() {
        return None;
    }
    composed_transport_zones(width, has_media)
        .into_iter()
        .enumerate()
        .find_map(|(index, zone)| {
            let (left, right) = zone?;
            (left <= x && x < right).then_some(index as u8)
        })
}

/// What an arranged media chip has to show besides the title.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MediaContent {
    pub has_media: bool,
    pub has_artist: bool,
    /// The item has a length, so its progress can be drawn.
    pub has_timeline: bool,
}

/// Places of an arranged media chip. They follow from its width, its part order and what the
/// item has, never from a measured text, so the painter and the hit tests agree.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ComposedMediaZones {
    /// Album cover; a click on it switches the media session.
    pub cover: Option<(f32, f32)>,
    pub artist: Option<(f32, f32)>,
    pub title: Option<(f32, f32)>,
    /// Timeline a press can seek on.
    pub timeline: Option<(f32, f32)>,
}

impl ComposedMediaZones {
    #[must_use]
    pub fn on_cover(&self, x: f32) -> bool {
        self.cover.is_some_and(|zone| near(zone, x))
    }

    /// The timeline under a pointer at (`x`, `y`) on a chip of `height`.
    #[must_use]
    pub fn timeline_at(&self, x: f32, y: f32, height: f32) -> Option<(f32, f32)> {
        self.timeline
            .filter(|&zone| near(zone, x) && (y - height * 0.5).abs() <= SEEK_HALF_BAND)
    }
}

fn near((left, right): (f32, f32), x: f32) -> bool {
    (left - MEDIA_HIT_SLOP..=right + MEDIA_HIT_SLOP).contains(&x)
}

/// Side of the square album cover on a chip of `height`.
fn cover_size(height: f32) -> f32 {
    (height - 14.0).clamp(14.0, 26.0)
}

/// Shown parts of a media chip; the title stands in when none of the chosen ones has data.
fn media_parts(parts: &[ChipPart], content: MediaContent) -> Vec<ChipPart> {
    let mut shown = unique_parts(parts);
    shown.retain(|part| match part {
        ChipPart::Icon | ChipPart::Value => true,
        ChipPart::Text => content.has_artist,
        ChipPart::Graph => content.has_timeline,
    });
    if shown.is_empty() {
        shown.push(ChipPart::Value);
    }
    shown
}

fn media_texts_min(shown: &[ChipPart]) -> f32 {
    match (
        shown.contains(&ChipPart::Value),
        shown.contains(&ChipPart::Text),
    ) {
        (true, true) => MEDIA_TEXT_MIN / ARTIST_SHARE,
        (false, false) => 0.0,
        _ => MEDIA_TEXT_MIN,
    }
}

fn media_gaps(shown: &[ChipPart]) -> f32 {
    PART_GAP_FULL * shown.len().saturating_sub(1) as f32
}

/// Places the parts of a media chip in the room its transport buttons leave. A chip that gets
/// too narrow gives up the artist, then the timeline, then the title.
#[must_use]
pub fn composed_media_zones(
    parts: &[ChipPart],
    content: MediaContent,
    width: f32,
    height: f32,
) -> ComposedMediaZones {
    let mut zones = ComposedMediaZones::default();
    if !width.is_finite() || !height.is_finite() {
        return zones;
    }
    let end = composed_transport_zones(width, content.has_media)
        .into_iter()
        .flatten()
        .next()
        .map_or(width - TRANSPORT_RIGHT_PAD, |(left, _)| {
            left - TRANSPORT_CONTENT_GAP
        });
    let room = (end - MEDIA_LEFT).max(0.0);
    let cover = cover_size(height).min(room);
    let mut shown = media_parts(parts, content);
    for part in [ChipPart::Text, ChipPart::Graph, ChipPart::Value] {
        let mut needed = media_gaps(&shown) + media_texts_min(&shown);
        if shown.contains(&ChipPart::Icon) {
            needed += cover;
        }
        if shown.contains(&ChipPart::Graph) {
            needed += TIMELINE_MIN;
        }
        if shown.len() < 2 || needed <= room {
            break;
        }
        shown.retain(|&known| known != part);
    }

    let mut flexible = room - media_gaps(&shown);
    if shown.contains(&ChipPart::Icon) {
        flexible -= cover;
    }
    let texts_min = media_texts_min(&shown);
    let timeline = match (shown.contains(&ChipPart::Graph), texts_min > 0.0) {
        (true, true) => (flexible * TIMELINE_SHARE).clamp(TIMELINE_MIN, TIMELINE_MAX),
        (true, false) => flexible,
        (false, _) => 0.0,
    };
    let texts = flexible - timeline;
    let artist = if shown.contains(&ChipPart::Value) {
        texts * ARTIST_SHARE
    } else {
        texts
    };
    let title = if shown.contains(&ChipPart::Text) {
        texts - artist
    } else {
        texts
    };

    // Only a lone cover leaves room; it sits in the middle of it.
    let spare = if shown == [ChipPart::Icon] {
        room - cover
    } else {
        0.0
    };
    let mut x = MEDIA_LEFT + spare * 0.5;
    for part in shown {
        let (zone, size) = match part {
            ChipPart::Icon => (&mut zones.cover, cover),
            ChipPart::Text => (&mut zones.artist, artist),
            ChipPart::Value => (&mut zones.title, title),
            ChipPart::Graph => (&mut zones.timeline, timeline),
        };
        *zone = Some((x, x + size));
        x += size + PART_GAP_FULL;
    }
    zones
}

/// One reading of a composed chip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposedMetric {
    pub text: String,
    pub value: String,
    /// Fill level in thousandths (`0..=1000`).
    pub share: Option<u16>,
    /// Recent trend points from [`trend_points`].
    pub trend: Vec<u16>,
}

impl ComposedMetric {
    fn has_graph(&self) -> bool {
        self.trend.len() >= 2 || self.share.is_some()
    }
}

/// Data for a user-composed chip layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposedChip {
    /// Shown parts, in order.
    pub parts: Vec<ChipPart>,
    pub icon: Option<WidgetIcon>,
    /// At least one; System Stats has one per meter, at most [`MAX_COMPOSED_METRICS`].
    pub metrics: Vec<ComposedMetric>,
    /// Label and value lines shown to the right while the chip is expanded; empty otherwise.
    pub details: Vec<(String, String)>,
    /// Inline controls kept at fixed positions.
    pub controls: ComposedControls,
}

impl ComposedChip {
    fn media_content(&self, has_media: bool) -> MediaContent {
        let metric = self.metrics.first();
        MediaContent {
            has_media,
            has_artist: metric.is_some_and(|metric| !metric.text.trim().is_empty()),
            has_timeline: metric.is_some_and(|metric| metric.share.is_some()),
        }
    }
}

/// An arranged chip between two states of its widget.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposedTween {
    /// Marks of both states, on their way from the old place to the new one.
    pub steady: ChipLayout,
    /// Marks only the old state has.
    pub leaving: ChipLayout,
    /// Marks only the new state has.
    pub entering: ChipLayout,
}

/// Lays out an arranged chip of the given width and height at `progress` (`0.0..=1.0`)
/// between `from` and `to`. Both ends equal [`layout`]. `None` on a chip too narrow for the
/// full design, whose shorter version has no counterpart to glide to.
#[must_use]
pub fn composed_tween(
    from: &ChipLookData,
    to: &ChipLookData,
    progress: f32,
    (width, height): (f32, f32),
    measure: &dyn Fn(&str, f32, bool) -> f32,
) -> Option<ComposedTween> {
    let progress = progress.clamp(0.0, 1.0);
    let between = |from: f32, to: f32| from + (to - from) * progress;
    let natural = |data| layout(data, Look::Original, None, measure).width;
    let (old_width, new_width) = (natural(from), natural(to));
    let crowding = width / between(old_width, new_width);
    if crowding.is_nan() || crowding < SQUEEZE_MIN {
        return None;
    }
    let place = |data, natural: f32| {
        let room = Some((natural * crowding, height));
        let (mut chip, switch) = layout_beside_switch(data, Look::Original, room, measure);
        // The switch stays at the edge of the chip while its width changes.
        if switch && let Some(bounds) = awake_switch_bounds(width, height) {
            push_switch(&mut chip, bounds);
        }
        chip
    };
    let (mut leaving, mut entering) = (place(from, old_width), place(to, new_width));
    let mut steady = ChipLayout {
        width,
        scale: between(leaving.scale, entering.scale),
        mirrored: entering.mirrored,
        marks: Vec::new(),
    };
    leaving.marks.retain(|old| {
        let next = entering.marks.iter().position(|new| old.continues_as(new));
        if let Some(next) = next {
            let mut mark = entering.marks.remove(next);
            mark.glide_from(old, 1.0 - progress);
            steady.marks.push(mark);
        }
        next.is_none()
    });
    Some(ComposedTween {
        steady,
        leaving,
        entering,
    })
}

impl Pen<'_> {
    /// Media chip: cover, texts and timeline in their click zones, then the buttons.
    /// Returns the width of the chip.
    pub(super) fn draw_composed_media(
        &mut self,
        chip: &ComposedChip,
        (has_media, playing): (bool, bool),
        size: Option<(f32, f32)>,
    ) -> f32 {
        let content = chip.media_content(has_media);
        let metric = chip.metrics.first();
        let title = metric.map_or("", |metric| metric.value.trim());
        let artist = metric.map_or("", |metric| metric.text.trim());
        let (width, height) =
            size.unwrap_or_else(|| (self.media_width(chip, content, title, artist), 40.0));
        let zones = composed_media_zones(&chip.parts, content, width, height);
        // The chip keeps one order in every language, and so does the side its texts start on.
        let lead = if crate::direction::direction().is_rtl() {
            MarkAlign::Trailing
        } else {
            MarkAlign::Leading
        };
        if let Some((left, right)) = zones.cover {
            self.marks.push(ChipMark::Cover {
                cx: (left + right) * 0.5,
                size: right - left,
            });
        }
        if let Some((left, right)) = zones.artist {
            let ink = MarkInk::Secondary;
            self.text(artist, 11.0, false, lead, left, right, 0.0, ink);
        }
        if let Some((left, right)) = zones.title {
            let ink = MarkInk::Primary;
            self.text(title, 12.5, true, lead, left, right, 0.0, ink);
        }
        if let Some((left, right)) = zones.timeline {
            let share = metric.and_then(|metric| metric.share).map(ratio);
            let ink = MarkInk::Tone(MarkTone::Accent);
            self.bar(left, right, 0.0, 4.0, share, ink);
        }
        let glyphs = [
            (GLYPH_PREV, MarkInk::Secondary),
            (
                if playing { GLYPH_PAUSE } else { GLYPH_PLAY },
                MarkInk::Primary,
            ),
            (GLYPH_NEXT, MarkInk::Secondary),
        ];
        for (zone, (glyph, ink)) in composed_transport_zones(width, has_media)
            .into_iter()
            .zip(glyphs)
        {
            if let Some((left, right)) = zone {
                self.marks.push(ChipMark::Glyph {
                    glyph,
                    cx: (left + right) * 0.5,
                    size: 12.0,
                    ink,
                });
            }
        }
        width
    }

    /// Narrowest chip that shows every chosen part of the current item and all its buttons.
    fn media_width(
        &self,
        chip: &ComposedChip,
        content: MediaContent,
        title: &str,
        artist: &str,
    ) -> f32 {
        let shown = media_parts(&chip.parts, content);
        let title = self.time_width(title, 12.5).min(MEDIA_TEXT_MAX);
        let artist = self.text_width(artist, 11.0, false).min(MEDIA_TEXT_MAX);
        let texts_min = media_texts_min(&shown);
        let texts = match (
            shown.contains(&ChipPart::Value),
            shown.contains(&ChipPart::Text),
        ) {
            (true, true) => (title / (1.0 - ARTIST_SHARE))
                .max(artist / ARTIST_SHARE)
                .min(MEDIA_TEXTS_MAX),
            (true, false) => title,
            (false, true) => artist,
            (false, false) => 0.0,
        }
        .max(texts_min);
        let timeline = match (shown.contains(&ChipPart::Graph), texts > 0.0) {
            (true, true) => {
                (texts * TIMELINE_SHARE / (1.0 - TIMELINE_SHARE)).clamp(TIMELINE_MIN, TIMELINE_MAX)
            }
            (true, false) => TIMELINE_MAX,
            (false, _) => 0.0,
        };
        let cover = if shown.contains(&ChipPart::Icon) {
            cover_size(40.0)
        } else {
            0.0
        };
        let (buttons, narrowest) = if content.has_media {
            (3.0, TRANSPORT_THREE_MIN_WIDTH)
        } else {
            (1.0, TRANSPORT_ONE_MIN_WIDTH)
        };
        let transport = TRANSPORT_CONTENT_GAP
            + buttons * TRANSPORT_BUTTON
            + (buttons - 1.0) * TRANSPORT_GAP
            + TRANSPORT_RIGHT_PAD;
        (MEDIA_LEFT + cover + texts + timeline + media_gaps(&shown) + transport)
            .max(narrowest)
            .ceil()
    }

    pub(super) fn draw_composed(&mut self, chip: &ComposedChip, detail: Detail) {
        let metrics = &chip.metrics[..chip.metrics.len().min(MAX_COMPOSED_METRICS)];
        if detail == Detail::Tiny {
            self.draw_composed_tiny(chip, metrics);
            return;
        }

        let part_gap = if detail == Detail::Full {
            PART_GAP_FULL
        } else {
            PART_GAP_LEAN
        };
        let metric_gap = if detail == Detail::Full {
            METRIC_GAP_FULL
        } else {
            METRIC_GAP_LEAN
        };
        let value_size = if detail == Detail::Full { 12.5 } else { 12.0 };
        let graph_width = if detail == Detail::Full {
            GRAPH_WIDTH_FULL
        } else {
            GRAPH_WIDTH_LEAN
        };

        let mut drew_any = false;
        let parts = unique_parts(&chip.parts);

        if metrics.len() <= 1 {
            let metric = metrics.first();
            for &part in &parts {
                match part {
                    ChipPart::Icon => {
                        if let Some(icon) = chip.icon.as_ref() {
                            if drew_any {
                                self.x += part_gap;
                            }
                            self.composed_icon(icon);
                            drew_any = true;
                        }
                    }
                    ChipPart::Text | ChipPart::Value | ChipPart::Graph => {
                        if let Some(metric) = metric
                            && self.draw_metric_part(
                                metric,
                                part,
                                value_size,
                                graph_width,
                                drew_any.then_some(part_gap),
                            )
                        {
                            drew_any = true;
                        }
                    }
                }
            }
        } else {
            let show_icon = chip.icon.is_some() && parts.contains(&ChipPart::Icon);
            let icon_at_end = show_icon && parts.last() == Some(&ChipPart::Icon);

            if show_icon
                && !icon_at_end
                && let Some(icon) = chip.icon.as_ref()
            {
                self.composed_icon(icon);
                drew_any = true;
            }

            let mut metric_parts = [ChipPart::Value; 3];
            let mut metric_part_len = 0;
            for &part in &parts {
                if part != ChipPart::Icon && metric_part_len < metric_parts.len() {
                    metric_parts[metric_part_len] = part;
                    metric_part_len += 1;
                }
            }
            let metric_parts = &metric_parts[..metric_part_len];

            for metric in metrics {
                let mut drew_metric = false;
                for &part in metric_parts {
                    let gap = if drew_metric {
                        Some(part_gap)
                    } else if drew_any {
                        Some(metric_gap)
                    } else {
                        None
                    };
                    if self.draw_metric_part(metric, part, value_size, graph_width, gap) {
                        drew_metric = true;
                        drew_any = true;
                    }
                }
            }

            if show_icon
                && icon_at_end
                && let Some(icon) = chip.icon.as_ref()
            {
                if drew_any {
                    self.x += part_gap;
                }
                self.composed_icon(icon);
                drew_any = true;
            }
        }

        if !drew_any {
            self.draw_composed_fallback(chip, metrics, value_size);
        }

        if detail == Detail::Full {
            self.draw_composed_details(&chip.details, part_gap);
        }
    }

    fn draw_composed_tiny(&mut self, chip: &ComposedChip, metrics: &[ComposedMetric]) {
        let parts = unique_parts(&chip.parts);
        if parts.contains(&ChipPart::Value)
            && let Some(value) = first_non_empty_value(metrics)
        {
            self.tiny(value);
            return;
        }
        for &part in &parts {
            match part {
                ChipPart::Icon => {
                    if let Some(icon) = chip.icon.as_ref() {
                        self.composed_icon(icon);
                        return;
                    }
                }
                ChipPart::Text => {
                    if let Some(text) = first_non_empty_text(metrics) {
                        self.tiny(text);
                        return;
                    }
                }
                ChipPart::Value => {
                    if let Some(value) = first_non_empty_value(metrics) {
                        self.tiny(value);
                        return;
                    }
                }
                ChipPart::Graph => {
                    if let Some(metric) = metrics.iter().find(|m| m.has_graph()) {
                        let graph_width = self.available.map_or(GRAPH_WIDTH_TINY, |avail| {
                            (avail - self.x - self.reserve.max(7.0)).clamp(4.0, GRAPH_WIDTH_TINY)
                        });
                        self.draw_composed_graph(metric, graph_width);
                        return;
                    }
                }
            }
        }
        self.draw_composed_fallback(chip, metrics, 10.5);
    }

    fn draw_composed_fallback(
        &mut self,
        chip: &ComposedChip,
        metrics: &[ComposedMetric],
        value_size: f32,
    ) {
        if let Some(value) = first_non_empty_value(metrics) {
            self.main_value(value, value_size);
        } else if let Some(text) = first_non_empty_text(metrics) {
            self.caption(text);
        } else if let Some(icon) = chip.icon.as_ref() {
            self.composed_icon(icon);
        } else {
            self.main_value(FALLBACK_DASH, value_size);
        }
    }

    fn draw_metric_part(
        &mut self,
        metric: &ComposedMetric,
        part: ChipPart,
        value_size: f32,
        graph_width: f32,
        gap: Option<f32>,
    ) -> bool {
        match part {
            ChipPart::Icon => false,
            ChipPart::Text => {
                let text = metric.text.trim();
                if text.is_empty() {
                    return false;
                }
                if let Some(gap) = gap {
                    self.x += gap;
                }
                self.caption(text);
                true
            }
            ChipPart::Value => {
                let value = metric.value.trim();
                if value.is_empty() {
                    return false;
                }
                if let Some(gap) = gap {
                    self.x += gap;
                }
                self.main_value(value, value_size);
                true
            }
            ChipPart::Graph => {
                if !metric.has_graph() {
                    return false;
                }
                if let Some(gap) = gap {
                    self.x += gap;
                }
                self.draw_composed_graph(metric, graph_width);
                true
            }
        }
    }

    fn composed_icon(&mut self, icon: &WidgetIcon) {
        self.marks.push(ChipMark::Picture {
            icon: icon.clone(),
            cx: self.x + ICON_SIZE * 0.5,
            size: ICON_SIZE,
            ink: MarkInk::Tone(MarkTone::Accent),
        });
        self.x += ICON_SIZE;
    }

    fn draw_composed_graph(&mut self, metric: &ComposedMetric, width: f32) {
        let ink = MarkInk::Tone(MarkTone::Accent);
        if metric.trend.len() >= 2 {
            self.trend(&metric.trend, width, ink);
        } else if let Some(share) = metric.share {
            self.bar(self.x, self.x + width, 0.0, 4.0, Some(ratio(share)), ink);
            self.x += width;
        }
    }

    pub(super) fn draw_composed_capture(&mut self, chip: &ComposedChip, width: Option<f32>) -> f32 {
        let parts = unique_parts(&chip.parts);
        let icon_pos = parts.iter().position(|&p| p == ChipPart::Icon);
        let text_pos = parts.iter().position(|&p| p == ChipPart::Text);
        let show_icon = icon_pos.is_some();
        let show_text = text_pos.is_some();
        let icon_first = match (icon_pos, text_pos) {
            (Some(i), Some(t)) => i < t,
            _ => true,
        };

        let labels: [&str; 3] =
            std::array::from_fn(|i| chip.metrics.get(i).map_or("", |metric| metric.text.trim()));
        let group_widths: [f32; 3] = std::array::from_fn(|i| {
            let has_text = show_text && !labels[i].is_empty();
            let has_icon = show_icon || !has_text;
            let text_w = if has_text {
                self.text_width(labels[i], 11.0, true).min(CAPTURE_NAME_MAX)
            } else {
                0.0
            };
            match (has_icon, has_text) {
                (true, true) => ICON_SIZE + CAPTURE_GROUP_GAP + text_w,
                (false, true) => text_w,
                (_, false) => ICON_SIZE,
            }
        });

        let width = width.unwrap_or_else(|| {
            let widest = group_widths.into_iter().fold(0.0_f32, f32::max);
            ((widest + 14.0) * 3.0).ceil()
        });

        let accent = MarkInk::Tone(MarkTone::Accent);
        for (index, (left, right)) in capture_zones(Look::Original, width).into_iter().enumerate() {
            if index > 0 {
                self.marks.push(ChipMark::Divider {
                    x: left,
                    height: self.graphic * 0.5,
                });
            }
            let zone_w = (right - left).max(0.0);
            let label = labels[index];
            let has_text = show_text && !label.is_empty();
            let has_icon = show_icon || !has_text;
            let group_w = group_widths[index];

            if group_w > zone_w - 8.0 {
                if has_icon {
                    let size = ICON_SIZE.min(zone_w);
                    self.zone_glyph(CAPTURE_GLYPHS[index], (left, right), size, accent);
                } else {
                    let pad = 4.0_f32.min(zone_w * 0.25);
                    self.zone_text(label, (left + pad, right - pad), 11.0, MarkInk::Primary);
                }
                continue;
            }

            let start = (left + right - group_w) * 0.5;
            match (has_icon, has_text) {
                (true, true) => {
                    let text_w = group_w - ICON_SIZE - CAPTURE_GROUP_GAP;
                    if icon_first {
                        self.marks.push(ChipMark::Glyph {
                            glyph: CAPTURE_GLYPHS[index],
                            cx: start + ICON_SIZE * 0.5,
                            size: ICON_SIZE,
                            ink: accent,
                        });
                        let text_left = start + ICON_SIZE + CAPTURE_GROUP_GAP;
                        self.text(
                            label,
                            11.0,
                            true,
                            MarkAlign::Leading,
                            text_left,
                            text_left + text_w,
                            0.0,
                            MarkInk::Primary,
                        );
                    } else {
                        self.text(
                            label,
                            11.0,
                            true,
                            MarkAlign::Leading,
                            start,
                            start + text_w,
                            0.0,
                            MarkInk::Primary,
                        );
                        self.marks.push(ChipMark::Glyph {
                            glyph: CAPTURE_GLYPHS[index],
                            cx: start + text_w + CAPTURE_GROUP_GAP + ICON_SIZE * 0.5,
                            size: ICON_SIZE,
                            ink: accent,
                        });
                    }
                }
                (false, true) => {
                    self.text(
                        label,
                        11.0,
                        true,
                        MarkAlign::Center,
                        start,
                        start + group_w,
                        0.0,
                        MarkInk::Primary,
                    );
                }
                (_, false) => {
                    self.zone_glyph(CAPTURE_GLYPHS[index], (left, right), ICON_SIZE, accent);
                }
            }
        }
        width
    }

    fn draw_detail_columns<'a>(&mut self, columns: impl Iterator<Item = (&'a str, &'a str)>) {
        for (index, (label, value)) in columns.enumerate() {
            if index > 0 {
                self.x += DETAIL_GAP;
            }
            self.draw_detail_column(label, value);
        }
    }

    fn draw_composed_details(&mut self, details: &[(String, String)], gap: f32) {
        let mut columns = detail_columns(details).peekable();
        if columns.peek().is_none() {
            return;
        }
        self.x += gap;
        self.marks.push(ChipMark::Divider {
            x: self.x,
            height: self.graphic * 0.55,
        });
        self.x += 1.0 + gap;
        self.draw_detail_columns(columns);
    }

    pub(super) fn draw_tail(&mut self, tail: &ChipTail) {
        self.marks.push(ChipMark::Divider {
            x: self.x,
            height: self.graphic * 0.55,
        });
        self.x += 1.0;
        let mut columns = detail_columns(&tail.details).peekable();
        if columns.peek().is_some() {
            self.x += DETAIL_GAP;
            self.draw_detail_columns(columns);
        }
        if tail.actions.is_empty() {
            return;
        }
        self.x += TAIL_BUTTON_PAD + TAIL_BUTTON * tail.actions.len() as f32;
        self.trailing = TAIL_BUTTON_PAD;
        let width = self
            .available
            .unwrap_or_else(|| (self.x + self.trailing).ceil());
        for action in &tail.actions {
            if let Some(bounds) = tail.action_bounds(*action, width) {
                self.zone_glyph(action.glyph(), bounds, 13.0, MarkInk::Secondary);
            }
        }
    }

    fn draw_detail_column(&mut self, label: &str, value: &str) {
        if label.is_empty() {
            let width = self.time_width(value, 11.5).min(NAME_MAX);
            self.value_only(value, 11.5, width);
            return;
        }
        let label_width = self.text_width(label, 9.5, false);
        let value_width = self.time_width(value, 11.5);
        let width = label_width.max(value_width).min(NAME_MAX);
        let left = self.x;
        let right = left + width;
        self.text(
            label,
            9.5,
            false,
            MarkAlign::Leading,
            left,
            right,
            -6.5,
            MarkInk::Secondary,
        );
        self.text(
            value,
            11.5,
            true,
            MarkAlign::Leading,
            left,
            right,
            6.0,
            MarkInk::Primary,
        );
        self.x = right;
    }
}

fn detail_columns(details: &[(String, String)]) -> impl Iterator<Item = (&str, &str)> {
    details
        .iter()
        .filter_map(|(label, value)| {
            let label = label.trim();
            let value = value.trim();
            (!value.is_empty()).then_some((label, value))
        })
        .take(MAX_COMPOSED_DETAILS)
}

fn unique_parts(parts: &[ChipPart]) -> Vec<ChipPart> {
    let mut out = Vec::with_capacity(parts.len().min(4));
    for &part in parts {
        if !out.contains(&part) {
            out.push(part);
        }
    }
    out
}

fn first_non_empty_value(metrics: &[ComposedMetric]) -> Option<&str> {
    metrics
        .iter()
        .map(|metric| metric.value.trim())
        .find(|value| !value.is_empty())
}

fn first_non_empty_text(metrics: &[ComposedMetric]) -> Option<&str> {
    metrics
        .iter()
        .map(|metric| metric.text.trim())
        .find(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::tests::{measure, texts};
    use super::*;

    fn sample_metric(
        text: &str,
        value: &str,
        share: Option<u16>,
        trend: Vec<u16>,
    ) -> ComposedMetric {
        ComposedMetric {
            text: text.into(),
            value: value.into(),
            share,
            trend,
        }
    }

    fn composed(
        parts: Vec<ChipPart>,
        icon: Option<WidgetIcon>,
        metrics: Vec<ComposedMetric>,
        details: Vec<(String, String)>,
    ) -> ChipLookData {
        ChipLookData::Composed(ComposedChip {
            parts,
            icon,
            metrics,
            details,
            controls: ComposedControls::None,
        })
    }

    #[test]
    fn part_order_is_respected_left_to_right() {
        let data = composed(
            vec![
                ChipPart::Graph,
                ChipPart::Value,
                ChipPart::Icon,
                ChipPart::Text,
            ],
            Some(WidgetIcon::Glyph(0xE823)),
            vec![sample_metric("CPU", "42%", Some(420), Vec::new())],
            Vec::new(),
        );
        let chip = layout(&data, Look::Original, None, &measure);
        let bar_x = chip
            .marks
            .iter()
            .find_map(|m| matches!(m, ChipMark::Bar { .. }).then(|| m.span().0))
            .expect("bar mark");
        let val_x = chip
            .marks
            .iter()
            .find_map(|m| match m {
                ChipMark::Text { text, left, .. } if text == "42%" => Some(*left),
                _ => None,
            })
            .expect("value mark");
        let icon_x = chip
            .marks
            .iter()
            .find_map(|m| matches!(m, ChipMark::Picture { .. }).then(|| m.span().0))
            .expect("icon mark");
        let text_x = chip
            .marks
            .iter()
            .find_map(|m| match m {
                ChipMark::Text { text, left, .. } if text == "CPU" => Some(*left),
                _ => None,
            })
            .expect("text mark");
        assert!(bar_x < val_x && val_x < icon_x && icon_x < text_x);
    }

    #[test]
    fn hidden_parts_are_omitted() {
        let data = composed(
            vec![ChipPart::Value],
            Some(WidgetIcon::Glyph(0xE823)),
            vec![sample_metric("CPU", "42%", Some(420), Vec::new())],
            Vec::new(),
        );
        let chip = layout(&data, Look::Original, None, &measure);
        assert_eq!(texts(&chip), ["42%"]);
        assert!(!chip.marks.iter().any(|m| matches!(
            m,
            ChipMark::Picture { .. } | ChipMark::Bar { .. } | ChipMark::Trend { .. }
        )));
    }

    #[test]
    fn graph_is_omitted_without_share_or_trend() {
        let data = composed(
            vec![ChipPart::Value, ChipPart::Graph],
            None,
            vec![sample_metric("Time", "14:30", None, Vec::new())],
            Vec::new(),
        );
        let chip = layout(&data, Look::Original, None, &measure);
        assert_eq!(texts(&chip), ["14:30"]);
        assert!(
            !chip
                .marks
                .iter()
                .any(|m| matches!(m, ChipMark::Bar { .. } | ChipMark::Trend { .. }))
        );
    }

    #[test]
    fn trend_is_preferred_over_bar_when_two_or_more_points_exist() {
        let data = composed(
            vec![ChipPart::Value, ChipPart::Graph],
            None,
            vec![sample_metric("GPU", "50%", Some(500), vec![200, 500, 800])],
            Vec::new(),
        );
        let chip = layout(&data, Look::Original, None, &measure);
        assert!(
            chip.marks
                .iter()
                .any(|m| matches!(m, ChipMark::Trend { .. }))
        );
        assert!(!chip.marks.iter().any(|m| matches!(m, ChipMark::Bar { .. })));
    }

    #[test]
    fn never_empty_fallback_uses_value_then_text_then_icon() {
        let with_value = composed(
            vec![ChipPart::Graph],
            Some(WidgetIcon::Glyph(0xE823)),
            vec![sample_metric("Clock", "14:30", None, Vec::new())],
            Vec::new(),
        );
        assert_eq!(
            texts(&layout(&with_value, Look::Original, None, &measure)),
            ["14:30"]
        );

        let with_text_only = composed(
            vec![ChipPart::Graph],
            Some(WidgetIcon::Glyph(0xE823)),
            vec![sample_metric("Clock", "", None, Vec::new())],
            Vec::new(),
        );
        assert_eq!(
            texts(&layout(&with_text_only, Look::Original, None, &measure)),
            ["Clock"]
        );

        let with_icon_only = composed(
            vec![ChipPart::Graph],
            Some(WidgetIcon::Glyph(0xE823)),
            vec![sample_metric("", "", None, Vec::new())],
            Vec::new(),
        );
        let chip = layout(&with_icon_only, Look::Original, None, &measure);
        assert!(
            chip.marks
                .iter()
                .any(|m| matches!(m, ChipMark::Picture { .. }))
        );
    }

    #[test]
    fn details_only_appear_when_present_and_expand_width() {
        let collapsed = composed(
            vec![ChipPart::Icon, ChipPart::Value],
            Some(WidgetIcon::Glyph(0xE823)),
            vec![sample_metric("Clock", "14:30", None, Vec::new())],
            Vec::new(),
        );
        let expanded = composed(
            vec![ChipPart::Icon, ChipPart::Value],
            Some(WidgetIcon::Glyph(0xE823)),
            vec![sample_metric("Clock", "14:30", None, Vec::new())],
            vec![
                ("Date".into(), "Dec 24".into()),
                ("Day".into(), "Thursday".into()),
            ],
        );
        let collapsed_layout = layout(&collapsed, Look::Original, None, &measure);
        let expanded_layout = layout(&expanded, Look::Original, None, &measure);
        assert!(
            !collapsed_layout
                .marks
                .iter()
                .any(|m| matches!(m, ChipMark::Divider { .. }))
        );
        assert!(
            expanded_layout
                .marks
                .iter()
                .any(|m| matches!(m, ChipMark::Divider { .. }))
        );
        assert!(expanded_layout.width > collapsed_layout.width);
    }

    #[test]
    fn squeezed_chip_stays_within_available_width() {
        let data = composed(
            vec![
                ChipPart::Icon,
                ChipPart::Text,
                ChipPart::Value,
                ChipPart::Graph,
            ],
            Some(WidgetIcon::Glyph(0xE9D9)),
            vec![
                sample_metric("CPU", "42%", Some(420), Vec::new()),
                sample_metric("RAM", "68%", Some(680), Vec::new()),
            ],
            vec![("GPU".into(), "18%".into()), ("Temp".into(), "54°C".into())],
        );
        let natural = layout(&data, Look::Original, None, &measure);
        for target in [natural.width * 0.85, natural.width * 0.55, 64.0] {
            let fitted = layout(&data, Look::Original, Some((target, 40.0)), &measure);
            assert_eq!(fitted.width, target);
            assert_ne!(fitted.marks, Vec::<ChipMark>::new());
            for mark in &fitted.marks {
                let (left, right) = mark.span();
                assert!(
                    left >= 0.0 && right <= target + 0.5,
                    "mark {mark:?} exceeds {target}: ({left}, {right})"
                );
            }
        }
    }

    #[test]
    fn multi_metric_places_icon_once_at_start_or_end() {
        let metrics = vec![
            sample_metric("CPU", "42%", Some(420), Vec::new()),
            sample_metric("RAM", "68%", Some(680), Vec::new()),
        ];
        let trailing_icon = composed(
            vec![ChipPart::Text, ChipPart::Value, ChipPart::Icon],
            Some(WidgetIcon::Glyph(0xE9D9)),
            metrics.clone(),
            Vec::new(),
        );
        let chip = layout(&trailing_icon, Look::Original, None, &measure);
        let icon_positions: Vec<f32> = chip
            .marks
            .iter()
            .filter(|m| matches!(m, ChipMark::Picture { .. }))
            .map(|m| m.span().0)
            .collect();
        assert_eq!(icon_positions.len(), 1);
        let last_text_right = chip
            .marks
            .iter()
            .filter(|m| matches!(m, ChipMark::Text { .. }))
            .map(|m| m.span().1)
            .fold(0.0_f32, f32::max);
        assert!(icon_positions[0] >= last_text_right);

        let middle_icon = composed(
            vec![ChipPart::Text, ChipPart::Icon, ChipPart::Value],
            Some(WidgetIcon::Glyph(0xE9D9)),
            metrics,
            Vec::new(),
        );
        let chip = layout(&middle_icon, Look::Original, None, &measure);
        let icon_x = chip
            .marks
            .iter()
            .find_map(|m| matches!(m, ChipMark::Picture { .. }).then(|| m.span().0))
            .expect("icon mark");
        let first_text_x = chip
            .marks
            .iter()
            .filter(|m| matches!(m, ChipMark::Text { .. }))
            .map(|m| m.span().0)
            .fold(f32::INFINITY, f32::min);
        assert!(icon_x < first_text_x);
    }

    fn with_controls(
        parts: &[ChipPart],
        metrics: Vec<ComposedMetric>,
        controls: ComposedControls,
    ) -> ChipLookData {
        ChipLookData::Composed(ComposedChip {
            parts: parts.to_vec(),
            icon: Some(WidgetIcon::Glyph(0xE768)),
            metrics,
            details: Vec::new(),
            controls,
        })
    }

    fn capture_metrics() -> Vec<ComposedMetric> {
        ["Region", "Window", "Full screen"]
            .into_iter()
            .map(|name| sample_metric(name, "", None, Vec::new()))
            .collect()
    }

    /// Horizontal extent as painted: icons follow the layout scale.
    fn painted_span(chip: &ChipLayout, mark: &ChipMark) -> (f32, f32) {
        match *mark {
            ChipMark::Glyph { cx, size, .. } | ChipMark::Picture { cx, size, .. } => {
                let half = size * chip.scale * 0.5;
                (cx - half, cx + half)
            }
            _ => mark.span(),
        }
    }

    const ORDERS: [&[ChipPart]; 5] = [
        &[
            ChipPart::Icon,
            ChipPart::Text,
            ChipPart::Value,
            ChipPart::Graph,
        ],
        &[
            ChipPart::Graph,
            ChipPart::Value,
            ChipPart::Text,
            ChipPart::Icon,
        ],
        &[ChipPart::Value],
        &[ChipPart::Icon],
        &[ChipPart::Graph],
    ];

    #[test]
    fn transport_zones_follow_the_width_and_never_overlap() {
        assert_eq!(composed_transport_zones(55.0, true), [None; 3]);
        assert_eq!(composed_transport_zones(f32::NAN, true), [None; 3]);
        for (width, has_media, count) in [
            (56.0, true, 1),
            (113.0, true, 1),
            (114.0, true, 3),
            (300.0, true, 3),
            (300.0, false, 1),
        ] {
            let zones = composed_transport_zones(width, has_media);
            assert_eq!(zones.iter().flatten().count(), count, "{width} {has_media}");
            assert!(zones[1].is_some());
            let mut previous = 0.0;
            for &(left, right) in zones.iter().flatten() {
                assert!(left >= previous && right > left && right <= width - 7.0);
                previous = right;
            }
        }
    }

    #[test]
    fn transport_hits_are_the_painted_zones() {
        let zones = composed_transport_zones(200.0, true);
        for (index, zone) in zones.into_iter().enumerate() {
            let (left, right) = zone.expect("zone");
            let index = u8::try_from(index).expect("index");
            assert_eq!(composed_transport_at(200.0, true, left), Some(index));
            assert_eq!(composed_transport_at(200.0, true, right - 0.1), Some(index));
            // The gap after a button belongs to none of them.
            assert_eq!(composed_transport_at(200.0, true, right + 0.5), None);
            let data = with_controls(
                ORDERS[0],
                vec![sample_metric("Artist", "Title", None, Vec::new())],
                ComposedControls::Transport {
                    has_media: true,
                    playing: true,
                },
            );
            assert_eq!(
                control_bounds(&data, Look::Original, 200.0, index),
                Some((left, right))
            );
        }
        assert_eq!(composed_transport_at(200.0, true, 10.0), None);
        assert_eq!(composed_transport_at(200.0, true, f32::NAN), None);
    }

    #[test]
    fn controls_keep_their_place_and_nothing_overflows_at_any_width() {
        let long = "A very long title that never fits on a crowded dock";
        let controls = [
            (ComposedControls::None, 0),
            (ComposedControls::Switch { off: false }, 0),
            (ComposedControls::Switch { off: true }, 2),
            (
                ComposedControls::Transport {
                    has_media: true,
                    playing: false,
                },
                3,
            ),
            (
                ComposedControls::Transport {
                    has_media: false,
                    playing: false,
                },
                1,
            ),
        ];
        for (controls, most) in controls {
            for parts in ORDERS {
                let data = with_controls(
                    parts,
                    vec![sample_metric(long, long, Some(400), Vec::new())],
                    controls,
                );
                for width in (24_u16..=400).step_by(4).map(f32::from) {
                    let chip = layout(&data, Look::Original, Some((width, 40.0)), &measure);
                    assert_eq!(chip.width, width);
                    let (first, count) = match controls {
                        ComposedControls::Transport { has_media, .. } => {
                            let zones = composed_transport_zones(width, has_media);
                            let first = zones.iter().flatten().next().map(|zone| zone.0);
                            (first, zones.iter().flatten().count())
                        }
                        ComposedControls::Switch { off: true } => {
                            let switch = awake_switch_bounds(width, 40.0).map(|bounds| bounds.0);
                            (switch, if switch.is_some() { 2 } else { 0 })
                        }
                        _ => (None, 0),
                    };
                    assert!(count <= most);
                    let content = chip.marks.len() - count;
                    for (index, mark) in chip.marks.iter().enumerate() {
                        let (left, right) = painted_span(&chip, mark);
                        assert!(
                            left >= -0.5 && right <= width + 0.5,
                            "{controls:?} {parts:?} {width}: {mark:?}"
                        );
                        if let Some(first) = first.filter(|_| index < content) {
                            assert!(
                                right <= first + 0.5,
                                "{controls:?} {parts:?} {width}: {mark:?} under a button"
                            );
                        }
                    }
                }
            }
        }
    }

    const fn media_content(has_media: bool, has_artist: bool, has_timeline: bool) -> MediaContent {
        MediaContent {
            has_media,
            has_artist,
            has_timeline,
        }
    }

    const MEDIA_CONTENTS: [MediaContent; 5] = [
        media_content(true, true, true),
        media_content(true, true, false),
        media_content(true, false, true),
        media_content(true, false, false),
        media_content(false, false, false),
    ];

    fn media_orders() -> Vec<Vec<ChipPart>> {
        let mut orders: Vec<Vec<ChipPart>> = Vec::new();
        for a in ChipPart::ALL {
            orders.push(vec![a]);
            for b in ChipPart::ALL.into_iter().filter(|b| *b != a) {
                orders.push(vec![a, b]);
                for c in ChipPart::ALL.into_iter().filter(|c| ![a, b].contains(c)) {
                    orders.push(vec![a, b, c]);
                    let last = ChipPart::ALL.into_iter().filter(|d| ![a, b, c].contains(d));
                    orders.extend(last.map(|d| vec![a, b, c, d]));
                }
            }
        }
        orders
    }

    fn placed(zones: &ComposedMediaZones) -> Vec<(ChipPart, (f32, f32))> {
        let mut placed: Vec<_> = [
            (ChipPart::Icon, zones.cover),
            (ChipPart::Text, zones.artist),
            (ChipPart::Value, zones.title),
            (ChipPart::Graph, zones.timeline),
        ]
        .into_iter()
        .filter_map(|(part, zone)| Some((part, zone?)))
        .collect();
        placed.sort_by(|a, b| a.1.0.total_cmp(&b.1.0));
        placed
    }

    #[test]
    fn media_parts_keep_their_order_and_never_touch_each_other_or_a_button() {
        for order in media_orders() {
            for content in MEDIA_CONTENTS {
                for step in 0_u16..=95 {
                    let width = 24.0 + f32::from(step) * 4.1;
                    let zones = composed_media_zones(&order, content, width, 40.0);
                    let placed = placed(&zones);
                    let context = format!("{order:?} {content:?} {width}: {placed:?}");
                    assert!(!placed.is_empty(), "{context}");
                    let positions: Vec<_> = placed
                        .iter()
                        .filter_map(|(part, _)| order.iter().position(|known| known == part))
                        .collect();
                    assert!(positions.is_sorted(), "{context}");
                    let mut previous = 0.0;
                    for (_, (left, right)) in &placed {
                        assert!(*left >= previous && right >= left, "{context}");
                        previous = *right + 6.9;
                    }
                    let end = composed_transport_zones(width, content.has_media)
                        .into_iter()
                        .flatten()
                        .next()
                        .map_or(width, |zone| zone.0);
                    let last = placed.last().map_or(0.0, |(_, zone)| zone.1);
                    assert!(last <= end - 5.9, "{context}");
                    // One spot never belongs to two controls.
                    for x in (0..500_u16).map(f32::from).take_while(|x| *x < width) {
                        let hits = usize::from(zones.on_cover(x))
                            + usize::from(zones.timeline_at(x, 20.0, 40.0).is_some())
                            + usize::from(
                                composed_transport_at(width, content.has_media, x).is_some(),
                            );
                        assert!(hits <= 1, "{context} at {x}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_media_chip_shows_every_chosen_part_at_its_own_width() {
        for order in media_orders() {
            for (artist, title, share) in [
                ("M83", "Midnight City", Some(250)),
                ("A", "B", Some(0)),
                ("", "A title that is far too long for any chip", Some(900)),
                ("Radio", "Live", None),
            ] {
                let data = with_controls(
                    &order,
                    vec![sample_metric(artist, title, share, Vec::new())],
                    ComposedControls::Transport {
                        has_media: true,
                        playing: true,
                    },
                );
                let content = MediaContent {
                    has_media: true,
                    has_artist: !artist.is_empty(),
                    has_timeline: share.is_some(),
                };
                let natural = layout(&data, Look::Original, None, &measure);
                assert!(!natural.mirrored);
                let zones = composed_media_zones(&order, content, natural.width, 40.0);
                let shown: Vec<_> = placed(&zones).into_iter().map(|(part, _)| part).collect();
                assert_eq!(shown, media_parts(&order, content), "{order:?}");
                // A short title is not trimmed at that width.
                if title.len() < 20
                    && let Some((left, right)) = zones.title
                {
                    assert!(right - left >= measure(title, 12.5, true), "{order:?}");
                }
            }
        }
    }

    #[test]
    fn a_narrow_media_chip_keeps_cover_and_timeline_longest() {
        let shown = |width: f32| {
            let zones = composed_media_zones(&ChipPart::ALL, MEDIA_CONTENTS[0], width, 40.0);
            placed(&zones)
                .into_iter()
                .map(|(part, _)| part)
                .collect::<Vec<_>>()
        };
        let (cover, title, line) = (ChipPart::Icon, ChipPart::Value, ChipPart::Graph);
        assert_eq!(shown(320.0).len(), 4);
        let three = shown(210.0);
        assert!(three.len() == 3 && !three.contains(&ChipPart::Text));
        assert!(three.contains(&line));
        assert_eq!(shown(160.0), [cover, title]);
        assert_eq!(shown(120.0), [cover]);
    }

    #[test]
    fn media_marks_are_painted_in_their_zones_at_any_width_and_height() {
        type Wanted = fn(&ChipMark) -> bool;
        let (cover, line): (Wanted, Wanted) = (
            |mark| matches!(mark, ChipMark::Cover { .. }),
            |mark| matches!(mark, ChipMark::Bar { .. }),
        );
        for parts in ORDERS {
            let data = with_controls(
                parts,
                vec![sample_metric("Artist", "Title", Some(500), Vec::new())],
                ComposedControls::Transport {
                    has_media: true,
                    playing: false,
                },
            );
            for (width, height) in [(118.4, 40.0), (205.68, 40.0), (244.3, 28.0), (301.9, 52.0)] {
                let chip = layout(&data, Look::Original, Some((width, height)), &measure);
                let zones = composed_media_zones(parts, MEDIA_CONTENTS[0], width, height);
                let span = |wanted: Wanted| {
                    chip.marks
                        .iter()
                        .find(|mark| wanted(mark))
                        .map(ChipMark::span)
                };
                let close =
                    |painted: Option<(f32, f32)>, zone: Option<(f32, f32)>| match (painted, zone) {
                        (Some(a), Some(b)) => (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01,
                        (None, None) => true,
                        _ => false,
                    };
                assert!(close(span(cover), zones.cover), "{parts:?} {width}");
                assert!(close(span(line), zones.timeline), "{parts:?} {width}");
                assert!(zones.cover.is_none_or(|(l, r)| r - l <= height));
                let buttons: Vec<f32> = chip
                    .marks
                    .iter()
                    .filter_map(|mark| match mark {
                        ChipMark::Glyph { cx, .. } => Some(*cx),
                        _ => None,
                    })
                    .collect();
                assert_eq!(buttons.len(), 3);
                for (index, cx) in buttons.into_iter().enumerate() {
                    let hit = composed_transport_at(width, true, cx).map(usize::from);
                    assert_eq!(hit, Some(index), "{parts:?} {width}");
                }
            }
        }
    }

    #[test]
    fn a_press_beside_the_timeline_does_not_seek() {
        let zones = composed_media_zones(&ChipPart::ALL, MEDIA_CONTENTS[0], 320.0, 40.0);
        let (left, right) = zones.timeline.expect("timeline");
        let middle = (left + right) * 0.5;
        assert_eq!(zones.timeline_at(middle, 20.0, 40.0), Some((left, right)));
        assert_eq!(zones.timeline_at(middle, 11.0, 40.0), Some((left, right)));
        assert_eq!(zones.timeline_at(middle, 10.0, 40.0), None);
        assert_eq!(zones.timeline_at(middle, 30.0, 40.0), None);
        assert_eq!(zones.timeline_at(left - 4.0, 20.0, 40.0), None);
        assert_eq!(zones.timeline_at(f32::NAN, 20.0, 40.0), None);
        assert!(!zones.on_cover(f32::NAN));
        assert_eq!(
            composed_media_zones(&ChipPart::ALL, MEDIA_CONTENTS[0], f32::NAN, 40.0),
            ComposedMediaZones::default()
        );
    }

    #[test]
    fn natural_width_keeps_every_button() {
        for has_media in [true, false] {
            let data = with_controls(
                &[ChipPart::Icon],
                vec![sample_metric("", "", None, Vec::new())],
                ComposedControls::Transport {
                    has_media,
                    playing: true,
                },
            );
            let natural = layout(&data, Look::Original, None, &measure);
            assert_eq!(
                composed_transport_zones(natural.width, has_media)
                    .iter()
                    .flatten()
                    .count(),
                if has_media { 3 } else { 1 }
            );
            assert!(!natural.mirrored);
        }
        let switch = with_controls(
            &[ChipPart::Icon],
            vec![sample_metric("", "", None, Vec::new())],
            ComposedControls::Switch { off: true },
        );
        let natural = layout(&switch, Look::Original, None, &measure);
        assert!(awake_switch_bounds(natural.width, 40.0).is_some());
    }

    #[test]
    fn capture_buttons_share_the_chip_in_thirds() {
        for parts in ORDERS {
            let data = with_controls(parts, capture_metrics(), ComposedControls::Capture);
            let natural = layout(&data, Look::Original, None, &measure).width;
            for width in [36.0, 72.0, 120.0, natural, natural + 60.0] {
                let chip = layout(&data, Look::Original, Some((width, 40.0)), &measure);
                assert!(!chip.mirrored);
                for mark in &chip.marks {
                    let (left, right) = painted_span(&chip, mark);
                    assert!(left >= -0.5 && right <= width + 0.5, "{parts:?} {mark:?}");
                }
                let glyphs: Vec<f32> = chip
                    .marks
                    .iter()
                    .filter_map(|mark| match mark {
                        ChipMark::Glyph { cx, .. } => Some(*cx),
                        _ => None,
                    })
                    .collect();
                // A layout without a part these buttons have still shows their icons.
                if !parts.contains(&ChipPart::Text) {
                    assert_eq!(glyphs.len(), 3, "{parts:?} {width}");
                }
                for (index, cx) in glyphs.into_iter().enumerate() {
                    assert_eq!(usize::from(capture_zone(Look::Original, cx, width)), index);
                }
            }
        }
    }

    #[test]
    fn capture_names_can_stand_alone_or_after_the_icon() {
        let names = with_controls(
            &[ChipPart::Text],
            capture_metrics(),
            ComposedControls::Capture,
        );
        let chip = layout(&names, Look::Original, None, &measure);
        assert_eq!(texts(&chip), ["Region", "Window", "Full screen"]);
        assert!(
            !chip
                .marks
                .iter()
                .any(|m| matches!(m, ChipMark::Glyph { .. }))
        );

        let text_first = with_controls(
            &[ChipPart::Text, ChipPart::Icon],
            capture_metrics(),
            ComposedControls::Capture,
        );
        let chip = layout(&text_first, Look::Original, None, &measure);
        let first_text = chip
            .marks
            .iter()
            .position(|m| matches!(m, ChipMark::Text { .. }));
        let first_glyph = chip
            .marks
            .iter()
            .position(|m| matches!(m, ChipMark::Glyph { .. }));
        assert!(first_text < first_glyph);
    }

    #[test]
    fn extended_chip_is_its_unchanged_body_plus_the_detail_columns() {
        use crate::chip_spec::WidgetChipSpec;

        let body = WidgetChipSpec::Styled {
            base: Box::new(WidgetChipSpec::Timed {
                is_focus: false,
                running: true,
                text: "04:10".into(),
            }),
            look: Look::Original,
            data: composed(
                vec![ChipPart::Value],
                None,
                vec![sample_metric("", "04:10", None, Vec::new())],
                Vec::new(),
            ),
        };
        let extend = |details: Vec<(String, String)>| WidgetChipSpec::Styled {
            base: Box::new(body.clone()),
            look: Look::Original,
            data: ChipLookData::Extended(ChipTail {
                details,
                actions: Vec::new(),
            }),
        };
        let state = extend(vec![("State".into(), "Running".into())]);
        let laps = extend(vec![(String::new(), "3 laps".into())]);
        let empty = extend(vec![("State".into(), " ".into())]);

        assert!(matches!(state.unstyled(), WidgetChipSpec::Timed { .. }));
        assert_eq!(format!("{:?}", state.body()), format!("{body:?}"));
        assert_eq!(format!("{:?}", body.body()), format!("{body:?}"));

        let key = |spec: &WidgetChipSpec| {
            let mut key = String::new();
            spec.write_cache_key(&mut key);
            key
        };
        assert!(key(&state).starts_with(&key(&body)));
        assert_ne!(key(&state), key(&laps));

        let measured = |text: &str, size: f32, bold: bool, _: bool| Some(measure(text, size, bold));
        let own = body.count_chip_width_with(measured).expect("body width");
        let tail = state.extension_width_with(&measured);
        assert!(tail > 0.0);
        assert_eq!(state.count_chip_width_with(measured), Some(own + tail));
        assert_eq!(body.extension_width_with(&measured), 0.0);
        assert_eq!(empty.extension_width_with(&measured), 0.0);

        let WidgetChipSpec::Styled { data, .. } = &state else {
            panic!("styled");
        };
        let columns = layout(data, Look::Original, Some((tail, 40.0)), &measure);
        assert_eq!(texts(&columns), ["State", "Running"]);
        assert!(!columns.mirrored);
        for mark in &columns.marks {
            let (left, right) = mark.span();
            assert!(left >= 0.0 && right <= tail, "{mark:?}");
        }
    }

    #[test]
    fn tail_buttons_are_drawn_where_they_are_clicked() {
        use TailAction::{CopyScreenshot, Expand, OpenScreenshotFolder};
        let details = vec![(String::new(), "Screenshot_20261224.png".to_owned())];
        for (details, actions) in [
            (Vec::new(), vec![Expand]),
            (Vec::new(), vec![OpenScreenshotFolder]),
            (details, vec![CopyScreenshot, OpenScreenshotFolder]),
        ] {
            let tail = ChipTail { details, actions };
            let data = ChipLookData::Extended(tail.clone());
            let width = layout(&data, Look::Original, None, &measure).width;
            let drawn = layout(&data, Look::Original, Some((width, 40.0)), &measure);
            let texts_end = drawn
                .marks
                .iter()
                .filter(|mark| matches!(mark, ChipMark::Text { .. }))
                .map(|mark| mark.span().1)
                .fold(1.0, f32::max);
            let glyphs: Vec<(char, f32)> = drawn
                .marks
                .iter()
                .filter_map(|mark| match mark {
                    ChipMark::Glyph { glyph, cx, .. } => Some((*glyph, *cx)),
                    _ => None,
                })
                .collect();
            assert_eq!(glyphs.len(), tail.actions.len());
            for (action, (glyph, cx)) in tail.actions.iter().zip(glyphs) {
                assert_eq!(glyph, action.glyph());
                assert_eq!(tail.action_at(cx, width), Some(*action));
                let bounds = control_bounds(&data, Look::Original, width, action.zone());
                let (left, right) = bounds.expect("a drawn button has bounds");
                assert!(left >= texts_end && right <= width, "{action:?}");
                assert_eq!(TailAction::from_zone(action.zone()), Some(*action));
            }
            // The details and the divider are not buttons, and neither is the chip itself.
            assert_eq!(tail.action_at(0.0, width), None);
            assert!((0..6).all(|zone| TailAction::from_zone(zone).is_none()));
        }
        let folder = ChipTail {
            details: Vec::new(),
            actions: vec![OpenScreenshotFolder],
        };
        assert_eq!(folder.action_bounds(CopyScreenshot, 40.0), None);
        assert!(ChipTail::default().is_empty() && !folder.is_empty());
    }

    /// An arranged chip whose value reads `value`, with a level and an inline switch.
    fn state(value: &str, share: Option<u16>, controls: ComposedControls) -> ChipLookData {
        let ChipLookData::Composed(chip) = composed(
            vec![
                ChipPart::Value,
                ChipPart::Icon,
                ChipPart::Text,
                ChipPart::Graph,
            ],
            Some(WidgetIcon::Glyph(0xE7F4)),
            vec![sample_metric("Mode", value, share, Vec::new())],
            Vec::new(),
        ) else {
            panic!("composed");
        };
        ChipLookData::Composed(ComposedChip { controls, ..chip })
    }

    #[test]
    fn a_tween_starts_and_ends_with_the_resting_chips() {
        let none = ComposedControls::None;
        let switch = |off| ComposedControls::Switch { off };
        for (from, to) in [
            (
                state("Saver", Some(140), none),
                state("Best performance", Some(140), none),
            ),
            (
                state("Saver", None, none),
                state("Balanced", Some(500), none),
            ),
            (
                state("Awake", None, switch(true)),
                state("2h", None, switch(false)),
            ),
            (
                state("2h", None, switch(false)),
                state("Awake", None, switch(true)),
            ),
        ] {
            let natural = |data| layout(data, Look::Original, None, &measure).width;
            for crowding in [1.0, 0.9] {
                for (progress, end) in [(0.0, &from), (1.0, &to)] {
                    let size = (natural(end) * crowding, 40.0);
                    let tween = composed_tween(&from, &to, progress, size, &measure)
                        .expect("room for the full design");
                    let gone = if progress == 0.0 {
                        tween.leaving
                    } else {
                        tween.entering
                    };
                    let rest = layout(end, Look::Original, Some(size), &measure);
                    assert!((tween.steady.scale - rest.scale).abs() < 0.001);
                    assert_eq!(tween.steady.mirrored, rest.mirrored);
                    let shown: Vec<_> = tween.steady.marks.iter().chain(&gone.marks).collect();
                    assert_eq!(shown.len(), rest.marks.len());
                    for mark in &rest.marks {
                        let (left, right) = mark.span();
                        assert!(
                            shown.iter().any(|other| {
                                std::mem::discriminant(*other) == std::mem::discriminant(mark)
                                    && (other.span().0 - left).abs() < 0.01
                                    && (other.span().1 - right).abs() < 0.01
                            }),
                            "{mark:?} is not where it rests at {progress}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_tween_moves_what_stays_and_replaces_only_the_text_that_changes() {
        let from = state("Saver", Some(140), ComposedControls::None);
        let to = state("Best performance", Some(140), ComposedControls::None);
        let natural = |data| layout(data, Look::Original, None, &measure);
        let (old, new) = (natural(&from), natural(&to));
        let width = (old.width + new.width) * 0.5;
        let tween = composed_tween(&from, &to, 0.5, (width, 40.0), &measure).expect("tween");

        assert_eq!(texts(&tween.leaving), ["Saver"]);
        assert_eq!(texts(&tween.entering), ["Best performance"]);
        assert_eq!(texts(&tween.steady), ["Mode"]);
        let icon = |marks: &[ChipMark]| {
            marks
                .iter()
                .find(|mark| matches!(mark, ChipMark::Picture { .. }))
                .map(|mark| mark.span().0)
                .expect("icon")
        };
        let halfway = (icon(&old.marks) + icon(&new.marks)) * 0.5;
        assert!((icon(&tween.steady.marks) - halfway).abs() < 0.6);
        assert_eq!(tween.steady.marks.len(), 3);

        // The shorter design of a crowded chip changes at once.
        assert_eq!(
            composed_tween(&from, &to, 0.5, (width * 0.7, 40.0), &measure),
            None
        );
    }

    #[test]
    fn the_switch_of_a_tween_stays_at_the_edge_of_the_chip() {
        let from = state("Awake", None, ComposedControls::Switch { off: true });
        let to = state("2h", None, ComposedControls::Switch { off: false });
        let natural = |data| layout(data, Look::Original, None, &measure).width;
        let width = (natural(&from) + natural(&to)) * 0.5;
        let tween = composed_tween(&from, &to, 0.5, (width, 40.0), &measure).expect("tween");

        let (left, _, right, _) = awake_switch_bounds(width, 40.0).expect("switch");
        assert!(tween.leaving.marks.iter().any(|mark| {
            matches!(mark, ChipMark::Bar { ratio: None, .. }) && mark.span() == (left, right)
        }));
        assert!(
            tween
                .entering
                .marks
                .iter()
                .all(|mark| !matches!(mark, ChipMark::Bar { ratio: None, .. }))
        );
    }
}
