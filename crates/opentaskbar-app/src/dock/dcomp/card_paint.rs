//! Painters of the measured island cards: the shared empty state and the compact Crypto
//! and Currency rows. Buttons are painted by the detail surface, like on every other card.
// Direct2D drawing is FFI; every call runs inside `DcompEngine::draw_surface`.
#![allow(clippy::undocumented_unsafe_blocks)]

use crate::design::brand_paths::{crypto_brand_color, crypto_brand_path, draw_path_data_logo};
use crate::dock::dcomp::ink::{Ink, Rect};
use crate::dock::dcomp::*;
use crate::dock::dynamic_island::card_kit::{EMPTY_CAPTION_PT, EMPTY_MESSAGE_PT};
use crate::dock::dynamic_island::{IslandDetailLayout, converter_result_rect};
use crate::widgets::island_quotes::QuoteRow;
use crate::widgets::{IslandDetailSpec, IslandEmptyState};
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;

impl Ink<'_> {
    /// The shared empty card: glyph badge, name, meta, one message and its caption.
    pub(super) unsafe fn empty_card(
        &self,
        title: &str,
        empty: &IslandEmptyState,
        layout: &IslandDetailLayout,
    ) -> Result<()> {
        let (fg, muted, accent) = (
            self.pal.text_primary,
            self.pal.text_secondary,
            self.pal.widget_accent,
        );
        let message = layout.headline;
        let width = message.2 - message.0;
        unsafe {
            if let [badge, meta] = *layout.rows.as_slice() {
                self.fill(badge, 8.0, accent, 0.20)?;
                self.glyph(empty.glyph, badge, 15.0, accent, 1.0)?;
                self.text(&empty.meta, EMPTY_CAPTION_PT, false, 2, meta, muted, 0.92)?;
            }
            self.text(title, 13.0, true, 1, layout.title, fg, 0.98)?;
            if message.3 - message.1 > 24.0 {
                self.wrapped(&empty.message, 13.0, true, message, fg, 0.98)?;
            } else {
                // Step down before the ellipsis when the estimate was too optimistic.
                let size = [EMPTY_MESSAGE_PT, 13.0]
                    .into_iter()
                    .find(|&size| self.measure(&empty.message, size, true) <= width)
                    .unwrap_or(12.0);
                self.text(&empty.message, size, true, 1, message, fg, 0.98)?;
            }
            self.text(
                &empty.caption,
                EMPTY_CAPTION_PT,
                false,
                1,
                layout.subtitle,
                muted,
                0.92,
            )?;
        }
        Ok(())
    }

    /// Crypto and Currency: header, badge rows with a change pill, then the converter bar.
    pub(super) unsafe fn compact_quote_card(
        &self,
        spec: &IslandDetailSpec,
        quotes: &[QuoteRow],
        layout: &IslandDetailLayout,
    ) -> Result<()> {
        let Some((viewport, max_scroll)) = layout.quote_viewport else {
            return Ok(());
        };
        let (fg, muted) = (self.pal.text_primary, self.pal.text_secondary);
        unsafe {
            self.text(&spec.title, 13.0, true, 1, layout.title, fg, 0.98)?;
            self.text(&spec.subtitle, 12.0, false, 2, layout.subtitle, muted, 0.92)?;
            self.dc
                .PushAxisAlignedClip(&self.d2d(viewport), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let drawn = quotes
                .iter()
                .zip(&layout.rows)
                .filter(|(_, row)| row.3 > viewport.1 && row.1 < viewport.3)
                .try_for_each(|(quote, &row)| self.quote_row(&spec.widget_id, quote, row));
            self.dc.PopAxisAlignedClip();
            drawn?;
            if max_scroll > 0.0
                && let Some(first) = layout.rows.first()
            {
                let height = viewport.3 - viewport.1;
                let thumb = height * height / (height + max_scroll);
                let top = viewport.1 + (height - thumb) * (viewport.1 - first.1) / max_scroll;
                self.fill(
                    (viewport.2 + 4.0, top, viewport.2 + 7.0, top + thumb),
                    1.5,
                    muted,
                    0.92,
                )?;
            }
            if let Some(result) = converter_result_rect(layout) {
                let dir = opentaskbar_ui::direction::direction();
                let bar = (viewport.0, result.1 - 4.0, viewport.2, result.3 + 4.0);
                // Drawn first, so the amount and unit buttons sit on it.
                self.fill(bar, 10.0, self.theme_ink(), 0.05)?;
                let m = |l: f32, r: f32| {
                    opentaskbar_ui::direction::mirror_span(dir, result.0, result.2, l, r)
                };
                let (al, ar) = m(result.0, result.0 + 16.0);
                let (vl, vr) = m(result.0 + 18.0, result.2 - 8.0);
                let arrow = (al, result.1, ar, result.3);
                self.text(
                    opentaskbar_ui::direction::glyph("\u{2192}"),
                    13.0,
                    false,
                    1,
                    arrow,
                    muted,
                    0.92,
                )?;
                let value = (vl, result.1, vr, result.3);
                let size = [15.0, 13.0]
                    .into_iter()
                    .find(|&size| self.measure(&spec.headline, size, true) <= value.2 - value.0)
                    .unwrap_or(12.0);
                self.text(&spec.headline, size, true, 2, value, fg, 0.98)?;
            }
        }
        Ok(())
    }

    unsafe fn quote_row(&self, widget_id: &str, quote: &QuoteRow, row: Rect) -> Result<()> {
        let (fg, muted) = (self.pal.text_primary, self.pal.text_secondary);
        let cy = (row.1 + row.3) * 0.5;
        let badge = (row.0, cy - 14.0, row.0 + 28.0, cy + 14.0);
        let mid = (row.0 + row.2) * 0.5;
        let text_left = badge.2 + 10.0;
        unsafe {
            self.fill(badge, 14.0, self.theme_ink(), 0.07)?;
            let logo = (widget_id == "crypto")
                .then(|| crypto_brand_path(&quote.ticker))
                .flatten();
            if let Some(path) = logo {
                let icon = (badge.0 + 6.0, badge.1 + 6.0, badge.2 - 6.0, badge.3 - 6.0);
                let color = crypto_brand_color(&quote.ticker).unwrap_or(fg);
                draw_path_data_logo(
                    &self.engine.d2d_factory,
                    self.dc,
                    path,
                    self.d2d(icon),
                    color,
                    1.0,
                )?;
            } else {
                let mark = match quote.ticker.split('/').next() {
                    Some("USD") => "$",
                    Some("GBP") => "\u{A3}",
                    Some("EUR") => "\u{20AC}",
                    Some("GOLD") => "Au",
                    _ => "\u{21C4}",
                };
                self.text(mark, 12.0, true, 0, badge, muted, 0.95)?;
            }
            if let Some(name) = quote.name() {
                let top = (text_left, cy - 17.0, mid, cy + 1.0);
                self.text(name, 13.0, true, 1, top, fg, 0.98)?;
                let bottom = (text_left, cy + 1.0, mid, cy + 16.0);
                self.text(&quote.ticker, 11.0, false, 1, bottom, muted, 0.92)?;
            } else {
                let label = (text_left, row.1, mid, row.3);
                self.text(&quote.ticker, 13.0, true, 1, label, fg, 0.98)?;
            }
            let Some(change) = &quote.change else {
                return self.text(
                    &quote.price,
                    14.0,
                    true,
                    2,
                    (mid, row.1, row.2, row.3),
                    fg,
                    0.98,
                );
            };
            let price = (mid, cy - 18.0, row.2, cy);
            self.text(&quote.price, 14.0, true, 2, price, fg, 0.98)?;
            let tone = if change.starts_with('+') {
                self.pal.success
            } else if change == "0.0%" {
                muted
            } else {
                self.pal.danger
            };
            let width = self.measure(change, 11.0, true) + 14.0;
            let pill = (row.2 - width, cy + 2.0, row.2, cy + 18.0);
            self.fill(pill, 8.0, tone, 0.14)?;
            self.text(change, 11.0, true, 0, pill, tone, 1.0)
        }
    }
}
