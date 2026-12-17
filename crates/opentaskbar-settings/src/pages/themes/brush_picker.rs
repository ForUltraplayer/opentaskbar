// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::semicolon_if_nothing_returned)]
use std::cell::Cell;
use std::rc::Rc;

use crate::*;

const SV_FIELD_COLS: usize = 24;
const SV_FIELD_ROWS: usize = 12;
const SV_FIELD_W: f32 = 312.0;
const SV_FIELD_H: f32 = 144.0;
/// Width of the colour bars inside the picker card.
const BAR_W: f32 = 312.0;

/// Height of the hue and opacity pills; the input slider's hit area matches it.
const BRUSH_TRACK_H: f32 = 14.0;
#[cfg(test)]
pub(crate) const BRUSH_HUE_MAX: f32 = 359.0;
#[cfg(test)]
pub(crate) const BRUSH_ALPHA_MAX: f32 = 255.0;

/// Hue in degrees for a hue-slider value (one-degree steps).
#[cfg(test)]
pub(crate) fn brush_hue_from_slider(value: f32) -> f64 {
    f64::from(value.round().clamp(0.0, BRUSH_HUE_MAX))
}

/// 8-bit alpha for an opacity-slider value.
#[cfg(test)]
pub(crate) fn brush_alpha_from_slider(value: f32) -> u8 {
    value.round().clamp(0.0, BRUSH_ALPHA_MAX) as u8
}

/// PlainUI theme for the hue/opacity input layer. Every role the slider paints
/// is transparent so the hand-painted gradient and thumb stay as they are; only
/// the keyboard focus ring shows, shaped like the 14 DIP pill.
fn brush_track_slider_theme() -> plainui::theme::Theme {
    use plainui::semantic::SemanticColor;
    let mut theme = plainui::theme::global_theme().unwrap_or_default();
    let clear = gpui::transparent_black();
    for role in [
        SemanticColor::Muted,
        SemanticColor::Primary,
        SemanticColor::Surface,
        SemanticColor::Border,
        SemanticColor::Disabled,
        SemanticColor::DisabledForeground,
    ] {
        theme.colors.set(role, clear);
    }
    theme.colors.hover = clear;
    let density = theme.tokens.density.factor().max(f32::EPSILON);
    theme.tokens.control_sm = BRUSH_TRACK_H / density;
    theme.tokens.radius_sm = BRUSH_TRACK_H * 0.5 / density;
    theme
}

/// Invisible PlainUI `Slider` that drives a hue or opacity pill: whole-unit
/// steps over `0..=max`, pointer capture while dragging, arrow/Page/Home/End
/// keys when focused.
pub(crate) fn brush_track_slider(
    id: &'static str,
    max: f32,
    value: f32,
    focus: FocusHandle,
    label: Option<SharedString>,
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> plainui::components::Slider {
    let slider = plainui::components::Slider::new(id, 0.0, max, value.clamp(0.0, max))
        .step(1.0)
        .theme(brush_track_slider_theme())
        .focus_handle(focus)
        .on_change(on_change);
    match label {
        Some(label) => slider.accessible_label(label),
        None => slider,
    }
}

/// Linear ramp between two colours for the picker bars.
fn ramp_between(
    from: opentaskbar_design::tokens::Rgba,
    to: opentaskbar_design::tokens::Rgba,
    f: f32,
) -> opentaskbar_design::tokens::Rgba {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * f).round() as u8;
    opentaskbar_design::tokens::Rgba::new(
        mix(from.r, to.r),
        mix(from.g, to.g),
        mix(from.b, to.b),
        mix(from.a, to.a),
    )
}

