// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::semicolon_if_nothing_returned)]
use std::cell::Cell;
use std::rc::Rc;

use crate::*;
use opentaskbar_design::tokens::{ElevationTokens, TypeRole};

const SV_FIELD_W: f32 = 384.0;
const SV_FIELD_H: f32 = 144.0;
#[cfg(test)]
const SV_FIELD_COLS: usize = 24;
#[cfg(test)]
const SV_FIELD_ROWS: usize = 12;
/// Width of the colour bars inside the picker card. Matches the modal's
/// content box (`420 - 2 * 18`) so every row shares one left/right edge.
const BAR_W: f32 = 384.0;
/// Height of the gradient stop strip.
const STRIP_H: f32 = 24.0;
/// Hairline border around the picker tracks. Absolute children (canvas,
/// thumb, markers, slider overlay) are positioned inside it, so their
/// coordinate space is the content box, not the outer `*_W` constants.
const TRACK_BORDER_DIP: f32 = 1.0;
/// Content width shared by the colour bars, the strip track and their handles.
const BAR_TRACK_W: f32 = BAR_W - 2.0 * TRACK_BORDER_DIP;
/// Content box of the SV field (the canvas and its marker).
const SV_TRACK_W: f32 = SV_FIELD_W - 2.0 * TRACK_BORDER_DIP;
const SV_TRACK_H: f32 = SV_FIELD_H - 2.0 * TRACK_BORDER_DIP;

/// Scrim alpha of the brush-picker layer. The per-layer scrim policy (Theme
/// Studio `0xd9`, widget/email editors `0x99`, brush picker `0x78`) lives in
/// [`opentaskbar_design::tokens::ModalScrim`] and is recorded in
/// DESIGN_SYSTEM.md; the picker is the lightest layer because it can open on
/// top of the Theme Studio scrim.
const BRUSH_PICKER_SCRIM_ALPHA: u8 = opentaskbar_design::tokens::ModalScrim::Picker.alpha();

/// A modal may use a translucent background material, but the composite of
/// that material over its scrim must stay at least this opaque.
const MODAL_MIN_COMPOSITE_ALPHA: f32 =
    opentaskbar_design::tokens::ModalScrim::MIN_MATERIAL_COMPOSITE_ALPHA;

/// Keeps a modal's background material separate from its scrim.
///
/// `fill` is the material the modal would paint (colour and alpha from the
/// theme/menu policy) and `scrim` is the dimming layer behind it. When the
/// composite is already at [`MODAL_MIN_COMPOSITE_ALPHA`] the material is
/// unchanged; otherwise its alpha is raised - never the scrim's - so the card
/// keeps its hue and the glass look while opaque ink stays legible. A fully
/// transparent material still becomes a surface: a modal is never see-through.
fn modal_material(fill: TokenRgba, scrim: TokenRgba) -> TokenRgba {
    let scrim_alpha = f32::from(scrim.a) / 255.0;
    let fill_alpha = f32::from(fill.a) / 255.0;
    let composite_alpha = 1.0 - (1.0 - scrim_alpha) * (1.0 - fill_alpha);
    if composite_alpha >= MODAL_MIN_COMPOSITE_ALPHA {
        return fill;
    }
    let needed = ((MODAL_MIN_COMPOSITE_ALPHA - scrim_alpha)
        / (1.0 - scrim_alpha).max(f32::EPSILON))
    .clamp(0.0, 1.0);
    fill.with_alpha((needed * 255.0).round() as u8)
}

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
///
/// BUG-05 upstream remainder (BLOCKED): in the pinned PlainUI revision
/// (`e800a24`, `components/forms/slider.rs`) the fill spans the whole track
/// while the thumb is clamped inside it, and hit-testing uses the unclamped
/// fraction, so track/fill/thumb/hit-test disagree at both ends. This overlay
/// hides the stock track and thumb, so the brush bars are unaffected; other
/// settings sliders stay blocked until PlainUI derives fill end, thumb centre
/// and hit-test from one geometry. Bump the `plainui` rev in the root
/// `Cargo.toml` after that fix lands.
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
    theme.tokens.control_sm = BRUSH_TRACK_DIP / density;
    theme.tokens.radius_sm = BRUSH_TRACK_DIP * 0.5 / density;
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

