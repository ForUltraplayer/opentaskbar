#![allow(clippy::undocumented_unsafe_blocks, clippy::too_many_arguments)]
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES1, ID2D1PathGeometry, ID2D1StrokeStyle,
};
use windows_numerics::Vector2;

use crate::atmosphere::{DayArcPhase, FocusMood, SurfaceAtmosphere};
use crate::flyout::*;
use opentaskbar_widgets::media_ambient::AmbientPalette;

/// Gradient stops for the Team B panel surface: the exempt scene washes keep
/// their `AmbientPalette` sky, everything else derives from the palette.
fn team_b_surface_stops(
    spec: &FlyoutSpec,
    scene: Option<(SurfaceAtmosphere, AmbientPalette)>,
    pal: &opentaskbar_design::Palette,
) -> [(f32, Rgb); 3] {
    let _ = spec;
    if let Some((_, sky)) = scene {
        let wash = |rgb: Rgb| crate::atmosphere::lerp_rgb(pal.surface, rgb, 0.12);
        return [
            (0.0, wash(sky.colors[0])),
            (0.52, wash(sky.colors[1])),
            (1.0, wash(sky.colors[2])),
        ];
    }
    // Stock panels: a quiet vertical lift from the popup surface to the
    // elevated tile colour, so theme packs and accent overrides carry through.
    [(0.0, pal.surface), (0.52, pal.surface), (1.0, pal.elevated)]
}

fn team_b_surface_alpha(glass_mode: bool, glass_tint_alpha: f32) -> f32 {
    if glass_mode {
        glass_tint_alpha.clamp(0.0, 0.65)
    } else {
        1.0
    }
}

/// Paints the full-card surface for redesigned Team B panels: the exempt scene
/// washes keep their `AmbientPalette` sky, every other panel lifts from the
/// themed popup surface to the elevated tile colour.
pub(crate) fn paint_team_b_surface(
    d2d: &DcD2d,
    wf: f32,
    hf: f32,
    radius: f32,
    spec: &FlyoutSpec,
    border: BorderStyle,
    use_spatial_glass: bool,
    system_colors: Option<(Rgb, Rgb)>,
    true_black: bool,
    pal: &opentaskbar_design::Palette,
    scene: Option<(SurfaceAtmosphere, AmbientPalette)>,
) {
    if let Some((_, base)) = system_colors {
        let bg = d2d_rgba(base, 1.0);
        if use_spatial_glass {
            d2d.clear(d2d_rgba((0, 0, 0), 0.0));
            d2d.fill_rrect(0.0, 0.0, wf, hf, radius, bg);
        } else {
            d2d.clear(bg);
        }
        return;
    }
    if true_black {
        let bg = d2d_rgba((0, 0, 0), 1.0);
        if use_spatial_glass {
            d2d.clear(d2d_rgba((0, 0, 0), 0.0));
            d2d.fill_rrect(0.0, 0.0, wf, hf, radius, bg);
        } else {
            d2d.clear(bg);
        }
        return;
    }

    let stops = team_b_surface_stops(spec, scene, pal);
    let alpha = team_b_surface_alpha(border.glass_mode, border.glass_tint_alpha);
    let d2d_stops: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|&(position, rgb)| D2D1_GRADIENT_STOP {
            position,
            color: d2d_rgba(rgb, alpha),
        })
        .collect();

    // Vertical gradient: the panel reads as a lit surface above a settled base.
    let start = Vector2 {
        X: wf * 0.5,
        Y: 0.0,
    };
    let end = Vector2 { X: wf * 0.5, Y: hf };

    if use_spatial_glass {
        d2d.clear(d2d_rgba((0, 0, 0), 0.0));
    } else {
        d2d.clear(d2d_rgba(stops[2].1, alpha));
    }

    unsafe {
        let target = d2d.target();
        if let Ok(collection) =
            target.CreateGradientStopCollection(&d2d_stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            && let Ok(brush) = target.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: start,
                    endPoint: end,
                },
                None,
                &collection,
            )
        {
            if use_spatial_glass {
                target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: d2d_rect(0.0, 0.0, wf, hf),
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &brush,
                );
            } else {
                target.FillRectangle(&d2d_rect(0.0, 0.0, wf, hf), &brush);
            }
        }
    }
}

pub(crate) struct TeamBPaintCtx<'a> {
    pub(crate) dpi: f32,
    pub(crate) is_dark: bool,
    pub(crate) pad: i32,
    pub(crate) pad_f: f32,
    pub(crate) content_w: i32,
    pub(crate) content_wf: f32,
    pub(crate) hovered_id: Option<u32>,
    pub(crate) focused_id: Option<u32>,
    pub(crate) editing: Option<&'a (u32, String)>,
    pub(crate) system_ink: Option<Rgb>,
    pub(crate) text_fg: D2D1_COLOR_F,
    pub(crate) sub_fg: D2D1_COLOR_F,
    pub(crate) line_col: D2D1_COLOR_F,
    pub(crate) well_bg: D2D1_COLOR_F,
    pub(crate) btn_bg: D2D1_COLOR_F,
    pub(crate) btn_hover_bg: D2D1_COLOR_F,
    pub(crate) card_r: f32,
    pub(crate) pill_r: f32,
    /// Palette accents shared by every Team B block, so no private colour ramp
    /// survives beside the theme tokens.
    pub(crate) blue: Rgb,
    pub(crate) mint: Rgb,
    pub(crate) amber: Rgb,
    /// Authored on-accent ink, resolved once per paint context instead of
    /// locking the global theme for every call.
    pub(crate) accent_text: Option<opentaskbar_design::tokens::Rgba>,
    /// Resolved palette, so on-accent foregrounds and hairlines stay themed.
    pub(crate) palette: opentaskbar_design::Palette,
}

impl<'a> TeamBPaintCtx<'a> {
    pub(crate) fn new(
        dpi: f32,
        is_dark: bool,
        pad: i32,
        content_w: i32,
        hovered_id: Option<u32>,
        focused_id: Option<u32>,
        editing: Option<&'a (u32, String)>,
        system_ink: Option<Rgb>,
        pal: &opentaskbar_design::Palette,
    ) -> Self {
        let sf = |v: f32| v * dpi;
        let text_rgb = system_ink.unwrap_or(pal.text_primary);
        let sub_rgb = system_ink.unwrap_or(pal.text_secondary);
        Self {
            dpi,
            is_dark,
            pad,
            pad_f: pad as f32,
            content_w,
            content_wf: content_w as f32,
            hovered_id,
            focused_id,
            editing,
            system_ink,
            text_fg: d2d_rgba(text_rgb, 1.0),
            sub_fg: d2d_rgba(sub_rgb, 1.0),
            line_col: d2d_rgba(pal.sep_rgb, 1.0),
            well_bg: d2d_rgba(pal.canvas, 1.0),
            btn_bg: d2d_rgba(pal.elevated, 1.0),
            btn_hover_bg: d2d_rgba(pal.hover, 1.0),
            card_r: sf(10.0),
            pill_r: sf(8.0),
            // General flyout interaction follows the theme accent; `WidgetBlue`
            // stays a widget/chart series role instead of redefining buttons,
            // selection and focus.
            blue: pal.accent,
            mint: pal.success,
            amber: pal.warning,
            accent_text: opentaskbar_design::active_accent_text(),
            palette: *pal,
        }
    }

    #[inline]
    fn sf(&self, v: f32) -> f32 {
        v * self.dpi
    }

    #[inline]
    fn s(&self, v: f32) -> i32 {
        (v * self.dpi).round() as i32
    }

    pub(crate) fn is_hot(&self, id: u32) -> bool {
        self.hovered_id == Some(id) || self.focused_id == Some(id)
    }

    /// Accent colour for a block. Callers pass palette colours, so this only
    /// applies the forced-colour ink override and never re-tints by polarity.
    pub(crate) fn accent_color(&self, rgb: Rgb, alpha: f32) -> D2D1_COLOR_F {
        if let Some(ink) = self.system_ink {
            return d2d_rgba(ink, alpha);
        }
        d2d_rgba(rgb, alpha)
    }

    /// Foreground that stays legible on `fill` (an actual painted accent/tint,
    /// not necessarily the palette accent). The authored `AccentText` is
    /// honoured when it meets the contrast target.
    ///
    /// Forced high contrast paints every accent fill with the system ink, so
    /// there the foreground is the maximum-contrast counterpart of that ink and
    /// the authored theme text is deliberately ignored.
    pub(crate) fn on_fill_fg(&self, fill: Rgb) -> D2D1_COLOR_F {
        let (fill, preferred) = match self.system_ink {
            Some(ink) => (
                opentaskbar_design::tokens::Rgba::from_rgb(ink.0, ink.1, ink.2),
                None,
            ),
            None => (
                opentaskbar_design::tokens::Rgba::from_rgb(fill.0, fill.1, fill.2),
                self.accent_text,
            ),
        };
        let fg = fill.best_foreground(preferred, 4.5);
        d2d_rgba((fg.r, fg.g, fg.b), 1.0)
    }

