// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::semicolon_if_nothing_returned)]
use crate::ui::settings::*;

impl SettingsView {
    /// Shared Figma-style floating Color & Gradient Brush Picker modal (used by both
    /// `ThemeBrushPicker` tokens and surface border colors).
    pub(crate) fn render_brush_picker_overlay(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.brush_picker_open {
            return None;
        }
        let allow_gradient = self.brush_picker_target == BrushPickerTarget::ThemeToken;
        let is_gradient = allow_gradient && self.brush_mode == BrushMode::Gradient;
        let active_color = self.brush_active_color();
        let active_hsv = Hsv::from(active_color);
        let alpha_pct = ((f32::from(self.brush_alpha) / 255.0) * 100.0).round() as i32;

        let modal_title = match self.brush_picker_target {
            BrushPickerTarget::ThemeToken => loc::t("ThemeBrushPicker"),
            BrushPickerTarget::BorderSurface(_) => loc::t("BorderColorLabel"),
            BrushPickerTarget::ShellButton(kind) => loc::t(shell_color_key(kind)),
            BrushPickerTarget::DynamicIslandBackground => loc::t("DynamicIslandBackground"),
        };

        // 2D Saturation / Value field (Figma-style crisp interactive square).
        const FIELD_COLS: usize = 24;
        const FIELD_ROWS: usize = 12;
        const FIELD_W: f32 = 312.0;
        const FIELD_H: f32 = 144.0;
        let field_hue = active_hsv.h;
        let mut sv_field = div()
            .id("figma-sv-field")
            .relative()
            .w(px(FIELD_W))
            .h(px(FIELD_H))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgba(t.border))
            .overflow_hidden();
        for row in 0..FIELD_ROWS {
            let mut line = div().w_full().h(px(FIELD_H / FIELD_ROWS as f32)).flex();
            for col in 0..FIELD_COLS {
                let cell = field_cell_hsv(field_hue, col, row, FIELD_COLS, FIELD_ROWS);
                let cell_color = cell.to_rgba(255).to_gpui();
                line = line.child(
                    div()
                        .id(SharedString::from(format!("figma-sv-{row}-{col}")))
                        .flex_1()
                        .h_full()
                        .cursor_pointer()
                        .bg(rgba(cell_color))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.set_brush_hsv(cell, cx);
                            }),
                        )
                        .on_mouse_move(cx.listener(
                            move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                                if ev.dragging() {
                                    this.set_brush_hsv(cell, cx);
                                }
                            },
                        )),
                );
            }
            sv_field = sv_field.child(line);
        }
        let marker_x =
            (active_hsv.s * f64::from(FIELD_W) - 7.0).clamp(0.0, f64::from(FIELD_W) - 14.0) as f32;
        let marker_y = ((1.0 - active_hsv.v) * f64::from(FIELD_H) - 7.0)
            .clamp(0.0, f64::from(FIELD_H) - 14.0) as f32;
        sv_field = sv_field.child(
            div()
                .absolute()
                .left(px(marker_x))
                .top(px(marker_y))
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(7.0))
                .border_2()
                .border_color(rgba(0xFFFF_FFFF))
                .bg(rgba(active_color.to_gpui())),
        );

        // Rainbow Hue spectrum bar (36 steps) with circular Figma thumb.
        const BAR_W: f32 = 312.0;
        const HUE_STEPS: usize = 36;
        let mut hue_bar = div()
            .id("figma-hue-bar")
            .relative()
            .w(px(BAR_W))
            .h(px(14.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(rgba(t.border))
            .overflow_hidden()
            .flex();
        for i in 0..HUE_STEPS {
            let hue = (i as f64 * 359.0) / (HUE_STEPS - 1) as f64;
            let seg_color = Hsv::new(hue, 1.0, 1.0).to_rgba(255).to_gpui();
            hue_bar = hue_bar.child(
                div()
                    .id(SharedString::from(format!("figma-hue-{i}")))
                    .flex_1()
                    .h_full()
                    .cursor_pointer()
                    .bg(rgba(seg_color))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let cur = this.brush_active_hsv();
                            this.set_brush_hsv(Hsv::new(hue, cur.s, cur.v), cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                        if ev.dragging() {
                            let cur = this.brush_active_hsv();
                            this.set_brush_hsv(Hsv::new(hue, cur.s, cur.v), cx);
                        }
                    })),
            );
        }
        let hue_thumb_x = ((active_hsv.h / 359.0) * f64::from(BAR_W) - 7.0)
            .clamp(0.0, f64::from(BAR_W) - 14.0) as f32;
        hue_bar = hue_bar.child(
            div()
                .absolute()
                .left(px(hue_thumb_x))
                .top(px(0.0))
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(7.0))
                .border_2()
                .border_color(rgba(0xFFFF_FFFF))
                .bg(rgba(
                    Hsv::new(active_hsv.h, 1.0, 1.0).to_rgba(255).to_gpui(),
                )),
        );

        // Opacity gradient bar (24 steps) with circular thumb.
        const ALPHA_STEPS: usize = 24;
        let mut alpha_bar = div()
            .id("figma-alpha-bar")
            .relative()
            .w(px(BAR_W))
            .h(px(14.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(rgba(t.border))
            .bg(rgba(t.surface_muted))
            .overflow_hidden()
            .flex();
        for i in 0..ALPHA_STEPS {
            let alpha = ((i as f32 / (ALPHA_STEPS - 1) as f32) * 255.0).round() as u8;
            let seg_color = crate::design::tokens::Rgba::new(
                active_color.r,
                active_color.g,
                active_color.b,
                alpha,
            )
            .to_gpui();
            alpha_bar = alpha_bar.child(
                div()
                    .id(SharedString::from(format!("figma-alpha-{i}")))
                    .flex_1()
                    .h_full()
                    .cursor_pointer()
                    .bg(rgba(seg_color))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.set_brush_alpha(alpha, cx);
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                        if ev.dragging() {
                            this.set_brush_alpha(alpha, cx);
                        }
                    })),
            );
        }
        let alpha_thumb_x =
            ((f32::from(self.brush_alpha) / 255.0) * BAR_W - 7.0).clamp(0.0, BAR_W - 14.0);
        alpha_bar = alpha_bar.child(
            div()
                .absolute()
                .left(px(alpha_thumb_x))
                .top(px(0.0))
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(7.0))
                .border_2()
                .border_color(rgba(0xFFFF_FFFF))
                .bg(rgba(active_color.to_gpui())),
        );

        let mut modal = div()
            .id("figma-brush-modal")
            .w(px(348.0))
            .max_w_full()
            .p(px(18.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(14.0))
            .bg(rgba(t.popover_bg))
            .border_1()
            .border_color(rgba(t.border))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

        // Header
        modal = modal.track_focus(&self.brush_picker_focus).tab_group();
        let hover_bg = t.surface_hover;
        modal = modal.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div().flex().items_center().gap(px(8.0)).child(
                        div()
                            .text_size(px(fonts::scaled_size(14.0)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgba(t.text_primary))
                            .child(modal_title),
                    ),
                )
                .child(
                    div()
                        .id("figma-brush-close-x")
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(7.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgba(hover_bg)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_brush_picker(window, cx);
                        }))
                        .child(icon_glyph("\u{E8BB}", 11.0, t.text_secondary)),
                ),
        );

        // Mode segmented bar (Solid | Gradient) — Figma fill-type switcher
        if allow_gradient {
            modal = modal.child(
                div()
                    .w_full()
                    .p(px(3.0))
                    .rounded(px(9.0))
                    .bg(rgba(t.surface_muted))
                    .border_1()
                    .border_color(rgba(t.border))
                    .flex()
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("figma-mode-solid")
                            .flex_1()
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .bg(rgba(if !is_gradient { t.accent } else { 0x0000_0000 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(px(fonts::scaled_size(12.0)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgba(if !is_gradient {
                                t.accent_fg
                            } else {
                                t.text_secondary
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.brush_mode = BrushMode::Solid;
                                cx.notify();
                            }))
                            .child(loc::t("SurfaceSolid")),
                    )
                    .child(
                        div()
                            .id("figma-mode-gradient")
                            .flex_1()
                            .h(px(28.0))
                            .rounded(px(6.0))
                            .bg(rgba(if is_gradient { t.accent } else { 0x0000_0000 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_size(px(fonts::scaled_size(12.0)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgba(if is_gradient {
                                t.accent_fg
                            } else {
                                t.text_secondary
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.brush_mode = BrushMode::Gradient;
                                cx.notify();
                            }))
                            .child(loc::t("Gradient")),
                    ),
            );
        }

        // Gradient stop strip + stop add/remove + angle slider (when Gradient is selected)
        if is_gradient {
            let stop_count = self.brush_stops.len().max(2);
            let mut strip = div()
                .id("figma-gradient-strip")
                .relative()
                .w(px(BAR_W))
                .h(px(24.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(rgba(t.border))
                .overflow_hidden()
                .flex();
            const STRIP_SEGMENTS: usize = 48;
            for segment in 0..STRIP_SEGMENTS {
                let pos = (segment as f64 + 0.5) / STRIP_SEGMENTS as f64;
                let scaled = pos * (stop_count - 1) as f64;
                let index = scaled.floor() as usize;
                let frac = scaled - index as f64;
                let a = self.brush_stops.get(index).copied().unwrap_or_default();
                let b = self
                    .brush_stops
                    .get((index + 1).min(stop_count - 1))
                    .copied()
                    .unwrap_or(a);
                let target = gradient_stop_at(pos, stop_count);
                let segment_color = a.mix(b, frac).to_gpui();
                strip = strip.child(
                    div()
                        .id(SharedString::from(format!("figma-strip-{segment}")))
                        .flex_1()
                        .h_full()
                        .cursor_pointer()
                        .bg(rgba(segment_color))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(stop) = this.brush_stops.get(target).copied() {
                                    this.brush_selected_stop = target;
                                    this.brush_hsv = Hsv::from(stop);
                                    this.brush_alpha = stop.a;
                                    this.brush_hex = stop.hex();
                                    cx.notify();
                                }
                            }),
                        )
                        .on_mouse_move(cx.listener(
                            move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                                if ev.dragging() {
                                    let from = this.brush_selected_stop;
                                    this.move_brush_stop(from, target, cx);
                                }
                            },
                        )),
                );
            }
            for (index, color) in self.brush_stops.iter().enumerate() {
                let left = (index as f32 / (stop_count - 1) as f32) * (BAR_W - 14.0);
                let selected = index == self.brush_selected_stop;
                strip = strip.child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(0.0))
                        .w(px(14.0))
                        .h(px(24.0))
                        .rounded(px(4.0))
                        .border_2()
                        .border_color(rgba(if selected { t.text_primary } else { t.border }))
                        .bg(rgba(color.to_gpui())),
                );
            }

            modal = modal
                .child(strip)
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(button(
                                    "figma-stop-add",
                                    t,
                                    loc::t("ColorAddStop"),
                                    ButtonVariant::Secondary,
                                    cx.listener(|this, _, _, cx| this.add_brush_stop(cx)),
                                ))
                                .child(button(
                                    "figma-stop-remove",
                                    t,
                                    loc::t("ColorRemove"),
                                    ButtonVariant::DangerSubtle,
                                    cx.listener(|this, _, _, cx| this.remove_brush_stop(cx)),
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgba(t.text_secondary))
                                .child(format!(
                                    "{}/{}",
                                    self.brush_stops.len(),
                                    MAX_GRADIENT_STOPS
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(fonts::scaled_size(12.0)))
                                .text_color(rgba(t.text_secondary))
                                .child(loc::t("ColorAngle")),
                        )
                        .child(self.setting_slider(
                            "figma-brush-angle",
                            t,
                            self.brush_angle as f32 / 360.0,
                            37,
                            format!("{:.0}\u{00B0}", self.brush_angle),
                            move |this, i, _, cx| {
                                this.brush_angle = (i as f64 * 360.0 / 36.0).min(360.0);
                                cx.notify();
                            },
                            cx,
                        )),
                );
        }

        // 2D SV Field + Hue + Opacity
        modal = modal.child(sv_field).child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(hue_bar)
                .child(alpha_bar),
        );

        // Editable HEX box + Opacity % readout
        let hex_focus = self.brush_hex_focus.clone();
        modal = modal.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(30.0))
                        .h(px(30.0))
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(rgba(t.border))
                        .bg(rgba(active_color.to_gpui())),
                )
                .child(
                    apply_focus_ring(
                        div()
                            .id("figma-hex-input")
                            .track_focus(&self.brush_hex_focus)
                            .tab_index(0)
                            .flex_1()
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded(px(7.0))
                            .bg(rgba(t.surface_muted))
                            .border_1()
                            .border_color(rgba(t.border))
                            .flex()
                            .items_center()
                            .justify_between()
                            .cursor_text(),
                        t,
                        FocusPolicy::Always,
                    )
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        hex_focus.focus(window);
                    })
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        let mut buffer = this.brush_hex.clone();
                        if apply_keystroke(
                            &mut buffer,
                            &event.keystroke.key,
                            event.keystroke.key_char.as_deref(),
                            false,
                        ) {
                            this.brush_hex = buffer;
                            if let Some(color) = crate::design::brush::parse_hex(&this.brush_hex) {
                                this.brush_hsv = Hsv::from(color);
                                this.brush_alpha = color.a;
                                if this.brush_mode == BrushMode::Gradient
                                    && let Some(stop) =
                                        this.brush_stops.get_mut(this.brush_selected_stop)
                                {
                                    *stop = color;
                                }
                            }
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgba(t.text_secondary))
                            .child(loc::t("ColorHEX")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgba(t.text_primary))
                            .child(self.brush_hex.clone()),
                    ),
                )
                .child(
                    div()
                        .w(px(54.0))
                        .h(px(30.0))
                        .rounded(px(7.0))
                        .bg(rgba(t.surface_muted))
                        .border_1()
                        .border_color(rgba(t.border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t_fmt("Percent", &[&alpha_pct.to_string()])),
                ),
        );

        // Quick swatches row
        const SWATCHES: [(u8, u8, u8); 8] = [
            (0x3B, 0x82, 0xF6),
            (0x63, 0x66, 0xF1),
            (0x8B, 0x5C, 0xF6),
            (0xEC, 0x48, 0x99),
            (0xEF, 0x44, 0x44),
            (0xF5, 0x9E, 0x0B),
            (0x10, 0xB9, 0x81),
            (0xF4, 0xF4, 0xF5),
        ];
        let mut swatch_row = div().w_full().flex().items_center().justify_between();
        for (idx, (r, g, b)) in SWATCHES.into_iter().enumerate() {
            let sw = crate::design::tokens::Rgba::from_rgb(r, g, b);
            swatch_row = swatch_row.child(
                div()
                    .id(SharedString::from(format!("figma-swatch-{idx}")))
                    .w(px(28.0))
                    .h(px(22.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgba(t.border))
                    .bg(rgba(sw.to_gpui()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_brush_hsv(Hsv::from(sw), cx);
                    })),
            );
        }
        modal = modal.child(swatch_row);

        // Footer actions
        let mut footer = div()
            .w_full()
            .pt(px(4.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0));
        match self.brush_picker_target {
            BrushPickerTarget::BorderSurface(index) => {
                footer = footer.child(button(
                    "figma-brush-reset",
                    t,
                    loc::t("Reset"),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, window, cx| {
                        this.reset_border_picker_color(index, window, cx)
                    }),
                ));
            }
            BrushPickerTarget::ShellButton(kind) => {
                footer = footer.child(button(
                    "figma-brush-reset",
                    t,
                    loc::t("Reset"),
                    ButtonVariant::Secondary,
                    cx.listener(move |this, _, window, cx| {
                        this.reset_shell_button_color(kind, window, cx);
                    }),
                ));
            }
            BrushPickerTarget::DynamicIslandBackground => {
                footer = footer.child(button(
                    "figma-brush-reset",
                    t,
                    loc::t("Reset"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, window, cx| {
                        this.settings.dynamic_island_background_color = None;
                        this.settings.dynamic_island_use_theme = true;
                        this.close_brush_picker(window, cx);
                        this.apply_theme_change(Some(window), cx);
                    }),
                ));
            }
            BrushPickerTarget::ThemeToken => footer = footer.child(div()),
        }
        footer = footer.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(button(
                    "figma-brush-cancel",
                    t,
                    loc::t("Close"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, window, cx| {
                        this.close_brush_picker(window, cx);
                    }),
                ))
                .child(button(
                    "figma-brush-apply",
                    t,
                    loc::t("Apply"),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, window, cx| {
                        this.apply_brush_picker_selection(window, cx)
                    }),
                )),
        );
        modal = modal.child(footer);

        Some(
            div()
                .id("figma-brush-backdrop")
                .absolute()
                .inset_0()
                // Keep the scrim inside the rounded window outline.
                .rounded(px(settings_corner_radius(window_chrome::is_windows_11())))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x7800_0000))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_brush_picker(window, cx);
                    }),
                )
                .child(modal)
                .into_any_element(),
        )
    }
}
