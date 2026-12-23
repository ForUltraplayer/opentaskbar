//! Measured building blocks of the island cards, shared by the island and the Dock's card
//! popup. One vertical stack is the only height source of a measured card, so the window,
//! the drawn blocks and the hit targets cannot disagree.

use crate::dock::dynamic_island::{DipRect, IslandDetailLayout};
use crate::widgets::island_system::SystemCard;
use crate::widgets::{IslandDetailSpec, IslandEmptyState};
use opentaskbar_core::dynamic_island::geometry as island_geo;

/// Space below the last block of a measured card.
pub(crate) const PAD_BOTTOM: f32 = 18.0;
pub(crate) const MIN_CARD_H: f32 = 132.0;
/// First row of a card, right below the control bar.
pub(crate) const CARD_TOP: f32 = 34.0;
/// Left and right content inset.
pub(crate) const CARD_PAD_X: f32 = 24.0;
/// Left and right content inset of compact empty/paused/setup cards.
pub(crate) const EMPTY_CARD_PAD_X: f32 = 18.0;
pub(crate) const EMPTY_CARD_MIN_W: f32 = 240.0;
pub(crate) const EMPTY_CARD_MAX_W: f32 = 276.0;
pub(crate) const ACTION_H: f32 = 30.0;
pub(crate) const CHIP_H: f32 = 28.0;
const ACTION_MIN_W: f32 = 74.0;
pub(crate) const ACTION_MAX_SINGLE_W: f32 = 168.0;
const BLOCK_GAP: f32 = 8.0;

/// Point sizes of the empty state, shared by its layout and painter.
pub(crate) const EMPTY_MESSAGE_PT: f32 = 14.0;
pub(crate) const EMPTY_CAPTION_PT: f32 = 12.0;

/// Tallest quote card; longer lists scroll inside it.
const QUOTE_MAX_H: f32 = 344.0;
pub(crate) const CRYPTO_ROW_H: f32 = 44.0;
pub(crate) const CURRENCY_ROW_H: f32 = 40.0;

/// Card blocks stacked from the top; `y` is the bottom of the last block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CardStack {
    pub(crate) l: f32,
    pub(crate) r: f32,
    pub(crate) y: f32,
}

impl CardStack {
    pub(crate) fn new(width: f32) -> Self {
        Self::with_pad_x(width, CARD_PAD_X)
    }

    pub(crate) fn with_pad_x(width: f32, pad_x: f32) -> Self {
        let width = if width.is_finite() {
            width.max(160.0)
        } else {
            crate::dock::dynamic_island::FIXED_WIDTH_DIPS
        };
        Self {
            l: pad_x,
            r: width - pad_x,
            y: CARD_TOP,
        }
    }

    pub(crate) fn row(&mut self, height: f32) -> DipRect {
        let rect = (self.l, self.y, self.r, self.y + height);
        self.y += height;
        rect
    }

    pub(crate) fn gap(&mut self, gap: f32) -> &mut Self {
        self.y += gap;
        self
    }

    pub(crate) fn height(&self) -> f32 {
        (self.y + PAD_BOTTOM).max(MIN_CARD_H)
    }
}

/// Window height for a stacked card whose window also reserves `bottom_inset` (page dots).
pub(crate) fn fit_bottom_inset(height: f32, bottom_inset: f32) -> f32 {
    height + (bottom_inset - PAD_BOTTOM).max(0.0)
}

/// Window height of a System & Controls card. Countdown and Day fill their card to the
/// bottom, so they also make room for the page dots.
pub(crate) fn system_card_height(card: &SystemCard, bottom_inset: f32) -> f32 {
    let height = crate::dock::dynamic_island::MEDIA_EXPANDED_HEADER_DIPS + card.expanded_height();
    match card {
        SystemCard::Timer {
            countdown: Some(_), ..
        }
        | SystemCard::Day { .. } => fit_bottom_inset(height, bottom_inset),
        _ => height,
    }
}

