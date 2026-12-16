use crate::*;

use opentaskbar_core::settings::{
    ActiveIndicatorStyle, DockCornerStyle, DockShellStyle, GlassRimStyle, IconContainerStyle,
};

pub(crate) fn resolved_theme_token_rgba(key: &str, fallback: (u8, u8, u8)) -> TokenRgba {
    ThemeManager::resolve(key)
        .and_then(|v| opentaskbar_design::theme::token_rgba(&v))
        .unwrap_or_else(|| TokenRgba::from_rgb(fallback.0, fallback.1, fallback.2))
}

fn with_alpha(color: TokenRgba, alpha: f64) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    TokenRgba::new(color.r, color.g, color.b, a).to_gpui()
}

fn surface_fill(bg: SurfaceBackground, base: TokenRgba, opacity: f64) -> u32 {
    match bg {
        SurfaceBackground::None => 0x0000_0000,
        SurfaceBackground::TrueBlack => 0x0000_00ff,
        SurfaceBackground::Solid => TokenRgba::new(base.r, base.g, base.b, 255).to_gpui(),
        SurfaceBackground::Glass | SurfaceBackground::Unknown => {
            with_alpha(base, opacity.clamp(0.25, 1.0))
        }
    }
}

/// Converts the flyout renderer's premultiplied BGRA pixels into the straight
/// RGBA frames GPUI paints, keeping the rounded-corner transparency intact.
fn flyout_bgra_to_rgba(width: u32, height: u32, bgra: &[u8]) -> Option<image::RgbaImage> {
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.as_chunks::<4>().0 {
        let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
        let unpremultiply = |c: u8| {
            if a == 0 {
                0
            } else if a == 255 {
                c
            } else {
                ((u32::from(c) * 255).div_ceil(u32::from(a))).min(255) as u8
            }
        };
        rgba.extend_from_slice(&[unpremultiply(r), unpremultiply(g), unpremultiply(b), a]);
    }
    image::RgbaImage::from_raw(width, height, rgba)
}

/// Paints one real widget flyout (same Direct2D painter as the live popups)
/// into a preview frame, scaled to fit the stage.
fn render_theme_flyout_preview(
    settings: &DockSettings,
    is_dark: bool,
    max_w: f32,
    max_h: f32,
) -> AnyElement {
    let spec = widgets::WidgetRuntime::build_period_progress_spec_at(
        "dayprogress",
        2026,
        12,
        15,
        14,
        30,
        is_dark,
    );
    let border = opentaskbar_ui::menu::BorderStyle::from_widget_settings(is_dark, settings);
    let image = std::rc::Rc::new(std::cell::OnceCell::new());
    let slot = image.clone();
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if bounds.intersect(&window.content_mask().bounds).is_empty() {
                return;
            }
            let frame = slot.get_or_init(|| {
                let (w, h, bgra) = opentaskbar_ui::flyout::render_flyout_spec_with_border_bgra(
                    &spec, is_dark, 1.0, border,
                )?;
                let pixels = flyout_bgra_to_rgba(w, h, &bgra)?;
                Some((
                    w as f32,
                    h as f32,
                    std::sync::Arc::new(gpui::RenderImage::new(vec![image::Frame::new(pixels)])),
                ))
            });
            let Some((w, h, render_image)) = frame else {
                return;
            };
            let scale = (max_w / w).min(max_h / h).min(1.0);
            let size = gpui::size(px(w * scale), px(h * scale));
            let rect = gpui::Bounds::centered_at(bounds.center(), size);
            if let Err(error) = window.paint_image(
                rect,
                rect,
                gpui::Corners::default(),
                render_image.clone(),
                0,
                false,
            ) {
                opentaskbar_core::log::error(format!("Theme flyout preview paint failed: {error}"));
            }
        },
    )
    .w_full()
    .h(px(max_h))
    .into_any_element()
}

