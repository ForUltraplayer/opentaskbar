// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::assigning_clones)]
use crate::components::{CONTROL_INNER_RADIUS, setting_section};
use crate::*;
use plainui::components::{
    Button, ButtonStyleOverride, ButtonVariant as PlainButtonVariant, SegmentedControl,
};
use plainui::style::{Style, StyleColor};

use crate::pages::themes::ThemeCardSpec;

use opentaskbar_core::settings::{
    ActiveIndicatorStyle, DockCornerStyle, DockShellStyle, GlassRimStyle, IconContainerStyle,
};

const THEME_CARD_GAP: f32 = 12.0;

pub(crate) fn theme_grid_columns(available_width: f32) -> usize {
    if !available_width.is_finite() {
        return 2;
    }
    if available_width >= 960.0 {
        4
    } else if available_width >= 620.0 {
        3
    } else if available_width >= 380.0 {
        2
    } else {
        1
    }
}

fn paint(hex: u32) -> StyleColor {
    crate::plainui_theme::rgba_u32_to_hsla(hex).into()
}

/// Paint override that keeps a PlainUI button on OpenTaskbar colours.
fn theme_paint(bg: u32, hover_bg: u32, fg: u32, border: u32) -> ButtonStyleOverride {
    let hsla = crate::plainui_theme::rgba_u32_to_hsla;
    ButtonStyleOverride {
        background: Some(hsla(bg)),
        foreground: Some(hsla(fg)),
        border_color: Some(hsla(border)),
        hover_background: Some(hsla(hover_bg)),
        active_background: Some(hsla(hover_bg)),
    }
}

/// Material preset card. A PlainUI button rather than a chip: chips take no
/// click handler or focus and clamp their icon slot below the 20 px swatch.
pub(crate) fn theme_preset_card(
    t: &UiTheme,
    preset_id: &str,
    label: String,
    swatch: u32,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let ring = if t.focus_visible {
        t.focus_indicator
    } else {
        t.border
    };
    let content = div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(9.0))
        .child(
            div()
                .size(px(20.0))
                .flex_shrink_0()
                .rounded(px(5.0))
                .bg(rgba(swatch))
                .border_1()
                .border_color(rgba(t.border)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(px(fonts::scaled_size(12.5)))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgba(t.text_primary))
                .child(label.clone()),
        );
    Button::with_id(
        SharedString::from(format!("theme-preset-{preset_id}")),
        label,
    )
    .variant(PlainButtonVariant::Secondary)
    .style_override(theme_paint(
        t.surface,
        t.surface_hover,
        t.text_primary,
        t.border,
    ))
    .style(Style::new().h_auto().px(11.0).py(9.0).rounded(9.0))
    .content(content)
    .hover_style(Style::new().border_color(paint(t.accent)))
    .focus_style(Style::new().border_width(1.0).border_color(paint(ring)))
    .on_click(on_click)
    // A column lets the content stretch so long names still ellipsize.
    .customize(|el| el.flex_col().items_stretch().flex_1().min_w_0())
    .into_any_element()
}

/// Round accent swatch. PlainUI `ColorSwatch` is a square, non-interactive
/// preview, so the swatch stays a circle built on a PlainUI button.
pub(crate) fn theme_accent_swatch(
    t: &UiTheme,
    slug: &str,
    hex: &str,
    color: u32,
    selected: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let border = if selected { t.text_primary } else { t.border };
    let ring = if t.focus_visible {
        t.focus_indicator
    } else {
        border
    };
    Button::with_id(
        SharedString::from(format!("studio-accent-{slug}")),
        hex.to_owned(),
    )
    .variant(PlainButtonVariant::Secondary)
    .style_override(theme_paint(color, color, color, border))
    .style(
        Style::new()
            .w(22.0)
            .h(22.0)
            .px(0.0)
            .py(0.0)
            .rounded(99.0)
            .border_width(2.0),
    )
    .content(div())
    .hover_style(Style::new().opacity(0.88))
    .focus_style(Style::new().border_width(2.0).border_color(paint(ring)))
    .on_click(on_click)
    .customize(gpui::Styled::flex_shrink_0)
    .into_any_element()
}