/// Paints `steps` side-by-side horizontal gradient quads sampled from `ramp`.
///
/// Adjacent quads share their edge coordinate and endpoint colour, so the
/// result is a continuous ramp instead of `steps` solid cells, and the paint
/// path allocates no per-segment elements.
fn paint_horizontal_ramp(
    bounds: gpui::Bounds<gpui::Pixels>,
    steps: usize,
    ramp: &impl Fn(f32) -> opentaskbar_design::tokens::Rgba,
    window: &mut Window,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if steps == 0 || !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return;
    }
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let steps_f = steps as f32;
    for step in 0..steps {
        let f0 = step as f32 / steps_f;
        let f1 = (step + 1) as f32 / steps_f;
        let x0 = origin_x + width * f0;
        let x1 = origin_x + width * f1;
        let segment = gpui::Bounds::new(
            gpui::point(px(x0), px(origin_y)),
            gpui::size(px(x1 - x0), px(height)),
        );
        window.paint_quad(gpui::fill(
            segment,
            gpui::linear_gradient(
                90.0,
                gpui::linear_color_stop(rgba(ramp(f0).to_gpui()), 0.0),
                gpui::linear_color_stop(rgba(ramp(f1).to_gpui()), 1.0),
            ),
        ));
    }
}

/// One colour bar: continuous ramp, thumb and an invisible PlainUI slider that
/// drags and keys the component. Styled with the settings theme so the card
/// matches the rest of the app.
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
    label: Option<SharedString>,
    focus: gpui::FocusHandle,
    entity: gpui::WeakEntity<SettingsView>,
) -> gpui::AnyElement {
    let bar = div()
        .id(id)
        .relative()
        .w(px(BAR_W))
        .h(px(BRUSH_TRACK_DIP))
        .rounded(px(BRUSH_TRACK_DIP * 0.5))
        .border_1()
        .border_color(rgba(t.border))
        .overflow_hidden()
        .flex()
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, (), window, _| paint_horizontal_ramp(bounds, steps, &ramp, window),
            )
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .left(px(clamped_thumb_offset(
                    f64::from(frac),
                    BAR_TRACK_W,
                    BRUSH_TRACK_DIP,
                )))
                .top(px(0.0))
                .w(px(BRUSH_TRACK_DIP))
                .h(px(BRUSH_TRACK_DIP))
                .rounded(px(BRUSH_TRACK_DIP * 0.5))
                .border_2()
                .border_color(rgba(t.text_primary))
                // Opaque ink: a translucent thumb would let the ramp show through it.
                .bg(rgba(thumb.with_alpha(255).to_gpui())),
        );
    bar.child(div().absolute().inset_0().child(brush_track_slider(
        slider_id,
        100.0,
        frac * 100.0,
        focus,
        label,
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
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.brush_picker_open {
            return None;
        }
        // Gradient editing stays available for roles that render a full
        // gradient and for tokens that already carry gradient data (a pack
        // gradient must never be flattened on apply). `brush_support` is the
        // single policy for which roles render the complete brush; the others
        // draw the representative first stop through `theme::token_rgba`.
        let renders_gradient =
            opentaskbar_design::tokens::brush_support(&self.token_name).renders_full_gradient();
        let has_gradient_data = self.brush_mode == BrushMode::Gradient
            || self.brush_stops.len() > 2
            || self.brush_stops.windows(2).any(|pair| pair[0] != pair[1]);
        let allow_gradient = self.brush_picker_target == BrushPickerTarget::ThemeToken
            && (renders_gradient || has_gradient_data);
        let is_gradient = allow_gradient && self.brush_mode == BrushMode::Gradient;
        let active_color = self.brush_active_color();
        // `brush_hsv` is the authoritative hue (HSV hue is undefined for gray,
        // so deriving it from the rounded RGBA would reset the field).
        let active_hsv = self.brush_hsv;
        let alpha_pct = ((f32::from(self.brush_alpha) / 255.0) * 100.0).round() as i32;

        let modal_title = match self.brush_picker_target {
            BrushPickerTarget::ThemeToken => loc::t(loc::Key::ThemeBrushPicker),
            BrushPickerTarget::BorderSurface(_) => loc::t(loc::Key::BorderColorLabel),
            BrushPickerTarget::ShellButton(kind) => {
                loc::t(shell_color_key(kind).unwrap_or("NotificationCenter"))
            }
            BrushPickerTarget::DynamicIslandBackground => loc::t(loc::Key::DynamicIslandBackground),
            BrushPickerTarget::WidgetGlass => loc::t(loc::Key::WidgetGlassColor),
        };

        // 2D Saturation / Value field (Figma-style crisp interactive square).
        let field_hue = sv_field_hue(self.brush_hsv, active_color);
        let sv_bounds: Rc<Cell<Option<SvFieldRect>>> = Rc::new(Cell::new(None));
        let prepaint_bounds = sv_bounds.clone();
        let down_bounds = sv_bounds.clone();
        let move_bounds = sv_bounds;
        let marker_x = clamped_thumb_offset(active_hsv.s, SV_TRACK_W, BRUSH_TRACK_DIP);
        let marker_y = clamped_thumb_offset(1.0 - active_hsv.v, SV_TRACK_H, BRUSH_TRACK_DIP);
        let sv_focus = self.switch_focus_handle(&gpui::ElementId::from("figma-sv-field"), cx);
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
            .track_focus(&sv_focus)
            .tab_index(0)
            .role(gpui::Role::Slider)
            .aria_label(modal_title)
            .aria_value(active_color.hex())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                // The SV field is the keyboard path for saturation/value now
                // that the dedicated S/V bars are gone: arrows move one
                // coarse step, Shift one fine step, Home/End jump saturation.
                let step = if event.keystroke.modifiers.shift {
                    0.01
                } else {
                    0.02
                };
                let (mut saturation, mut value) = (this.brush_hsv.s, this.brush_hsv.v);
                match event.keystroke.key.as_str() {
                    "left" => saturation = (saturation - step).max(0.0),
                    "right" => saturation = (saturation + step).min(1.0),
                    "down" => value = (value - step).max(0.0),
                    "up" => value = (value + step).min(1.0),
                    "home" => saturation = 0.0,
                    "end" => saturation = 1.0,
                    _ => return,
                }
                this.set_brush_hsv(Hsv::new(this.brush_hsv.h, saturation, value), cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    if let Some(rect) = down_bounds.get() {
                        let hue = sv_field_hue(this.brush_hsv, this.brush_active_color());
                        if let Some(hsv) = sv_field_hsv_continuous(
                            hue,
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            rect,
                        ) {
                            this.set_brush_hsv(hsv, cx);
                        }
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                if ev.dragging()
                    && let Some(rect) = move_bounds.get()
                {
                    let hue = sv_field_hue(this.brush_hsv, this.brush_active_color());
                    if let Some(hsv) = sv_field_hsv_continuous(
                        hue,
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        rect,
                    ) && (this.brush_hsv != hsv
                        || this.brush_active_color() != hsv.to_rgba(this.brush_alpha))
                    {
                        this.set_brush_hsv(hsv, cx);
                    }
                }
            }))
            .child(
                gpui::canvas(
                    move |bounds, _, _| {
                        prepaint_bounds.set(Some(SvFieldRect::from_bounds(bounds)));
                    },
                    move |bounds, (), window, _| {
                        paint_sv_field(bounds, field_hue, window);
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .left(px(marker_x))
                    .top(px(marker_y))
                    .w(px(BRUSH_TRACK_DIP))
                    .h(px(BRUSH_TRACK_DIP))
                    .rounded(px(BRUSH_TRACK_DIP * 0.5))
                    .border_2()
                    .border_color(rgba(t.text_primary))
                    // Opaque ink: the field must not show through the marker.
                    .bg(rgba(active_color.with_alpha(255).to_gpui())),
            );
        let sv_field = apply_focus_ring(sv_field, t, FocusPolicy::FocusVisible);

        // Hue and opacity ramps share the colour-bar builder; saturation and
        // value are edited directly on the continuous SV field above.
        const RAMP_STEPS: usize = 36;
        let hue = active_hsv.h;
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
                None,
                self.switch_focus_handle(&gpui::ElementId::from("figma-hue-slider"), cx),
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
                Some(loc::t(loc::Key::SurfaceOpacityLabel).into()),
                self.switch_focus_handle(&gpui::ElementId::from("figma-alpha-slider"), cx),
                cx.entity().downgrade(),
            ));

        // Match the popup menus: their surface token at the configured menu
        // opacity, the menu border settings and a soft elevation shadow, so the
        // card reads as the same glass material instead of a solid panel.
        // The material stays translucent, but it is resolved against the modal
        // scrim (see `modal_material`) so the card never becomes a transparent
        // sheet over the page; ink and focus colours inside stay opaque.
        let is_dark = self.is_dark();
        let pal = opentaskbar_design::active_palette(is_dark);
        let menu_base =
            crate::pages::themes::resolved_theme_token_rgba("MenuMaterial", pal.surface);
        let scrim_packed = crate::components::modal_scrim(t, BRUSH_PICKER_SCRIM_ALPHA);
        let scrim = TokenRgba::new(
            (scrim_packed >> 24) as u8,
            (scrim_packed >> 16) as u8,
            (scrim_packed >> 8) as u8,
            scrim_packed as u8,
        );
        let material = match self.settings.menu_background {
            SurfaceBackground::None => TokenRgba::new(menu_base.r, menu_base.g, menu_base.b, 0),
            SurfaceBackground::TrueBlack => TokenRgba::new(0, 0, 0, 255),
            SurfaceBackground::Solid => TokenRgba::new(menu_base.r, menu_base.g, menu_base.b, 255),
            SurfaceBackground::Glass | SurfaceBackground::Unknown => TokenRgba::new(
                menu_base.r,
                menu_base.g,
                menu_base.b,
                ((self.settings.menu_opacity.clamp(0.25, 1.0)) * 255.0).round() as u8,
            ),
        };
        let menu_fill = modal_material(material, scrim).to_gpui();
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
            .rounded(px(crate::components::DIALOG_RADIUS))
            .bg(rgba(menu_fill))
            .when(menu_border_w > 0.0, |el| {
                el.border(px(menu_border_w)).border_color(rgba(menu_border))
            })
            .shadow(vec![crate::components::shadow_layer(
                crate::group_editor::shadow_hsla(if is_dark { 0x0000_0073 } else { 0x0000_0033 }),
                ElevationTokens::POPOVER,
            )])
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });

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
                            .text_size(px(fonts::scaled_role_size(TypeRole::Body)))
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

        // Mode switcher (Solid | Gradient) on the shared PlainUI segmented
        // control instead of a hand-built track.
        if allow_gradient {
            let mode_focus =
                self.switch_focus_handle(&gpui::ElementId::from("figma-brush-mode"), cx);
            let select_mode = cx.listener(|this, index: &usize, _, cx| {
                let mode = if *index == 0 {
                    BrushMode::Solid
                } else {
                    BrushMode::Gradient
                };
                this.set_brush_mode(mode, cx);
            });
            modal = modal.child(segmented_item(
                t,
                is_dark,
                loc::t(loc::Key::Gradient),
                mode_focus,
                usize::from(is_gradient),
                [
                    ("figma-mode-solid", loc::t(loc::Key::SurfaceSolid)),
                    ("figma-mode-gradient", loc::t(loc::Key::Gradient)),
                ],
                move |index, window, app| select_mode(&index, window, app),
            ));
        }

        // Gradient stop strip + stop add/remove + angle slider (when Gradient is selected)
        if is_gradient {
            // Evenly spaced editor stops: the picker format has no per-stop
            // positions, so the strip and the markers share `index / (n - 1)`.
            let stops: Vec<opentaskbar_design::tokens::Rgba> = match self.brush_stops.len() {
                0 => vec![active_color, active_color],
                1 => vec![self.brush_stops[0], self.brush_stops[0]],
                _ => self.brush_stops.clone(),
            };
            let strip_bounds: Rc<Cell<Option<SvFieldRect>>> = Rc::new(Cell::new(None));
            let prepaint_bounds = strip_bounds.clone();
            let down_bounds = strip_bounds.clone();
            let move_bounds = strip_bounds;
            let paint_stops = stops.clone();
            let stop_count = stops.len();
            let strip_focus =
                self.switch_focus_handle(&gpui::ElementId::from("figma-gradient-strip"), cx);
            let selected_color = stops
                .get(self.brush_selected_stop)
                .copied()
                .unwrap_or(active_color);
            let mut strip = div()
                .id("figma-gradient-strip")
                .relative()
                .w(px(BAR_W))
                .h(px(STRIP_H))
                .rounded(px(7.0))
                .border_1()
                .border_color(rgba(t.border))
                .overflow_hidden();
            strip = strip.child(
                gpui::canvas(
                    move |bounds, _, _| {
                        prepaint_bounds.set(Some(SvFieldRect::from_bounds(bounds)));
                    },
                    move |bounds, (), window, _| {
                        paint_gradient_strip(bounds, &paint_stops, window);
                    },
                )
                .size_full(),
            );
            for (index, color) in stops.iter().enumerate() {
                // The selected stop is twice as wide and fully outlined, so the
                // strip reads as one selected handle among the others instead of
                // sixteen equal hairlines.
                let selected = index == self.brush_selected_stop;
                let marker_w = if selected {
                    BRUSH_TRACK_DIP * 0.5
                } else {
                    BRUSH_TRACK_DIP * 0.25
                };
                let left = strip_stop_center(index, stop_count) - marker_w * 0.5;
                strip = strip.child(
                    div()
                        .absolute()
                        .left(px(left))
                        .top(px(0.0))
                        .w(px(marker_w))
                        .h_full()
                        .rounded(px(marker_w * 0.5))
                        .border(px(if selected { 2.0 } else { 1.0 }))
                        .border_color(rgba(if selected { t.text_primary } else { t.border }))
                        .bg(rgba(color.with_alpha(255).to_gpui())),
                );
            }
            // One focusable pointer surface for select + drag instead of one
            // handler per painted segment; the markers stay separate visual
            // elements and are exposed as a slider position.
            let hit_surface = div()
                .id("figma-strip-hit")
                .absolute()
                .inset_0()
                .track_focus(&strip_focus)
                .tab_index(0)
                .border_1()
                .border_color(gpui::transparent_black())
                .role(gpui::Role::Slider)
                .aria_label(loc::t(loc::Key::Gradient))
                .aria_value(selected_color.hex())
                .aria_numeric_value(self.brush_selected_stop as f64)
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(stop_count.saturating_sub(1) as f64)
                .aria_position_in_set((self.brush_selected_stop + 1).min(stop_count))
                .aria_size_of_set(stop_count)
                .cursor_pointer()
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    let count = this.brush_stops.len();
                    if count == 0 {
                        return;
                    }
                    let selected = this.brush_selected_stop.min(count - 1);
                    match event.keystroke.key.as_str() {
                        "left" => this.select_brush_stop(selected.saturating_sub(1), cx),
                        "right" => this.select_brush_stop((selected + 1).min(count - 1), cx),
                        "home" => this.select_brush_stop(0, cx),
                        "end" => this.select_brush_stop(count - 1, cx),
                        "delete" | "backspace" => this.remove_brush_stop(cx),
                        "insert" | "=" | "+" => this.add_brush_stop(cx),
                        _ => {}
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        if let Some(rect) = down_bounds.get() {
                            let target = strip_stop_at(f32::from(ev.position.x), rect, stop_count);
                            this.select_brush_stop(target, cx);
                        }
                    }),
                )
                .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| {
                    if ev.dragging()
                        && let Some(rect) = move_bounds.get()
                    {
                        let target = strip_stop_at(f32::from(ev.position.x), rect, stop_count);
                        let from = this.brush_selected_stop;
                        this.move_brush_stop(from, target, cx);
                    }
                }));
            strip = strip.child(apply_focus_ring(hit_surface, t, FocusPolicy::Always));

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
                                .child(button_with_state(
                                    "figma-stop-add",
                                    t,
                                    loc::t(loc::Key::ColorAddStop),
                                    ButtonVariant::Secondary,
                                    self.brush_stops.len() < MAX_GRADIENT_STOPS,
                                    cx.listener(|this, _, _, cx| this.add_brush_stop(cx)),
                                ))
                                .child(button_with_state(
                                    "figma-stop-remove",
                                    t,
                                    loc::t(loc::Key::ColorRemove),
                                    ButtonVariant::DangerSubtle,
                                    self.brush_stops.len() > 2,
                                    cx.listener(|this, _, _, cx| this.remove_brush_stop(cx)),
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(fonts::scaled_role_size(TypeRole::Metadata)))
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
                                .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                                .text_color(rgba(t.text_secondary))
                                .child(loc::t(loc::Key::ColorAngle)),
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
        let hex_focused = self.brush_hex_focus.is_focused(window);
        let input_height = (fonts::scaled_role_line_height(TypeRole::Caption) + 12.0).max(30.0);
        let (hex_before, hex_selected, hex_after) = opentaskbar_ui::text_input::selection_slices(
            &self.brush_hex,
            self.brush_hex_selection.clone(),
        );
        let hex_span = |content: &str| {
            div()
                .whitespace_nowrap()
                .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgba(t.text_primary))
                .child(content.to_owned())
        };
        let mut hex_line = div()
            .flex()
            .items_center()
            .overflow_hidden()
            .child(hex_span(hex_before));
        if hex_selected.is_empty() {
            if hex_focused {
                hex_line = hex_line.child(opentaskbar_ui::text_input::blinking_caret(
                    "figma-hex-caret",
                    t.text_primary,
                    true,
                ));
            }
        } else {
            hex_line = hex_line
                .child(hex_span(hex_selected).bg(rgba(t.accent_soft)))
                .when(hex_focused, |line| {
                    line.child(opentaskbar_ui::text_input::blinking_caret(
                        "figma-hex-caret",
                        t.text_primary,
                        true,
                    ))
                });
        }
        hex_line = hex_line.child(hex_span(hex_after));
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
                            .h(px(input_height))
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            if !this.brush_hex_focus.is_focused(window) {
                                let len = this.brush_hex.encode_utf16().count();
                                this.brush_hex_selection = len..len;
                            }
                            this.brush_hex_focus.focus(window, cx);
                            cx.notify();
                        }),
                    )
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if this.handle_brush_hex_key_down(event, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .text_size(px(fonts::scaled_role_size(TypeRole::Metadata)))
                            .text_color(rgba(t.text_secondary))
                            .child(loc::t(loc::Key::ColorHEX)),
                    )
                    .child(hex_line),
                )
                .child(
                    div()
                        .min_w(px(54.0))
                        .px(px(8.0))
                        .h(px(input_height))
                        .rounded(px(7.0))
                        .bg(rgba(t.surface_muted))
                        .border_1()
                        .border_color(rgba(t.border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t(loc::Key::Percent.arg(&alpha_pct.to_string()))),
                ),
        );

        // Numeric channel readout (R/G/B and H/S/V plus alpha).
        let channel_rgb = active_color;
        let channel_hsv = active_hsv;
        let channel_text = |text: String, t: &UiTheme| {
            div()
                .text_size(px(fonts::scaled_role_size(TypeRole::Metadata)))
                .text_color(rgba(t.text_secondary))
                .child(text)
        };
        modal = modal.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(4.0))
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
                    loc::t(loc::Key::Reset),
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
                    loc::t(loc::Key::Reset),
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
                    loc::t(loc::Key::Reset),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, window, cx| {
                        this.settings.dynamic_island_background_color = None;
                        this.settings.dynamic_island_use_theme = true;
                        this.close_brush_picker(window, cx);
                        this.apply_theme_change(Some(window), cx);
                    }),
                ));
            }
            BrushPickerTarget::WidgetGlass => {
                footer = footer.child(button(
                    "figma-brush-reset",
                    t,
                    loc::t(loc::Key::Reset),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, window, cx| {
                        this.reset_widget_glass_color(window, cx);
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
                    loc::t(loc::Key::Close),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, window, cx| {
                        this.close_brush_picker(window, cx);
                    }),
                ))
                .child(button(
                    "figma-brush-apply",
                    t,
                    loc::t(loc::Key::Apply),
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
                .bg(rgba(crate::components::modal_scrim(
                    t,
                    BRUSH_PICKER_SCRIM_ALPHA,
                )))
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

/// Normalized `(saturation, value)` for a window-space pointer position inside
/// the SV field: x maps to saturation, y maps to `1 - value`, clamped to the
/// field. This is the continuous mapping the field paints and hit-tests with.
fn sv_field_normalized(pointer_x: f32, pointer_y: f32, rect: SvFieldRect) -> Option<(f64, f64)> {
    if !pointer_x.is_finite()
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
    let saturation = ((pointer_x - rect.origin_x) / rect.width).clamp(0.0, 1.0);
    let value = 1.0 - ((pointer_y - rect.origin_y) / rect.height).clamp(0.0, 1.0);
    Some((f64::from(saturation), f64::from(value)))
}

/// Converts a window-space pointer position to the SV field's continuous HSV.
fn sv_field_hsv_continuous(
    hue: f64,
    pointer_x: f32,
    pointer_y: f32,
    rect: SvFieldRect,
) -> Option<Hsv> {
    let (saturation, value) = sv_field_normalized(pointer_x, pointer_y, rect)?;
    Some(Hsv::new(hue, saturation, value))
}

/// Centre of stop `index` of `count` on the strip track, clamped so the
/// handle stays fully inside it. [`strip_stop_at`] is its exact inverse.
fn strip_stop_center(index: usize, count: usize) -> f32 {
    let fraction = if count <= 1 {
        0.0
    } else {
        index as f64 / (count - 1) as f64
    };
    let half = BRUSH_TRACK_DIP * 0.5;
    (fraction as f32 * BAR_TRACK_W).clamp(half, (BAR_TRACK_W - half).max(half))
}

/// Nearest stop index for a pointer x inside the strip canvas `rect` - the
/// inverse of [`strip_stop_center`] over the same track.
fn strip_stop_at(pointer_x: f32, rect: SvFieldRect, count: usize) -> usize {
    if count <= 1 || !pointer_x.is_finite() || !rect.width.is_finite() || rect.width <= 0.0 {
        return 0;
    }
    let half = BRUSH_TRACK_DIP * 0.5;
    let center = (pointer_x - rect.origin_x).clamp(half, (rect.width - half).max(half));
    gradient_stop_at(f64::from(center / rect.width), count)
}

/// Paints the continuous SV field: a white→hue saturation ramp with a
/// transparent→black value overlay on top.
fn paint_sv_field(bounds: gpui::Bounds<gpui::Pixels>, field_hue: f64, window: &mut Window) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return;
    }
    let white = opentaskbar_design::tokens::Rgba::from_rgb(255, 255, 255);
    let hue = Hsv::new(field_hue, 1.0, 1.0).to_rgba(255);
    window.paint_quad(gpui::fill(
        bounds,
        gpui::linear_gradient(
            90.0,
            gpui::linear_color_stop(rgba(white.to_gpui()), 0.0),
            gpui::linear_color_stop(rgba(hue.to_gpui()), 1.0),
        ),
    ));
    let transparent = opentaskbar_design::tokens::Rgba::new(0, 0, 0, 0);
    let black = opentaskbar_design::tokens::Rgba::new(0, 0, 0, 255);
    window.paint_quad(gpui::fill(
        bounds,
        gpui::linear_gradient(
            180.0,
            gpui::linear_color_stop(rgba(transparent.to_gpui()), 0.0),
            gpui::linear_color_stop(rgba(black.to_gpui()), 1.0),
        ),
    ));
}

/// Paints evenly spaced gradient stops as continuous linear segments.
fn paint_gradient_strip(
    bounds: gpui::Bounds<gpui::Pixels>,
    stops: &[opentaskbar_design::tokens::Rgba],
    window: &mut Window,
) {
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return;
    }
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    match stops {
        [] => {}
        [only] => window.paint_quad(gpui::fill(bounds, rgba(only.with_alpha(255).to_gpui()))),
        _ => {
            let segments = (stops.len() - 1) as f32;
            for (index, pair) in stops.windows(2).enumerate() {
                let x0 = origin_x + width * index as f32 / segments;
                let x1 = origin_x + width * (index + 1) as f32 / segments;
                let segment = gpui::Bounds::new(
                    gpui::point(px(x0), px(origin_y)),
                    gpui::size(px(x1 - x0), px(height)),
                );
                window.paint_quad(gpui::fill(
                    segment,
                    gpui::linear_gradient(
                        90.0,
                        gpui::linear_color_stop(rgba(pair[0].to_gpui()), 0.0),
                        gpui::linear_color_stop(rgba(pair[1].to_gpui()), 1.0),
                    ),
                ));
            }
        }
    }
}

/// Maps a window-space pointer position inside the SV field bounds to a clamped
/// `(col, row)` cell index on the `cols × rows` discrete grid.
///
/// Retained as the reference for the pre-continuous mapping tests; the live
/// field uses [`sv_field_normalized`].
#[cfg(test)]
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
#[cfg(test)]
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