/// Pages whose card may be shorter than the height of their widget id.
pub(crate) fn may_be_measured(widget_id: &str) -> bool {
    let canonical = crate::widgets::registry::canonical_widget_id(widget_id);
    matches!(
        canonical,
        "battery" | "brightness" | "clipboardhistory" | "crypto" | "currency"
    ) || canonical.starts_with("social_")
        || crate::dock::dynamic_island::is_dev_analytics_widget(widget_id)
}

/// `count` equal columns of `rect` separated by `gap`.
pub(crate) fn split(rect: DipRect, count: usize, gap: f32) -> Vec<DipRect> {
    let width =
        ((rect.2 - rect.0 - gap * count.saturating_sub(1) as f32) / count.max(1) as f32).max(1.0);
    (0..count)
        .map(|i| {
            let x = rect.0 + i as f32 * (width + gap);
            (x, rect.1, x + width, rect.3)
        })
        .collect()
}

/// Segmented row of equally wide chips.
pub(crate) fn chip_bar(rect: DipRect, count: usize) -> Vec<DipRect> {
    split(rect, count, 6.0)
}

/// Equally wide metric cells.
pub(crate) fn metric_row(rect: DipRect, count: usize) -> Vec<DipRect> {
    split(rect, count, BLOCK_GAP)
}

/// Text width estimate, so layouts stay independent of the render device. Painters wrap
/// or step the font down when the real glyphs differ.
pub(crate) fn text_width(text: &str, size: f32) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            '\u{2E80}'.. => 1.0,
            ' ' | '.' | ',' | ':' | 'i' | 'l' | 'j' | 'I' => 0.3,
            'm' | 'w' | 'M' | 'W' => 0.85,
            c if c.is_uppercase() => 0.68,
            _ => 0.55,
        })
        .sum();
    em * size
}

fn action_button_width(label: &str, single: bool) -> f32 {
    let width = (text_width(label, 12.0) + 26.0).max(ACTION_MIN_W);
    if single {
        width.min(ACTION_MAX_SINGLE_W)
    } else {
        width
    }
}

/// Left-aligned buttons sized to their labels, sharing the row when they would overflow.
pub(crate) fn action_bar(rect: DipRect, labels: &[&str]) -> Vec<DipRect> {
    let single = labels.len() == 1;
    let widths: Vec<f32> = labels
        .iter()
        .map(|label| action_button_width(label, single))
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + BLOCK_GAP * labels.len().saturating_sub(1) as f32;
    let available = rect.2 - rect.0;
    if total > available {
        if single {
            let width = available.clamp(1.0, ACTION_MAX_SINGLE_W);
            return vec![(rect.0, rect.1, rect.0 + width, rect.3)];
        }
        return split(rect, labels.len(), BLOCK_GAP);
    }
    let mut x = rect.0;
    widths
        .into_iter()
        .map(|width| {
            let button = (x, rect.1, x + width, rect.3);
            x += width + BLOCK_GAP;
            button
        })
        .collect()
}

/// Compact width for an expanded empty, paused, or setup Island card, sized to its content
/// with `EMPTY_CARD_PAD_X` horizontal padding and clamped to `240.0..=276.0` DIP.
pub(crate) fn empty_card_width(
    title: &str,
    empty: &IslandEmptyState,
    action_labels: &[&str],
) -> f32 {
    let meta_w = if empty.meta.is_empty() {
        0.0
    } else {
        8.0 + text_width(&empty.meta, EMPTY_CAPTION_PT) + 4.0
    };
    let header_w = 28.0 + 8.0 + text_width(title, 13.0) + meta_w;
    let message_w = text_width(&empty.message, EMPTY_MESSAGE_PT);
    let caption_w = if empty.caption.is_empty() {
        0.0
    } else {
        text_width(&empty.caption, EMPTY_CAPTION_PT)
    };
    let actions_w = if action_labels.is_empty() {
        0.0
    } else {
        let single = action_labels.len() == 1;
        action_labels
            .iter()
            .map(|label| action_button_width(label, single))
            .sum::<f32>()
            + BLOCK_GAP * action_labels.len().saturating_sub(1) as f32
    };
    let content_w = header_w.max(message_w).max(caption_w).max(actions_w);
    (content_w + 2.0 * EMPTY_CARD_PAD_X).clamp(EMPTY_CARD_MIN_W, EMPTY_CARD_MAX_W)
}

