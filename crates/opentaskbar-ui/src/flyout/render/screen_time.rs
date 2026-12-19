//! Direct2D renderer for the local Screen Time flyout panel.
//!
//! Draws all six sections (header, hero + compact 7-day mini bars, selected
//! day header, animated top-5 apps list, interactive 7-day bar chart, and
//! summary footer) using design tokens from `pal`, honoring both light and dark
//! themes.

use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};

use crate::flyout::layout::{screen_time_day_column_x, screen_time_layout_metrics};
use crate::flyout::model::{SCREEN_TIME_DAY_BASE, ScreenTimeAppRow, ScreenTimePanelSpec};
use crate::flyout::screen_time_anim::ScreenTimeMotion;
use opentaskbar_design::d2d::{
    D2dIconBitmapCache, DcD2d, TextAlign, d2d_color as d2d_rgba, d2d_rect,
};

const SCREEN_TIME_GLYPH: char = '\u{E823}';

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_screen_time_panel(
    d2d: &mut DcD2d,
    icon_bitmaps: &mut D2dIconBitmapCache,
    panel: &ScreenTimePanelSpec,
    motion: Option<&ScreenTimeMotion>,
    y: i32,
    pad: i32,
    content_w: i32,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
    hovered_id: Option<u32>,
    focused_id: Option<u32>,
) -> i32 {
    let sf = |v: f32| v * dpi;
    let pad_f = pad as f32;
    let content_wf = content_w as f32;
    let right_f = pad_f + content_wf;
    let base_y = y as f32;
    let m = screen_time_layout_metrics(panel, dpi, content_w);

    let text_fg = d2d_rgba(pal.text_primary, 1.0);
    let sub_fg = d2d_rgba(pal.text_secondary, 1.0);
    let accent_rgb = pal.accent;
    let accent_fg = d2d_rgba(accent_rgb, 1.0);
    let sep_col = d2d_rgba(pal.sep_rgb, if is_dark { 0.80 } else { 0.90 });

    // ------------------------------------------------------------------
    // 1. Small "Screen time" header
    // ------------------------------------------------------------------
    let hdr_top = base_y + m.header_top as f32;
    let hdr_bot = hdr_top + m.header_h as f32;
    let glyph_sz = sf(12.5);
    d2d.draw_glyph(
        SCREEN_TIME_GLYPH,
        d2d_rect(pad_f, hdr_top, pad_f + sf(16.0), hdr_bot),
        glyph_sz,
        accent_fg,
    );
    let badge_w = if panel.header_badge.is_empty() {
        0.0
    } else {
        (d2d.measure_text_width(
            &panel.header_badge,
            sf(10.0),
            DWRITE_FONT_WEIGHT_MEDIUM,
            false,
        ) + sf(14.0))
        .min(content_wf * 0.42)
    };
    let title_right = if badge_w > 0.0 {
        right_f - badge_w - sf(6.0)
    } else {
        right_f
    };
    d2d.draw_text(
        &panel.header_title,
        d2d_rect(pad_f + sf(20.0), hdr_top, title_right, hdr_bot),
        sf(12.0),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Left,
        sub_fg,
        true,
    );
    if badge_w > 0.0 {
        let badge_l = right_f - badge_w;
        let badge_h = sf(18.0);
        let badge_t = hdr_top + ((m.header_h as f32 - badge_h) * 0.5).max(0.0);
        let (badge_bg, badge_fg) = if panel.tracking_paused {
            (
                d2d_rgba(pal.warning, if is_dark { 0.16 } else { 0.14 }),
                d2d_rgba(pal.warning, 1.0),
            )
        } else {
            (
                d2d_rgba(pal.text_primary, if is_dark { 0.06 } else { 0.05 }),
                d2d_rgba(pal.text_secondary, 0.90),
            )
        };
        d2d.fill_rrect(
            badge_l,
            badge_t,
            right_f,
            badge_t + badge_h,
            badge_h * 0.5,
            badge_bg,
        );
        d2d.draw_text(
            &panel.header_badge,
            d2d_rect(badge_l, badge_t, right_f, badge_t + badge_h),
            sf(10.0),
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Center,
            badge_fg,
            true,
        );
    }

    // ------------------------------------------------------------------
    // 2. Hero total ("4h 13m" + "at the PC today") & compact 7-day mini bars
    // ------------------------------------------------------------------
    let hero_top = base_y + m.hero_top as f32;
    let hero_bot = hero_top + m.hero_h as f32;
    let mini_w = sf(108.0).min(content_wf * 0.38);
    let mini_l = right_f - mini_w;
    let hero_text_r = (mini_l - sf(12.0)).max(pad_f + sf(80.0));

    let hero_total = motion.map_or(panel.today_total_text.as_str(), |anim| {
        anim.hero_total_text(panel)
    });
    d2d.draw_text(
        hero_total,
        d2d_rect(pad_f, hero_top - sf(2.0), hero_text_r, hero_top + sf(36.0)),
        sf(30.0),
        DWRITE_FONT_WEIGHT_BOLD,
        TextAlign::Left,
        text_fg,
        true,
    );
    d2d.draw_text(
        &panel.today_subtitle,
        d2d_rect(pad_f, hero_top + sf(37.0), hero_text_r, hero_bot),
        sf(12.0),
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Left,
        sub_fg,
        true,
    );

    // Compact 7-day mini bar chart capsule on the right.
    let mini_h = sf(48.0);
    let mini_top = hero_top + ((m.hero_h as f32 - mini_h) * 0.5).max(0.0);
    let mini_bot = mini_top + mini_h;
    let well_fill = d2d_rgba(pal.text_primary, if is_dark { 0.04 } else { 0.035 });
    let well_stroke = d2d_rgba(pal.text_primary, 0.07);
    d2d.fill_rrect_bordered(
        mini_l,
        mini_top,
        right_f,
        mini_bot,
        sf(8.0),
        well_fill,
        well_stroke,
        1.0,
    );
    let mini_pad_x = sf(9.0);
    let mini_pad_top = sf(8.0);
    let mini_pad_bot = sf(7.0);
    let mini_plot_h = (mini_h - mini_pad_top - mini_pad_bot).max(sf(8.0));
    let mini_base_y = mini_bot - mini_pad_bot;
    let mini_inner_w = (mini_w - mini_pad_x * 2.0).max(sf(28.0));
    let mini_gap = sf(4.0);
    let mini_bar_w = ((mini_inner_w - mini_gap * 6.0) / 7.0).max(sf(4.0));
    let selected_day = panel.selected_day.min(6);
    // Baseline hairline inside mini chart.
    d2d.draw_line(
        mini_l + mini_pad_x,
        mini_base_y + sf(1.5),
        right_f - mini_pad_x,
        mini_base_y + sf(1.5),
        d2d_rgba(pal.text_secondary, if is_dark { 0.18 } else { 0.16 }),
        1.0,
    );
    for i in 0..7 {
        let ratio = motion.map_or(panel.days[i].ratio, |anim| anim.day_bar_ratios[i].value);
        let ratio = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let has_time = panel.days[i].total_secs > 0;
        let bar_h = if has_time {
            (ratio * mini_plot_h).max(sf(3.0))
        } else {
            sf(2.0)
        };
        let bx = mini_l + mini_pad_x + i as f32 * (mini_bar_w + mini_gap);
        let by = mini_base_y - bar_h;
        let is_active = i == selected_day || panel.days[i].is_today;
        let alpha = if i == selected_day {
            1.0
        } else if is_active {
            if is_dark { 0.62 } else { 0.56 }
        } else if has_time {
            if is_dark { 0.30 } else { 0.28 }
        } else {
            0.12
        };
        d2d.fill_rrect(
            bx,
            by,
            bx + mini_bar_w,
            mini_base_y,
            (mini_bar_w * 0.45).min(bar_h * 0.5),
            d2d_rgba(accent_rgb, alpha),
        );
    }

    // Hairline divider between today overview and selected day section.
    let div_y = (base_y + m.divider_y as f32).round() + 0.5;
    d2d.draw_line(pad_f, div_y, right_f, div_y, sep_col, 1.0);

    // ------------------------------------------------------------------
    // 3. Day header ("Thursday, November 26 · 4h 41m")
    // ------------------------------------------------------------------
    let day_hdr_top = base_y + m.day_header_top as f32;
    let day_hdr_bot = day_hdr_top + m.day_header_h as f32;
    let switch_t = motion.map_or(1.0, |anim| anim.day_switch.value.clamp(0.0, 1.0));
    let switch_dir = motion.map_or(1.0, |anim| anim.switch_dir);
    let in_day_switch = switch_t < 0.999;

    // Optional compact "Today" pill on the right when viewing today.
    let today_pill_w = if panel.days[selected_day].is_today && !panel.today_tag.is_empty() {
        let tw = d2d.measure_text_width(
            &panel.today_tag,
            sf(10.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            false,
        );
        (tw + sf(14.0)).min(sf(68.0))
    } else {
        0.0
    };
    let day_hdr_right = if today_pill_w > 0.0 {
        right_f - today_pill_w - sf(6.0)
    } else {
        right_f
    };

    let day_total = motion.map_or(panel.selected_day_total_text.as_str(), |anim| {
        anim.day_total_text(panel)
    });
    let hdr_slide = if in_day_switch {
        switch_dir * sf(6.0) * (1.0 - switch_t)
    } else {
        0.0
    };
    let hdr_alpha = if in_day_switch {
        ((switch_t - 0.10) / 0.90).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let date_w = d2d.measure_text_width(
        &panel.selected_day_date,
        sf(12.5),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        true,
    );
    let sep_str = " · ";
    let sep_w = d2d.measure_text_width(sep_str, sf(12.5), DWRITE_FONT_WEIGHT_MEDIUM, false);
    let dur_w = d2d.measure_text_width(day_total, sf(12.5), DWRITE_FONT_WEIGHT_SEMI_BOLD, true);
    let date_max_w = (day_hdr_right - pad_f - sep_w - dur_w - sf(2.0)).max(sf(60.0));
    let date_draw_w = (date_w.ceil() + sf(3.0)).min(date_max_w);
    let date_l = pad_f + hdr_slide;
    d2d.draw_text(
        &panel.selected_day_date,
        d2d_rect(
            date_l,
            day_hdr_top,
            (date_l + date_draw_w).min(day_hdr_right),
            day_hdr_bot,
        ),
        sf(12.5),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Left,
        d2d_rgba(pal.text_primary, hdr_alpha),
        true,
    );
    let sep_l = (date_l + date_draw_w).min(day_hdr_right);
    if sep_l + sep_w < day_hdr_right {
        d2d.draw_text(
            sep_str,
            d2d_rect(
                sep_l,
                day_hdr_top,
                (sep_l + sep_w + sf(2.0)).min(day_hdr_right),
                day_hdr_bot,
            ),
            sf(12.5),
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Left,
            d2d_rgba(pal.text_secondary, 0.72 * hdr_alpha),
            false,
        );
        let dur_l = sep_l + sep_w;
        d2d.draw_text(
            day_total,
            d2d_rect(dur_l, day_hdr_top, day_hdr_right, day_hdr_bot),
            sf(12.5),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Left,
            d2d_rgba(accent_rgb, hdr_alpha),
            true,
        );
    }
    if today_pill_w > 0.0 {
        let pill_l = right_f - today_pill_w;
        let pill_h = sf(17.0);
        let pill_t = day_hdr_top + ((m.day_header_h as f32 - pill_h) * 0.5).max(0.0);
        d2d.fill_rrect(
            pill_l,
            pill_t,
            right_f,
            pill_t + pill_h,
            pill_h * 0.5,
            d2d_rgba(accent_rgb, if is_dark { 0.16 } else { 0.12 }),
        );
        d2d.draw_text(
            &panel.today_tag,
            d2d_rect(pill_l, pill_t, right_f, pill_t + pill_h),
            sf(10.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Center,
            accent_fg,
            true,
        );
    }

    // ------------------------------------------------------------------
    // 4. Top 5 apps list (animated reveal, day-switch crossfade, morphing bars)
    // ------------------------------------------------------------------
    let rows_top = base_y + m.rows_top as f32;
    let row_hf = m.row_h as f32;
    let rows_bot = rows_top + m.rows_h as f32;
    let rows_clip = d2d_rect(pad_f - sf(2.0), rows_top, right_f + sf(2.0), rows_bot);
    // SAFETY: matched with PopAxisAlignedClip immediately after drawing rows.
    unsafe {
        d2d.target()
            .PushAxisAlignedClip(&rows_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }

    let outgoing_alpha = if in_day_switch {
        (1.0 - switch_t * 1.45).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let incoming_alpha = if in_day_switch {
        ((switch_t - 0.15) / 0.85).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let out_slide_x = -switch_dir * sf(10.0) * switch_t;
    let in_slide_x = if in_day_switch {
        switch_dir * sf(10.0) * (1.0 - switch_t)
    } else {
        0.0
    };

    let prev_rows: &[ScreenTimeAppRow] = motion.map_or(&[], |anim| anim.prev_rows.as_slice());

    if panel.apps.is_empty() && outgoing_alpha <= 0.01 {
        // Calm centered empty state inside the 5-row slot.
        let mid_y = rows_top + m.rows_h as f32 * 0.5;
        d2d.draw_glyph(
            SCREEN_TIME_GLYPH,
            d2d_rect(pad_f, mid_y - sf(28.0), right_f, mid_y - sf(4.0)),
            sf(20.0),
            d2d_rgba(pal.text_secondary, 0.50),
        );
        d2d.draw_wrapped_text(
            &panel.empty_message,
            d2d_rect(
                pad_f + sf(12.0),
                mid_y + sf(2.0),
                right_f - sf(12.0),
                mid_y + sf(44.0),
            ),
            sf(11.5),
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Center,
            d2d_rgba(pal.text_secondary, 0.85),
        );
    } else {
        let max_slots = panel
            .apps
            .len()
            .max(if outgoing_alpha > 0.01 {
                prev_rows.len()
            } else {
                0
            })
            .min(5);
        for slot in 0..max_slots {
            let row_top = rows_top + slot as f32 * row_hf;
            let row_bot = row_top + row_hf;
            let hover_v = motion.map_or(0.0, |anim| anim.row_hover[slot].value.clamp(0.0, 1.0));
            let press_v = motion.map_or(0.0, |anim| anim.row_press[slot].value.clamp(0.0, 1.0));
            let reveal_v = motion.map_or(1.0, |anim| anim.row_reveal[slot].value.clamp(0.0, 1.0));
            let open_slide_y = (1.0 - reveal_v) * sf(6.0);

            // Hover & press plate (only when a live row occupies this slot).
            if slot < panel.apps.len() && (hover_v > 0.005 || press_v > 0.005) {
                let inset = press_v * sf(1.2);
                let plate_alpha = if is_dark {
                    hover_v * 0.55 + press_v * 0.25
                } else {
                    hover_v * 0.65 + press_v * 0.25
                };
                d2d.fill_rrect(
                    pad_f + inset,
                    row_top + sf(1.0) + inset,
                    right_f - inset,
                    row_bot - sf(1.0) - inset,
                    sf(7.0),
                    d2d_rgba(pal.hover, plate_alpha.clamp(0.0, 0.95)),
                );
            }

            // Outgoing row icon + text during day switch.
            if outgoing_alpha > 0.01
                && let Some(old_row) = prev_rows.get(slot)
            {
                draw_app_row_content(
                    d2d,
                    icon_bitmaps,
                    old_row,
                    pad_f + out_slide_x,
                    right_f + out_slide_x,
                    row_top,
                    row_hf,
                    dpi,
                    is_dark,
                    pal,
                    outgoing_alpha,
                    0.0,
                );
            }

            // Incoming / active row icon + text.
            if let Some(row) = panel.apps.get(slot) {
                let alpha = (reveal_v * incoming_alpha).clamp(0.0, 1.0);
                if alpha > 0.01 {
                    let press_shift = press_v * sf(0.6);
                    draw_app_row_content(
                        d2d,
                        icon_bitmaps,
                        row,
                        pad_f + in_slide_x + press_shift,
                        right_f + in_slide_x - press_shift,
                        row_top + open_slide_y,
                        row_hf,
                        dpi,
                        is_dark,
                        pal,
                        alpha,
                        hover_v,
                    );
                }
            }

            // Persistent morphing progress bar anchored to the slot so bars smoothly
            // lengthen/shorten across day switches instead of popping.
            let bar_ratio = motion.map_or_else(
                || panel.apps.get(slot).map_or(0.0, |r| r.ratio),
                |anim| anim.row_bar_ratios[slot].value,
            );
            let bar_ratio = if bar_ratio.is_finite() {
                bar_ratio.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let has_current = slot < panel.apps.len();
            let bar_alpha = if has_current {
                reveal_v
            } else {
                outgoing_alpha
            };
            if bar_alpha > 0.01 {
                let bar_l = pad_f + sf(34.0);
                let bar_r = (right_f - sf(6.0)).max(bar_l + sf(20.0));
                let bar_w_full = bar_r - bar_l;
                let bar_h = sf(4.5) + hover_v * sf(0.8);
                let bar_y = row_top + open_slide_y + sf(25.0) - hover_v * sf(0.4);
                let bar_rad = bar_h * 0.5;
                d2d.fill_rrect(
                    bar_l,
                    bar_y,
                    bar_r,
                    bar_y + bar_h,
                    bar_rad,
                    d2d_rgba(pal.text_primary, 0.075 * bar_alpha),
                );
                if bar_ratio > 0.002 {
                    let fill_w = (bar_w_full * bar_ratio).max(bar_h);
                    // Subtle rank hierarchy brightening smoothly on hover.
                    let rank_alpha = (1.0 - slot as f32 * 0.10).clamp(0.56, 1.0);
                    let fill_alpha = (rank_alpha + (1.0 - rank_alpha) * hover_v) * bar_alpha;
                    d2d.fill_rrect(
                        bar_l,
                        bar_y,
                        (bar_l + fill_w).min(bar_r),
                        bar_y + bar_h,
                        bar_rad,
                        d2d_rgba(accent_rgb, fill_alpha.clamp(0.0, 1.0)),
                    );
                }
            }
        }
    }
    // SAFETY: balances PushAxisAlignedClip above.
    unsafe {
        d2d.target().PopAxisAlignedClip();
    }

    // ------------------------------------------------------------------
    // 5. Selectable 7-day interactive bar chart
    // ------------------------------------------------------------------
    let chart_top = base_y + m.chart_top as f32;
    let chart_hf = m.chart_h as f32;
    let chart_bot = chart_top + chart_hf;
    let card_fill = d2d_rgba(pal.text_primary, if is_dark { 0.038 } else { 0.032 });
    let card_stroke = d2d_rgba(pal.text_primary, 0.075);
    d2d.fill_rrect_bordered(
        pad_f,
        chart_top,
        right_f,
        chart_bot,
        sf(10.0),
        card_fill,
        card_stroke,
        1.0,
    );

    let plot_top = chart_top + sf(22.0);
    let plot_bot = chart_bot - sf(24.0);
    let plot_h = (plot_bot - plot_top).max(sf(16.0));
    let label_top = plot_bot + sf(4.0);
    let label_bot = chart_bot - sf(5.0);

    // Sliding selection highlight pill across the 7 day columns.
    let sel_pos = motion.map_or(selected_day as f32, |anim| {
        anim.selected_day_pos.value.clamp(0.0, 6.0)
    });
    let (col0_l, col0_r) = screen_time_day_column_x(0, pad, content_w, dpi);
    let (col6_l, _) = screen_time_day_column_x(6, pad, content_w, dpi);
    let col_span_w = (col0_r - col0_l) as f32;
    let sel_col_l = col0_l as f32 + ((col6_l - col0_l) as f32) * (sel_pos / 6.0);
    let sel_pill_l = sel_col_l + sf(2.0);
    let sel_pill_r = sel_col_l + col_span_w - sf(2.0);
    d2d.fill_rrect_bordered(
        sel_pill_l,
        chart_top + sf(4.0),
        sel_pill_r,
        chart_bot - sf(4.0),
        sf(7.0),
        d2d_rgba(accent_rgb, if is_dark { 0.13 } else { 0.10 }),
        d2d_rgba(accent_rgb, if is_dark { 0.28 } else { 0.22 }),
        1.0,
    );

    // Subtle dashed 7-day average reference line across the plot.
    if panel.average_ratio.is_finite() && panel.average_ratio > 0.02 {
        let avg_r = panel.average_ratio.clamp(0.02, 1.0);
        let avg_y = (plot_bot - avg_r * plot_h).round() + 0.5;
        let line_l = pad_f + sf(10.0);
        let line_r = right_f - sf(10.0);
        let dash = sf(3.5);
        let gap = sf(3.5);
        let dash_col = d2d_rgba(pal.text_secondary, if is_dark { 0.24 } else { 0.22 });
        let mut x = line_l;
        while x < line_r {
            let x2 = (x + dash).min(line_r);
            d2d.draw_line(x, avg_y, x2, avg_y, dash_col, 1.0);
            x += dash + gap;
        }
    }

    // Determine which day shows the floating duration label above its bar:
    // hovered day takes priority so users can peek any day before clicking,
    // then keyboard-focused day, otherwise the currently selected day.
    let hovered_day = hovered_id
        .and_then(|id| id.checked_sub(SCREEN_TIME_DAY_BASE))
        .map(|i| i as usize)
        .filter(|&i| i < 7);
    let focused_day = focused_id
        .and_then(|id| id.checked_sub(SCREEN_TIME_DAY_BASE))
        .map(|i| i as usize)
        .filter(|&i| i < 7);
    let readout_day = hovered_day.or(focused_day).unwrap_or(selected_day);

    for day_idx in 0..7 {
        let (col_l_i, col_r_i) = screen_time_day_column_x(day_idx, pad, content_w, dpi);
        let col_l = col_l_i as f32;
        let col_r = col_r_i as f32;
        let col_w = (col_r - col_l).max(sf(12.0));
        let col_cx = (col_l + col_r) * 0.5;
        let is_selected = day_idx == selected_day;

        let hover_v = motion.map_or(0.0, |anim| anim.day_hover[day_idx].value.clamp(0.0, 1.0));
        let press_v = motion.map_or(0.0, |anim| anim.day_press[day_idx].value.clamp(0.0, 1.0));

        // Hover / press column wash for non-selected bars (selected bar uses sliding pill).
        if !is_selected && (hover_v > 0.005 || press_v > 0.005) {
            let inset = sf(2.0) + press_v * sf(1.0);
            let wash_alpha = hover_v * (if is_dark { 0.42 } else { 0.55 }) + press_v * 0.22;
            d2d.fill_rrect(
                col_l + inset,
                chart_top + sf(4.0) + press_v * sf(1.0),
                col_r - inset,
                chart_bot - sf(4.0) - press_v * sf(1.0),
                sf(7.0),
                d2d_rgba(pal.hover, wash_alpha.clamp(0.0, 0.90)),
            );
        }

        // Bar geometry with smooth spring height + slight tactile press compression.
        let raw_ratio = motion.map_or(panel.days[day_idx].ratio, |anim| {
            anim.day_bar_ratios[day_idx].value
        });
        let ratio = if raw_ratio.is_finite() {
            raw_ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let has_time = panel.days[day_idx].total_secs > 0;
        let press_scale = 1.0 - press_v * 0.06;
        let bar_w = (col_w * 0.44).clamp(sf(12.0), sf(18.0)) + hover_v * sf(1.2);
        let bar_h = if has_time {
            (ratio * plot_h * press_scale).max(sf(4.0))
        } else {
            sf(2.5)
        };
        let bar_l = col_cx - bar_w * 0.5;
        let bar_r = col_cx + bar_w * 0.5;
        let bar_t = plot_bot - bar_h;
        let bar_rad = sf(4.5).min(bar_w * 0.5).min(bar_h * 0.5);

        let bar_alpha = if is_selected {
            1.0
        } else if has_time {
            let base = if is_dark { 0.28 } else { 0.25 };
            let target = if is_dark { 0.70 } else { 0.65 };
            base + (target - base) * hover_v
        } else {
            let base = 0.12;
            base + 0.12 * hover_v
        };
        d2d.fill_rrect(
            bar_l,
            bar_t,
            bar_r,
            plot_bot,
            bar_rad,
            d2d_rgba(accent_rgb, bar_alpha.clamp(0.0, 1.0)),
        );

        // Weekday short label beneath each bar.
        let label_color = if is_selected {
            text_fg
        } else if hover_v > 0.2 {
            d2d_rgba(pal.text_primary, 0.72 + 0.28 * hover_v)
        } else {
            sub_fg
        };
        let label_weight = if is_selected {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_MEDIUM
        };
        d2d.draw_text(
            &panel.days[day_idx].weekday_short,
            d2d_rect(col_l, label_top, col_r, label_bot),
            sf(10.5),
            label_weight,
            TextAlign::Center,
            label_color,
            true,
        );

        // Subtle dot marker on today when another day is selected so today stays anchored.
        if panel.days[day_idx].is_today && !is_selected {
            d2d.fill_circle(
                col_cx,
                chart_bot - sf(3.2),
                sf(1.6),
                d2d_rgba(accent_rgb, 0.85),
            );
        }
    }

    // Floating duration readout above the active (hovered/focused/selected) bar.
    {
        let (col_l_i, col_r_i) = screen_time_day_column_x(readout_day, pad, content_w, dpi);
        let cx = (col_l_i + col_r_i) as f32 * 0.5;
        let readout = &panel.days[readout_day].duration_text;
        let readout_w =
            (d2d.measure_text_width(readout, sf(9.5), DWRITE_FONT_WEIGHT_SEMI_BOLD, false)
                + sf(6.0))
            .max(sf(34.0));
        let rl = (cx - readout_w * 0.5).clamp(
            pad_f + sf(6.0),
            (right_f - sf(6.0) - readout_w).max(pad_f + sf(6.0)),
        );
        let readout_col = if readout_day == selected_day || hovered_day == Some(readout_day) {
            accent_fg
        } else {
            sub_fg
        };
        d2d.draw_text(
            readout,
            d2d_rect(rl, chart_top + sf(5.0), rl + readout_w, plot_top - sf(1.0)),
            sf(9.5),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Center,
            readout_col,
            true,
        );
    }

    // ------------------------------------------------------------------
    // 6. Footer ("The last seven days: 4h 52m a day on average. Pick a day to see its apps.")
    // ------------------------------------------------------------------
    let footer_top = base_y + m.footer_top as f32;
    let footer_bot = footer_top + m.footer_h as f32;
    d2d.draw_wrapped_text(
        &panel.footer,
        d2d_rect(pad_f, footer_top, right_f, footer_bot),
        sf(11.0),
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Left,
        d2d_rgba(pal.text_secondary, 0.90),
    );

    m.total_h
}

#[allow(clippy::too_many_arguments)]
fn draw_app_row_content(
    d2d: &mut DcD2d,
    icon_bitmaps: &mut D2dIconBitmapCache,
    row: &ScreenTimeAppRow,
    left: f32,
    right: f32,
    row_top: f32,
    row_h: f32,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
    alpha: f32,
    hover_v: f32,
) {
    let sf = |v: f32| v * dpi;
    let icon_sz = sf(20.0);
    let icon_l = left + sf(6.0);
    let icon_t = row_top + (row_h - icon_sz) * 0.5;
    let icon_dst = d2d_rect(icon_l, icon_t, icon_l + icon_sz, icon_t + icon_sz);

    if let Some(icon) = row.icon.as_deref() {
        icon_bitmaps.draw_revision_icon_alpha(
            d2d,
            icon.width,
            icon.height,
            &icon.bgra,
            icon_dst,
            alpha,
        );
    } else {
        // Refined monogram badge fallback when an app has no cached icon yet.
        d2d.fill_rrect(
            icon_l,
            icon_t,
            icon_l + icon_sz,
            icon_t + icon_sz,
            sf(5.0),
            d2d_rgba(pal.accent, (if is_dark { 0.20 } else { 0.14 }) * alpha),
        );
        let initial = row
            .name
            .chars()
            .find(|c| c.is_alphanumeric())
            .and_then(|c| c.to_uppercase().next())
            .unwrap_or('A');
        let mut buf = [0u8; 4];
        let glyph_str = initial.encode_utf8(&mut buf);
        d2d.draw_text(
            glyph_str,
            icon_dst,
            sf(10.5),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Center,
            d2d_rgba(pal.accent, alpha),
            false,
        );
    }

    let text_l = left + sf(34.0);
    let text_r = (right - sf(6.0)).max(text_l + sf(32.0));
    let dur_w = (d2d.measure_text_width(
        &row.duration_text,
        sf(11.5),
        DWRITE_FONT_WEIGHT_MEDIUM,
        false,
    ) + sf(6.0))
    .min((text_r - text_l) * 0.42);
    let name_r = (text_r - dur_w - sf(6.0)).max(text_l + sf(20.0));
    let line_t = row_top + sf(4.0);
    let line_b = row_top + sf(21.0);

    d2d.draw_text(
        &row.name,
        d2d_rect(text_l, line_t, name_r, line_b),
        sf(12.0),
        DWRITE_FONT_WEIGHT_MEDIUM,
        TextAlign::Left,
        d2d_rgba(pal.text_primary, alpha),
        true,
    );

    let dur_rgb = if hover_v > 0.35 {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    d2d.draw_text(
        &row.duration_text,
        d2d_rect(text_r - dur_w, line_t, text_r, line_b),
        sf(11.5),
        DWRITE_FONT_WEIGHT_MEDIUM,
        TextAlign::Right,
        d2d_rgba(dur_rgb, alpha),
        true,
    );
}