fn dock_preview_radius(style: DockCornerStyle, explicit_radius: Option<i32>) -> f32 {
    match style {
        DockCornerStyle::Capsule => 999.0,
        DockCornerStyle::Squircle => 15.0,
        DockCornerStyle::Subtle => 8.0,
        DockCornerStyle::Theme | DockCornerStyle::Unknown => {
            explicit_radius.map_or(14.0, |r| r.clamp(0, 32) as f32)
        }
    }
}

impl SettingsView {
    pub(crate) fn render_theme_live_preview(
        &self,
        t: &UiTheme,
        is_dark: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pal = opentaskbar_design::active_palette(is_dark);
        let dock_base = resolved_theme_token_rgba("DockMaterial", pal.dock_pill);
        let card_base = resolved_theme_token_rgba("WidgetCard", pal.elevated);
        let accent = resolved_theme_token_rgba("AccentBrush", pal.accent);
        let text = resolved_theme_token_rgba("TextPrimary", pal.text_primary);
        let text_dim = with_alpha(text, 0.65);
        let border_default = resolved_theme_token_rgba("DockBorderMaterial", pal.border_rgb);

        let dock_bg = surface_fill(
            self.settings.dock_background,
            dock_base,
            self.settings.dock_opacity,
        );
        let dock_border_color = self
            .settings
            .dock_border_color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or_else(|| border_default.to_gpui());
        let dock_border_w = if self.settings.dock_shell_style == DockShellStyle::Bare
            || self.settings.dock_background == SurfaceBackground::None
        {
            0.0
        } else {
            self.settings.dock_border_thickness.clamp(0.0, 3.0) as f32
        };
        let dock_radius = match self.settings.dock_shell_style {
            DockShellStyle::FullWidthBar => 0.0,
            _ => dock_preview_radius(
                self.settings.dock_corner_style,
                self.settings.dock_corner_radius,
            ),
        };
        let rim_alpha = if self.settings.oled_reduce_glow_enabled
            || self.settings.glass_rim_style == GlassRimStyle::None
            || self.settings.dock_background != SurfaceBackground::Glass
        {
            0.0
        } else {
            let scale = match self.settings.glass_rim_style {
                GlassRimStyle::GradientRim => 0.34,
                GlassRimStyle::SoftHalo => 0.24,
                GlassRimStyle::Sheen | GlassRimStyle::Unknown => 0.20,
                GlassRimStyle::None => 0.0,
            };
            (self.settings.glass_edge_glow.clamp(0.0, 1.0) * scale) as f32
        };

        let stage_bg = match self.theme_preview_bg {
            ThemePreviewBg::Dark => 0x1013_1aff,
            ThemePreviewBg::Light => 0xc4d3_e4ff,
            ThemePreviewBg::Grid => 0x1618_1dff,
        };

        // Icon-only segments: PlainUI `SegmentedControl` options are text-only.
        let bg_controls = segmented_track(
            t,
            [
                (ThemePreviewBg::Dark, "theme-pbg-dark", "\u{E708}"),
                (ThemePreviewBg::Light, "theme-pbg-light", "\u{E706}"),
                (ThemePreviewBg::Grid, "theme-pbg-grid", "\u{E80A}"),
            ]
            .into_iter()
            .map(|(bg, id, glyph)| {
                let selected = self.theme_preview_bg == bg;
                let fg = if selected {
                    t.text_primary
                } else {
                    t.text_secondary
                };
                apply_focus_ring(
                    div()
                        .id(id)
                        .tab_index(0)
                        .cursor_pointer()
                        .rounded(px(5.0))
                        .w(px(28.0))
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(selected, |el| el.bg(rgba(t.surface_hover)))
                        .hover(move |s| s.bg(rgba(t.surface_hover))),
                    t,
                    FocusPolicy::FocusVisible,
                )
                .child(icon_glyph(glyph, 12.0, fg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.theme_preview_bg = bg;
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect(),
        );

        // -----------------------------------------------------------------
        // Dynamic Island preview (top center, deterministic preview fixture)
        // -----------------------------------------------------------------
        // Same sources as the live capsule (`ui::dock::dynamic_island`): the
        // island tint follows DockMaterial/WidgetIsland when "use theme" is on
        // and the custom background colour otherwise, falling back to the
        // palette's dock pill.
        let (island_tint, _) = if self.settings.dynamic_island_use_theme {
            opentaskbar_design::theme::theme_surface_tint("DockMaterial", "DockBorderMaterial")
        } else {
            (
                self.settings
                    .dynamic_island_background_color
                    .as_deref()
                    .and_then(opentaskbar_design::parse_hex_rgb),
                None,
            )
        };
        let island_base = island_tint.map_or_else(
            || TokenRgba::from_rgb(pal.dock_pill.0, pal.dock_pill.1, pal.dock_pill.2),
            |(r, g, b)| TokenRgba::from_rgb(r, g, b),
        );
        let island_bg = surface_fill(
            self.settings.dynamic_island_background,
            island_base,
            self.settings.dynamic_island_opacity,
        );
        let island_border_w = if self.settings.dynamic_island_background == SurfaceBackground::None
        {
            0.0
        } else {
            self.settings.widget_border_thickness.clamp(0.0, 8.0) as f32
        };
        let island_border = self
            .settings
            .widget_border_color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or_else(|| {
                let border = opentaskbar_design::active_palette(is_dark).border_rgb;
                TokenRgba::from_rgb(border.0, border.1, border.2).to_gpui()
            });
        let island_expanded = self.theme_preview_island_expanded;
        // The pill and chips below are mock previews, not settings controls.
        let island_pill = div()
            .id("theme-pv-island")
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.theme_preview_island_expanded = !this.theme_preview_island_expanded;
                cx.notify();
            }))
            .rounded(px(if island_expanded { 16.0 } else { 999.0 }))
            .bg(rgba(island_bg))
            .when(island_border_w > 0.0, |el| {
                el.border(px(island_border_w))
                    .border_color(rgba(island_border))
            })
            .px(px(if island_expanded { 12.0 } else { 8.0 }))
            .py(px(if island_expanded { 6.0 } else { 3.0 }))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(self.render_widget_preview("media"))
            .when(island_expanded, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .pl(px(4.0))
                        .child(icon_glyph("\u{E892}", 10.0, text_dim))
                        .child(icon_glyph("\u{E769}", 11.0, text.to_gpui()))
                        .child(icon_glyph("\u{E893}", 10.0, text_dim)),
                )
            });