/// Detail layout whose panel covers a stacked card of window height `height`.
fn stacked_layout(width: f32, height: f32, bottom_inset: f32) -> IslandDetailLayout {
    let px = island_geo::DETAILS_PADDING_X_DIPS;
    let top = CARD_TOP - 4.0;
    let panel = (
        px,
        top,
        width.max(160.0) - px,
        (height - bottom_inset.max(0.0)).max(top + 40.0),
    );
    IslandDetailLayout {
        panel,
        title: panel,
        headline: panel,
        subtitle: panel,
        rows: Vec::new(),
        buttons: Vec::new(),
        media: None,
        clock: None,
        weather: None,
        quote_viewport: None,
        notch_stats: None,
        live: None,
        system: None,
        pack7: None,
    }
}

/// Extends a measured card into the maximized host as the transition progresses.
/// The measured height remains unchanged so the expanded host can still size itself.
pub(crate) fn expand_measured_panel(
    layout: &mut IslandDetailLayout,
    measured_height: f32,
    host_height: f32,
    progress: f32,
) -> f32 {
    if !host_height.is_finite() || !progress.is_finite() {
        return 0.0;
    }
    let extra = (host_height - measured_height).max(0.0) * progress.clamp(0.0, 1.0);
    layout.panel.3 += extra;
    extra
}

fn move_down(rect: &mut DipRect, distance: f32) {
    rect.1 += distance;
    rect.3 += distance;
}

/// Keep the header and its badge fixed, center the message, and anchor actions below it.
pub(crate) fn expand_empty_content(layout: &mut IslandDetailLayout, extra: f32) {
    move_down(&mut layout.headline, extra * 0.5);
    move_down(&mut layout.subtitle, extra * 0.5);
    for button in &mut layout.buttons {
        move_down(button, extra);
    }
}

/// Grow the scrolling viewport before allocating any remaining space above the footer.
pub(crate) fn expand_quote_content(
    layout: &mut IslandDetailLayout,
    extra: f32,
    row_height: f32,
    offset: f32,
) {
    let Some((viewport, _)) = layout.quote_viewport else {
        return;
    };
    let content_height = layout.rows.len() as f32 * row_height;
    let viewport_height = ((viewport.3 - viewport.1) + extra).min(content_height);
    let max_scroll = (content_height - viewport_height).max(0.0);
    let offset = crate::dock::dynamic_island::island_detail_scroll_offset(offset, max_scroll, 0.0);
    layout.quote_viewport = Some((
        (
            viewport.0,
            viewport.1,
            viewport.2,
            viewport.1 + viewport_height,
        ),
        max_scroll,
    ));
    for (index, row) in layout.rows.iter_mut().enumerate() {
        let top = viewport.1 + index as f32 * row_height - offset;
        row.1 = top;
        row.3 = top + row_height;
    }
    for button in &mut layout.buttons {
        move_down(button, extra);
    }
}

/// Rebuild the clickable GitHub rows from the same geometry used to paint the columns.
pub(crate) fn expand_github_content(
    layout: &mut IslandDetailLayout,
    extra: f32,
    columns: &[crate::widgets::IslandGitHubColumn],
) {
    let Some(mut refresh) = layout.buttons.first().copied() else {
        return;
    };
    let row_count: usize = columns
        .iter()
        .take(3)
        .map(|column| {
            column
                .items
                .len()
                .min(crate::widgets::telemetry::GITHUB_MAX_ITEMS_PER_COLUMN)
        })
        .sum();
    let open = layout.buttons.get(1 + row_count).copied();
    move_down(&mut refresh, extra);
    let geometry = crate::dock::dynamic_island::island_github_columns_geometry(
        layout.panel,
        refresh.1,
        columns,
    );
    layout.buttons.clear();
    layout.buttons.push(refresh);
    for column in geometry.columns {
        layout.buttons.extend(column.item_rects);
    }
    if let Some(mut open) = open {
        move_down(&mut open, extra);
        layout.buttons.push(open);
    }
}