/// Surface selector: one focus stop, arrow / Home / End keys move the selection.
pub(crate) fn theme_surface_tabs(
    t: &UiTheme,
    is_dark: bool,
    selected: ThemeSurfaceTab,
    focus: FocusHandle,
    on_select: impl Fn(ThemeSurfaceTab, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let tabs = [
        (ThemeSurfaceTab::Dock, "surf-tab-dock", "SurfaceDock"),
        (ThemeSurfaceTab::Menu, "surf-tab-menu", "SurfaceMenu"),
        (ThemeSurfaceTab::Widget, "surf-tab-widget", "SurfaceWidget"),
        (
            ThemeSurfaceTab::Settings,
            "surf-tab-settings",
            "SurfaceSettings",
        ),
    ];
    // Spacing and inner radius tuned to the other segmented controls.
    let mut theme = crate::plainui_theme::from_ui_theme(t, is_dark);
    theme.tokens.spacing_unit = 3.0;
    theme.tokens.radius_sm = CONTROL_INNER_RADIUS;
    let ring = if t.focus_visible {
        t.focus_indicator
    } else {
        t.border
    };
    let index = tabs
        .iter()
        .position(|(tab, _, _)| *tab == selected)
        .unwrap_or(0);
    tabs.iter()
        .fold(SegmentedControl::new(index), |control, tab| {
            control.option(tab.1, loc::t(tab.2))
        })
        .theme(theme)
        .style(Style::new().border_color(paint(t.border)))
        .focus_style(Style::new().border_width(1.0).border_color(paint(ring)))
        .typeahead(false)
        .accessible_label(loc::t("SectionSurfaces"))
        .focus_handle(focus)
        .on_change(move |index, win, app| {
            if let Some((tab, _, _)) = tabs.get(index) {
                on_select(*tab, win, app);
            }
        })
        .into_any_element()
}

impl SettingsView {
    /// Populates `theme_packs_cache` once per `is_dark` state or explicit invalidation,
    /// avoiding synchronous filesystem discovery and JSON parsing on every scroll frame.
    pub(crate) fn ensure_theme_packs_cache(&mut self, is_dark: bool) {
        if self
            .theme_packs_cache
            .as_ref()
            .is_some_and(|(cached_dark, _)| *cached_dark == is_dark)
        {
            return;
        }
        let effective_theme = if is_dark {
            AppTheme::Dark
        } else {
            AppTheme::Light
        };
        let all_packs = theme_packs::discover(&Self::themes_root());
        let (built_in_packs, custom_packs): (Vec<_>, Vec<_>) = all_packs
            .into_iter()
            .partition(|pack| theme_packs::is_built_in(&pack.id));

        let stock_pal = opentaskbar_design::palette(is_dark);
        let win_accent = opentaskbar_design::windows_palette::read_for(is_dark)
            .tokens()
            .get("AccentBrush")
            .and_then(opentaskbar_design::theme::token_rgba)
            .unwrap_or_else(|| {
                TokenRgba::from_rgb(stock_pal.accent.0, stock_pal.accent.1, stock_pal.accent.2)
            });
        let win_default_swatches = ThemePreviewSwatches {
            surface: TokenRgba::from_rgb(
                stock_pal.dock_pill.0,
                stock_pal.dock_pill.1,
                stock_pal.dock_pill.2,
            ),
            card: TokenRgba::from_rgb(
                stock_pal.elevated.0,
                stock_pal.elevated.1,
                stock_pal.elevated.2,
            ),
            accent: win_accent,
            text: TokenRgba::from_rgb(
                stock_pal.text_primary.0,
                stock_pal.text_primary.1,
                stock_pal.text_primary.2,
            ),
            border: TokenRgba::from_rgb(
                stock_pal.border_rgb.0,
                stock_pal.border_rgb.1,
                stock_pal.border_rgb.2,
            ),
        };

        let mut specs: Vec<ThemeCardSpec> =
            Vec::with_capacity(built_in_packs.len() + custom_packs.len() + 1);
        specs.push(ThemeCardSpec {
            id: None,
            title: loc::t("ThemeWindowsAppearance"),
            is_built_in: true,
            swatches: win_default_swatches,
        });
        for pack in built_in_packs {
            let swatches = theme_packs::preview_swatches(&pack, effective_theme);
            let title = pack.display_name().to_owned();
            specs.push(ThemeCardSpec {
                id: Some(pack.id),
                title,
                is_built_in: true,
                swatches,
            });
        }
        for pack in custom_packs {
            let swatches = theme_packs::preview_swatches(&pack, effective_theme);
            let title = pack.display_name().to_owned();
            specs.push(ThemeCardSpec {
                id: Some(pack.id),
                title,
                is_built_in: false,
                swatches,
            });
        }
        self.theme_packs_cache = Some((is_dark, specs));
    }

    pub(crate) fn render_themes(
        &self,
        t: &UiTheme,
        is_dark: bool,
        available_width: f32,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let query = if self.search_transition.active {
            String::new()
        } else {
            self.search_text.trim().to_lowercase()
        };
        let show_packs = matches!(
            self.theme_nav_filter,
            ThemeNavFilter::All | ThemeNavFilter::BuiltIn | ThemeNavFilter::Custom
        );
        let show_glass = matches!(
            self.theme_nav_filter,
            ThemeNavFilter::All | ThemeNavFilter::Glass
        );
        let show_surfaces = matches!(
            self.theme_nav_filter,
            ThemeNavFilter::All | ThemeNavFilter::Surfaces
        );
        let show_type_oled = matches!(
            self.theme_nav_filter,
            ThemeNavFilter::All | ThemeNavFilter::TypographyOled
        );
        let show_animations = matches!(
            self.theme_nav_filter,
            ThemeNavFilter::All | ThemeNavFilter::Animations
        );

        let mut out: Vec<AnyElement> = Vec::new();

        // ---------------------------------------------------------------------
        // SECTION 1: Theme Pack Gallery (served from memory cache; zero scroll I/O)
        // ---------------------------------------------------------------------
        if show_packs {
            let mut specs: Vec<ThemeCardSpec> = self
                .theme_packs_cache
                .as_ref()
                .map(|(_, cached)| cached.clone())
                .unwrap_or_default();
            match self.theme_nav_filter {
                ThemeNavFilter::BuiltIn => specs.retain(|spec| spec.is_built_in),
                ThemeNavFilter::Custom => specs.retain(|spec| !spec.is_built_in),
                _ => {}
            }
            if !query.is_empty() {
                specs.retain(|spec| spec.title.to_lowercase().contains(&query));
            }

            let columns = theme_grid_columns(available_width);
            let mut pack_head = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(fonts::scaled_size(14.5)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgba(t.text_primary))
                        .child(loc::t("ThemePack")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(compact_card_button(
                            "btn-theme-import",
                            t,
                            loc::t("ThemePackImport"),
                            ButtonVariant::Secondary,
                            cx.listener(|this, _, _, cx| this.import_theme(cx)),
                        ))
                        .child(compact_card_button(
                            "btn-theme-folder",
                            t,
                            loc::t("ThemePackOpenFolder"),
                            ButtonVariant::Secondary,
                            cx.listener(|_, _, _, _| {
                                pins::launch(Self::themes_root().to_string_lossy().into_owned());
                            }),
                        )),
                );
            if !self.theme_status.is_empty() {
                pack_head = pack_head.child(
                    div()
                        .text_size(px(fonts::scaled_size(12.0)))
                        .text_color(rgba(t.text_secondary))
                        .child(self.theme_status.clone()),
                );
            }

            let mut grid_rows = div().w_full().flex().flex_col().gap(px(THEME_CARD_GAP));
            if specs.is_empty() {
                grid_rows = grid_rows.child(
                    div()
                        .w_full()
                        .py(px(22.0))
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(rgba(t.border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(fonts::scaled_size(12.5)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t("SettingsSearchEmpty")),
                );
            } else {
                let mut cards: Vec<AnyElement> = specs
                    .into_iter()
                    .map(|spec| self.render_theme_card(t, spec, cx))
                    .collect();
                while !cards.is_empty() {
                    let take = columns.min(cards.len());
                    let mut chunk: Vec<AnyElement> = cards.drain(..take).collect();
                    while chunk.len() < columns {
                        chunk.push(div().flex_1().min_w_0().into_any_element());
                    }
                    grid_rows = grid_rows.child(
                        div()
                            .w_full()
                            .flex()
                            .items_start()
                            .gap(px(THEME_CARD_GAP))
                            .children(chunk),
                    );
                }
            }

            out.push(
                self.highlight_target(
                    "ThemePack",
                    t,
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .child(pack_head)
                        .child(grid_rows),
                )
                .into_any_element(),
            );
        }

        // ---------------------------------------------------------------------
        // SECTION 2: Material Presets & Glass Optics
        // ---------------------------------------------------------------------
        if show_glass {
            let presets: [(&str, &str, u32); 8] = [
                ("liquid_glass", "ThemePresetLiquidGlass", 0x3b4d_6bff),
                ("frosted_acrylic", "ThemePresetFrostedAcrylic", 0x525c_6eff),
                ("dark_mica", "ThemePresetDarkMica", 0x262a_34ff),
                ("oled_black", "ThemePresetOledBlack", 0x0000_00ff),
                ("solid_flat", "ThemePresetSolidFlat", 0x2326_2eff),
                ("minimal", "ThemePresetMinimal", 0x1a1d_24ff),
                ("vibrant", "ThemePresetVibrant", 0x2d5e_7eff),
                ("high_contrast", "ThemePresetHighContrast", 0x0c0d_10ff),
            ];
            let preset_cols = if available_width >= 660.0 { 4 } else { 2 };
            let preset_gap = 9.0;
            let mut preset_grid = div().w_full().flex().flex_col().gap(px(preset_gap));
            for chunk in presets.chunks(preset_cols) {
                let mut row = div().w_full().flex().gap(px(preset_gap));
                for &(preset_id, label_key, swatch_col) in chunk {
                    let pid: &'static str = preset_id;
                    row = row.child(theme_preset_card(
                        t,
                        preset_id,
                        loc::t(label_key),
                        swatch_col,
                        cx.listener(move |this, _, win, cx| {
                            this.snapshot_theme_for_undo();
                            this.apply_theme_preset(pid, win, cx);
                        }),
                    ));
                }
                preset_grid = preset_grid.child(row);
            }

            // Accent swatch row
            let mono_hex = if is_dark { "#FFE4E4E7" } else { "#FF27272A" };
            let accents: [(&str, &str); 10] = [
                ("aurora", "#FF38BDF8"),
                ("mauve", "#FFCBA6F7"),
                ("nord", "#FF88C0D0"),
                ("gruvbox", "#FFFABD2F"),
                ("solarized", "#FF2AA198"),
                ("tokyo", "#FF7AA2F7"),
                ("emerald", "#FF10B981"),
                ("rose", "#FFF43F5E"),
                ("coral", "#FFF97316"),
                ("mono", mono_hex),
            ];
            let active_accent_u32 = t.accent;
            let mut swatch_bar = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0));
            for (slug, hex) in accents {
                let color_u32 = parse_hex_color(hex).unwrap_or(t.accent);
                let is_selected = (color_u32 & 0xFFFF_FF00) == (active_accent_u32 & 0xFFFF_FF00);
                let hex_click = hex.to_owned();
                swatch_bar = swatch_bar.child(theme_accent_swatch(
                    t,
                    slug,
                    hex,
                    color_u32,
                    is_selected,
                    cx.listener(move |this, _, win, cx| {
                        this.apply_accent_swatch(&hex_click, win, cx);
                    }),
                ));
            }
            swatch_bar = swatch_bar.child(compact_card_button(
                "btn-accent-custom-picker",
                t,
                loc::t("ThemeCustomBadge"),
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| {
                    this.open_token_brush_picker("AccentBrush", cx);
                }),
            ));

            let rim_dd = self.enum_dropdown_win(
                "themes-glass-rim",
                t,
                vec![
                    (loc::t("GlassRimSheen"), GlassRimStyle::Sheen),
                    (loc::t("GlassRimGradientRim"), GlassRimStyle::GradientRim),
                    (loc::t("GlassRimSoftHalo"), GlassRimStyle::SoftHalo),
                    (loc::t("GlassRimNone"), GlassRimStyle::None),
                ],
                self.settings.glass_rim_style,
                |this, style, win, cx| {
                    if this.settings.glass_rim_style != style {
                        this.settings.glass_rim_style = style;
                        this.settings.active_shell_preset = None;
                        this.apply_theme_change(Some(win), cx);
                    }
                },
                cx,
            );

            let mut glass_rows: Vec<AnyElement> = vec![
                self.setting_row(
                    Some("Theme"),
                    t,
                    None,
                    loc::t("ColorSwatchAccent"),
                    None,
                    swatch_bar,
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("GlassRimLabel"),
                    None,
                    rim_dd,
                    SettingRowLayout::Inline,
                ),
            ];

            let any_glass = self.settings.dock_background == SurfaceBackground::Glass
                || self.settings.dynamic_island_background == SurfaceBackground::Glass
                || self.settings.menu_background == SurfaceBackground::Glass
                || self.settings.widget_background == SurfaceBackground::Glass
                || self.settings.settings_background == SurfaceBackground::Glass;
            if any_glass {
                let blur_px = self.settings.glass_blur_sigma.clamp(0.0, 36.0).round() as i32;
                let sat_pct =
                    (self.settings.glass_saturation.clamp(0.8, 2.0) * 100.0).round() as i32;
                let edge_pct =
                    (self.settings.glass_edge_glow.clamp(0.0, 1.0) * 100.0).round() as i32;
                let noise_pct = (self.settings.glass_noise.clamp(0.0, 1.0) * 100.0).round() as i32;
                let readability_pct =
                    (self.settings.glass_readability.clamp(0.0, 1.0) * 100.0).round() as i32;
                glass_rows.extend([
                    self.setting_row(
                        Some("GlassBlurLabel"),
                        t,
                        None,
                        loc::t("GlassBlurLabel"),
                        None,
                        self.setting_slider(
                            "glass-blur",
                            t,
                            (self.settings.glass_blur_sigma.clamp(0.0, 36.0) as f32) / 36.0,
                            37,
                            loc::t_fmt("PixelsValue", &[&blur_px.to_string()]),
                            |this, i, win, cx| {
                                let next = (i as f64).clamp(0.0, 36.0);
                                if (this.settings.glass_blur_sigma - next).abs() > 0.01 {
                                    this.settings.glass_blur_sigma = next;
                                    this.sync_settings_glass(win);
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("GlassSaturationLabel"),
                        t,
                        None,
                        loc::t("GlassSaturationLabel"),
                        None,
                        self.setting_slider(
                            "glass-sat",
                            t,
                            ((self.settings.glass_saturation.clamp(0.8, 2.0) as f32) - 0.8) / 1.2,
                            31,
                            loc::t_fmt("OpacityPercent", &[&sat_pct.to_string()]),
                            |this, i, win, cx| {
                                let next = (0.80 + (i as f64) * 0.04).clamp(0.80, 2.0);
                                if (this.settings.glass_saturation - next).abs() > 0.001 {
                                    this.settings.glass_saturation = next;
                                    this.settings.active_shell_preset = None;
                                    this.sync_settings_glass(win);
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("GlassEdgeGlowLabel"),
                        t,
                        None,
                        loc::t("GlassEdgeGlowLabel"),
                        None,
                        self.setting_slider(
                            "glass-edge",
                            t,
                            self.settings.glass_edge_glow.clamp(0.0, 1.0) as f32,
                            26,
                            loc::t_fmt("OpacityPercent", &[&edge_pct.to_string()]),
                            |this, i, win, cx| {
                                let next = ((i as f64) * 0.04).clamp(0.0, 1.0);
                                if (this.settings.glass_edge_glow - next).abs() > 0.001 {
                                    this.settings.glass_edge_glow = next;
                                    this.sync_settings_glass(win);
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("GlassReadabilityLabel"),
                        t,
                        None,
                        loc::t("GlassReadabilityLabel"),
                        None,
                        self.setting_slider(
                            "glass-readability",
                            t,
                            self.settings.glass_readability.clamp(0.0, 1.0) as f32,
                            21,
                            loc::t_fmt("OpacityPercent", &[&readability_pct.to_string()]),
                            |this, i, win, cx| {
                                let next = ((i as f64) * 0.05).clamp(0.0, 1.0);
                                if (this.settings.glass_readability - next).abs() > 0.001 {
                                    this.settings.glass_readability = next;
                                    this.sync_settings_glass(win);
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("GlassPointerLightLabel"),
                        t,
                        None,
                        loc::t("GlassPointerLightLabel"),
                        None,
                        self.bool_switch(
                            "sw-glass-ptr",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: self.settings.glass_pointer_light,
                                on_toggle: std::rc::Rc::new(|this, win, cx| {
                                    this.settings.glass_pointer_light =
                                        !this.settings.glass_pointer_light;
                                    this.sync_settings_glass(win);
                                    this.auto_save(cx);
                                }),
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        None,
                        t,
                        None,
                        loc::t("GlassNoiseLabel"),
                        None,
                        self.setting_slider(
                            "glass-noise",
                            t,
                            self.settings.glass_noise.clamp(0.0, 1.0) as f32,
                            21,
                            loc::t_fmt("OpacityPercent", &[&noise_pct.to_string()]),
                            |this, i, win, cx| {
                                let next = (i as f64 * 0.05).clamp(0.0, 1.0);
                                if (this.settings.glass_noise - next).abs() > 0.001 {
                                    this.settings.glass_noise = next;
                                    this.settings.active_shell_preset = None;
                                    this.apply_theme_change(Some(win), cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                ]);
            }

            out.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(fonts::scaled_size(14.5)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgba(t.text_primary))
                            .child(loc::t("ThemeMaterialPresets")),
                    )
                    .child(preset_grid)
                    .into_any_element(),
            );
            out.push(setting_section(loc::t("SectionTheme"), glass_rows));
        }

        // ---------------------------------------------------------------------
        // SECTION 3: Surfaces & Geometry (tabbed per surface + Dock shell geometry)
        // ---------------------------------------------------------------------
        if show_surfaces {
            let select_tab = cx.listener(|this, tab: &ThemeSurfaceTab, _, cx| {
                this.open_dropdown = None;
                this.theme_surface_tab = *tab;
                cx.notify();
            });
            let surface_tabs = theme_surface_tabs(
                t,
                is_dark,
                self.theme_surface_tab,
                self.switch_focus_handle(&gpui::ElementId::from("theme-surface-tabs"), cx),
                move |tab, win, app| select_tab(&tab, win, app),
            );

            let (
                surf_bg_row,
                surf_opacity_row,
                surf_border_index,
                surf_border_id,
                surf_border_target,
                surf_border_label,
                surf_border_thickness,
                surf_border_color,
            ) = match self.theme_surface_tab {
                ThemeSurfaceTab::Dock => (
                    self.highlight_target(
                        "DockBackground",
                        t,
                        div().w_full().flex().flex_col().child(self.surface_row(
                            t,
                            cx,
                            "surf-dock",
                            "SurfaceDock",
                            loc::t("SurfaceDock"),
                            self.settings.dock_background,
                            |settings, value| settings.dock_background = value,
                        )),
                    )
                    .into_any_element(),
                    self.highlight_target(
                        "DockOpacity",
                        t,
                        div().w_full().flex().flex_col().child(disabled_hint(
                            SharedString::from("hint-opacity-0"),
                            t,
                            self.settings.dock_background == SurfaceBackground::None,
                            loc::t("DisabledReasonOpacityNeedsSurface"),
                            self.surface_opacity_row(
                                t,
                                cx,
                                "SurfaceOpacityLabel:Dock",
                                "surf-op-dock",
                                SurfaceKind::Dock,
                                loc::t("SurfaceOpacityLabel"),
                                self.settings.dock_background,
                                self.settings.dock_opacity,
                            ),
                            self.disabled_hint_state(),
                            cx,
                        )),
                    )
                    .into_any_element(),
                    0usize,
                    "border-dock",
                    "SurfaceBorderDock",
                    loc::t("SurfaceDock"),
                    self.settings.dock_border_thickness,
                    self.settings.dock_border_color.clone(),
                ),
                ThemeSurfaceTab::Menu => (
                    self.surface_row(
                        t,
                        cx,
                        "surf-menu",
                        "SurfaceMenu",
                        loc::t("SurfaceMenu"),
                        self.settings.menu_background,
                        |settings, value| settings.menu_background = value,
                    ),
                    self.highlight_target(
                        "SurfaceOpacityLabel:Surfaces",
                        t,
                        div().w_full().flex().flex_col().child(disabled_hint(
                            SharedString::from("hint-opacity-1"),
                            t,
                            self.settings.menu_background == SurfaceBackground::None,
                            loc::t("DisabledReasonOpacityNeedsSurface"),
                            self.surface_opacity_row(
                                t,
                                cx,
                                "SurfaceOpacityLabel:Menu",
                                "surf-op-menu",
                                SurfaceKind::Menu,
                                loc::t("SurfaceOpacityLabel"),
                                self.settings.menu_background,
                                self.settings.menu_opacity,
                            ),
                            self.disabled_hint_state(),
                            cx,
                        )),
                    )
                    .into_any_element(),
                    1usize,
                    "border-menu",
                    "SurfaceBorderMenu",
                    loc::t("SurfaceMenu"),
                    self.settings.menu_border_thickness,
                    self.settings.menu_border_color.clone(),
                ),
                ThemeSurfaceTab::Widget => (
                    self.surface_row(
                        t,
                        cx,
                        "surf-widget",
                        "SurfaceWidget",
                        loc::t("SurfaceWidget"),
                        self.settings.widget_background,
                        |settings, value| settings.widget_background = value,
                    ),
                    disabled_hint(
                        SharedString::from("hint-opacity-2"),
                        t,
                        self.settings.widget_background == SurfaceBackground::None,
                        loc::t("DisabledReasonOpacityNeedsSurface"),
                        self.surface_opacity_row(
                            t,
                            cx,
                            "SurfaceOpacityLabel:Widget",
                            "surf-op-widget",
                            SurfaceKind::Widget,
                            loc::t("SurfaceOpacityLabel"),
                            self.settings.widget_background,
                            self.settings.widget_opacity,
                        ),
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    2usize,
                    "border-widget",
                    "SurfaceBorderWidget",
                    loc::t("SurfaceWidget"),
                    self.settings.widget_border_thickness,
                    self.settings.widget_border_color.clone(),
                ),
                ThemeSurfaceTab::Settings => (
                    self.surface_row(
                        t,
                        cx,
                        "surf-settings",
                        "SurfaceSettings",
                        loc::t("SurfaceSettings"),
                        self.settings.settings_background,
                        |settings, value| settings.settings_background = value,
                    ),
                    disabled_hint(
                        SharedString::from("hint-opacity-3"),
                        t,
                        self.settings.settings_background == SurfaceBackground::None,
                        loc::t("DisabledReasonOpacityNeedsSurface"),
                        self.surface_opacity_row(
                            t,
                            cx,
                            "SurfaceOpacityLabel:Settings",
                            "surf-op-settings",
                            SurfaceKind::Settings,
                            loc::t("SurfaceOpacityLabel"),
                            self.settings.settings_background,
                            self.settings.settings_opacity,
                        ),
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    3usize,
                    "border-settings",
                    "SurfaceBorderSettings",
                    loc::t("SurfaceSettings"),
                    self.settings.settings_border_thickness,
                    self.settings.settings_border_color.clone(),
                ),
            };

            let read: std::rc::Rc<StepperRead> = std::rc::Rc::new(move |settings| {
                let value = match surf_border_index {
                    0 => settings.dock_border_thickness,
                    1 => settings.menu_border_thickness,
                    2 => settings.widget_border_thickness,
                    _ => settings.settings_border_thickness,
                };
                (value * 10.0).round() as i32
            });
            let write: std::rc::Rc<StepperWrite> = std::rc::Rc::new(move |settings, value| {
                set_border_thickness(settings, surf_border_index, f64::from(value) / 10.0);
            });
            let step = self.stepper_with_readout(
                surf_border_id,
                t,
                format!("{surf_border_thickness:.1}"),
                0,
                80,
                5,
                read,
                write,
                cx,
            );
            let color_btn = color_field(
                SharedString::from(format!("{surf_border_id}-color")),
                t,
                surf_border_color.as_deref().and_then(parse_hex_color),
                surf_border_color.unwrap_or_else(|| loc::t("Automatic")),
                None,
                false,
                cx.listener(move |this, _, _, cx| {
                    this.edit_border_color(surf_border_index, cx);
                }),
                Some(cx.listener(move |this, _, win, cx| {
                    this.reset_border_picker_color(surf_border_index, win, cx);
                })),
            );
            let border_row = self.setting_row(
                Some(surf_border_target),
                t,
                None,
                loc::t_fmt(
                    "BorderStyleRowLabel",
                    &[&surf_border_label, &loc::t("BorderStyleLabel")],
                ),
                None,
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(step)
                    .child(color_btn),
                SettingRowLayout::Inline,
            );

            let shell_style_dd = self.enum_dropdown_win(
                "themes-shell-style",
                t,
                vec![
                    (
                        loc::t("ShellStyleFloatingPill"),
                        DockShellStyle::FloatingPill,
                    ),
                    (
                        loc::t("ShellStyleSplitIslands"),
                        DockShellStyle::SplitIslands,
                    ),
                    (
                        loc::t("ShellStyleFullWidthBar"),
                        DockShellStyle::FullWidthBar,
                    ),
                    (loc::t("ShellStyleBare"), DockShellStyle::Bare),
                ],
                self.settings.dock_shell_style,
                |this, style, win, cx| {
                    if this.settings.dock_shell_style != style {
                        this.settings.dock_shell_style = style;
                        this.settings.active_shell_preset = None;
                        this.apply_theme_change(Some(win), cx);
                    }
                },
                cx,
            );
            let corner_style_dd = self.enum_dropdown_win(
                "themes-corner-style",
                t,
                vec![
                    (loc::t("CornerStyleTheme"), DockCornerStyle::Theme),
                    (loc::t("CornerStyleCapsule"), DockCornerStyle::Capsule),
                    (loc::t("CornerStyleSquircle"), DockCornerStyle::Squircle),
                    (loc::t("CornerStyleSubtle"), DockCornerStyle::Subtle),
                ],
                self.settings.dock_corner_style,
                |this, style, win, cx| {
                    if this.settings.dock_corner_style != style {
                        this.settings.dock_corner_style = style;
                        this.settings.active_shell_preset = None;
                        this.apply_theme_change(Some(win), cx);
                    }
                },
                cx,
            );
            let radius_label = self.settings.dock_corner_radius.map_or_else(
                || loc::t("Automatic"),
                |r| loc::t_fmt("PixelsValue", &[&r.to_string()]),
            );
            let icon_container_dd = self.enum_dropdown_win(
                "themes-icon-container",
                t,
                vec![
                    (loc::t("IconContainerNone"), IconContainerStyle::None),
                    (
                        loc::t("IconContainerFrostedBubble"),
                        IconContainerStyle::FrostedBubble,
                    ),
                    (
                        loc::t("IconContainerSolidBubble"),
                        IconContainerStyle::SolidBubble,
                    ),
                ],
                self.settings.icon_container_style,
                |this, style, win, cx| {
                    if this.settings.icon_container_style != style {
                        this.settings.icon_container_style = style;
                        this.settings.active_shell_preset = None;
                        this.apply_theme_change(Some(win), cx);
                    }
                },
                cx,
            );
            let indicator_dd = self.enum_dropdown_win(
                "themes-active-indicator",
                t,
                vec![
                    (loc::t("ActiveIndicatorDot"), ActiveIndicatorStyle::Dot),
                    (loc::t("ActiveIndicatorBar"), ActiveIndicatorStyle::Bar),
                    (loc::t("ActiveIndicatorTile"), ActiveIndicatorStyle::Tile),
                ],
                self.settings.active_indicator_style,
                |this, style, win, cx| {
                    if this.settings.active_indicator_style != style {
                        this.settings.active_indicator_style = style;
                        this.settings.active_shell_preset = None;
                        this.apply_theme_change(Some(win), cx);
                    }
                },
                cx,
            );
            let island_gap = self.settings.island_gap_dips.clamp(0, 64);
            let container_pct =
                (self.settings.icon_container_opacity.clamp(0.0, 1.0) * 100.0).round() as i32;

            let surface_rows: Vec<AnyElement> = vec![
                surf_bg_row,
                surf_opacity_row,
                border_row,
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("ShellStyleLabel"),
                    None,
                    shell_style_dd,
                    SettingRowLayout::Inline,
                ),
                disabled_hint(
                    SharedString::from("hint-page-0"),
                    t,
                    self.settings.dock_shell_style != DockShellStyle::SplitIslands,
                    loc::t("DisabledReasonSplitIslands"),
                    self.setting_row(
                        None,
                        t,
                        None,
                        loc::t("IslandGapLabel"),
                        None,
                        self.setting_slider(
                            "island-gap",
                            t,
                            island_gap as f32 / 64.0,
                            65,
                            loc::t_fmt("PixelsValue", &[&island_gap.to_string()]),
                            |this, i, win, cx| {
                                let next = (i as i32).clamp(0, 64);
                                if this.settings.island_gap_dips != next {
                                    this.settings.island_gap_dips = next;
                                    this.settings.active_shell_preset = None;
                                    this.apply_theme_change(Some(win), cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("CornerStyleLabel"),
                    None,
                    corner_style_dd,
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("DockCornerRadius"),
                    t,
                    None,
                    loc::t("DockCornerRadius"),
                    None,
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(self.setting_slider(
                            "rad",
                            t,
                            self.settings.dock_corner_radius.unwrap_or(16) as f32 / 32.0,
                            17,
                            radius_label,
                            |this, i, _, cx| {
                                let next = Some(((i as i32) * 2).clamp(0, 32));
                                if this.settings.dock_corner_radius != next {
                                    this.settings.dock_corner_radius = next;
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ))
                        .when(self.settings.dock_corner_radius.is_some(), |row| {
                            row.child(compact_card_button(
                                "btn-radius-auto",
                                t,
                                loc::t("Automatic"),
                                ButtonVariant::Secondary,
                                cx.listener(|this, _, _, cx| {
                                    this.settings.dock_corner_radius = None;
                                    this.auto_save(cx);
                                }),
                            ))
                        }),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("IconContainerLabel"),
                    None,
                    icon_container_dd,
                    SettingRowLayout::Inline,
                ),
                disabled_hint(
                    SharedString::from("hint-page-1"),
                    t,
                    self.settings.icon_container_style == IconContainerStyle::None,
                    loc::t("DisabledReasonIconContainerNone"),
                    self.setting_row(
                        None,
                        t,
                        None,
                        loc::t("IconContainerOpacityLabel"),
                        None,
                        self.setting_slider(
                            "icon-bubble-opacity",
                            t,
                            self.settings.icon_container_opacity.clamp(0.0, 1.0) as f32,
                            21,
                            loc::t_fmt("OpacityPercent", &[&container_pct.to_string()]),
                            |this, i, win, cx| {
                                let next = (i as f64 * 0.05).clamp(0.0, 1.0);
                                if (this.settings.icon_container_opacity - next).abs() > 0.001 {
                                    this.settings.icon_container_opacity = next;
                                    this.settings.active_shell_preset = None;
                                    this.apply_theme_change(Some(win), cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("ActiveIndicatorLabel"),
                    None,
                    indicator_dd,
                    SettingRowLayout::Inline,
                ),
            ];

            let mut surface_card = div()
                .w_full()
                .rounded(px(12.0))
                .bg(rgba(t.surface))
                .border_1()
                .border_color(rgba(t.border))
                .flex()
                .flex_col();
            let row_count = surface_rows.len();
            for (idx, row) in surface_rows.into_iter().enumerate() {
                surface_card = surface_card.child(row);
                if idx + 1 < row_count {
                    surface_card =
                        surface_card.child(div().h(px(1.0)).mx(px(16.0)).bg(rgba(t.separator)));
                }
            }

            out.push(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(fonts::scaled_size(14.5)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgba(t.text_primary))
                                    .child(loc::t("SectionSurfaces")),
                            )
                            .child(surface_tabs),
                    )
                    .child(surface_card)
                    .into_any_element(),
            );

            // Shell button icon colors
            out.push(setting_section(
                loc::t("SectionShellButtonColors"),
                vec![
                    self.setting_row(
                        Some("StartButtonColor"),
                        t,
                        None,
                        loc::t("StartButtonColor"),
                        None,
                        self.shell_color_control(
                            t,
                            cx,
                            opentaskbar_ui::chip_spec::ShellButton::Start,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("SearchButtonColor"),
                        t,
                        None,
                        loc::t("SearchButtonColor"),
                        None,
                        self.shell_color_control(
                            t,
                            cx,
                            opentaskbar_ui::chip_spec::ShellButton::Search,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("TaskViewButtonColor"),
                        t,
                        None,
                        loc::t("TaskViewButtonColor"),
                        None,
                        self.shell_color_control(
                            t,
                            cx,
                            opentaskbar_ui::chip_spec::ShellButton::TaskView,
                        ),
                        SettingRowLayout::Inline,
                    ),
                ],
            ));
        }

        // ---------------------------------------------------------------------
        // SECTION 4: Typography & OLED
        // ---------------------------------------------------------------------
        if show_type_oled {
            let mut font_options: Vec<DropdownOption> =
                Vec::with_capacity(self.installed_fonts.len() + 1);
            let native_entity = cx.entity().downgrade();
            let default_face = fonts::native_ui_face();
            let default_selected = self.settings.ui_font_family.trim().is_empty()
                || self
                    .settings
                    .ui_font_family
                    .eq_ignore_ascii_case(default_face);
            font_options.push(DropdownOption {
                label: SharedString::from(default_face),
                flag_path: None,
                glyph: None,
                selected: default_selected,
                on_select: std::rc::Rc::new(move |_win, app| {
                    let _ = native_entity.update(app, |this, cx| {
                        this.open_dropdown = None;
                        this.clear_picker_state("ui-font-family");
                        this.settings.ui_font_family.clear();
                        fonts::set_selected_family("");
                        this.auto_save(cx);
                    });
                }),
            });
            for name in &self.installed_fonts {
                if name.eq_ignore_ascii_case(default_face) {
                    continue;
                }
                let selected = self.settings.ui_font_family.eq_ignore_ascii_case(name);
                let family = name.clone();
                let entity = cx.entity().downgrade();
                font_options.push(DropdownOption {
                    label: SharedString::from(name.clone()),
                    flag_path: None,
                    glyph: None,
                    selected,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let family = family.clone();
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.clear_picker_state("ui-font-family");
                            this.settings.ui_font_family = family.clone();
                            fonts::set_selected_family(&family);
                            this.auto_save(cx);
                        });
                    }),
                });
            }

            let threshold_options: Vec<(String, i32)> = [0, 10, 20, 30, 50]
                .into_iter()
                .map(|value| {
                    let label = if value == 0 {
                        format!(
                            "{} · {}",
                            loc::t("WirelessBatteryAlertOff"),
                            loc::t_fmt("OpacityPercent", &["0"])
                        )
                    } else {
                        loc::t_fmt("OpacityPercent", &[&value.to_string()])
                    };
                    (label, value)
                })
                .collect();
            let shift_minutes = self.settings.burn_in_shift_minutes.clamp(5, 120);

            out.push(setting_section(
                loc::t("ThemeSectionTypography"),
                vec![
                    self.setting_row(
                        Some("UiFontFamily"),
                        t,
                        None,
                        loc::t("UiFontFamily"),
                        None,
                        self.make_searchable_dropdown(
                            "ui-font-family",
                            t,
                            &self.font_picker_focus,
                            &font_options,
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("UiFontSize"),
                        t,
                        None,
                        loc::t("UiFontSize"),
                        None,
                        self.setting_slider(
                            "ui-font-size",
                            t,
                            (self.settings.ui_font_size - 9.0) / 15.0,
                            16,
                            loc::t_fmt(
                                "PixelsValue",
                                &[&(self.settings.ui_font_size.round() as i32).to_string()],
                            ),
                            |this, i, _, cx| {
                                let next = (9.0 + i as f32).clamp(9.0, 24.0);
                                if (this.settings.ui_font_size - next).abs() > 0.01 {
                                    this.settings.ui_font_size = next;
                                    fonts::apply_settings(&this.settings);
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                ],
            ));

            out.push(
                self.highlight_target(
                    "SurfaceTrueBlack",
                    t,
                    div().w_full().flex().flex_col().child(setting_section(
                        loc::t("SectionDisplayCare"),
                        vec![
                            self.setting_row(
                                Some("OledReduceGlow"),
                                t,
                                None,
                                loc::t("OledReduceGlow"),
                                None,
                                self.bool_switch(
                                    "sw-oled-reduce-glow",
                                    t,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.oled_reduce_glow_enabled,
                                        on_toggle: std::rc::Rc::new(|this, win, cx| {
                                            this.settings.oled_reduce_glow_enabled =
                                                !this.settings.oled_reduce_glow_enabled;
                                            this.sync_settings_glass(win);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            ),
                            self.setting_row(
                                Some("BurnInShift"),
                                t,
                                None,
                                loc::t("BurnInShift"),
                                None,
                                self.bool_switch(
                                    "sw-burn-in-shift",
                                    t,
                                    BoolSwitchBinding::Field {
                                        checked: self.settings.burn_in_shift_enabled,
                                        field: |s| &mut s.burn_in_shift_enabled,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            ),
                            disabled_hint(
                                SharedString::from("hint-page-6"),
                                t,
                                !self.settings.burn_in_shift_enabled,
                                loc::t_fmt("DisabledReasonEnableAbove", &[&loc::t("BurnInShift")]),
                                self.setting_row(
                                    Some("BurnInShiftInterval"),
                                    t,
                                    None,
                                    loc::t("BurnInShiftInterval"),
                                    None,
                                    self.setting_slider(
                                        "burn-in-interval",
                                        t,
                                        (shift_minutes - 5) as f32 / 115.0,
                                        116,
                                        loc::t_fmt("MinutesShort", &[&shift_minutes.to_string()]),
                                        |this, i, _, cx| {
                                            let next = (5 + i as i32).clamp(5, 120);
                                            if this.settings.burn_in_shift_minutes != next {
                                                this.settings.burn_in_shift_minutes = next;
                                                this.auto_save(cx);
                                            }
                                        },
                                        cx,
                                    ),
                                    SettingRowLayout::Inline,
                                ),
                                self.disabled_hint_state(),
                                cx,
                            )
                            .into_any_element(),
                            self.setting_row(
                                Some("OledAutoTrigger"),
                                t,
                                None,
                                loc::t("OledAutoTrigger"),
                                None,
                                self.bool_switch(
                                    "sw-oled-auto-trigger",
                                    t,
                                    BoolSwitchBinding::Field {
                                        checked: self.settings.oled_auto_trigger_enabled,
                                        field: |s| &mut s.oled_auto_trigger_enabled,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            ),
                            disabled_hint(
                                SharedString::from("hint-page-7"),
                                t,
                                !self.settings.oled_auto_trigger_enabled,
                                loc::t_fmt(
                                    "DisabledReasonEnableAbove",
                                    &[&loc::t("OledAutoTrigger")],
                                ),
                                self.setting_row(
                                    Some("OledLowBatteryThreshold"),
                                    t,
                                    None,
                                    loc::t("OledLowBatteryThreshold"),
                                    None,
                                    self.enum_dropdown(
                                        "oled-low-battery-threshold",
                                        t,
                                        threshold_options,
                                        self.settings.oled_low_battery_threshold,
                                        |this, value, cx| {
                                            this.settings.oled_low_battery_threshold = value;
                                            this.auto_save(cx);
                                        },
                                        cx,
                                    ),
                                    SettingRowLayout::Inline,
                                ),
                                self.disabled_hint_state(),
                                cx,
                            )
                            .into_any_element(),
                            self.setting_row(
                                Some("OledAutoOnNightLight"),
                                t,
                                None,
                                loc::t("OledAutoOnNightLight"),
                                None,
                                self.bool_switch(
                                    "sw-oled-night-light",
                                    t,
                                    BoolSwitchBinding::Field {
                                        checked: self.settings.oled_auto_on_night_light,
                                        field: |s| &mut s.oled_auto_on_night_light,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            ),
                            self.setting_row(
                                Some("AmbientMode"),
                                t,
                                None,
                                loc::t("AmbientMode"),
                                None,
                                self.bool_switch(
                                    "sw-ambient-mode",
                                    t,
                                    BoolSwitchBinding::Field {
                                        checked: self.settings.ambient_mode_enabled,
                                        field: |s| &mut s.ambient_mode_enabled,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            ),
                        ],
                    )),
                )
                .into_any_element(),
            );
        }

        if show_animations {
            out.extend(self.render_animations(t, cx));
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::theme_grid_columns;

    #[test]
    fn theme_grid_columns_scales_with_width() {
        assert_eq!(theme_grid_columns(320.0), 1);
        assert_eq!(theme_grid_columns(480.0), 2);
        assert_eq!(theme_grid_columns(720.0), 3);
        assert_eq!(theme_grid_columns(1080.0), 4);
        assert_eq!(theme_grid_columns(f32::NAN), 2);
    }
}