/// One colour bar: ramp, thumb and an invisible PlainUI slider that drags and
/// keys the component. Styled with the settings theme so the card matches the
/// rest of the app.
#[allow(clippy::too_many_arguments)]
fn color_bar(
    id: &'static str,
    slider_id: &'static str,
    t: &UiTheme,
    frac: f32,
    thumb: opentaskbar_design::tokens::Rgba,
    steps: usize,
    ramp: impl Fn(f32) -> opentaskbar_design::tokens::Rgba + 'static,
    component: BrushComponent,
    focus: gpui::FocusHandle,
    entity: gpui::WeakEntity<SettingsView>,
) -> gpui::AnyElement {
    let mut bar = div()
        .id(id)
        .relative()
        .w(px(BAR_W))
        .h(px(14.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(rgba(t.border))
        .overflow_hidden()
        .flex();
    for i in 0..steps {
        let f = i as f32 / (steps.max(2) - 1) as f32;
        bar = bar.child(div().flex_1().h_full().bg(rgba(ramp(f).to_gpui())));
    }
    let thumb_x = (frac * BAR_W - 7.0).clamp(0.0, BAR_W - 14.0);
    bar = bar.child(
        div()
            .absolute()
            .left(px(thumb_x))
            .top(px(0.0))
            .w(px(14.0))
            .h(px(14.0))
            .rounded(px(7.0))
            .border_2()
            .border_color(rgba(t.text_primary))
            .bg(rgba(thumb.to_gpui())),
    );
    bar.child(div().absolute().inset_0().child(brush_track_slider(
        slider_id,
        100.0,
        frac * 100.0,
        focus,
        None,
        move |value, _, app| {
            let _ = entity.update(app, |this, cx| {
                this.set_brush_component(component, value / 100.0, cx);
            });
        },
    )))
    .into_any_element()
}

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
        let field_hue = sv_field_hue(self.brush_hsv, active_color);
        let sv_bounds: Rc<Cell<Option<SvFieldRect>>> = Rc::new(Cell::new(None));
        let prepaint_bounds = sv_bounds.clone();
        let down_bounds = sv_bounds.clone();
        let move_bounds = sv_bounds;
        let marker_x = (active_hsv.s * f64::from(SV_FIELD_W) - 7.0)
            .clamp(0.0, f64::from(SV_FIELD_W) - 14.0) as f32;
        let marker_y = ((1.0 - active_hsv.v) * f64::from(SV_FIELD_H) - 7.0)
            .clamp(0.0, f64::from(SV_FIELD_H) - 14.0) as f32;
        let sv_field = div()
            .id("figma-sv-field")
            .relative()
            .w(px(SV_FIELD_W))
            .h(px(SV_FIELD_H))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgba(t.border))
            .overflow_hidden()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    if let Some(rect) = down_bounds.get() {
                        let hue = sv_field_hue(this.brush_hsv, this.brush_active_color());
                        if let Some(cell) = sv_field_hsv_at(
                            hue,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            rect,
                            SV_FIELD_COLS,
                            SV_FIELD_ROWS,
                        ) {
                            this.set_brush_hsv(cell, cx);
                        }
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                if ev.dragging()
                    && let Some(rect) = move_bounds.get()
                {
                    let hue = sv_field_hue(this.brush_hsv, this.brush_active_color());
                    if let Some(cell) = sv_field_hsv_at(
                        hue,
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        rect,
                        SV_FIELD_COLS,
                        SV_FIELD_ROWS,
                    ) && (this.brush_hsv != cell
                        || this.brush_active_color() != cell.to_rgba(this.brush_alpha))
                    {
                        this.set_brush_hsv(cell, cx);
                    }
                }
            }))
            .child(
                gpui::canvas(
                    move |bounds, _, _| {
                        prepaint_bounds.set(Some(SvFieldRect::from_bounds(bounds)));
                    },
                    move |bounds, (), window, _| {
                        paint_sv_field_grid(
                            bounds,
                            field_hue,
                            SV_FIELD_COLS,
                            SV_FIELD_ROWS,
                            window,
                        );
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(px(marker_x))
                    .top(px(marker_y))
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded(px(7.0))
                    .border_2()
                    .border_color(rgba(t.text_primary))
                    .bg(rgba(active_color.to_gpui())),
            );

        // Hue / Saturation / Brightness / Alpha ramps share one builder.
        const RAMP_STEPS: usize = 36;
        let hue = active_hsv.h;
        let (sat, val) = (active_hsv.s, active_hsv.v);
        let gray_end = Hsv::new(hue, 0.0, val).to_rgba(255);
        let sat_end = Hsv::new(hue, 1.0, val).to_rgba(255);
        let black_end = Hsv::new(hue, sat, 0.0).to_rgba(255);
        let bright_end = Hsv::new(hue, sat, 1.0).to_rgba(255);
        let alpha_end = opentaskbar_design::tokens::Rgba::new(
            active_color.r,
            active_color.g,
            active_color.b,
            255,
        );
        let alpha_start = opentaskbar_design::tokens::Rgba::new(
            active_color.r,
            active_color.g,
            active_color.b,
            0,
        );
        let bars = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(color_bar(
                "figma-hue-bar",
                "figma-hue-slider",
                t,
                (hue / 359.0) as f32,
                Hsv::new(hue, 1.0, 1.0).to_rgba(255),
                RAMP_STEPS,
                move |f| Hsv::new(f64::from(f) * 359.0, 1.0, 1.0).to_rgba(255),
                BrushComponent::Hue,
                self.switch_focus_handle(&gpui::ElementId::from("figma-hue-slider"), cx),
                cx.entity().downgrade(),
            ))
            .child(color_bar(
                "figma-sat-bar",
                "figma-sat-slider",
                t,
                sat as f32,
                active_color,
                RAMP_STEPS,
                move |f| ramp_between(gray_end, sat_end, f),
                BrushComponent::Saturation,
                self.switch_focus_handle(&gpui::ElementId::from("figma-sat-slider"), cx),
                cx.entity().downgrade(),
            ))
            .child(color_bar(
                "figma-val-bar",
                "figma-val-slider",
                t,
                val as f32,
                active_color,
                RAMP_STEPS,
                move |f| ramp_between(black_end, bright_end, f),
                BrushComponent::Value,
                self.switch_focus_handle(&gpui::ElementId::from("figma-val-slider"), cx),
                cx.entity().downgrade(),
            ))
            .child(color_bar(
                "figma-alpha-bar",
                "figma-alpha-slider",
                t,
                f32::from(self.brush_alpha) / 255.0,
                active_color,
                RAMP_STEPS,
                move |f| ramp_between(alpha_start, alpha_end, f),
                BrushComponent::Alpha,
                self.switch_focus_handle(&gpui::ElementId::from("figma-alpha-slider"), cx),
                cx.entity().downgrade(),
            ));

        // Match the popup menus: their surface token at the configured menu
        // opacity, the menu border settings and a soft elevation shadow, so the
        // card reads as the same glass material instead of a solid panel.
        let is_dark = self.is_dark();
        let pal = opentaskbar_design::active_palette(is_dark);
        let menu_base =
            crate::pages::themes::resolved_theme_token_rgba("MenuMaterial", pal.surface);
        let menu_fill = match self.settings.menu_background {
            SurfaceBackground::None => 0x0000_0000,
            SurfaceBackground::TrueBlack => 0x0000_00ff,
            SurfaceBackground::Solid => {
                TokenRgba::new(menu_base.r, menu_base.g, menu_base.b, 255).to_gpui()
            }
            SurfaceBackground::Glass | SurfaceBackground::Unknown => TokenRgba::new(
                menu_base.r,
                menu_base.g,
                menu_base.b,
                ((self.settings.menu_opacity.clamp(0.25, 1.0)) * 255.0).round() as u8,
            )
            .to_gpui(),
        };
        let menu_border = self
            .settings
            .menu_border_color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or_else(|| {
                TokenRgba::new(pal.border_rgb.0, pal.border_rgb.1, pal.border_rgb.2, 255).to_gpui()
            });
        let menu_border_w = self.settings.menu_border_thickness.clamp(0.0, 3.0) as f32;
        let mut modal = div()
            .id("figma-brush-modal")
            .relative()
            .left(px(self.brush_modal_offset.0))
            .top(px(self.brush_modal_offset.1))
            .w(px(420.0))
            .max_w_full()
            .p(px(18.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .rounded(px(14.0))
            .bg(rgba(menu_fill))
            .when(menu_border_w > 0.0, |el| {
                el.border(px(menu_border_w)).border_color(rgba(menu_border))
            })
            .shadow(vec![gpui::BoxShadow {
                color: crate::group_editor::shadow_hsla(if is_dark {
                    0x0000_0073
                } else {
                    0x0000_0033
                }),
                blur_radius: px(28.0),
                spread_radius: px(0.0),
                offset: gpui::point(px(0.0), px(10.0)),
                inset: false,
            }])
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

        // Header
        modal = modal
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(12.0))
                    .right(px(12.0))
                    .h(px(1.0))
                    .bg(rgba(t.separator)),
            )
            .track_focus(&self.brush_picker_focus)
            .tab_group();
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
        modal = modal.child(sv_field).child(bars);

        // Editable HEX box + Opacity % readout
        let hex_focus = self.brush_hex_focus.clone();
        modal = modal.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(brush_swatch(active_color, 30.0))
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
                        hex_focus.focus(window, cx);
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
                            if let Some(hsla) =
                                plainui::components::parse_hex_color(&this.brush_hex)
                            {
                                let rgba: gpui::Rgba = hsla.into();
                                let color = opentaskbar_design::tokens::Rgba::new(
                                    (rgba.r * 255.0).round() as u8,
                                    (rgba.g * 255.0).round() as u8,
                                    (rgba.b * 255.0).round() as u8,
                                    (rgba.a * 255.0).round() as u8,
                                );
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

        // Numeric channel readout (R/G/B and H/S/V plus alpha).
        let channel_rgb = active_color;
        let channel_hsv = active_hsv;
        let channel_text = |text: String, t: &UiTheme| {
            div()
                .text_size(px(fonts::scaled_size(11.0)))
                .text_color(rgba(t.text_secondary))
                .child(text)
        };
        modal = modal.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(channel_text(
                    format!(
                        "R {}  G {}  B {}",
                        channel_rgb.r, channel_rgb.g, channel_rgb.b
                    ),
                    t,
                ))
                .child(channel_text(
                    format!(
                        "H {:.0}°  S {:.0}%  V {:.0}%",
                        channel_hsv.h,
                        channel_hsv.s * 100.0,
                        channel_hsv.v * 100.0
                    ),
                    t,
                )),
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
            let sw = opentaskbar_design::tokens::Rgba::from_rgb(r, g, b);
            swatch_row = swatch_row.child(
                div()
                    .id(SharedString::from(format!("figma-swatch-{idx}")))
                    .w(px(28.0))
                    .h(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_brush_hsv(Hsv::from(sw), cx);
                    }))
                    .child(brush_swatch(sw, 22.0)),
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
                .bg(rgba(crate::components::modal_scrim(t, 0x78)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.close_brush_picker(window, cx);
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                    if let Some((last_x, last_y)) = this.brush_drag_origin {
                        if !ev.dragging() {
                            this.brush_drag_origin = None;
                            cx.notify();
                            return;
                        }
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
                )
                .child(modal)
                .into_any_element(),
        )
    }
}

/// PlainUI swatch for brush preview/quick colours; themed via the synced global theme.
fn brush_swatch(
    color: opentaskbar_design::tokens::Rgba,
    size: f32,
) -> plainui::components::ColorSwatch {
    plainui::components::ColorSwatch::new(crate::plainui_theme::rgba_u32_to_hsla(color.to_gpui()))
        .size(px(size))
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SvFieldRect {
    origin_x: f32,
    origin_y: f32,
    width: f32,
    height: f32,
}

impl SvFieldRect {
    fn from_bounds(bounds: gpui::Bounds<gpui::Pixels>) -> Self {
        Self {
            origin_x: f32::from(bounds.origin.x),
            origin_y: f32::from(bounds.origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
        }
    }
}

/// Resolves the SV field's hue while preserving the active `brush_hsv` hue on
/// gray, white, black, or low-value quantized colors where `Hsv::from(Rgba)`
/// collapses hue to `0.0` or drifts under 8-bit rounding.
fn sv_field_hue(brush_hsv: Hsv, active_color: opentaskbar_design::tokens::Rgba) -> f64 {
    if brush_hsv.to_rgba(active_color.a) == active_color {
        return brush_hsv.h;
    }
    if active_color.r == active_color.g && active_color.g == active_color.b {
        brush_hsv.h
    } else {
        Hsv::from(active_color).h
    }
}

/// Maps a window-space pointer position inside the SV field bounds to a clamped
/// `(col, row)` cell index on the `cols × rows` discrete grid.
fn sv_field_cell_at(
    pointer_x: f32,
    pointer_y: f32,
    rect: SvFieldRect,
    cols: usize,
    rows: usize,
) -> Option<(usize, usize)> {
    if cols == 0
        || rows == 0
        || !pointer_x.is_finite()
        || !pointer_y.is_finite()
        || !rect.origin_x.is_finite()
        || !rect.origin_y.is_finite()
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        return None;
    }
    let norm_x = ((pointer_x - rect.origin_x) / rect.width).clamp(0.0, 1.0);
    let norm_y = ((pointer_y - rect.origin_y) / rect.height).clamp(0.0, 1.0);
    let col = ((norm_x * cols as f32).floor() as usize).min(cols - 1);
    let row = ((norm_y * rows as f32).floor() as usize).min(rows - 1);
    Some((col, row))
}

/// Converts a window-space pointer position to the discrete SV grid's HSV value.
fn sv_field_hsv_at(
    hue: f64,
    pointer_x: f32,
    pointer_y: f32,
    rect: SvFieldRect,
    cols: usize,
    rows: usize,
) -> Option<Hsv> {
    let (col, row) = sv_field_cell_at(pointer_x, pointer_y, rect, cols, rows)?;
    Some(field_cell_hsv(hue, col, row, cols, rows))
}

/// Paints the `cols × rows` discrete SV cells directly into the canvas bounds
/// using shared cell edges so adjacent quads never leave subpixel seams.
fn paint_sv_field_grid(
    bounds: gpui::Bounds<gpui::Pixels>,
    field_hue: f64,
    cols: usize,
    rows: usize,
    window: &mut Window,
) {
    let rect = SvFieldRect::from_bounds(bounds);
    if cols == 0
        || rows == 0
        || !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        return;
    }
    let cols_f = cols as f32;
    let rows_f = rows as f32;
    for row in 0..rows {
        let y0 = rect.origin_y + (row as f32 * rect.height) / rows_f;
        let y1 = rect.origin_y + ((row + 1) as f32 * rect.height) / rows_f;
        for col in 0..cols {
            let x0 = rect.origin_x + (col as f32 * rect.width) / cols_f;
            let x1 = rect.origin_x + ((col + 1) as f32 * rect.width) / cols_f;
            let cell = field_cell_hsv(field_hue, col, row, cols, rows);
            let cell_bounds = gpui::Bounds::new(
                gpui::point(px(x0), px(y0)),
                gpui::size(px(x1 - x0), px(y1 - y0)),
            );
            window.paint_quad(gpui::fill(cell_bounds, rgba(cell.to_rgba(255).to_gpui())));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SV_FIELD_COLS, SV_FIELD_H, SV_FIELD_ROWS, SV_FIELD_W, SvFieldRect, sv_field_cell_at,
        sv_field_hsv_at, sv_field_hue,
    };
    use crate::field_cell_hsv;
    use opentaskbar_design::brush::Hsv;
    use opentaskbar_design::tokens::Rgba;

    const RECT: SvFieldRect = SvFieldRect {
        origin_x: 40.0,
        origin_y: 80.0,
        width: SV_FIELD_W - 2.0,
        height: SV_FIELD_H - 2.0,
    };

    #[test]
    fn sv_field_corners_map_to_expected_cells_and_hsv() {
        let hue = 215.0;
        let cases = [
            (RECT.origin_x, RECT.origin_y, 0, 0),
            (
                RECT.origin_x + RECT.width,
                RECT.origin_y,
                SV_FIELD_COLS - 1,
                0,
            ),
            (
                RECT.origin_x,
                RECT.origin_y + RECT.height,
                0,
                SV_FIELD_ROWS - 1,
            ),
            (
                RECT.origin_x + RECT.width,
                RECT.origin_y + RECT.height,
                SV_FIELD_COLS - 1,
                SV_FIELD_ROWS - 1,
            ),
        ];
        for (x, y, col, row) in cases {
            assert_eq!(
                sv_field_cell_at(x, y, RECT, SV_FIELD_COLS, SV_FIELD_ROWS),
                Some((col, row))
            );
            assert_eq!(
                sv_field_hsv_at(hue, x, y, RECT, SV_FIELD_COLS, SV_FIELD_ROWS),
                Some(field_cell_hsv(hue, col, row, SV_FIELD_COLS, SV_FIELD_ROWS))
            );
        }
    }

    #[test]
    fn sv_field_center_and_cell_midpoints_round_trip() {
        let hue = 142.0;
        assert_eq!(
            sv_field_cell_at(
                RECT.origin_x + RECT.width * 0.5,
                RECT.origin_y + RECT.height * 0.5,
                RECT,
                SV_FIELD_COLS,
                SV_FIELD_ROWS,
            ),
            Some((SV_FIELD_COLS / 2, SV_FIELD_ROWS / 2))
        );
        for row in 0..SV_FIELD_ROWS {
            let y = RECT.origin_y + ((row as f32 + 0.5) * RECT.height) / SV_FIELD_ROWS as f32;
            for col in 0..SV_FIELD_COLS {
                let x = RECT.origin_x + ((col as f32 + 0.5) * RECT.width) / SV_FIELD_COLS as f32;
                assert_eq!(
                    sv_field_cell_at(x, y, RECT, SV_FIELD_COLS, SV_FIELD_ROWS),
                    Some((col, row))
                );
                assert_eq!(
                    sv_field_hsv_at(hue, x, y, RECT, SV_FIELD_COLS, SV_FIELD_ROWS),
                    Some(field_cell_hsv(hue, col, row, SV_FIELD_COLS, SV_FIELD_ROWS))
                );
            }
        }
    }

    #[test]
    fn sv_field_clamps_out_of_bounds_edges() {
        assert_eq!(
            sv_field_cell_at(
                RECT.origin_x - 24.0,
                RECT.origin_y - 12.0,
                RECT,
                SV_FIELD_COLS,
                SV_FIELD_ROWS,
            ),
            Some((0, 0))
        );
        assert_eq!(
            sv_field_cell_at(
                RECT.origin_x + RECT.width + 24.0,
                RECT.origin_y + RECT.height + 12.0,
                RECT,
                SV_FIELD_COLS,
                SV_FIELD_ROWS,
            ),
            Some((SV_FIELD_COLS - 1, SV_FIELD_ROWS - 1))
        );
        assert_eq!(
            sv_field_cell_at(
                RECT.origin_x - 1.0,
                RECT.origin_y + RECT.height * 0.5,
                RECT,
                SV_FIELD_COLS,
                SV_FIELD_ROWS,
            ),
            Some((0, SV_FIELD_ROWS / 2))
        );
        assert_eq!(
            sv_field_cell_at(
                RECT.origin_x + RECT.width + 1.0,
                RECT.origin_y + RECT.height * 0.5,
                RECT,
                SV_FIELD_COLS,
                SV_FIELD_ROWS,
            ),
            Some((SV_FIELD_COLS - 1, SV_FIELD_ROWS / 2))
        );
    }

    #[test]
    fn sv_field_rejects_degenerate_and_non_finite_inputs() {
        assert_eq!(
            sv_field_cell_at(RECT.origin_x, RECT.origin_y, RECT, 0, SV_FIELD_ROWS),
            None
        );
        assert_eq!(
            sv_field_cell_at(RECT.origin_x, RECT.origin_y, RECT, SV_FIELD_COLS, 0),
            None
        );
        assert_eq!(
            sv_field_cell_at(
                RECT.origin_x,
                RECT.origin_y,
                SvFieldRect { width: 0.0, ..RECT },
                SV_FIELD_COLS,
                SV_FIELD_ROWS,
            ),
            None
        );
        assert_eq!(
            sv_field_cell_at(
                RECT.origin_x,
                RECT.origin_y,
                SvFieldRect {
                    height: -4.0,
                    ..RECT
                },
                SV_FIELD_COLS,
                SV_FIELD_ROWS,
            ),
            None
        );
        assert_eq!(
            sv_field_cell_at(f32::NAN, RECT.origin_y, RECT, SV_FIELD_COLS, SV_FIELD_ROWS),
            None
        );
        assert_eq!(
            sv_field_cell_at(
                RECT.origin_x,
                f32::INFINITY,
                RECT,
                SV_FIELD_COLS,
                SV_FIELD_ROWS
            ),
            None
        );
    }

    #[test]
    fn sv_field_hue_preserves_hue_in_gray_and_black_tones() {
        let hue = 210.0;
        let black = Hsv::new(hue, 0.75, 0.0);
        assert_eq!(sv_field_hue(black, black.to_rgba(255)), hue);

        let white = Hsv::new(hue, 0.0, 1.0);
        assert_eq!(sv_field_hue(white, white.to_rgba(255)), hue);

        let gray = Hsv::new(hue, 0.0, 0.5);
        assert_eq!(sv_field_hue(gray, gray.to_rgba(255)), hue);

        let dark_cell = field_cell_hsv(hue, 0, SV_FIELD_ROWS - 1, SV_FIELD_COLS, SV_FIELD_ROWS);
        assert_eq!(sv_field_hue(dark_cell, dark_cell.to_rgba(255)), hue);

        // Unsynced chromatic gradient stop uses the stop's hue; achromatic keeps brush_hsv.h.
        let green_stop = Rgba::from_rgb(0x10, 0xB9, 0x81);
        assert_eq!(sv_field_hue(black, green_stop), Hsv::from(green_stop).h);
        let gray_stop = Rgba::from_rgb(0x80, 0x80, 0x80);
        assert_eq!(sv_field_hue(black, gray_stop), hue);
    }
}