/// The shared empty, setup and paused card: glyph badge, name and meta, one message with an
/// optional caption, then the spec's actions and the island's full-flyout button.
/// `rows` hold the badge and the meta.
/// Returns the layout and the window height.
pub(crate) fn empty_state_layout(
    spec: &IslandDetailSpec,
    empty: &IslandEmptyState,
    open_full_label: Option<&str>,
    width: f32,
    bottom_inset: f32,
) -> (IslandDetailLayout, f32) {
    let mut stack = CardStack::with_pad_x(width, EMPTY_CARD_PAD_X);
    stack.gap(2.0);
    let head = stack.row(28.0);
    let badge = (head.0, head.1, head.0 + 28.0, head.3);
    let meta_w = if empty.meta.is_empty() {
        0.0
    } else {
        text_width(&empty.meta, EMPTY_CAPTION_PT).min((head.2 - head.0) * 0.45) + 4.0
    };
    let meta = (head.2 - meta_w, head.1, head.2, head.3);
    let title_r = if empty.meta.is_empty() {
        head.2
    } else {
        meta.0 - 8.0
    };
    let title = (badge.2 + 8.0, head.1, title_r, head.3);

    stack.gap(BLOCK_GAP);
    let available = stack.r - stack.l;
    let message_w = text_width(&empty.message, EMPTY_MESSAGE_PT);
    let wraps = message_w > available;
    let mut message = stack.row(if wraps { 36.0 } else { 20.0 });
    let caption = if empty.caption.is_empty() {
        (message.2, message.1, message.2, message.3)
    } else if !wraps
        && message_w + BLOCK_GAP + text_width(&empty.caption, EMPTY_CAPTION_PT) <= available
    {
        let split_x = message.0 + message_w + BLOCK_GAP;
        let rect = (split_x, message.1, message.2, message.3);
        message.2 = split_x - BLOCK_GAP * 0.5;
        rect
    } else {
        stack.row(16.0)
    };

    let labels: Vec<&str> = spec
        .actions
        .iter()
        .map(|a| a.label.as_ref())
        .chain(open_full_label)
        .collect();
    let buttons = if labels.is_empty() {
        Vec::new()
    } else {
        stack.gap(BLOCK_GAP);
        action_bar(stack.row(ACTION_H), &labels)
    };

    let height = fit_bottom_inset(stack.height(), bottom_inset);
    let mut layout = stacked_layout(width, height, bottom_inset);
    layout.title = title;
    layout.headline = message;
    layout.subtitle = caption;
    layout.rows = vec![badge, meta];
    layout.buttons = buttons;
    (layout, height)
}

