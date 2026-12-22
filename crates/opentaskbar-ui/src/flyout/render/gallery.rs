//! Direct2D paint for [`GalleryItem`]s. Geometry comes from `flyout::gallery`.
use opentaskbar_design::Rgb;
use opentaskbar_design::d2d::{DcD2d, TextAlign, d2d_rect};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use super::charts::draw_area_curve;
use super::team_b::TeamBPaintCtx;
use crate::flyout::gallery::*;
use crate::flyout::*;

const HEAT_LEVELS: [Rgb; 5] = [
    (0x30, 0x37, 0x3b),
    (0x16, 0x4d, 0x37),
    (0x22, 0x74, 0x4c),
    (0x38, 0xab, 0x68),
    (0x7a, 0xe2, 0x90),
];

const REGULAR: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_NORMAL;
const SEMI: DWRITE_FONT_WEIGHT = DWRITE_FONT_WEIGHT_SEMI_BOLD;

fn weight(semibold: bool) -> DWRITE_FONT_WEIGHT {
    if semibold { SEMI } else { REGULAR }
}

struct Pen<'a, 'b> {
    d2d: &'a mut DcD2d,
    ctx: &'a TeamBPaintCtx<'b>,
    k: f32,
    left: f32,
    right: f32,
}

impl Pen<'_, '_> {
    fn ink(&self, ink: GalleryInk) -> D2D1_COLOR_F {
        match ink {
            GalleryInk::Text => self.ctx.text_fg,
            GalleryInk::Sub => self.ctx.sub_fg,
            GalleryInk::Tint(rgb) => self.ctx.accent_color(rgb, 1.0),
        }
    }

    fn text(
        &mut self,
        text: &str,
        rect: (f32, f32, f32, f32),
        size: f32,
        font_weight: DWRITE_FONT_WEIGHT,
        align: TextAlign,
        ink: GalleryInk,
    ) {
        if text.is_empty() || rect.2 <= rect.0 {
            return;
        }
        let color = self.ink(ink);
        self.d2d.draw_text(
            text,
            d2d_rect(rect.0, rect.1, rect.2, rect.3),
            size * self.k,
            font_weight,
            align,
            color,
            true,
        );
    }

    fn width(&mut self, text: &str, size: f32, font_weight: DWRITE_FONT_WEIGHT) -> f32 {
        (self
            .d2d
            .measure_text_width(text, size * self.k, font_weight, true))
        .ceil()
            + 2.0 * self.k
    }

    /// Draws a right-aligned run sized to its text and returns its left edge.
    fn trailing(
        &mut self,
        text: &str,
        right: f32,
        rows: (f32, f32),
        size: f32,
        font_weight: DWRITE_FONT_WEIGHT,
        ink: GalleryInk,
    ) -> f32 {
        if text.is_empty() {
            return right;
        }
        let w = self
            .width(text, size, font_weight)
            .min((right - self.left) * 0.7);
        self.text(
            text,
            (right - w, rows.0, right, rows.1),
            size,
            font_weight,
            TextAlign::Right,
            ink,
        );
        right - w
    }

    fn wrapped(&mut self, text: &str, rect: (f32, f32, f32, f32)) {
        let color = self.ctx.sub_fg;
        self.d2d.draw_wrapped_text(
            text,
            d2d_rect(rect.0, rect.1, rect.2, rect.3),
            14.0 * self.k,
            REGULAR,
            TextAlign::Start,
            color,
        );
    }

    fn glyph(&mut self, glyph: u16, rect: (f32, f32, f32, f32), size: f32, color: D2D1_COLOR_F) {
        let ch = char::from_u32(u32::from(glyph)).unwrap_or('\u{E9D2}');
        self.d2d.draw_glyph(
            ch,
            d2d_rect(rect.0, rect.1, rect.2, rect.3),
            size * self.k,
            color,
        );
    }

    fn hairline_at(&mut self, y: f32, color: D2D1_COLOR_F) {
        let thick = self.k.round().max(1.0);
        self.d2d.fill_rrect(
            self.left,
            y.round(),
            self.right,
            y.round() + thick,
            0.0,
            color,
        );
    }

