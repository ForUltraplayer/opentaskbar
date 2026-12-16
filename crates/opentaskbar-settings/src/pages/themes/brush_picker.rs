// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::semicolon_if_nothing_returned)]
use std::cell::Cell;
use std::rc::Rc;

use crate::*;

/// Width of the colour bars and the gradient strip inside the picker card.
const BAR_W: f32 = 312.0;

impl SettingsView {
    /// Shared Figma-style floating Color & Gradient Brush Picker modal (used by both
    /// `ThemeBrushPicker` tokens and surface border colors).
    /// PlainUI's own HSLA picker drives the brush, so the panel tracks the
    /// component's saturation/value field, hue/alpha sliders and live preview.
    fn plainui_picker(&self, is_gradient: bool, cx: &mut Context<Self>) -> AnyElement {
        use plainui::components::ColorPicker;
        let selected = if is_gradient {
            self.brush_stops
                .get(self.brush_selected_stop)
                .copied()
                .unwrap_or_else(|| self.brush_active_color())
        } else {
            self.brush_active_color()
        };
        let hsla = crate::plainui_theme::rgba_u32_to_hsla(selected.to_gpui());
        let weak = cx.entity().downgrade();
        div()
            .w_full()
            .child(
                ColorPicker::new("figma-plainui-color", hsla)
                    .show_alpha(true)
                    .theme(plainui::theme::global_theme().unwrap_or_default())
                    .on_change(move |next, _, app| {
                        let _ = weak.update(app, |this, cx| {
                            this.apply_plainui_color(next, cx);
                        });
                    }),
            )
            .into_any_element()
    }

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

        let modal_title = match self.brush_picker_target {
            BrushPickerTarget::ThemeToken => loc::t("ThemeBrushPicker"),
            BrushPickerTarget::BorderSurface(_) => loc::t("BorderColorLabel"),
            BrushPickerTarget::ShellButton(kind) => loc::t(shell_color_key(kind)),
            BrushPickerTarget::DynamicIslandBackground => loc::t("DynamicIslandBackground"),
        };

        let mut modal = div()
            .id("figma-brush-modal")
            .relative()
            .left(px(self.brush_modal_offset.0))
            .top(px(self.brush_modal_offset.1))
            // PlainUI's picker lays its label column + bars out at ~360 DIP;
            // the card must fit that plus padding or the header buttons and
            // the alpha thumb clip at the edge.
            .w(px(424.0))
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
                )
                .cursor_move()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                        this.brush_drag_origin =
                            Some((f32::from(ev.position.x), f32::from(ev.position.y)));
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                    if let Some((last_x, last_y)) = this.brush_drag_origin {
                        let x = f32::from(ev.position.x);
                        let y = f32::from(ev.position.y);
                        if x != last_x || y != last_y {
                            this.brush_modal_offset.0 += x - last_x;
                            this.brush_modal_offset.1 += y - last_y;
                            this.brush_drag_origin = Some((x, y));
                            cx.notify();
                        }
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.brush_drag_origin = None;
                        cx.notify();
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.brush_drag_origin = None;
                        cx.notify();
                    }),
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

        // PlainUI HSLA picker (same component as its design system).
        modal = modal.child(self.plainui_picker(is_gradient, cx));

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