/// Compact Crypto and Currency card. `actions` are the converter's `[amount, unit]` pair or
/// empty; the full-flyout button follows them when `open_full` is set. Returns the layout
/// and the window height.
pub(crate) fn quote_card_layout(
    width: f32,
    bottom_inset: f32,
    count: usize,
    row_height: f32,
    converter: Option<(&str, &str)>,
    open_full: bool,
    offset: f32,
) -> (IslandDetailLayout, f32) {
    let mut stack = CardStack::new(width);
    let head = stack.row(24.0);
    let mid = (head.0 + head.2) * 0.5;
    stack.gap(BLOCK_GAP);
    let below = if converter.is_some() { 52.0 } else { 0.0 }
        + if open_full { BLOCK_GAP + ACTION_H } else { 0.0 };
    let content = count as f32 * row_height;
    let visible = content.min(QUOTE_MAX_H - stack.y - below - PAD_BOTTOM);
    let viewport = stack.row(visible);
    let max_scroll = (content - visible).max(0.0);
    let offset = crate::dock::dynamic_island::island_detail_scroll_offset(offset, max_scroll, 0.0);

    let mut buttons = Vec::new();
    if let Some((amount, unit)) = converter {
        stack.gap(12.0);
        let bar = stack.row(40.0);
        // Both chips shrink on narrow cards so the result beside them keeps room.
        let span = bar.2 - bar.0;
        let amount_w = (text_width(amount, 13.0) + 20.0)
            .clamp(56.0, 140.0)
            .min(span * 0.25);
        let unit_w = (text_width(unit, 13.0) + 34.0).max(56.0).min(span * 0.25);
        let left = bar.0 + 4.0;
        buttons.push((left, bar.1 + 4.0, left + amount_w, bar.3 - 4.0));
        let left = left + amount_w + 6.0;
        buttons.push((left, bar.1 + 4.0, left + unit_w, bar.3 - 4.0));
    }
    if open_full {
        stack.gap(BLOCK_GAP);
        buttons.push(stack.row(ACTION_H));
    }

    let height = fit_bottom_inset(stack.height(), bottom_inset);
    let mut layout = stacked_layout(width, height, bottom_inset);
    layout.title = (head.0, head.1, mid, head.3);
    layout.subtitle = (mid, head.1, head.2, head.3);
    layout.rows = (0..count)
        .map(|index| {
            let y = viewport.1 + index as f32 * row_height - offset;
            (viewport.0, y, viewport.2, y + row_height)
        })
        .collect();
    layout.buttons = buttons;
    layout.quote_viewport = Some((viewport, max_scroll));
    (layout, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(labels: &[&str]) -> IslandDetailSpec {
        IslandDetailSpec {
            widget_id: "calendar".to_owned(),
            title: "Calendar".to_owned(),
            headline: String::new(),
            subtitle: String::new(),
            rows: Vec::new(),
            actions: labels
                .iter()
                .map(|label| crate::widgets::IslandDetailAction {
                    id: "open_settings".to_owned(),
                    label: std::borrow::Cow::Owned((*label).to_owned()),
                    primary: false,
                })
                .collect(),
            has_full_flyout: false,
            stats: None,
            live: None,
            productivity: None,
            dev: None,
            empty: None,
        }
    }

    fn empty(message: &str, caption: &str) -> IslandEmptyState {
        IslandEmptyState {
            glyph: "\u{E787}",
            message: message.to_owned(),
            caption: caption.to_owned(),
            meta: "14 days".to_owned(),
        }
    }

    fn inside(outer: DipRect, inner: DipRect) -> bool {
        inner.0 >= outer.0 && inner.1 >= outer.1 && inner.2 <= outer.2 && inner.3 <= outer.3
    }

    #[test]
    fn maximized_empty_card_centers_message_and_anchors_actions() {
        let spec = spec(&["Set up calendar"]);
        let (base, height) = empty_state_layout(
            &spec,
            &empty("Setup required", "Details"),
            None,
            440.0,
            12.0,
        );
        let mut layout = base.clone();
        assert_eq!(
            expand_measured_panel(&mut layout, height, f32::NAN, 1.0),
            0.0
        );
        assert_eq!(expand_measured_panel(&mut layout, height, 400.0, 0.0), 0.0);
        let extra = expand_measured_panel(&mut layout, height, 400.0, 1.0);
        expand_empty_content(&mut layout, extra);
        assert_eq!(layout.title, base.title);
        assert_eq!(layout.rows, base.rows);
        assert_eq!(layout.headline.1, base.headline.1 + extra * 0.5);
        assert_eq!(layout.buttons[0].3, base.buttons[0].3 + extra);
        assert!((layout.panel.3 - (400.0 - 12.0)).abs() < 0.01);
        assert!(layout.headline.3 <= layout.buttons[0].1);
        assert!(inside(layout.panel, layout.buttons[0]));
    }

    #[test]
    fn maximized_quotes_reclaim_scroll_space_and_keep_footer_separate() {
        let (mut layout, height) =
            quote_card_layout(440.0, 12.0, 12, CRYPTO_ROW_H, None, true, 1000.0);
        let (_, previous_scroll) = layout.quote_viewport.expect("quote viewport");
        let extra = expand_measured_panel(&mut layout, height, 500.0, 1.0);
        expand_quote_content(&mut layout, extra, CRYPTO_ROW_H, 1000.0);
        let (viewport, max_scroll) = layout.quote_viewport.expect("expanded viewport");
        assert!(max_scroll < previous_scroll);
        assert!((layout.rows[11].3 - viewport.3).abs() < 0.01);
        assert!(viewport.3 < layout.buttons[0].1);
        assert!(inside(layout.panel, layout.buttons[0]));
        assert!((layout.panel.3 - 488.0).abs() < 0.01);
    }

    #[test]
    fn maximized_github_rows_use_the_painted_column_geometry() {
        use crate::widgets::IslandGitHubColumn;
        use crate::widgets::telemetry::GitHubItemSummary;

        let columns = vec![IslandGitHubColumn {
            label: "Issues".to_owned(),
            count: 1,
            items: vec![GitHubItemSummary {
                number: 1,
                title: "Issue".to_owned(),
                html_url: String::new(),
            }],
        }];
        let (mut layout, height) = crate::dock::dynamic_island::island_github_columns_layout(
            440.0,
            34.0,
            12.0,
            &columns,
            "Refresh",
            Some("Open"),
        );
        assert_eq!(
            layout.buttons[1].3 - layout.buttons[1].1,
            crate::dock::dynamic_island::GITHUB_COLUMNS_ROW_HEIGHT_DIPS
        );
        let extra = expand_measured_panel(&mut layout, height, 440.0, 1.0);
        expand_github_content(&mut layout, extra, &columns);
        let geometry = crate::dock::dynamic_island::island_github_columns_geometry(
            layout.panel,
            layout.buttons[0].1,
            &columns,
        );
        assert_eq!(layout.buttons[1], geometry.columns[0].item_rects[0]);
        let row_height = layout.buttons[1].3 - layout.buttons[1].1;
        assert!(row_height > crate::dock::dynamic_island::GITHUB_COLUMNS_ROW_HEIGHT_DIPS);
        assert!(row_height <= 36.0);
        assert!(geometry.columns[0].box_rect.1 > layout.title.3);
        assert!(layout.buttons[1].3 < layout.buttons[0].1);
        assert!(inside(layout.panel, layout.buttons[0]));
        assert!((layout.panel.3 - 428.0).abs() < 0.01);
    }

    #[test]
    fn measured_cards_keep_the_bottom_padding_budget() {
        let spec = spec(&["Set up calendar"]);
        let message = empty("API key required", "");
        let (layout, height) = empty_state_layout(&spec, &message, None, 440.0, 12.0);
        assert!((height - 148.0).abs() < 0.01, "{height}");
        assert!((height - layout.buttons[0].3 - PAD_BOTTOM).abs() < 0.01);

        for (rows, row_height, converter, expected) in [
            (2, CRYPTO_ROW_H, None, 172.0),
            (3, CURRENCY_ROW_H, Some(("1", "USD")), 256.0),
        ] {
            let (layout, height) =
                quote_card_layout(440.0, 12.0, rows, row_height, converter, false, 0.0);
            assert!((height - expected).abs() < 0.01, "{height}");
            let last =
                converter.map_or_else(|| layout.rows[rows - 1].3, |_| layout.buttons[1].3 + 4.0);
            assert!((height - last - PAD_BOTTOM).abs() < 0.01);
        }
    }

    #[test]
    fn long_quote_lists_stop_at_the_card_cap_and_scroll() {
        let (layout, height) = quote_card_layout(440.0, 12.0, 12, CRYPTO_ROW_H, None, true, 1000.0);
        assert!((height - QUOTE_MAX_H).abs() < 0.01);
        let (viewport, max_scroll) = layout.quote_viewport.expect("viewport");
        assert!(max_scroll > 0.0);
        assert!((layout.rows[11].3 - viewport.3).abs() < 0.01);
        assert!(viewport.3 < layout.buttons[0].1);
    }

    #[test]
    fn empty_state_hit_rects_stay_inside_the_panel() {
        let message = "Fuer diese Karte wird ein gueltiger API-Schluessel benoetigt, bitte \
                       in den Einstellungen hinterlegen";
        for width in [240.0, 440.0] {
            for inset in [12.0, 20.0] {
                let spec = spec(&["Einstellungen oeffnen", "Nutzungsseite oeffnen"]);
                let state = empty(message, "Display 1");
                let (layout, height) = empty_state_layout(&spec, &state, None, width, inset);
                assert!(height >= 166.0, "{height}");
                assert_eq!(layout.buttons.len(), 2);
                assert!(layout.buttons[0].2 <= layout.buttons[1].0);
                for rect in layout.buttons.iter().chain(&layout.rows) {
                    assert!(inside(layout.panel, *rect), "{width}/{inset}: {rect:?}");
                }
                assert!(layout.subtitle.3 <= layout.buttons[0].1);
            }
        }
    }

    #[test]
    fn empty_card_width_clamps_to_compact_band_and_social_is_measured() {
        let short = IslandEmptyState {
            glyph: "\u{E8C8}",
            message: "Paused".to_owned(),
            caption: String::new(),
            meta: String::new(),
        };
        assert!((empty_card_width("Clip", &short, &["Enable"]) - EMPTY_CARD_MIN_W).abs() < 0.01);

        let paused_tr = IslandEmptyState {
            glyph: "\u{E8C8}",
            message: "Pano gecmisi duraklatildi".to_owned(),
            caption: String::new(),
            meta: String::new(),
        };
        let paused_w =
            empty_card_width("Pano Gecmisi", &paused_tr, &["Pano gecmisini etkinlestir"]);
        assert!(
            (EMPTY_CARD_MIN_W..=EMPTY_CARD_MAX_W).contains(&paused_w),
            "paused_w={paused_w}"
        );

        let long = empty(
            "Fuer diese Karte wird ein gueltiger API-Schluessel benoetigt, bitte hinterlegen",
            "Display 1",
        );
        assert!(
            (empty_card_width(
                "X Followers",
                &long,
                &["Einstellungen oeffnen", "Nutzungsseite oeffnen"],
            ) - EMPTY_CARD_MAX_W)
                .abs()
                < 0.01
        );

        for id in [
            "clipboardhistory",
            "social_x",
            "social_instagram",
            "social_youtube",
            "social_twitch",
            "social_kick",
        ] {
            assert!(may_be_measured(id), "{id} should be measured");
        }
    }

    #[test]
    fn action_bar_uses_proportional_30_dip_buttons_with_single_button_cap() {
        assert!((ACTION_H - 30.0).abs() < 0.01);
        let row = (24.0, 100.0, 416.0, 100.0 + ACTION_H);

        let short = action_bar(row, &["Yenile"]);
        assert_eq!(short.len(), 1);
        assert!((short[0].3 - short[0].1 - 30.0).abs() < 0.01);
        assert!((short[0].2 - short[0].0 - ACTION_MIN_W).abs() < 0.01);

        let long = action_bar(row, &["Pano gecmisini ayarlardan etkinlestir"]);
        assert_eq!(long.len(), 1);
        assert!((long[0].2 - long[0].0 - ACTION_MAX_SINGLE_W).abs() < 0.01);
        assert!(long[0].2 < row.2);

        let narrow_row = (18.0, 100.0, 222.0, 100.0 + ACTION_H);
        let pair = action_bar(narrow_row, &["Refresh now", "Open settings"]);
        assert_eq!(pair.len(), 2);
        assert!(pair[0].2 <= pair[1].0);
        assert!(pair[1].2 <= narrow_row.2 + 0.01);
    }
}