    /// Chart gridline: a low-alpha optical neutral overlay, not a semantic
    /// divider, so it follows the theme ink instead of a fixed white/black.
    fn gridline(&mut self, y: f32, alpha: f32) {
        let rgb = self.ctx.system_ink.unwrap_or(self.ctx.palette.text_primary);
        self.hairline_at(y, d2d_rgba(rgb, alpha));
    }

    /// Semantic separator: the theme's divider role (system ink in forced
    /// colours).
    fn separator(&mut self, y: f32) {
        let rgb = self.ctx.system_ink.unwrap_or(self.ctx.palette.sep_rgb);
        self.hairline_at(y, d2d_rgba(rgb, 1.0));
    }

    fn boxed(
        &self,
        rect: (f32, f32, f32, f32),
        radius: f32,
        fill: D2D1_COLOR_F,
        border: D2D1_COLOR_F,
    ) {
        self.d2d.fill_rrect_bordered(
            rect.0,
            rect.1,
            rect.2,
            rect.3,
            radius * self.k,
            fill,
            border,
            self.k,
        );
    }

    fn head(
        &mut self,
        top: f32,
        glyph: u16,
        tone: Rgb,
        title: &str,
        right_text: Option<&str>,
        select: Option<&GallerySelect>,
    ) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let bottom = top
            + if select.is_some() {
                SELECT_HEIGHT
            } else {
                HEAD_HEIGHT
            } * k;
        let color = self.ctx.accent_color(tone, 1.0);
        self.glyph(glyph, (left, top, left + 20.0 * k, bottom), 20.0, color);
        let title_right = match (select, right_text) {
            (Some(select), _) => right - (select.width + 8.0) * k,
            (None, Some(text)) => {
                self.trailing(text, right, (top, bottom), 12.6, REGULAR, GalleryInk::Sub) - 10.0 * k
            }
            (None, None) => right,
        };
        self.text(
            title,
            (left + 30.0 * k, top, title_right, bottom),
            15.82,
            SEMI,
            TextAlign::Start,
            GalleryInk::Text,
        );
        if let Some(select) = select {
            self.select(select, top);
        }
    }

    fn select(&mut self, select: &GallerySelect, top: f32) {
        let k = self.k;
        let right = self.right;
        let left = right - select.width * k;
        let bottom = top + SELECT_HEIGHT * k;
        let fill = if self.ctx.is_hot(select.id) {
            self.ctx.btn_hover_bg
        } else {
            self.ctx.well_bg
        };
        self.boxed((left, top, right, bottom), 8.0, fill, self.ctx.line_col);
        self.text(
            &select.value,
            (left + 12.0 * k, top, right - 24.0 * k, bottom),
            14.0,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Text,
        );
        let color = self.ctx.text_fg;
        let chevron = if select.open { 0xE70E } else { 0xE70D };
        self.glyph(
            chevron,
            (right - 24.0 * k, top, right - 6.0 * k, bottom),
            10.0,
            color,
        );
        if !select.open {
            return;
        }
        let menu_left = right - select.width.max(150.0) * k;
        let menu_top = bottom + MENU_GAP * k;
        let menu_bottom =
            menu_top + (MENU_PAD * 2.0 + select.options.len() as f32 * OPTION_HEIGHT) * k;
        self.boxed(
            (menu_left, menu_top, right, menu_bottom),
            8.0,
            self.ctx.well_bg,
            self.ctx.line_col,
        );
        for (index, (id, label, selected)) in select.options.iter().enumerate() {
            let row_top = menu_top + (MENU_PAD + index as f32 * OPTION_HEIGHT) * k;
            let row_bottom = row_top + OPTION_HEIGHT * k;
            if self.ctx.is_hot(*id) || *selected {
                let fill = if *selected {
                    d2d_rgba(self.ctx.palette.selected_fill, 0.55)
                } else {
                    self.ctx.btn_hover_bg
                };
                self.d2d.fill_rrect(
                    menu_left + MENU_PAD * k,
                    row_top,
                    right - MENU_PAD * k,
                    row_bottom,
                    6.0 * k,
                    fill,
                );
            }
            self.text(
                label,
                (menu_left + 12.0 * k, row_top, right - 10.0 * k, row_bottom),
                14.0,
                REGULAR,
                TextAlign::Start,
                GalleryInk::Text,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn market(
        &mut self,
        top: f32,
        height: f32,
        badge: Option<&GalleryBadge>,
        title: &str,
        title_size: f32,
        subtitle: &str,
        run: &GalleryText,
    ) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let bottom = top + height;
        let text_left = match badge {
            Some(GalleryBadge::Coin { symbol, fill, ink }) => {
                let r = 19.0 * k;
                let cy = top + height * 0.5;
                self.d2d.fill_circle(left + r, cy, r, d2d_rgba(*fill, 1.0));
                self.d2d.draw_text(
                    symbol,
                    d2d_rect(left, cy - r, left + r * 2.0, cy + r),
                    19.3 * k,
                    SEMI,
                    TextAlign::Center,
                    d2d_rgba(*ink, 1.0),
                    false,
                );
                left + 50.0 * k
            }
            Some(GalleryBadge::Glyph { glyph, tone }) => {
                let color = self.ctx.accent_color(*tone, 1.0);
                self.glyph(*glyph, (left, top, left + 32.0 * k, bottom), 28.0, color);
                left + 44.0 * k
            }
            None => left,
        };
        let text_right = self.trailing(
            &run.text,
            right,
            (top, bottom),
            run.size,
            weight(run.semibold),
            run.ink,
        ) - 10.0 * k;
        self.text(
            title,
            (text_left, top, text_right, top + 22.0 * k),
            title_size,
            SEMI,
            TextAlign::Start,
            GalleryInk::Text,
        );
        self.text(
            subtitle,
            (text_left, bottom - 19.0 * k, text_right, bottom),
            12.6,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Sub,
        );
    }

    fn area(&mut self, top: f32, values: &[f32], color: Rgb) {
        let k = self.k;
        let finite: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
        if finite.len() < 2 {
            return;
        }
        let lo = finite.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = finite.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let span = hi - lo;
        let norm: Vec<f32> = finite
            .iter()
            .map(|v| {
                if span <= f32::EPSILON {
                    0.5
                } else {
                    (v - lo) / span
                }
            })
            .collect();
        let plot = (
            self.left,
            top + 9.0 * k,
            self.right - 3.0 * k,
            top + (AREA_HEIGHT - 9.0) * k,
        );
        let tint = if self.ctx.is_dark {
            color
        } else {
            let deepen = |c: u8| (f32::from(c) * 0.6) as u8;
            (deepen(color.0), deepen(color.1), deepen(color.2))
        };
        draw_area_curve(self.d2d, &norm, plot, tint, 0.22, 0.0, 2.0 * k);
        if let Some(last) = norm.last() {
            let dot_y = plot.3 - last * (plot.3 - plot.1);
            self.d2d
                .fill_circle(plot.2, dot_y, 3.0 * k, d2d_rgba(tint, 1.0));
        }
    }

    fn quotes(&mut self, top: f32, rows: &[GalleryQuote]) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let mut row_top = top;
        for (index, quote) in rows.iter().enumerate() {
            if index > 0 {
                self.separator(row_top);
            }
            let text_top = row_top + if index == 0 { 10.0 } else { 11.0 } * k;
            let line = (text_top, text_top + LINE_HEIGHT * k);
            let change_left =
                self.trailing(&quote.change, right, line, 14.0, SEMI, quote.change_ink);
            let price_left = self.trailing(
                &quote.price,
                change_left - 6.0 * k,
                line,
                14.0,
                SEMI,
                GalleryInk::Text,
            );
            let name_right = price_left - 10.0 * k;
            self.text(
                &quote.name,
                (left, line.0, name_right, line.1),
                14.0,
                REGULAR,
                TextAlign::Start,
                GalleryInk::Text,
            );
            let symbol_left = left + self.width(&quote.name, 14.0, REGULAR) + 3.0 * k;
            self.text(
                &quote.symbol,
                (symbol_left, line.0 + k, name_right, line.1),
                12.6,
                REGULAR,
                TextAlign::Start,
                GalleryInk::Sub,
            );
            row_top += quote_row_height(index, rows.len()) * k;
        }
    }

    fn converter(&mut self, top: f32, id: u32, value: &str, unit: &str, output: &str) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let bottom = top + BUTTON_HEIGHT * k;
        let input_right = left + converter_input_width(right - left, k);
        let editing = self.ctx.editing.filter(|(edit_id, _)| *edit_id == id);
        let border = if editing.is_some() || self.ctx.focused_id == Some(id) {
            d2d_rgba(self.ctx.blue, 0.7)
        } else {
            self.ctx.line_col
        };
        self.boxed(
            (left, top, input_right, bottom),
            8.0,
            self.ctx.well_bg,
            border,
        );
        let shown = editing.map_or(value, |(_, buf)| buf.as_str());
        self.text(
            shown,
            (left + 12.0 * k, top, input_right - 10.0 * k, bottom),
            14.0,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Text,
        );
        if editing.is_some() {
            let measured = self.d2d.measure_text_width(shown, 14.0 * k, REGULAR, true);
            let caret_x = (left + 13.0 * k + measured).min(input_right - 8.0 * k);
            let color = self.ctx.text_fg;
            self.d2d.fill_rrect(
                caret_x,
                top + 11.0 * k,
                caret_x + k,
                bottom - 11.0 * k,
                0.0,
                color,
            );
        }
        let out_left = self.trailing(
            output,
            right,
            (top, bottom),
            14.0,
            REGULAR,
            GalleryInk::Text,
        );
        self.text(
            unit,
            (input_right + 10.0 * k, top, out_left - 6.0 * k, bottom),
            14.0,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Text,
        );
    }

    fn bars(
        &mut self,
        top: f32,
        values: &[f32],
        labels: &[String],
        axis: &(String, String),
        id_base: u32,
    ) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let plot_bottom = top + BARS_PLOT_HEIGHT * k;
        for third in 0..3 {
            self.gridline(top + BARS_PLOT_HEIGHT * k * third as f32 / 3.0, 0.063);
        }
        self.gridline(plot_bottom - k, 0.2);
        let count = values.len();
        let max = values.iter().copied().fold(0.0_f32, f32::max);
        let gap = if count > 16 { 2.0 } else { 5.0 } * k;
        let bar_w =
            ((right - left - gap * count.saturating_sub(1) as f32) / count.max(1) as f32).max(1.0);
        let mut hovered = None;
        for (index, value) in values.iter().enumerate() {
            let hot = self.ctx.is_hot(id_base + index as u32);
            if hot {
                hovered = Some(index);
            }
            let share = if max > 0.0 { value / max } else { 0.0 };
            let h = (share * (BARS_PLOT_HEIGHT - 1.0) * k).max(4.0 * k);
            let x = left + index as f32 * (bar_w + gap);
            let color = if hot {
                d2d_rgba(self.ctx.mint, 1.0)
            } else {
                d2d_rgba(self.ctx.palette.widget_accent, 0.44)
            };
            let base = plot_bottom - k;
            let r = (4.0 * k).min(bar_w * 0.5).min(h * 0.5);
            // Clip a taller rounded rect at the baseline so only the top corners round.
            let clip = d2d_rect(x, base - h, x + bar_w, base);
            // SAFETY: the clip is pushed and popped on the live target of this paint pass.
            unsafe {
                self.d2d
                    .target()
                    .PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            self.d2d
                .fill_rrect(x, base - h, x + bar_w, base + r, r, color);
            // SAFETY: matches the push above.
            unsafe {
                self.d2d.target().PopAxisAlignedClip();
            }
        }
        let axis_top = plot_bottom + BARS_AXIS_GAP * k;
        let axis_bottom = axis_top + BARS_AXIS_HEIGHT * k;
        let rect = (left, axis_top, right, axis_bottom);
        if let Some(label) = hovered.and_then(|i| labels.get(i)) {
            self.text(
                label,
                rect,
                12.18,
                REGULAR,
                TextAlign::Center,
                GalleryInk::Sub,
            );
        } else {
            self.text(
                &axis.0,
                rect,
                12.18,
                REGULAR,
                TextAlign::Start,
                GalleryInk::Sub,
            );
            self.text(
                &axis.1,
                rect,
                12.18,
                REGULAR,
                TextAlign::Right,
                GalleryInk::Sub,
            );
        }
    }

    fn shares(&mut self, top: f32, title: &str, rows: &[(String, String, f32)]) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let mut row_top = top;
        if !title.is_empty() {
            self.text(
                title,
                (left, top, right, top + LINE_HEIGHT * k),
                14.0,
                SEMI,
                TextAlign::Start,
                GalleryInk::Text,
            );
            row_top += SHARE_TITLE_HEIGHT * k;
        }
        for (label, value, share) in rows {
            let row_bottom = row_top + SHARE_ROW_HEIGHT * k;
            let fill_right = left + (right - left) * share.clamp(0.0, 1.0);
            if fill_right > left + k {
                self.d2d.fill_rrect(
                    left,
                    row_top,
                    fill_right,
                    row_bottom,
                    5.0 * k,
                    d2d_rgba(self.ctx.mint, 0.08),
                );
            }
            let value_left = self.trailing(
                value,
                right - 9.0 * k,
                (row_top, row_bottom),
                14.0,
                SEMI,
                GalleryInk::Text,
            );
            self.text(
                label,
                (left + 9.0 * k, row_top, value_left - 10.0 * k, row_bottom),
                14.0,
                REGULAR,
                TextAlign::Start,
                GalleryInk::Text,
            );
            row_top = row_bottom;
        }
    }

    fn heat(&mut self, top: f32, levels: &[u8]) {
        let k = self.k;
        let gap = HEAT_GAP * k;
        let cell = (self.right - self.left - gap * (HEAT_WEEKS - 1) as f32) / HEAT_WEEKS as f32;
        let slots = HEAT_WEEKS as usize * 7;
        let shown = &levels[levels.len().saturating_sub(slots)..];
        for slot in 0..slots {
            let level = shown.get(slot).copied().unwrap_or(0).min(4) as usize;
            let x = self.left + (slot / 7) as f32 * (cell + gap);
            let y = top + (slot % 7) as f32 * (cell + gap);
            let color = if let Some(ink) = self.ctx.system_ink {
                d2d_rgba(ink, 0.15 + level as f32 * 0.21)
            } else if self.ctx.is_dark || level > 0 {
                d2d_rgba(HEAT_LEVELS[level], 1.0)
            } else {
                d2d_rgba((0, 0, 0), 0.07)
            };
            self.d2d
                .fill_rrect(x, y, x + cell, y + cell, 2.0 * k, color);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mail(
        &mut self,
        top: f32,
        height: f32,
        id: u32,
        from: &str,
        time: &str,
        subject: &str,
        body: Option<&str>,
    ) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        self.separator(top);
        if self.ctx.is_hot(id) {
            self.d2d.fill_rrect(
                left,
                top + 7.0 * k,
                right,
                top + MAIL_HEADER_HEIGHT * k,
                0.0,
                self.ctx.btn_hover_bg,
            );
        }
        let line_top = top + 15.0 * k;
        let line = (line_top, line_top + LINE_HEIGHT * k);
        let from_right = if time.is_empty() {
            right
        } else {
            self.trailing(time, right, line, 12.6, REGULAR, GalleryInk::Sub) - 10.0 * k
        };
        self.text(
            from,
            (left, line.0, from_right, line.1),
            14.0,
            SEMI,
            TextAlign::Start,
            GalleryInk::Text,
        );
        let subject_top = line.1 + 4.0 * k;
        self.text(
            subject,
            (left, subject_top, right, subject_top + LINE_HEIGHT * k),
            14.0,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Sub,
        );
        if let Some(body) = body {
            self.wrapped(
                body,
                (
                    left,
                    top + (MAIL_HEADER_HEIGHT + 8.0) * k,
                    right,
                    top + height,
                ),
            );
        }
    }

    fn check(&mut self, top: f32, id: u32, label: &str, checked: bool) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let rect = (
            left + 4.0 * k,
            top + 3.5 * k,
            left + 17.0 * k,
            top + 16.5 * k,
        );
        if checked {
            let fill = self
                .ctx
                .accent_color(self.ctx.blue, if self.ctx.is_hot(id) { 0.88 } else { 1.0 });
            self.d2d
                .fill_rrect(rect.0, rect.1, rect.2, rect.3, 2.5 * k, fill);
            let color = self.ctx.on_fill_fg(self.ctx.blue);
            self.glyph(0xE73E, rect, 10.0, color);
        } else {
            let fill = if self.ctx.is_hot(id) {
                self.ctx.btn_hover_bg
            } else {
                self.ctx.well_bg
            };
            self.boxed(rect, 2.5, fill, d2d_rgba(self.ctx.palette.border_rgb, 1.0));
        }
        self.text(
            label,
            (left + 30.0 * k, top, right, top + LINE_HEIGHT * k),
            14.0,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Text,
        );
    }

    fn button(&mut self, top: f32, id: u32, label: &str, pressed: bool) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let bottom = top + BUTTON_HEIGHT * k;
        let (fill, border, ink) = if pressed {
            (
                d2d_rgba(self.ctx.palette.selected_fill, 1.0),
                d2d_rgba(self.ctx.palette.selected_stroke, 0.46),
                GalleryInk::Tint(self.ctx.palette.selected_fg),
            )
        } else if self.ctx.is_hot(id) {
            (self.ctx.btn_hover_bg, self.ctx.line_col, GalleryInk::Text)
        } else {
            (self.ctx.btn_bg, self.ctx.line_col, GalleryInk::Text)
        };
        self.boxed((left, top, right, bottom), 8.0, fill, border);
        self.text(
            label,
            (left + 12.0 * k, top, right - 12.0 * k, bottom),
            14.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Center,
            ink,
        );
        if pressed {
            let color = self.ink(ink);
            self.glyph(
                0xE73E,
                (right - 28.0 * k, top, right - 12.0 * k, bottom),
                14.0,
                color,
            );
        }
    }

    fn weather_now(&mut self, top: f32, glyph: u16, temp: &str, condition: &str, feels: &str) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        let color = self.ctx.text_fg;
        self.glyph(
            glyph,
            (left, top + 5.8 * k, left + 47.6 * k, top + 53.8 * k),
            47.6,
            color,
        );
        let temp_left = left + 61.6 * k;
        let temp_right = temp_left + self.width(temp, 50.4, REGULAR);
        self.text(
            temp,
            (temp_left, top, temp_right + 2.0 * k, top + 59.5 * k),
            50.4,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Text,
        );
        let text_left = temp_right + 12.0 * k;
        self.text(
            condition,
            (text_left, top + 9.5 * k, right, top + 30.0 * k),
            14.0,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Text,
        );
        self.text(
            feels,
            (text_left, top + 30.5 * k, right, top + 48.0 * k),
            12.6,
            REGULAR,
            TextAlign::Start,
            GalleryInk::Sub,
        );
    }

    fn weather_stats(&mut self, top: f32, cells: &[(String, String)]) {
        let k = self.k;
        let left = self.left;
        self.separator(top);
        self.separator(top + 73.6 * k);
        let col_w = (self.right - left - 16.0 * k) / 3.0;
        for (index, (label, value)) in cells.iter().take(3).enumerate() {
            let l = left + index as f32 * (col_w + 8.0 * k);
            self.text(
                label,
                (l, top + 16.0 * k, l + col_w, top + 33.0 * k),
                12.6,
                REGULAR,
                TextAlign::Start,
                GalleryInk::Sub,
            );
            self.text(
                value,
                (l, top + 39.3 * k, l + col_w, top + 59.6 * k),
                14.0,
                SEMI,
                TextAlign::Start,
                GalleryInk::Text,
            );
        }
    }

    fn weather_days(&mut self, top: f32, rows: &[(u16, String, String)]) {
        let k = self.k;
        let (left, right) = (self.left, self.right);
        for (index, (glyph, day, range)) in rows.iter().enumerate() {
            let line = (
                top + index as f32 * 46.0 * k,
                top + (index + 1) as f32 * 46.0 * k,
            );
            let color = d2d_rgba(self.ctx.blue, 1.0);
            self.glyph(*glyph, (left, line.0, left + 22.0 * k, line.1), 22.0, color);
            let range_left = self.trailing(range, right, line, 14.0, SEMI, GalleryInk::Text);
            self.text(
                day,
                (left + 32.0 * k, line.0, range_left - 10.0 * k, line.1),
                14.0,
                REGULAR,
                TextAlign::Start,
                GalleryInk::Text,
            );
        }
    }
}