        // -----------------------------------------------------------------
        // Dock preview (bottom center, real D2D widget chips + size_profile)
        // -----------------------------------------------------------------
        let dock_profile = opentaskbar_ui::layout::size_profile(&self.settings);
        let tile_size = (dock_profile.cell * 0.72).clamp(26.0, 38.0);
        let icon_glyph_size = (tile_size * 0.46).clamp(13.0, 18.0);
        let icon_radius = if self.settings.dock_corner_style == DockCornerStyle::Subtle {
            6.0
        } else {
            9.0
        };
        let icon_container_bg = match self.settings.icon_container_style {
            IconContainerStyle::None | IconContainerStyle::Unknown => 0x0000_0000,
            IconContainerStyle::FrostedBubble => {
                with_alpha(card_base, self.settings.icon_container_opacity * 0.55)
            }
            IconContainerStyle::SolidBubble => {
                with_alpha(card_base, self.settings.icon_container_opacity.max(0.25))
            }
        };
        let render_app = |glyph: &'static str, active: bool| -> AnyElement {
            let tile_bg =
                if active && self.settings.active_indicator_style == ActiveIndicatorStyle::Tile {
                    with_alpha(accent, 0.24)
                } else {
                    icon_container_bg
                };
            div()
                .relative()
                .size(px(tile_size))
                .rounded(px(icon_radius))
                .bg(rgba(tile_bg))
                .flex()
                .items_center()
                .justify_center()
                .child(icon_glyph(glyph, icon_glyph_size, text.to_gpui()))
                .when(
                    active && self.settings.active_indicator_style != ActiveIndicatorStyle::Tile,
                    |el| {
                        let ind_w = match self.settings.active_indicator_style {
                            ActiveIndicatorStyle::Dot | ActiveIndicatorStyle::Unknown => 4.0,
                            ActiveIndicatorStyle::Bar => 12.0,
                            ActiveIndicatorStyle::Tile => 0.0,
                        };
                        el.child(
                            div()
                                .absolute()
                                .bottom(px(2.0))
                                .w(px(ind_w))
                                .h(px(3.0))
                                .rounded(px(99.0))
                                .bg(rgba(accent.to_gpui())),
                        )
                    },
                )
                .into_any_element()
        };

        let clock_chip = || -> AnyElement { self.render_widget_preview("clock") };
        let progress_chip = |id: &'static str, cx: &mut Context<Self>| -> AnyElement {
            div()
                .id(id)
                .cursor_pointer()
                .flex()
                .items_center()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.theme_preview_flyout_open = !this.theme_preview_flyout_open;
                    cx.notify();
                }))
                .child(self.render_widget_preview("dayprogress"))
                .into_any_element()
        };

        let style_dock_shell = |el: gpui::Div| -> gpui::Div {
            let styled = el
                .relative()
                .flex()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(dock_radius))
                .bg(rgba(dock_bg))
                .when(dock_border_w > 0.0, |d| {
                    d.border(px(dock_border_w))
                        .border_color(rgba(dock_border_color))
                });
            if rim_alpha > 0.01 {
                styled.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(10.0))
                        .right(px(10.0))
                        .h(px(1.0))
                        .bg(rgba(
                            TokenRgba::new(255, 255, 255, (rim_alpha * 255.0).round() as u8)
                                .to_gpui(),
                        )),
                )
            } else {
                styled
            }
        };

        let is_split = self.settings.dock_shell_style == DockShellStyle::SplitIslands;
        let is_full = self.settings.dock_shell_style == DockShellStyle::FullWidthBar;
        let island_gap = self.settings.island_gap_dips.clamp(4, 48) as f32;

        let dock_bar: AnyElement = if is_split {
            div()
                .flex()
                .items_center()
                .gap(px(island_gap))
                .child(
                    style_dock_shell(div())
                        .child(render_app("\u{E80A}", true))
                        .child(render_app("\u{E8B7}", false))
                        .child(render_app("\u{E756}", true)),
                )
                .child(
                    style_dock_shell(div())
                        .child(clock_chip())
                        .child(progress_chip("theme-pv-chip-split", cx)),
                )
                .into_any_element()
        } else {
            style_dock_shell(div().when(is_full, |d| d.w_full().justify_center()))
                .child(render_app("\u{E80A}", true))
                .child(render_app("\u{E8B7}", false))
                .child(render_app("\u{E756}", true))
                .child(
                    div()
                        .w(px(1.0))
                        .h(px(18.0))
                        .mx(px(2.0))
                        .bg(rgba(with_alpha(text, 0.20))),
                )
                .child(clock_chip())
                .child(progress_chip("theme-pv-chip-main", cx))
                .into_any_element()
        };

        let mini_flyout = self
            .theme_preview_flyout_open
            .then(|| render_theme_flyout_preview(&self.settings, is_dark, 320.0, 200.0));

        div()
            .relative()
            .w_full()
            .min_h(px(196.0))
            .rounded(px(12.0))
            .bg(rgba(stage_bg))
            .border_1()
            .border_color(rgba(t.border))
            .overflow_hidden()
            .px(px(16.0))
            .py(px(14.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .absolute()
                    .top(px(8.0))
                    .right(px(8.0))
                    .child(bg_controls),
            )
            .child(island_pill)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .when_some(mini_flyout, gpui::ParentElement::child)
                    .child(dock_bar),
            )
            .into_any_element()
    }
}