    pub(crate) fn draw_flyout_header(
        &self,
        d2d: &mut DcD2d,
        glyph: u16,
        title: &str,
        subtitle: Option<&str>,
        bounds: (f32, f32, f32, f32),
    ) {
        let (left, top, right, bottom) = bounds;
        let icon = self.sf(16.0);
        let title_bottom = if subtitle.is_some() {
            top + self.sf(22.0)
        } else {
            bottom
        };
        if let Some(ch) = char::from_u32(u32::from(glyph)) {
            d2d.draw_glyph(
                ch,
                d2d_rect(left, top, left + icon, title_bottom),
                icon,
                self.text_fg,
            );
        }
        let start = left + icon + self.sf(8.0);
        d2d.draw_text(
            title,
            d2d_rect(start, top, right, title_bottom),
            self.sf(14.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Start,
            self.text_fg,
            false,
        );
        if let Some(sub) = subtitle {
            d2d.draw_text(
                sub,
                d2d_rect(start, title_bottom, right, bottom),
                self.sf(11.5),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                self.sub_fg,
                false,
            );
        }
    }

    pub(crate) fn draw_primary_button(
        &self,
        d2d: &mut DcD2d,
        bounds: (f32, f32, f32, f32),
        tone: Option<Rgb>,
        disabled: bool,
        hovered: bool,
    ) -> D2D1_COLOR_F {
        let base = tone.unwrap_or(self.palette.accent);
        let fill = if hovered && !disabled {
            let mix = |a: u8, b: u8| ((u16::from(a) * 9 + u16::from(b)) / 10) as u8;
            let ink = self.palette.text_primary;
            (mix(base.0, ink.0), mix(base.1, ink.1), mix(base.2, ink.2))
        } else {
            base
        };
        let alpha = if disabled { 0.45 } else { 1.0 };
        let bg = self.accent_color(fill, alpha);
        let (left, top, right, bottom) = bounds;
        d2d.fill_rrect(left, top, right, bottom, (bottom - top) * 0.5, bg);
        D2D1_COLOR_F {
            a: alpha,
            ..self.on_fill_fg(fill)
        }
    }

    pub(crate) fn draw_selected_row(
        &self,
        d2d: &mut DcD2d,
        bounds: (f32, f32, f32, f32),
        alpha: f32,
    ) {
        let (left, top, right, bottom) = bounds;
        d2d.fill_rrect(
            left,
            top,
            right,
            bottom,
            self.pill_r,
            self.accent_color(
                self.palette.accent,
                alpha * if self.is_dark { 0.16 } else { 0.10 },
            ),
        );
    }

    fn create_stroke_style(&self, d2d: &DcD2d, round: bool) -> Option<ID2D1StrokeStyle> {
        let cap = if round {
            D2D1_CAP_STYLE_ROUND
        } else {
            D2D1_CAP_STYLE_FLAT
        };
        let props = D2D1_STROKE_STYLE_PROPERTIES1 {
            startCap: cap,
            endCap: cap,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 4.0,
            ..Default::default()
        };
        unsafe {
            d2d.factory()
                .CreateStrokeStyle(&props, None)
                .ok()
                .map(Into::into)
        }
    }

    fn stroke_polyline(
        &self,
        d2d: &DcD2d,
        pts: &[Vector2],
        color: D2D1_COLOR_F,
        width: f32,
        round: bool,
    ) {
        if pts.len() < 2 {
            return;
        }
        unsafe {
            let Ok(geom) = d2d.factory().CreatePathGeometry() else {
                return;
            };
            let path: ID2D1PathGeometry = geom.into();
            let Ok(sink) = path.Open() else {
                return;
            };
            sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
            for &pt in &pts[1..] {
                sink.AddLine(pt);
            }
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            let Ok(brush) = d2d.target().CreateSolidColorBrush(&color, None) else {
                return;
            };
            let style = self.create_stroke_style(d2d, round);
            d2d.target()
                .DrawGeometry(&path, &brush, width, style.as_ref());
        }
    }
}

/// Paints a Team B `ButtonBar` using the exact HTML button tokens.
pub(crate) fn paint_team_b_button_bar(
    d2d: &mut DcD2d,
    ctx: &TeamBPaintCtx<'_>,
    y: &mut i32,
    buttons: &[FlyoutButton],
) {
    let h = ctx.s(TEAM_B_BUTTON_BAR_HEIGHT_DIPS);
    let hf = h as f32;
    let yf = *y as f32;
    let gap = ctx.s(TEAM_B_BUTTON_BAR_GAP_DIPS);
    let bw = button_bar_button_width(buttons, ctx.content_w, gap, ctx.dpi);
    let bwf = bw as f32;
    let pad_x = ctx.sf(10.0).min((bwf - ctx.sf(8.0)).max(0.0) * 0.5);

    for (i, button) in buttons.iter().enumerate() {
        let left = (ctx.pad + (i as i32) * (bw + gap)) as f32;
        let hovered = !button.disabled && ctx.is_hot(button.id);
        let alpha_mul = if button.disabled { 0.55 } else { 1.0 };

        let (fg, weight) = if button.primary {
            let fg = ctx.draw_primary_button(
                d2d,
                (left, yf, left + bwf, yf + hf),
                button.accent_override.or(button.tone),
                button.disabled,
                hovered,
            );
            (fg, DWRITE_FONT_WEIGHT_SEMI_BOLD)
        } else {
            let bg = if hovered {
                ctx.btn_hover_bg
            } else {
                ctx.btn_bg
            };
            let fill_col = D2D1_COLOR_F {
                a: bg.a * alpha_mul,
                ..bg
            };

            let fg_col = D2D1_COLOR_F {
                a: ctx.text_fg.a * alpha_mul,
                ..ctx.text_fg
            };
            d2d.fill_rrect(left, yf, left + bwf, yf + hf, hf * 0.5, fill_col);
            (fg_col, DWRITE_FONT_WEIGHT_MEDIUM)
        };

        if let Some(glyph) = button.glyph.and_then(|g| char::from_u32(u32::from(g))) {
            let icon_w = ctx.sf(14.0);
            let gap_w = ctx.sf(6.0);
            let text_w = d2d
                .measure_text_width(&button.label, ctx.sf(13.5), weight, false)
                .min((bwf - pad_x * 2.0 - icon_w - gap_w).max(0.0));
            let start = left + ((bwf - icon_w - gap_w - text_w) * 0.5).max(pad_x);
            d2d.draw_glyph(
                glyph,
                d2d_rect(start, yf, start + icon_w, yf + hf),
                ctx.sf(14.0),
                fg,
            );
            d2d.draw_text(
                &button.label,
                d2d_rect(start + icon_w + gap_w, yf, left + bwf - pad_x, yf + hf),
                ctx.sf(13.5),
                weight,
                TextAlign::Start,
                fg,
                false,
            );
        } else {
            d2d.draw_text(
                &button.label,
                d2d_rect(left + pad_x, yf, left + bwf - pad_x, yf + hf),
                ctx.sf(13.5),
                weight,
                TextAlign::Center,
                fg,
                false,
            );
        }
    }
    *y += h + ctx.s(6.0);
}

/// Paints the redesigned CalendarGrid matching `#clock` in `flyouts.html`.
pub(crate) fn paint_team_b_calendar_grid(
    d2d: &mut DcD2d,
    ctx: &TeamBPaintCtx<'_>,
    y: &mut i32,
    year: i32,
    month: u32,
    weeks: CalendarWeeks,
    offset_px: i32,
    today: (i32, u32, u32),
    selected: Option<(i32, u32, u32)>,
    view: CalendarView,
    prev_month_id: u32,
    title_id: u32,
    next_month_id: u32,
    day_id_base: u32,
    marked_cells: u64,
    note_cells: u64,
    ics_cells: u64,
    labels: &[crate::flyout::CalendarLabel],
) {
    let nav_h = ctx.s(34.0);
    let btn_w = ctx.s(34.0);
    let left = ctx.pad;
    let right = ctx.pad + ctx.content_w;
    let nav_top = *y as f32;
    let nav_bot = (*y + nav_h) as f32;

    let nav_buttons = if crate::direction::direction().is_rtl() {
        [
            (prev_month_id, '\u{E76C}', right - btn_w, right),
            (next_month_id, '\u{E76B}', left, left + btn_w),
        ]
    } else {
        [
            (prev_month_id, '\u{E76B}', left, left + btn_w),
            (next_month_id, '\u{E76C}', right - btn_w, right),
        ]
    };
    for (id, glyph, bl, br) in nav_buttons {
        if ctx.is_hot(id) {
            d2d.fill_rrect(
                bl as f32,
                nav_top,
                br as f32,
                nav_bot,
                ctx.pill_r,
                ctx.btn_hover_bg,
            );
        }
        d2d.draw_glyph(
            glyph,
            d2d_rect(bl as f32, nav_top, br as f32, nav_bot),
            ctx.sf(15.0),
            ctx.sub_fg,
        );
    }

    // Switch the header and muted dates together at the midpoint in either direction.
    let (year, month) = if view == CalendarView::Days && offset_px != 0 {
        weeks.nearest(offset_px, ctx.s(calendar::ROW_DIP)).month()
    } else {
        (year, month)
    };
    let decade_start = (year / 10) * 10;
    let nav_title = match view {
        CalendarView::Days => telemetry::format_month_year(loc::language(), year, month),
        CalendarView::Months => year.to_string(),
        CalendarView::Years => format!("{decade_start}–{}", decade_start + 9),
    };
    let title_l = (left + btn_w + ctx.s(4.0)) as f32;
    let title_r = (right - btn_w - ctx.s(4.0)) as f32;
    if ctx.is_hot(title_id) {
        d2d.fill_rrect(
            title_l,
            nav_top,
            title_r,
            nav_bot,
            ctx.pill_r,
            ctx.btn_hover_bg,
        );
    }
    d2d.draw_text(
        &nav_title,
        d2d_rect(title_l, nav_top, title_r, nav_bot),
        ctx.sf(14.0),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Center,
        ctx.text_fg,
        true,
    );
    *y += nav_h + ctx.s(16.0);

    match view {
        CalendarView::Days => {
            let order = calendar_weekday_order(weeks.first_weekday());
            let wd_h = ctx.s(32.0);
            let grid = calendar::DayGrid::new(
                weeks,
                day_id_base,
                ctx.pad,
                *y + wd_h,
                ctx.content_w,
                ctx.dpi,
            );
            let cell_w = grid.cell_w;
            for (col, dow) in order.iter().enumerate() {
                let l = (ctx.pad + col as i32 * cell_w) as f32;
                let r = l + cell_w as f32;
                let lbl = weekday_short_label(*dow);
                d2d.draw_text(
                    &lbl,
                    d2d_rect(l, *y as f32, r, (*y + ctx.s(28.0)) as f32),
                    ctx.sf(12.6),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Center,
                    ctx.sub_fg,
                    false,
                );
            }
            *y += wd_h;

            let cell_h = grid.row_h;
            let circle_d = ctx.sf(36.0).min(cell_w as f32 - ctx.sf(2.0));
            let circle_r = circle_d * 0.5;
            let sel_bg = ctx.accent_color(ctx.blue, 1.0);
            let sel_ink = ctx.on_fill_fg(ctx.blue);
            let locale = loc::current_locale();

            let annotated = labels.iter().any(|label| !label.text.is_empty());
            let trailing = if crate::direction::direction().is_rtl() {
                -1.0
            } else {
                1.0
            };
            if offset_px != 0 {
                let clip = d2d_rect(
                    left as f32,
                    *y as f32,
                    right as f32,
                    grid.bounds.bottom as f32,
                );
                // SAFETY: only the day rows move. The matching pop below leaves
                // the weekdays and notes outside this nested clip.
                unsafe {
                    d2d.target().PushAxisAlignedClip(
                        &clip,
                        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                };
            }
            let cells = if offset_px == 0 {
                calendar::DAYS
            } else {
                CalendarWeeks::CELLS
            };
            for cell in 0..cells as i32 {
                let Some((cy, cm, cd)) = weeks.date(cell as u32) else {
                    continue;
                };
                let in_month = (cy, cm) == (year, month);
                let row = cell / 7;
                let col = cell % 7;
                let id = day_id_base + cell as u32;
                let is_sel = selected.map_or((cy, cm, cd) == today, |sel| sel == (cy, cm, cd));
                let is_today_unsel = (cy, cm, cd) == today && !is_sel;
                let is_hov = ctx.is_hot(id);

                let cx = (ctx.pad + col * cell_w) as f32 + cell_w as f32 * 0.5;
                // Annotations are indexed by day of the displayed month, so
                // adjacent-month cells must not pick up a neighbour's label.
                let label = if in_month {
                    labels.get(cd as usize - 1).copied().unwrap_or_default()
                } else {
                    crate::flyout::CalendarLabel::default()
                };
                let cell_top = (*y + row * cell_h - offset_px) as f32;
                let cy_px = cell_top + ctx.sf(18.0);
                let lunar = opentaskbar_core::l10n_format::chinese_lunar_date(locale, cy, cm, cd);
                // Holiday captions already carry the lunar text, so a separate
                // lunar sub-line would duplicate it.
                let lunar = lunar.filter(|_| !annotated);
                let (left, right) = (cx - circle_r, cx + circle_r);
                let (top, bottom) = (cy_px - circle_r, cy_px + circle_r);

                if annotated && (is_sel || is_hov) {
                    let half = (cell_w as f32 * 0.5 - ctx.sf(2.0)).min(ctx.sf(21.0));
                    d2d.fill_rrect(
                        cx - half,
                        cell_top,
                        cx + half,
                        cell_top + ctx.sf(36.0),
                        ctx.card_r,
                        if is_sel { sel_bg } else { ctx.btn_hover_bg },
                    );
                } else if lunar.is_some() {
                    // A two-line tile uses the same 36 DIP hit target as a
                    // one-line date. Keep its lower corners wide enough for a
                    // leap-month name.
                    if is_sel || is_hov {
                        let fill = if is_sel { sel_bg } else { ctx.btn_hover_bg };
                        d2d.fill_rrect(left, top, right, bottom, ctx.card_r, fill);
                    } else if is_today_unsel {
                        d2d.stroke_rrect(
                            left,
                            top,
                            right,
                            bottom,
                            ctx.card_r,
                            ctx.accent_color(ctx.blue, 0.55),
                            ctx.sf(1.2),
                        );
                    }
                } else if is_sel {
                    d2d.fill_circle(cx, cy_px, circle_r, sel_bg);
                } else if is_hov {
                    d2d.fill_circle(cx, cy_px, circle_r, ctx.btn_hover_bg);
                } else if is_today_unsel {
                    d2d.stroke_circle(
                        cx,
                        cy_px,
                        circle_r - ctx.sf(0.75),
                        ctx.accent_color(ctx.blue, 0.55),
                        ctx.sf(1.2),
                    );
                }

                let muted = !in_month && !is_sel && !is_today_unsel && !is_hov;
                let fg = if is_sel {
                    sel_ink
                } else if muted && ctx.system_ink.is_none() {
                    D2D1_COLOR_F {
                        a: if ctx.is_dark { 0.71 } else { 0.64 },
                        ..ctx.text_fg
                    }
                } else {
                    ctx.text_fg
                };
                let weight = if is_sel || is_today_unsel {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                };
                let ds = cd.to_string();
                let date_bottom = if let Some(lunar) = lunar {
                    let line = lunar.grid_label();
                    d2d.draw_text(
                        line,
                        d2d_rect(left, cy_px, right, bottom - ctx.sf(1.0)),
                        ctx.sf(if line.chars().count() > 2 { 10.0 } else { 11.0 }),
                        DWRITE_FONT_WEIGHT_NORMAL,
                        TextAlign::Center,
                        if is_sel || ctx.is_dark || muted {
                            fg
                        } else {
                            ctx.sub_fg
                        },
                        false,
                    );
                    cy_px + ctx.sf(3.0)
                } else {
                    bottom
                };
                d2d.draw_text(
                    &ds,
                    if annotated {
                        // Annotated cells lift the number to the cell top and
                        // reserve the lower half for the holiday caption.
                        let ny = cell_top + ctx.sf(10.0);
                        d2d_rect(cx - circle_r, ny - circle_r, cx + circle_r, ny + circle_r)
                    } else {
                        d2d_rect(left, top, right, date_bottom)
                    },
                    ctx.sf(13.5),
                    weight,
                    TextAlign::Center,
                    fg,
                    true,
                );

                let accent = ctx.accent_color(ctx.blue, 1.0);
                if !label.text.is_empty() {
                    let caption = if label.text.chars().count() > 4 {
                        "◆"
                    } else {
                        label.text
                    };
                    d2d.draw_text(
                        caption,
                        d2d_rect(
                            cx - cell_w as f32 * 0.5,
                            cell_top + ctx.sf(18.0),
                            cx + cell_w as f32 * 0.5,
                            cell_top + ctx.sf(34.0),
                        ),
                        ctx.sf(if caption.chars().count() >= 4 {
                            9.0
                        } else {
                            10.5
                        }),
                        DWRITE_FONT_WEIGHT_NORMAL,
                        TextAlign::Center,
                        if is_sel {
                            sel_ink
                        } else if label.highlighted {
                            accent
                        } else {
                            ctx.sub_fg
                        },
                        false,
                    );
                }
                if !label.badge.is_empty() {
                    let bx = cx + trailing * ctx.sf(14.0);
                    d2d.draw_text(
                        label.badge,
                        d2d_rect(
                            bx - ctx.sf(6.0),
                            cell_top + ctx.sf(2.0),
                            bx + ctx.sf(6.0),
                            cell_top + ctx.sf(15.0),
                        ),
                        ctx.sf(9.5),
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        TextAlign::Center,
                        if annotated && is_sel {
                            sel_ink
                        } else {
                            ctx.text_fg
                        },
                        false,
                    );
                }
                let marked = (note_cells | marked_cells | ics_cells) & (1u64 << cell) != 0;
                if marked {
                    let dot_r = ctx.sf(2.0);
                    let (dot_x, dot_y) = if annotated {
                        (cx - trailing * ctx.sf(14.0), cell_top + ctx.sf(9.0))
                    } else if lunar.is_some() {
                        (right - ctx.sf(5.0), top + ctx.sf(6.0))
                    } else {
                        (cx, bottom - ctx.sf(4.0))
                    };
                    d2d.fill_circle(dot_x, dot_y, dot_r, fg);
                }
            }
            if offset_px != 0 {
                // SAFETY: balances the clip enclosing the moving day rows.
                unsafe { d2d.target().PopAxisAlignedClip() };
            }
            *y = grid.bounds.bottom - ctx.s(4.0) + ctx.s(10.0);
        }
        CalendarView::Months | CalendarView::Years => {
            let total_h = ctx.s(32.0) + 5 * ctx.s(40.0) - ctx.s(4.0);
            let tile_w = ctx.content_w / 4;
            let tile_h = total_h / 3;
            for idx in 0..12i32 {
                let row = idx / 4;
                let col = idx % 4;
                let id = day_id_base + idx as u32;
                let l = (ctx.pad + col * tile_w) as f32 + ctx.sf(4.0);
                let t = (*y + row * tile_h) as f32 + ctx.sf(4.0);
                let r = (ctx.pad + (col + 1) * tile_w) as f32 - ctx.sf(4.0);
                let b = (*y + (row + 1) * tile_h) as f32 - ctx.sf(4.0);

                let (label, is_current, in_range) = if view == CalendarView::Months {
                    let m = (idx + 1) as u32;
                    let short: String = telemetry::month_name(m).chars().take(3).collect();
                    (short, year == today.0 && m == today.1, true)
                } else {
                    let yr = decade_start - 1 + idx;
                    (
                        yr.to_string(),
                        yr == today.0,
                        (decade_start..decade_start + 10).contains(&yr),
                    )
                };

                if is_current {
                    d2d.fill_rrect(l, t, r, b, ctx.card_r, ctx.accent_color(ctx.blue, 1.0));
                } else if ctx.is_hot(id) {
                    d2d.fill_rrect(l, t, r, b, ctx.card_r, ctx.btn_hover_bg);
                } else {
                    d2d.fill_rrect_bordered(l, t, r, b, ctx.card_r, ctx.btn_bg, ctx.line_col, 1.0);
                }
                let fg = if is_current {
                    ctx.on_fill_fg(ctx.blue)
                } else if in_range {
                    ctx.text_fg
                } else {
                    ctx.sub_fg
                };
                d2d.draw_text(
                    &label,
                    d2d_rect(l, t, r, b),
                    ctx.sf(13.0),
                    if is_current {
                        DWRITE_FONT_WEIGHT_SEMI_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_MEDIUM
                    },
                    TextAlign::Center,
                    fg,
                    true,
                );
            }
            *y += total_h + ctx.s(10.0);
        }
    }
}

/// Paints a redesigned Team B block and advances `y`. Returns `true` if `block` was handled.
pub(crate) fn paint_team_b_block(
    d2d: &mut DcD2d,
    ctx: &TeamBPaintCtx<'_>,
    y: &mut i32,
    block: &FlyoutBlock,
) -> bool {
    let yf = *y as f32;
    let pad_f = ctx.pad_f;
    let content_wf = ctx.content_wf;
    let right_f = pad_f + content_wf;

    match block {
        FlyoutBlock::Gallery { item, gap } => {
            super::gallery::paint_gallery_item(d2d, ctx, y, item, *gap);
            true
        }
        FlyoutBlock::HeaderBar {
            glyph,
            glyph_color: _,
            title,
            right_text,
            right_text_color,
            action_id,
            action_glyph,
        } => {
            let row_h = ctx.s(if action_id.is_some() { 34.0 } else { 24.0 });
            let row_hf = row_h as f32;
            let mut title_right = right_f;
            if let (Some(aid), Some(ag)) = (*action_id, *action_glyph) {
                let sz = ctx.sf(34.0);
                let bl = right_f - sz;
                let bt = yf + (row_hf - sz) * 0.5;
                if ctx.is_hot(aid) {
                    d2d.fill_rrect(bl, bt, right_f, bt + sz, ctx.pill_r, ctx.btn_hover_bg);
                }
                let ach = char::from_u32(u32::from(ag)).unwrap_or('\u{E710}');
                d2d.draw_glyph(
                    ach,
                    d2d_rect(bl, bt, right_f, bt + sz),
                    ctx.sf(15.0),
                    ctx.sub_fg,
                );
                title_right = bl - ctx.sf(8.0);
            } else if let Some(rt) = right_text {
                let rt_w = d2d
                    .measure_text_width(rt, ctx.sf(13.2), DWRITE_FONT_WEIGHT_NORMAL, true)
                    .max(ctx.sf(32.0));
                let rt_fg = right_text_color.map_or(ctx.sub_fg, |rgb| ctx.accent_color(rgb, 1.0));
                d2d.draw_text(
                    rt,
                    d2d_rect(right_f - rt_w - ctx.sf(4.0), yf, right_f, yf + row_hf),
                    ctx.sf(13.2),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Right,
                    rt_fg,
                    true,
                );
                title_right = right_f - rt_w - ctx.sf(10.0);
            }
            ctx.draw_flyout_header(
                d2d,
                *glyph,
                title,
                None,
                (pad_f, yf, title_right, yf + row_hf),
            );
            *y += header_bar_height_px(action_id.is_some(), ctx.dpi);
            true
        }

        FlyoutBlock::ClockHero {
            time_text,
            date_text,
            today_id,
            today_label,
        } => {
            let h = ctx.s(62.0);
            let hf = h as f32;
            let bw = ctx.sf(68.0);
            let bh = ctx.sf(36.0);
            let bl = right_f - bw;
            let bt = yf + (hf - bh) * 0.5;
            let hot = ctx.is_hot(*today_id);
            d2d.fill_rrect_bordered(
                bl,
                bt,
                right_f,
                bt + bh,
                ctx.pill_r,
                if hot { ctx.btn_hover_bg } else { ctx.btn_bg },
                ctx.line_col,
                1.0,
            );
            d2d.draw_text(
                today_label,
                d2d_rect(bl + ctx.sf(4.0), bt, right_f - ctx.sf(4.0), bt + bh),
                ctx.sf(13.5),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Center,
                ctx.text_fg,
                false,
            );
            let text_right = bl - ctx.sf(10.0);
            d2d.draw_text(
                time_text,
                d2d_rect(pad_f, yf - ctx.sf(2.0), text_right, yf + ctx.sf(42.0)),
                ctx.sf(36.4),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Start,
                ctx.text_fg,
                true,
            );
            d2d.draw_text(
                date_text,
                d2d_rect(pad_f, yf + ctx.sf(42.0), text_right, yf + hf),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.sub_fg,
                false,
            );
            *y += h + ctx.s(16.0);
            true
        }

        FlyoutBlock::StopwatchHero {
            whole,
            fraction,
            elapsed_cs,
            accent,
        } => {
            let h = ctx.s(78.0);
            let hf = h as f32;
            let dial_d = ctx.sf(78.0);
            let dial_r = dial_d * 0.5;
            let cx = right_f - dial_r;
            let cy = yf + dial_r;

            // Left: split MM:SS + smaller blue ,CC / .CC on matching baseline
            let text_right = cx - dial_r - ctx.sf(10.0);
            let max_px = ctx.sf(48.0);
            let run_w = d2d.measure_text_width(whole, max_px, DWRITE_FONT_WEIGHT_SEMI_BOLD, true)
                + d2d.measure_text_width(
                    fraction,
                    max_px * 0.63,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    true,
                );
            let main_px =
                max_px * ((text_right - pad_f - ctx.sf(2.0)) / run_w.max(1.0)).clamp(0.1, 1.0);
            let frac_px = main_px * 0.63;
            let whole_w =
                d2d.measure_text_width(whole, main_px, DWRITE_FONT_WEIGHT_SEMI_BOLD, true);
            d2d.draw_text(
                whole,
                d2d_rect(pad_f, yf, text_right, yf + hf),
                main_px,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Start,
                ctx.text_fg,
                true,
            );
            let drop = (main_px - frac_px) * 0.36;
            d2d.draw_text(
                fraction,
                d2d_rect(pad_f + whole_w, yf + drop, text_right, yf + hf + drop),
                frac_px,
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Start,
                ctx.accent_color(*accent, 1.0),
                true,
            );

            // Right: 78x78 dial matching `stopwatch-fixed.html` (FIXED 60 TICKS)
            let dial_fill = if ctx.is_dark {
                d2d_rgba((0x20, 0x2d, 0x3b), 1.0)
            } else {
                d2d_rgba((0xe4, 0xec, 0xf6), 1.0)
            };
            d2d.fill_circle(cx, cy, ctx.sf(32.5), dial_fill);

            let tick_rgb = if ctx.is_dark {
                (0x9f, 0xbb, 0xde)
            } else {
                (0x4a, 0x67, 0x8a)
            };
            let round_style = ctx.create_stroke_style(d2d, true);
            unsafe {
                let target = d2d.target();
                if let (Ok(major_brush), Ok(minor_brush)) = (
                    target.CreateSolidColorBrush(&d2d_rgba(tick_rgb, 1.0), None),
                    target.CreateSolidColorBrush(&d2d_rgba(tick_rgb, 0.65), None),
                ) {
                    for i in 0..60u32 {
                        let major = i % 5 == 0;
                        let rad = (i as f32 * 6.0).to_radians();
                        let ux = rad.sin();
                        let uy = -rad.cos();
                        let r_outer = ctx.sf(39.0 - if major { 1.2 } else { 1.4 });
                        let r_inner = ctx.sf(39.0 - if major { 5.2 } else { 3.8 });
                        let p0 = Vector2 {
                            X: cx + ux * r_outer,
                            Y: cy + uy * r_outer,
                        };
                        let p1 = Vector2 {
                            X: cx + ux * r_inner,
                            Y: cy + uy * r_inner,
                        };
                        let sw = ctx.sf(if major { 1.7 } else { 1.2 });
                        let brush = if major { &major_brush } else { &minor_brush };
                        target.DrawLine(p0, p1, brush, sw, round_style.as_ref());
                    }
                }
            }

            // Needle: snaps to whole seconds under reduced motion, smooth otherwise
            let reduced = !FLYOUT_ANIMATIONS_ENABLED.load(Ordering::Relaxed);
            let deg = if reduced {
                ((elapsed_cs / 100) % 60) as f32 * 6.0
            } else {
                (elapsed_cs % 6000) as f32 * 0.06
            };
            let nrad = deg.to_radians();
            let nlen = ctx.sf(78.0 * 0.43);
            let needle_col = ctx.accent_color(*accent, 1.0);
            d2d.draw_line(
                cx,
                cy,
                cx + nrad.sin() * nlen,
                cy - nrad.cos() * nlen,
                needle_col,
                ctx.sf(2.0),
            );
            d2d.fill_circle(cx, cy, ctx.sf(4.0), needle_col);

            *y += h + ctx.s(16.0);
            true
        }

        FlyoutBlock::PomodoroHero {
            time_text,
            caption,
            accent,
        } => {
            let time_h = ctx.sf(56.0);
            d2d.draw_text(
                time_text,
                d2d_rect(pad_f, yf, right_f, yf + time_h),
                ctx.sf(49.0),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Center,
                ctx.text_fg,
                true,
            );
            let cap_top = yf + time_h + ctx.sf(9.0);
            d2d.draw_text(
                caption,
                d2d_rect(pad_f, cap_top, right_f, cap_top + ctx.sf(18.0)),
                ctx.sf(12.6),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Center,
                ctx.accent_color(*accent, 1.0),
                false,
            );
            *y += ctx.s(56.0) + ctx.s(9.0) + ctx.s(18.0) + ctx.s(16.0);
            true
        }

        FlyoutBlock::NotePaperEditor {
            id,
            value,
            placeholder,
            index_label,
            save_id,
            save_label,
            save_disabled,
            accent,
            ..
        } => {
            let total_h = note_paper_editor_height_px(value, ctx.dpi, ctx.content_w);
            let card_h = (total_h - ctx.s(16.0)) as f32;
            let paper_bg = if ctx.is_dark {
                d2d_rgba(*accent, 0.071)
            } else {
                d2d_rgba((0xff, 0xf3, 0xd6), 0.72)
            };
            d2d.fill_rrect(pad_f, yf, right_f, yf + card_h, ctx.sf(9.0), paper_bg);

            let inner_l = pad_f + ctx.sf(12.0);
            let inner_r = right_f - ctx.sf(12.0);
            let footer_h = ctx.sf(36.0);
            let footer_top = yf + card_h - ctx.sf(12.0) - footer_h;
            let body_top = yf + ctx.sf(12.0);
            let body_bot = (footer_top - ctx.sf(10.0)).max(body_top + ctx.sf(40.0));

            let active_buf = ctx
                .editing
                .filter(|(eid, _)| *eid == *id)
                .map(|(_, buf)| buf.as_str());
            let shown = active_buf.unwrap_or(value.as_str());
            if active_buf.is_some() {
                d2d.stroke_rrect(
                    inner_l - ctx.sf(4.0),
                    body_top - ctx.sf(2.0),
                    inner_r + ctx.sf(4.0),
                    body_bot + ctx.sf(2.0),
                    ctx.sf(4.0),
                    ctx.accent_color(ctx.blue, 0.85),
                    ctx.sf(1.5),
                );
            }
            let body_text_col = if shown.is_empty() {
                ctx.sub_fg
            } else if ctx.is_dark {
                d2d_rgba((0xff, 0xe8, 0xbe), 1.0)
            } else {
                ctx.text_fg
            };
            let display_str = if let Some(buf) = active_buf {
                format!("{buf}|")
            } else if shown.is_empty() {
                placeholder.clone()
            } else {
                shown.to_owned()
            };
            d2d.draw_wrapped_text(
                &display_str,
                d2d_rect(
                    inner_l + ctx.sf(2.0),
                    body_top + ctx.sf(2.0),
                    inner_r - ctx.sf(2.0),
                    body_bot,
                ),
                ctx.sf(13.5),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                body_text_col,
            );

            // Footer: left "Not 1 / 3", right Save button
            let btn_w = ctx.sf(72.0);
            let btn_l = inner_r - btn_w;
            d2d.draw_text(
                index_label,
                d2d_rect(
                    inner_l,
                    footer_top,
                    btn_l - ctx.sf(8.0),
                    footer_top + footer_h,
                ),
                ctx.sf(12.6),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.sub_fg,
                true,
            );
            let save_alpha = if *save_disabled { 0.55 } else { 1.0 };
            let save_hot = !*save_disabled && ctx.is_hot(*save_id);
            let save_bg = if save_hot {
                ctx.btn_hover_bg
            } else {
                ctx.btn_bg
            };
            d2d.fill_rrect_bordered(
                btn_l,
                footer_top,
                inner_r,
                footer_top + footer_h,
                ctx.pill_r,
                D2D1_COLOR_F {
                    a: save_bg.a * save_alpha,
                    ..save_bg
                },
                D2D1_COLOR_F {
                    a: ctx.line_col.a * save_alpha,
                    ..ctx.line_col
                },
                1.0,
            );
            d2d.draw_text(
                save_label,
                d2d_rect(
                    btn_l + ctx.sf(4.0),
                    footer_top,
                    inner_r - ctx.sf(4.0),
                    footer_top + footer_h,
                ),
                ctx.sf(13.5),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Center,
                ctx.accent_color(*accent, save_alpha),
                false,
            );
            *y += total_h;
            true
        }

        FlyoutBlock::SegmentedTabs { items, disabled } => {
            let well_h = ctx.sf(40.0);
            let alpha_mul = if *disabled { 0.82 } else { 1.0 };
            d2d.fill_rrect(pad_f, yf, right_f, yf + well_h, well_h * 0.5, ctx.btn_bg);
            if !items.is_empty() {
                let inner_l = pad_f + ctx.sf(4.0);
                let inner_r = right_f - ctx.sf(4.0);
                let tab_t = yf + ctx.sf(4.0);
                let tab_b = yf + well_h - ctx.sf(4.0);
                let gap = ctx.sf(4.0);
                let n = items.len() as f32;
                let item_w = ((inner_r - inner_l - gap * (n - 1.0).max(0.0)) / n).max(1.0);
                for (i, (id, label, active)) in items.iter().enumerate() {
                    let il = inner_l + i as f32 * (item_w + gap);
                    let ir = if i + 1 == items.len() {
                        inner_r
                    } else {
                        il + item_w
                    };
                    let hot = !*disabled && ctx.is_hot(*id);
                    if *active {
                        d2d.fill_rrect(
                            il,
                            tab_t,
                            ir,
                            tab_b,
                            (tab_b - tab_t) * 0.5,
                            ctx.accent_color(ctx.palette.accent, 1.0),
                        );
                    } else if hot {
                        d2d.fill_rrect(
                            il,
                            tab_t,
                            ir,
                            tab_b,
                            (tab_b - tab_t) * 0.5,
                            ctx.btn_hover_bg,
                        );
                    }
                    let fg = D2D1_COLOR_F {
                        a: if *active {
                            1.0
                        } else {
                            ctx.text_fg.a * alpha_mul
                        },
                        ..if *active {
                            ctx.on_fill_fg(ctx.palette.accent)
                        } else {
                            ctx.text_fg
                        }
                    };
                    d2d.draw_text(
                        label,
                        d2d_rect(il + ctx.sf(4.0), tab_t, ir - ctx.sf(4.0), tab_b),
                        ctx.sf(12.9),
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        TextAlign::Center,
                        fg,
                        false,
                    );
                }
            }
            *y += ctx.s(40.0) + ctx.s(16.0);
            true
        }

        FlyoutBlock::RadialCountdown {
            ratio,
            time_text,
            status,
            accent,
        } => {
            let dia = ctx.sf(174.0);
            let outer_r = dia * 0.5;
            let thickness = ctx.sf(4.0);
            let ring_r = outer_r - thickness * 0.5;
            let cx = pad_f + content_wf * 0.5;
            let cy = yf + outer_r;

            let track_col = if ctx.is_dark {
                d2d_rgba((0xff, 0xff, 0xff), 0.071)
            } else {
                d2d_rgba((0x00, 0x00, 0x00), 0.09)
            };
            d2d.stroke_circle(cx, cy, ring_r, track_col, thickness);

            let clamped = ratio.clamp(0.0, 1.0);
            if clamped > 0.001 {
                let sweep = clamped * TAU;
                let steps = ((sweep / TAU) * 96.0).ceil().max(12.0) as usize;
                let mut pts = Vec::with_capacity(steps + 1);
                for i in 0..=steps {
                    let theta = -FRAC_PI_2 + sweep * (i as f32 / steps as f32);
                    pts.push(Vector2 {
                        X: cx + ring_r * theta.cos(),
                        Y: cy + ring_r * theta.sin(),
                    });
                }
                ctx.stroke_polyline(d2d, &pts, ctx.accent_color(*accent, 1.0), thickness, false);
            }

            let font = ctx.sf(42.0);
            let width = d2d.measure_text_width(time_text, font, DWRITE_FONT_WEIGHT_SEMI_BOLD, true);
            d2d.draw_text(
                time_text,
                d2d_rect(
                    cx - outer_r,
                    cy - ctx.sf(24.0),
                    cx + outer_r,
                    cy + ctx.sf(24.0),
                ),
                font * (dia * 0.8 / width.max(1.0)).min(1.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Center,
                ctx.text_fg,
                true,
            );

            let mut advance = ctx.s(174.0);
            if let Some(st) = status {
                let st_top = yf + dia + ctx.sf(6.0);
                d2d.draw_text(
                    st,
                    d2d_rect(pad_f, st_top, right_f, st_top + ctx.sf(20.0)),
                    ctx.sf(12.6),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Center,
                    ctx.sub_fg,
                    false,
                );
                advance += ctx.s(26.0);
            }
            *y += advance + ctx.s(16.0);
            true
        }

        FlyoutBlock::StageProgress {
            completed,
            total,
            active_fraction,
            accent,
        } => {
            let count = (*total).max(1);
            let gap = ctx.sf(6.0);
            let seg_h = ctx.sf(6.0);
            let seg_r = seg_h * 0.5;
            let seg_w = ((content_wf - gap * (count as f32 - 1.0)) / count as f32).max(4.0);
            let track_col = if ctx.is_dark {
                d2d_rgba((0xff, 0xff, 0xff), 0.11)
            } else {
                d2d_rgba((0x00, 0x00, 0x00), 0.10)
            };
            let fill_col = ctx.accent_color(*accent, 1.0);
            for i in 0..count {
                let sl = pad_f + i as f32 * (seg_w + gap);
                let sr = sl + seg_w;
                d2d.fill_rrect(sl, yf, sr, yf + seg_h, seg_r, track_col);
                if i < *completed {
                    d2d.fill_rrect(sl, yf, sr, yf + seg_h, seg_r, fill_col);
                } else if i == *completed
                    && let Some(frac) = *active_fraction
                {
                    let fw = (seg_w * frac.clamp(0.0, 1.0)).max(0.0);
                    if fw > ctx.sf(1.0) {
                        d2d.fill_rrect(
                            sl,
                            yf,
                            sl + fw.max(seg_h).min(seg_w),
                            yf + seg_h,
                            seg_r,
                            fill_col,
                        );
                    }
                }
            }
            *y += ctx.s(6.0) + ctx.s(16.0);
            true
        }

        FlyoutBlock::InlineNumberInput {
            id,
            label,
            value,
            disabled,
            ..
        } => {
            let row_h = ctx.sf(36.0);
            let box_w = ctx.sf(74.0);
            let box_l = right_f - box_w;
            let alpha_mul = if *disabled { 0.55 } else { 1.0 };

            d2d.draw_text(
                label,
                d2d_rect(pad_f, yf, box_l - ctx.sf(10.0), yf + row_h),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.sub_fg,
                false,
            );

            let active_buf = ctx
                .editing
                .filter(|(eid, _)| *eid == *id)
                .map(|(_, buf)| buf.as_str());
            let bd = if active_buf.is_some() {
                ctx.accent_color(ctx.blue, 1.0)
            } else {
                // Keep a subtle >= 3:1 outline while idle so the input boundary stays
                // discoverable on both light and dark surfaces (WCAG 1.4.11).
                d2d_rgba(ctx.palette.switch_off, alpha_mul)
            };
            d2d.fill_rrect_bordered(
                box_l,
                yf,
                right_f,
                yf + row_h,
                row_h * 0.5,
                D2D1_COLOR_F {
                    a: ctx.btn_bg.a * alpha_mul,
                    ..ctx.well_bg
                },
                bd,
                if active_buf.is_some() { 1.5 } else { 1.0 },
            );
            let display = match active_buf {
                Some(buf) => format!("{buf}|"),
                None => value.clone(),
            };
            d2d.draw_text(
                &display,
                d2d_rect(box_l + ctx.sf(10.0), yf, right_f - ctx.sf(10.0), yf + row_h),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                D2D1_COLOR_F {
                    a: ctx.text_fg.a * alpha_mul,
                    ..ctx.text_fg
                },
                true,
            );
            *y += ctx.s(36.0) + ctx.s(16.0);
            true
        }

        FlyoutBlock::LapTable {
            headers,
            rows,
            summary,
        } => {
            let hdr_h = ctx.sf(32.0);
            let row_h = ctx.sf(32.0);
            let hdr_bg = if ctx.is_dark {
                d2d_rgba((0x1c, 0x24, 0x2e), 1.0)
            } else {
                d2d_rgba((0x00, 0x00, 0x00), 0.04)
            };
            d2d.fill_rect(pad_f, yf, right_f, yf + hdr_h, hdr_bg);

            let c0_r = pad_f + content_wf * 0.24;
            let c1_r = pad_f + content_wf * 0.64;
            d2d.draw_text(
                &headers[0],
                d2d_rect(pad_f + ctx.sf(2.0), yf, c0_r, yf + hdr_h),
                ctx.sf(13.0),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Start,
                ctx.sub_fg,
                false,
            );
            d2d.draw_text(
                &headers[1],
                d2d_rect(c0_r, yf, c1_r, yf + hdr_h),
                ctx.sf(13.0),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Right,
                ctx.sub_fg,
                false,
            );
            d2d.draw_text(
                &headers[2],
                d2d_rect(c1_r, yf, right_f - ctx.sf(2.0), yf + hdr_h),
                ctx.sf(13.0),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Right,
                ctx.sub_fg,
                false,
            );
            d2d.draw_line(pad_f, yf + hdr_h, right_f, yf + hdr_h, ctx.line_col, 1.0);

            let mut cy = yf + hdr_h;
            for (idx_s, split_s, total_s, is_best) in rows.iter().take(6) {
                let fg = if *is_best {
                    ctx.accent_color(ctx.mint, 1.0)
                } else {
                    ctx.text_fg
                };
                d2d.draw_text(
                    idx_s,
                    d2d_rect(pad_f + ctx.sf(2.0), cy, c0_r, cy + row_h),
                    ctx.sf(13.0),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Start,
                    fg,
                    true,
                );
                d2d.draw_text(
                    split_s,
                    d2d_rect(c0_r, cy, c1_r, cy + row_h),
                    ctx.sf(13.0),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Right,
                    fg,
                    true,
                );
                d2d.draw_text(
                    total_s,
                    d2d_rect(c1_r, cy, right_f - ctx.sf(2.0), cy + row_h),
                    ctx.sf(13.0),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Right,
                    fg,
                    true,
                );
                cy += row_h;
                d2d.draw_line(pad_f, cy, right_f, cy, ctx.line_col, 1.0);
            }
            if let Some(sum) = summary {
                d2d.draw_text(
                    sum,
                    d2d_rect(pad_f, cy + ctx.sf(14.0), right_f, cy + ctx.sf(34.0)),
                    ctx.sf(12.6),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Start,
                    ctx.sub_fg,
                    true,
                );
            }
            *y += lap_table_height_px(rows.len(), summary.is_some(), ctx.dpi);
            true
        }

        FlyoutBlock::DayEntryRow {
            accent,
            text,
            meta,
            delete_id,
        } => {
            let h = day_entry_row_height_px(text, meta.is_some(), ctx.dpi, ctx.content_w);
            let content_h = (h - ctx.s(14.0)).max(ctx.s(24.0)) as f32;
            let bar_w = ctx.sf(2.0);
            d2d.fill_rect(
                pad_f,
                yf,
                pad_f + bar_w,
                yf + content_h,
                ctx.accent_color(*accent, 1.0),
            );
            let del_sz = ctx.sf(34.0);
            let del_l = right_f - del_sz;
            let del_t = yf + (content_h - del_sz).max(0.0) * 0.5;
            if ctx.is_hot(*delete_id) {
                d2d.fill_rrect(
                    del_l,
                    del_t,
                    right_f,
                    del_t + del_sz,
                    ctx.pill_r,
                    ctx.btn_hover_bg,
                );
            }
            d2d.draw_glyph(
                '\u{E711}',
                d2d_rect(del_l, del_t, right_f, del_t + del_sz),
                ctx.sf(14.0),
                ctx.sub_fg,
            );

            let text_l = pad_f + ctx.sf(12.0);
            let text_r = del_l - ctx.sf(6.0);
            let text_bot = if meta.is_some() {
                yf + content_h - ctx.sf(16.0)
            } else {
                yf + content_h
            };
            d2d.draw_wrapped_text(
                text,
                d2d_rect(text_l, yf + ctx.sf(7.0), text_r, text_bot),
                ctx.sf(13.5),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.text_fg,
            );
            if let Some(m) = meta {
                d2d.draw_text(
                    m,
                    d2d_rect(text_l, text_bot, text_r, yf + content_h),
                    ctx.sf(11.8),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Start,
                    ctx.sub_fg,
                    true,
                );
            }
            *y += h;
            true
        }

        FlyoutBlock::InlineAddRow {
            input_id,
            placeholder,
            value,
            button_id,
            button_label,
            button_glyph,
            accent,
        } => {
            let h = ctx.sf(38.0);
            let btn_w = if button_label.is_empty() {
                ctx.sf(40.0)
            } else {
                ctx.sf(64.0)
            };
            let gap = ctx.sf(10.0);
            let btn_l = right_f - btn_w;
            let input_r = (btn_l - gap).max(pad_f);

            let active_buf = ctx
                .editing
                .filter(|(eid, _)| *eid == *input_id)
                .map(|(_, buf)| buf.as_str());
            let input_bd = if active_buf.is_some() {
                ctx.accent_color(ctx.blue, 1.0)
            } else {
                ctx.line_col
            };
            d2d.fill_rrect_bordered(
                pad_f,
                yf,
                input_r,
                yf + h,
                ctx.pill_r,
                ctx.well_bg,
                input_bd,
                if active_buf.is_some() { 1.5 } else { 1.0 },
            );
            let (shown, fg) = match active_buf {
                Some(buf) => (format!("{buf}|"), ctx.text_fg),
                None if !value.is_empty() => (value.clone(), ctx.text_fg),
                None => (placeholder.clone(), ctx.sub_fg),
            };
            d2d.draw_text(
                &shown,
                d2d_rect(pad_f + ctx.sf(11.0), yf, input_r - ctx.sf(10.0), yf + h),
                ctx.sf(13.5),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                fg,
                false,
            );

            let accent_rgb = accent.unwrap_or(ctx.blue);
            let btn_hot = ctx.is_hot(*button_id);
            let fill_rgb = if btn_hot && ctx.is_dark {
                (
                    (f32::from(accent_rgb.0) * 1.06).min(255.0) as u8,
                    (f32::from(accent_rgb.1) * 1.06).min(255.0) as u8,
                    (f32::from(accent_rgb.2) * 1.06).min(255.0) as u8,
                )
            } else {
                accent_rgb
            };
            d2d.fill_rrect(
                btn_l,
                yf,
                right_f,
                yf + h,
                ctx.pill_r,
                ctx.accent_color(fill_rgb, 1.0),
            );
            let btn_fg = ctx.on_fill_fg(fill_rgb);
            if let Some(g) = button_glyph.and_then(|cp| char::from_u32(u32::from(cp)))
                && button_label.is_empty()
            {
                d2d.draw_glyph(
                    g,
                    d2d_rect(btn_l, yf, right_f, yf + h),
                    ctx.sf(16.0),
                    btn_fg,
                );
            } else {
                d2d.draw_text(
                    button_label,
                    d2d_rect(btn_l + ctx.sf(4.0), yf, right_f - ctx.sf(4.0), yf + h),
                    ctx.sf(13.5),
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    TextAlign::Center,
                    btn_fg,
                    false,
                );
            }
            *y += ctx.s(38.0) + ctx.s(19.0);
            true
        }

        FlyoutBlock::NoteListRow {
            id,
            pin_id,
            title,
            pinned,
            active,
        } => {
            let h = ctx.s(44.0);
            let hf = h as f32;
            d2d.draw_line(pad_f, yf, right_f, yf, ctx.line_col, 1.0);

            let pin_sz = ctx.sf(34.0);
            let pin_t = yf + (hf - pin_sz) * 0.5;
            if *pinned {
                d2d.fill_rrect(
                    pad_f,
                    pin_t,
                    pad_f + pin_sz,
                    pin_t + pin_sz,
                    ctx.pill_r,
                    ctx.accent_color(ctx.amber, 0.09),
                );
            } else if ctx.is_hot(*pin_id) {
                d2d.fill_rrect(
                    pad_f,
                    pin_t,
                    pad_f + pin_sz,
                    pin_t + pin_sz,
                    ctx.pill_r,
                    ctx.btn_hover_bg,
                );
            }
            d2d.draw_glyph(
                '\u{E718}',
                d2d_rect(pad_f, pin_t, pad_f + pin_sz, pin_t + pin_sz),
                ctx.sf(15.0),
                if *pinned {
                    ctx.accent_color(ctx.amber, 1.0)
                } else {
                    ctx.sub_fg
                },
            );

            let name_l = pad_f + pin_sz + ctx.sf(6.0);
            if *active {
                ctx.draw_selected_row(
                    d2d,
                    (
                        name_l - ctx.sf(4.0),
                        yf + ctx.sf(4.0),
                        right_f,
                        yf + hf - ctx.sf(4.0),
                    ),
                    1.0,
                );
            } else if ctx.is_hot(*id) {
                d2d.fill_rrect(
                    name_l - ctx.sf(4.0),
                    yf + ctx.sf(4.0),
                    right_f,
                    yf + hf - ctx.sf(4.0),
                    ctx.pill_r,
                    ctx.btn_hover_bg,
                );
            }
            d2d.draw_text(
                title,
                d2d_rect(name_l, yf, right_f - ctx.sf(4.0), yf + hf),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Start,
                if *active {
                    ctx.accent_color(ctx.blue, 1.0)
                } else {
                    ctx.text_fg
                },
                false,
            );
            *y += h;
            true
        }

        FlyoutBlock::TaskRow {
            check_id,
            delete_id,
            text,
            completed,
        } => {
            let h = task_row_height_px(text, ctx.dpi, ctx.content_w);
            let hf = h as f32;
            let del_w = ctx.sf(28.0);
            let row_hot = ctx.is_hot(*check_id) || ctx.is_hot(*delete_id);

            let box_sz = ctx.sf(17.0);
            let box_t = yf + (hf - box_sz) * 0.5;
            let box_r = ctx.sf(4.0);
            if *completed {
                d2d.fill_rrect(
                    pad_f,
                    box_t,
                    pad_f + box_sz,
                    box_t + box_sz,
                    box_r,
                    ctx.accent_color(ctx.mint, 1.0),
                );
                d2d.draw_glyph(
                    '\u{E73E}',
                    d2d_rect(pad_f, box_t, pad_f + box_sz, box_t + box_sz),
                    ctx.sf(11.0),
                    ctx.on_fill_fg(ctx.mint),
                );
            } else {
                let bd = if row_hot {
                    ctx.accent_color(ctx.mint, 0.85)
                } else if ctx.is_dark {
                    d2d_rgba((0xff, 0xff, 0xff), 0.34)
                } else {
                    d2d_rgba((0x00, 0x00, 0x00), 0.32)
                };
                d2d.fill_rrect_bordered(
                    pad_f,
                    box_t,
                    pad_f + box_sz,
                    box_t + box_sz,
                    box_r,
                    ctx.well_bg,
                    bd,
                    1.2,
                );
            }

            let text_l = pad_f + box_sz + ctx.sf(10.0);
            let text_r = right_f - del_w;
            let text_col = if *completed { ctx.sub_fg } else { ctx.text_fg };
            let text_top = yf + ctx.sf(10.0);
            d2d.draw_wrapped_text(
                text,
                d2d_rect(text_l, text_top, text_r, yf + hf - ctx.sf(6.0)),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                text_col,
            );
            if *completed {
                let line_w = d2d
                    .measure_text_width(text, ctx.sf(13.8), DWRITE_FONT_WEIGHT_NORMAL, false)
                    .min(text_r - text_l);
                let strike_y = yf + hf * 0.5;
                d2d.draw_line(text_l, strike_y, text_l + line_w, strike_y, ctx.sub_fg, 1.0);
            }

            // Delete icon appears subtly only on hover/focus so resting rows match HTML 1:1.
            if row_hot {
                let del_l = right_f - del_w;
                if ctx.is_hot(*delete_id) {
                    d2d.fill_rrect(
                        del_l,
                        yf + ctx.sf(7.0),
                        right_f,
                        yf + hf - ctx.sf(7.0),
                        ctx.pill_r,
                        ctx.btn_hover_bg,
                    );
                }
                d2d.draw_glyph(
                    '\u{E711}',
                    d2d_rect(del_l, yf, right_f, yf + hf),
                    ctx.sf(12.0),
                    ctx.sub_fg,
                );
            }
            d2d.draw_line(pad_f, yf + hf, right_f, yf + hf, ctx.line_col, 1.0);
            *y += h;
            true
        }

        FlyoutBlock::DisclosureHeader {
            id,
            label,
            expanded,
        } => {
            let h = ctx.s(36.0);
            let hf = h as f32;
            if ctx.is_hot(*id) {
                d2d.fill_rrect(pad_f, yf, right_f, yf + hf, ctx.pill_r, ctx.btn_hover_bg);
            }
            let glyph = if *expanded { '\u{E70D}' } else { '\u{E76C}' };
            let icon_w = ctx.sf(14.0);
            d2d.draw_glyph(
                glyph,
                d2d_rect(pad_f, yf, pad_f + icon_w, yf + hf),
                ctx.sf(10.0),
                ctx.sub_fg,
            );
            d2d.draw_text(
                label,
                d2d_rect(pad_f + icon_w + ctx.sf(6.0), yf, right_f, yf + hf),
                ctx.sf(13.5),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.sub_fg,
                false,
            );
            *y += h + ctx.s(4.0);
            true
        }

        FlyoutBlock::PrayerHero {
            next_name,
            next_time,
            city,
            date_label,
            accent,
            ..
        } => {
            let h = ctx.s(66.0);
            let hf = h as f32;
            // 3px amber left border + 14px left pad matching `#prayer .next`
            d2d.fill_rect(
                pad_f,
                yf + ctx.sf(2.0),
                pad_f + ctx.sf(3.0),
                yf + hf - ctx.sf(2.0),
                ctx.accent_color(*accent, 1.0),
            );
            let left_x = pad_f + ctx.sf(17.0);
            let split_x = pad_f + content_wf * 0.56;
            d2d.draw_text(
                next_name,
                d2d_rect(left_x, yf, split_x, yf + ctx.sf(20.0)),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.accent_color(*accent, 1.0),
                false,
            );
            d2d.draw_text(
                next_time,
                d2d_rect(left_x, yf + ctx.sf(20.0), split_x, yf + hf),
                ctx.sf(35.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Start,
                ctx.text_fg,
                true,
            );
            // Right column: City + Date (vertically centered in the spread)
            let right_top = yf + (hf - ctx.sf(38.0)) * 0.5;
            d2d.draw_text(
                city,
                d2d_rect(split_x, right_top, right_f, right_top + ctx.sf(20.0)),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Right,
                ctx.text_fg,
                false,
            );
            d2d.draw_text(
                date_label,
                d2d_rect(
                    split_x,
                    right_top + ctx.sf(20.0),
                    right_f,
                    right_top + ctx.sf(38.0),
                ),
                ctx.sf(12.6),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Right,
                ctx.sub_fg,
                false,
            );
            *y += h + ctx.s(10.0);
            true
        }

        FlyoutBlock::PrayerGrid { items, accent } => {
            let row_h = ctx.s(45.0);
            let row_hf = row_h as f32;
            let col_gap = ctx.sf(20.0);
            let col_w = (content_wf - col_gap) * 0.5;
            for (idx, (name, time, is_next, _is_past)) in items.iter().enumerate() {
                let row = (idx / 2) as f32;
                let col = (idx % 2) as f32;
                let cl = pad_f + col * (col_w + col_gap);
                let cr = cl + col_w;
                let ct = yf + row * row_hf;
                d2d.draw_line(cl, ct, cr, ct, ctx.line_col, 1.0);
                let mid = cl + col_w * 0.56;
                d2d.draw_text(
                    name,
                    d2d_rect(cl, ct, mid, ct + row_hf),
                    ctx.sf(13.8),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Start,
                    ctx.sub_fg,
                    false,
                );
                d2d.draw_text(
                    time,
                    d2d_rect(mid, ct, cr, ct + row_hf),
                    ctx.sf(13.8),
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    TextAlign::Right,
                    if *is_next {
                        ctx.accent_color(*accent, 1.0)
                    } else {
                        ctx.text_fg
                    },
                    true,
                );
            }
            *y += prayer_grid_height_px(items.len(), ctx.dpi);
            true
        }

        FlyoutBlock::PeriodVisual(visual) => {
            paint_period_visual(d2d, ctx, *y, visual);
            *y += period_visual_height_px(visual, ctx.dpi, ctx.content_w);
            true
        }

        FlyoutBlock::PeriodFooter {
            left_label,
            left_value,
            right_label,
            right_value,
        } => {
            d2d.draw_line(pad_f, yf, right_f, yf, ctx.line_col, 1.0);
            let top = yf + ctx.sf(13.0);
            let mid = pad_f + content_wf * 0.5;
            d2d.draw_text(
                left_label,
                d2d_rect(pad_f, top, mid - ctx.sf(6.0), top + ctx.sf(18.0)),
                ctx.sf(12.6),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.sub_fg,
                false,
            );
            d2d.draw_text(
                left_value,
                d2d_rect(
                    pad_f,
                    top + ctx.sf(20.0),
                    mid - ctx.sf(6.0),
                    top + ctx.sf(41.0),
                ),
                ctx.sf(14.4),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Start,
                ctx.text_fg,
                true,
            );
            d2d.draw_text(
                right_label,
                d2d_rect(mid + ctx.sf(6.0), top, right_f, top + ctx.sf(18.0)),
                ctx.sf(12.6),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Right,
                ctx.sub_fg,
                false,
            );
            d2d.draw_text(
                right_value,
                d2d_rect(
                    mid + ctx.sf(6.0),
                    top + ctx.sf(20.0),
                    right_f,
                    top + ctx.sf(41.0),
                ),
                ctx.sf(14.4),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Right,
                ctx.text_fg,
                true,
            );
            *y += ctx.s(54.0);
            true
        }

        _ => false,
    }
}

fn paint_period_visual(d2d: &mut DcD2d, ctx: &TeamBPaintCtx<'_>, y: i32, visual: &PeriodVisual) {
    let yf = y as f32;
    let pad_f = ctx.pad_f;
    let content_wf = ctx.content_wf;
    let right_f = pad_f + content_wf;

    match visual {
        PeriodVisual::DayArc {
            date_label,
            percent_text,
            ratio,
            time_text,
            is_night: _,
        } => {
            // Top spread: date left, bold percent right
            let spread_h = ctx.sf(22.0);
            let pct_w = ctx.sf(64.0);
            d2d.draw_text(
                date_label,
                d2d_rect(pad_f, yf, right_f - pct_w, yf + spread_h),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.text_fg,
                false,
            );
            d2d.draw_text(
                percent_text,
                d2d_rect(right_f - pct_w, yf, right_f, yf + spread_h),
                ctx.sf(13.8),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Right,
                ctx.text_fg,
                true,
            );

            // Exact SVG-matched arc (`viewBox="0 0 300 104"`, `M13 99 A137 84 0 0 1 287 99`)
            let arc_top = yf + spread_h + ctx.sf(14.0);
            let k = content_wf / 300.0;
            let arc_h = 104.0 * k;
            let cx = pad_f + 150.0 * k;
            let cy = arc_top + 99.0 * k;
            let rx = 137.0 * k;
            let ry = 84.0 * k;
            let stroke_w = 3.0 * k;

            let steps = 64usize;
            let mut track_pts = Vec::with_capacity(steps + 1);
            for i in 0..=steps {
                let theta = PI * (i as f32 / steps as f32);
                track_pts.push(Vector2 {
                    X: cx - rx * theta.cos(),
                    Y: cy - ry * theta.sin(),
                });
            }
            let track_col = if ctx.is_dark {
                d2d_rgba((0xff, 0xff, 0xff), 0.19)
            } else {
                d2d_rgba((0x00, 0x00, 0x00), 0.16)
            };
            ctx.stroke_polyline(d2d, &track_pts, track_col, stroke_w, false);

            let arc_rgb = ctx.palette.accent;
            let arc_col = ctx.accent_color(arc_rgb, 1.0);
            let clamped = ratio.clamp(0.0, 1.0);
            let end_angle = PI * clamped;
            if clamped > 0.002 {
                let psteps = ((clamped * 64.0).ceil().max(8.0)) as usize;
                let mut prog_pts = Vec::with_capacity(psteps + 1);
                for i in 0..=psteps {
                    let theta = end_angle * (i as f32 / psteps as f32);
                    prog_pts.push(Vector2 {
                        X: cx - rx * theta.cos(),
                        Y: cy - ry * theta.sin(),
                    });
                }
                ctx.stroke_polyline(d2d, &prog_pts, arc_col, stroke_w, true);
            }
            let dot_x = cx - rx * end_angle.cos();
            let dot_y = cy - ry * end_angle.sin();
            d2d.fill_circle(dot_x, dot_y, 12.0 * k, ctx.accent_color(arc_rgb, 0.14));
            d2d.fill_circle(dot_x, dot_y, 6.0 * k, arc_col);

            // Centered hero HH:MM nestled at the bottom of the arc
            let hero_bot = arc_top + arc_h - ctx.sf(6.0);
            d2d.draw_text(
                time_text,
                d2d_rect(pad_f, hero_bot - ctx.sf(38.0), right_f, hero_bot),
                ctx.sf(31.5),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Center,
                ctx.text_fg,
                true,
            );

            // Hours axis: 00:00 | 12:00 | 24:00
            let hrs_top = arc_top + arc_h + ctx.sf(4.0);
            let hrs_bot = hrs_top + ctx.sf(18.0);
            d2d.draw_text(
                "00:00",
                d2d_rect(pad_f, hrs_top, pad_f + content_wf * 0.33, hrs_bot),
                ctx.sf(11.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Start,
                ctx.sub_fg,
                true,
            );
            d2d.draw_text(
                "12:00",
                d2d_rect(
                    pad_f + content_wf * 0.33,
                    hrs_top,
                    pad_f + content_wf * 0.67,
                    hrs_bot,
                ),
                ctx.sf(11.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Center,
                ctx.sub_fg,
                true,
            );
            d2d.draw_text(
                "24:00",
                d2d_rect(pad_f + content_wf * 0.67, hrs_top, right_f, hrs_bot),
                ctx.sf(11.8),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Right,
                ctx.sub_fg,
                true,
            );
        }

        PeriodVisual::WeekBars {
            range_label,
            percent_text,
            days,
            accent,
        } => {
            let head_h = ctx.sf(28.0);
            let pct_w = ctx.sf(74.0);
            let accent_col = ctx.accent_color(*accent, 1.0);
            d2d.draw_text(
                range_label,
                d2d_rect(pad_f, yf, right_f - pct_w, yf + head_h),
                ctx.sf(21.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Start,
                ctx.text_fg,
                true,
            );
            d2d.draw_text(
                percent_text,
                d2d_rect(right_f - pct_w, yf, right_f, yf + head_h),
                ctx.sf(21.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Right,
                accent_col,
                true,
            );

            let cols = days.len().max(1) as f32;
            let gap = ctx.sf(6.0);
            let col_w = (content_wf - gap * (cols - 1.0)) / cols;
            let track_w = (col_w * 0.58).max(ctx.sf(12.0));
            let track_h = ctx.sf(64.0);
            let track_r = ctx.sf(6.0);
            let wd_top = yf + head_h + ctx.sf(16.0);
            let track_top = wd_top + ctx.sf(18.0) + ctx.sf(6.0);
            let num_top = track_top + track_h + ctx.sf(6.0);
            let track_bg = if ctx.is_dark {
                d2d_rgba((0xff, 0xff, 0xff), 0.071)
            } else {
                d2d_rgba((0x00, 0x00, 0x00), 0.08)
            };

            for (i, (wd, day_num, fill_ratio, is_today)) in days.iter().enumerate() {
                let cl = pad_f + i as f32 * (col_w + gap);
                let cr = cl + col_w;
                let tl = cl + (col_w - track_w) * 0.5;
                let tr = tl + track_w;

                d2d.draw_text(
                    wd,
                    d2d_rect(cl, wd_top, cr, wd_top + ctx.sf(18.0)),
                    ctx.sf(12.6),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Center,
                    if *is_today { accent_col } else { ctx.sub_fg },
                    false,
                );
                d2d.fill_rrect(tl, track_top, tr, track_top + track_h, track_r, track_bg);
                let fh = track_h * fill_ratio.clamp(0.0, 1.0);
                if fh > ctx.sf(1.0) {
                    let ft = track_top + track_h - fh;
                    let r = track_r.min(fh * 0.5);
                    d2d.fill_rrect(tl, ft, tr, track_top + track_h, r, accent_col);
                }
                if *is_today {
                    let off = ctx.sf(2.5);
                    d2d.stroke_rrect(
                        tl - off,
                        track_top - off,
                        tr + off,
                        track_top + track_h + off,
                        track_r + ctx.sf(1.5),
                        accent_col,
                        ctx.sf(1.0).max(1.0),
                    );
                }
                let ds = day_num.to_string();
                d2d.draw_text(
                    &ds,
                    d2d_rect(cl, num_top, cr, num_top + ctx.sf(20.0)),
                    ctx.sf(13.8),
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    TextAlign::Center,
                    if *is_today { accent_col } else { ctx.text_fg },
                    true,
                );
            }
        }

        PeriodVisual::MonthGrid {
            month_label,
            percent_text,
            weekdays,
            leading_blanks,
            days_in_month,
            today_day,
            accent,
        } => {
            let head_h = ctx.sf(28.0);
            let pct_w = ctx.sf(74.0);
            let accent_col = ctx.accent_color(*accent, 1.0);
            d2d.draw_text(
                month_label,
                d2d_rect(pad_f, yf, right_f - pct_w, yf + head_h),
                ctx.sf(21.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Start,
                ctx.text_fg,
                true,
            );
            d2d.draw_text(
                percent_text,
                d2d_rect(right_f - pct_w, yf, right_f, yf + head_h),
                ctx.sf(21.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Right,
                accent_col,
                true,
            );

            let gap = ctx.sf(4.0);
            let cell_w = (content_wf - gap * 6.0) / 7.0;
            let wd_top = yf + head_h + ctx.sf(16.0);
            let wd_h = ctx.sf(20.0);
            for (col, wd) in weekdays.iter().take(7).enumerate() {
                let cl = pad_f + col as f32 * (cell_w + gap);
                d2d.draw_text(
                    wd,
                    d2d_rect(cl, wd_top, cl + cell_w, wd_top + wd_h),
                    ctx.sf(12.6),
                    DWRITE_FONT_WEIGHT_NORMAL,
                    TextAlign::Center,
                    ctx.sub_fg,
                    false,
                );
            }

            let grid_top = wd_top + wd_h + gap;
            let cell_h = ctx.sf(28.0);
            let cell_r = ctx.sf(5.0);
            let done_bg = ctx.accent_color(*accent, 0.12);
            let future_bg = if ctx.is_dark {
                d2d_rgba((0xff, 0xff, 0xff), 0.032)
            } else {
                d2d_rgba((0x00, 0x00, 0x00), 0.04)
            };
            let today_ink = ctx.on_fill_fg(*accent);

            for day in 1..=*days_in_month {
                let slot = usize::from(*leading_blanks) + usize::from(day - 1);
                let col = (slot % 7) as f32;
                let row = (slot / 7) as f32;
                let l = pad_f + col * (cell_w + gap);
                let t = grid_top + row * (cell_h + gap);
                let (bg, fg, weight) = match day.cmp(today_day) {
                    std::cmp::Ordering::Equal => (accent_col, today_ink, DWRITE_FONT_WEIGHT_BOLD),
                    std::cmp::Ordering::Less => (done_bg, accent_col, DWRITE_FONT_WEIGHT_NORMAL),
                    std::cmp::Ordering::Greater => {
                        (future_bg, ctx.sub_fg, DWRITE_FONT_WEIGHT_NORMAL)
                    }
                };
                d2d.fill_rrect(l, t, l + cell_w, t + cell_h, cell_r, bg);
                let ds = day.to_string();
                d2d.draw_text(
                    &ds,
                    d2d_rect(l, t, l + cell_w, t + cell_h),
                    ctx.sf(13.2),
                    weight,
                    TextAlign::Center,
                    fg,
                    true,
                );
            }
        }

        PeriodVisual::YearDots {
            year_label,
            percent_text,
            day_of_year,
            days_in_year,
            accent,
        } => {
            let head_h = ctx.sf(28.0);
            let pct_w = ctx.sf(74.0);
            let accent_col = ctx.accent_color(*accent, 1.0);
            d2d.draw_text(
                year_label,
                d2d_rect(pad_f, yf, right_f - pct_w, yf + head_h),
                ctx.sf(21.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Start,
                ctx.text_fg,
                true,
            );
            d2d.draw_text(
                percent_text,
                d2d_rect(right_f - pct_w, yf, right_f, yf + head_h),
                ctx.sf(21.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Right,
                accent_col,
                true,
            );

            let (_rows, dot, step) =
                period_year_dots_metrics(*days_in_year, ctx.content_w, ctx.dpi);
            let rad = dot * 0.5;
            let grid_top = yf + head_h + ctx.sf(16.0);
            let future_col = if ctx.is_dark {
                d2d_rgba((0xff, 0xff, 0xff), 0.137)
            } else {
                d2d_rgba((0x00, 0x00, 0x00), 0.14)
            };
            let today_col = if ctx.is_dark {
                d2d_rgba((0xff, 0xff, 0xff), 1.0)
            } else {
                d2d_rgba((0x11, 0x18, 0x27), 1.0)
            };
            let today_idx = usize::from((*day_of_year).saturating_sub(1));

            for i in 0..usize::from(*days_in_year) {
                let col = (i % 31) as f32;
                let row = (i / 31) as f32;
                let cx = pad_f + col * step + rad;
                let cy = grid_top + row * step + rad;
                match i.cmp(&today_idx) {
                    std::cmp::Ordering::Less => d2d.fill_circle(cx, cy, rad, accent_col),
                    std::cmp::Ordering::Equal => {
                        d2d.fill_circle(cx, cy, rad, today_col);
                        d2d.stroke_circle(
                            cx,
                            cy,
                            rad + ctx.sf(1.2),
                            today_col,
                            ctx.sf(1.0).max(1.0),
                        );
                    }
                    std::cmp::Ordering::Greater => d2d.fill_circle(cx, cy, rad, future_col),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::team_b_surface_alpha;

    #[test]
    fn glass_surface_uses_configured_transparency_in_every_presentation_path() {
        assert_eq!(team_b_surface_alpha(true, 0.12), 0.12);
        assert_eq!(team_b_surface_alpha(true, 0.18), 0.18);
        assert_eq!(team_b_surface_alpha(true, 1.0), 0.65);
        assert_eq!(team_b_surface_alpha(false, 0.12), 1.0);
    }
}