/// Paints `item` at `y` and advances `y` by its height plus `gap`.
pub(crate) fn paint_gallery_item(
    d2d: &mut DcD2d,
    ctx: &TeamBPaintCtx<'_>,
    y: &mut i32,
    item: &GalleryItem,
    gap: f32,
) {
    let k = ctx.dpi;
    let top = *y as f32;
    let height_px = item_height_px(item, k, ctx.content_w);
    let height = height_px as f32;
    let mut p = Pen {
        d2d,
        ctx,
        k,
        left: ctx.pad_f,
        right: ctx.pad_f + ctx.content_wf,
    };
    let (left, right) = (p.left, p.right);

    match item {
        GalleryItem::Surface(_) => {}
        GalleryItem::Head {
            glyph,
            tone,
            title,
            right: right_text,
            select,
        } => p.head(
            top,
            *glyph,
            *tone,
            title,
            right_text.as_deref(),
            select.as_ref(),
        ),
        GalleryItem::Spread {
            left: run,
            right: trailing,
            ..
        } => {
            let run_right = match trailing {
                Some(t) => {
                    p.trailing(
                        &t.text,
                        right,
                        (top, top + height),
                        t.size,
                        weight(t.semibold),
                        t.ink,
                    ) - 10.0 * k
                }
                None => right,
            };
            p.text(
                &run.text,
                (left, top, run_right, top + height),
                run.size,
                weight(run.semibold),
                TextAlign::Start,
                run.ink,
            );
        }
        GalleryItem::Market {
            badge,
            title,
            title_size,
            subtitle,
            right: run,
        } => p.market(
            top,
            height,
            badge.as_ref(),
            title,
            *title_size,
            subtitle,
            run,
        ),
        GalleryItem::Range {
            low_label,
            low,
            high_label,
            high,
        } => {
            for (label, value, align) in [
                (low_label, low, TextAlign::Start),
                (high_label, high, TextAlign::Right),
            ] {
                p.text(
                    label,
                    (left, top, right, top + 19.0 * k),
                    12.6,
                    REGULAR,
                    align,
                    GalleryInk::Sub,
                );
                p.text(
                    value,
                    (left, top + 20.3 * k, right, top + 40.6 * k),
                    14.0,
                    SEMI,
                    align,
                    GalleryInk::Text,
                );
            }
        }
        GalleryItem::Area { values, color } => p.area(top, values, *color),
        GalleryItem::Quotes(rows) => p.quotes(top, rows),
        GalleryItem::Converter {
            id,
            value,
            unit,
            output,
        } => p.converter(top, *id, value, unit, output),
        GalleryItem::Bars {
            values,
            labels,
            axis,
            id_base,
        } => p.bars(top, values, labels, axis, *id_base),
        GalleryItem::Shares { title, rows } => p.shares(top, title, rows),
        GalleryItem::Heat { levels } => p.heat(top, levels),
        GalleryItem::Commit { sha, subject } => {
            let bar = d2d_rgba(ctx.palette.border_rgb, 1.0);
            p.d2d
                .fill_rrect(left, top, left + 2.0 * k, top + height, 0.0, bar);
            let text_left = left + COMMIT_INSET * k;
            p.text(
                sha,
                (text_left, top + 2.0 * k, right, top + 22.6 * k),
                14.0,
                SEMI,
                TextAlign::Start,
                GalleryInk::Tint(ctx.blue),
            );
            p.wrapped(subject, (text_left, top + 23.3 * k, right, top + height));
        }
        GalleryItem::Mail {
            id,
            from,
            time,
            subject,
            body,
            expanded,
        } => p.mail(
            top,
            height,
            *id,
            from,
            time,
            subject,
            body.as_deref().filter(|b| *expanded && !b.is_empty()),
        ),
        GalleryItem::SelectRow { label, select } => {
            p.text(
                label,
                (
                    left,
                    top,
                    right - (select.width + 8.0) * k,
                    top + SELECT_HEIGHT * k,
                ),
                14.0,
                REGULAR,
                TextAlign::Start,
                GalleryInk::Text,
            );
            p.select(select, top);
        }
        GalleryItem::Check { id, label, checked } => p.check(top, *id, label, *checked),
        GalleryItem::Button { id, label, pressed } => p.button(top, *id, label, *pressed),
        GalleryItem::WeatherNow {
            glyph,
            temp,
            condition,
            feels,
        } => p.weather_now(top, *glyph, temp, condition, feels),
        GalleryItem::WeatherStats(cells) => p.weather_stats(top, cells),
        GalleryItem::WeatherDays(rows) => p.weather_days(top, rows),
        GalleryItem::Message(text) => p.wrapped(text, (left, top, right, top + height)),
    }
    *y += height_px + (gap * k).round() as i32;
}
