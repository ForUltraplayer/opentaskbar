// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::assigning_clones)]
use crate::components::{CONTROL_INNER_RADIUS, setting_section};
use crate::*;
use opentaskbar_design::tokens::TypeRole;
#[cfg(test)]
use plainui::components::{Button, ButtonStyleOverride};
use plainui::components::{ButtonVariant as PlainButtonVariant, SegmentedControl};
use plainui::style::{Style, StyleColor};

use crate::pages::themes::ThemeCardSpec;

use opentaskbar_core::settings::{
    ActiveIndicatorStyle, DockCornerStyle, DockGlassMaterial, DockShellStyle, GlassRimStyle,
    IconContainerStyle,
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
#[cfg(test)]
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
#[cfg(test)]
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
                .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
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
///
/// The standalone accent row was removed in favour of Theme Studio's accent
/// control; the helper stays as the control-visual regression fixture.
#[cfg(test)]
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
        .accessible_label(loc::t(loc::Key::SectionSurfaces))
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
        let generation = opentaskbar_design::theme::ThemeManager::generation();
        let root_stamp = std::fs::metadata(Self::themes_root())
            .and_then(|meta| meta.modified())
            .ok();
        if self.theme_packs_cache.as_ref().is_some_and(
            |(cached_dark, cached_generation, cached_stamp, _)| {
                *cached_dark == is_dark
                    && *cached_generation == generation
                    && *cached_stamp == root_stamp
            },
        ) {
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

        // One Windows palette read and one base layer for the whole gallery;
        // each card only resolves its own pack on top.
        let preview = theme_packs::ThemePreviewLayers::new(effective_theme);
        let win_default_swatches = preview.windows_swatches();

        let mut specs: Vec<ThemeCardSpec> =
            Vec::with_capacity(built_in_packs.len() + custom_packs.len() + 1);
        specs.push(ThemeCardSpec {
            id: None,
            title: loc::t(loc::Key::ThemeWindowsAppearance).to_owned(),
            is_built_in: true,
            swatches: win_default_swatches,
        });
        for pack in built_in_packs {
            let swatches = preview.swatches(&pack);
            let title = pack.display_name().to_owned();
            specs.push(ThemeCardSpec {
                id: Some(pack.id),
                title,
                is_built_in: true,
                swatches,
            });
        }
        for pack in custom_packs {
            let swatches = preview.swatches(&pack);
            let title = pack.display_name().to_owned();
            specs.push(ThemeCardSpec {
                id: Some(pack.id),
                title,
                is_built_in: false,
                swatches,
            });
        }
        self.theme_packs_cache = Some((is_dark, generation, root_stamp, specs));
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
            // Borrow the cached specs: only the cheap per-card fields are
            // cloned while rendering, never the gradient-carrying swatches.
            let cached = self
                .theme_packs_cache
                .as_ref()
                .map(|(_, _, _, cached)| cached.as_slice())
                .unwrap_or_default();
            let specs: Vec<&ThemeCardSpec> = cached
                .iter()
                .filter(|spec| match self.theme_nav_filter {
                    ThemeNavFilter::BuiltIn => spec.is_built_in,
                    ThemeNavFilter::Custom => !spec.is_built_in,
                    _ => true,
                })
                .filter(|spec| query.is_empty() || spec.title.to_lowercase().contains(&query))
                .collect();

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
                        .text_size(px(fonts::scaled_role_size(TypeRole::SectionHeader)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgba(t.text_primary))
                        .child(loc::t(loc::Key::ThemePack)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(compact_card_button(
                            "btn-theme-import",
                            t,
                            loc::t(loc::Key::ThemePackImport),
                            ButtonVariant::Secondary,
                            cx.listener(|this, _, _, cx| this.import_theme(cx)),
                        ))
                        .child(compact_card_button(
                            "btn-theme-folder",
                            t,
                            loc::t(loc::Key::ThemePackOpenFolder),
                            ButtonVariant::Secondary,
                            cx.listener(|_, _, _, _| {
                                pins::launch(Self::themes_root().to_string_lossy().into_owned());
                            }),
                        )),
                );
            if !self.theme_status.is_empty() {
                pack_head = pack_head.child(
                    div()
                        .text_size(px(fonts::scaled_role_size(
                            opentaskbar_design::tokens::TypeRole::Caption,
                        )))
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
                        .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t(loc::Key::SettingsSearchEmpty)),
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
            let rim_dd = self.enum_dropdown_win(
                "themes-glass-rim",
                t,
                vec![
                    (loc::t(loc::Key::GlassRimSheen), GlassRimStyle::Sheen),
                    (
                        loc::t(loc::Key::GlassRimGradientRim),
                        GlassRimStyle::GradientRim,
                    ),
                    (loc::t(loc::Key::GlassRimSoftHalo), GlassRimStyle::SoftHalo),
                    (loc::t(loc::Key::GlassRimNone), GlassRimStyle::None),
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

            let mut glass_rows: Vec<AnyElement> = vec![self.setting_row(
                None,
                t,
                None,
                loc::t(loc::Key::GlassRimLabel),
                None,
                rim_dd,
                SettingRowLayout::Inline,
            )];

            if self.settings.dock_background == SurfaceBackground::Glass {
                let material_dd = self.enum_dropdown_win(
                    "themes-dock-glass-material",
                    t,
                    vec![
                        (
                            loc::t(loc::Key::GlassMaterialOriginal),
                            DockGlassMaterial::Original,
                        ),
                        (
                            loc::t(loc::Key::GlassMaterialThinClear),
                            DockGlassMaterial::ThinClear,
                        ),
                        (
                            loc::t(loc::Key::GlassMaterialLensEdge),
                            DockGlassMaterial::LensEdge,
                        ),
                        (
                            loc::t(loc::Key::GlassMaterialLightFrost),
                            DockGlassMaterial::LightFrost,
                        ),
                    ],
                    self.settings.dock_glass_material,
                    |this, material, win, cx| {
                        if this.settings.dock_glass_material != material {
                            this.settings.dock_glass_material = material;
                            this.settings.active_shell_preset = None;
                            this.apply_theme_change(Some(win), cx);
                        }
                    },
                    cx,
                );
                glass_rows.insert(
                    0,
                    self.setting_row(
                        Some("GlassMaterialLabel"),
                        t,
                        None,
                        loc::t(loc::Key::GlassMaterialLabel),
                        None,
                        material_dd,
                        SettingRowLayout::Inline,
                    ),
                );
            }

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
                        loc::t(loc::Key::GlassBlurLabel),
                        None,
                        self.setting_slider(
                            "glass-blur",
                            t,
                            (self.settings.glass_blur_sigma.clamp(0.0, 36.0) as f32) / 36.0,
                            37,
                            loc::t(loc::Key::PixelsValue.arg(&blur_px.to_string())),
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
                        loc::t(loc::Key::GlassSaturationLabel),
                        None,
                        self.setting_slider(
                            "glass-sat",
                            t,
                            ((self.settings.glass_saturation.clamp(0.8, 2.0) as f32) - 0.8) / 1.2,
                            31,
                            loc::t(loc::Key::Percent.arg(&sat_pct.to_string())),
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
                        loc::t(loc::Key::GlassEdgeGlowLabel),
                        None,
                        self.setting_slider(
                            "glass-edge",
                            t,
                            self.settings.glass_edge_glow.clamp(0.0, 1.0) as f32,
                            26,
                            loc::t(loc::Key::Percent.arg(&edge_pct.to_string())),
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
                        loc::t(loc::Key::GlassReadabilityLabel),
                        None,
                        self.setting_slider(
                            "glass-readability",
                            t,
                            self.settings.glass_readability.clamp(0.0, 1.0) as f32,
                            21,
                            loc::t(loc::Key::Percent.arg(&readability_pct.to_string())),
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
                        loc::t(loc::Key::GlassPointerLightLabel),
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
                        loc::t(loc::Key::GlassNoiseLabel),
                        None,
                        self.setting_slider(
                            "glass-noise",
                            t,
                            self.settings.glass_noise.clamp(0.0, 1.0) as f32,
                            21,
                            loc::t(loc::Key::Percent.arg(&noise_pct.to_string())),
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

            out.push(setting_section(loc::t(loc::Key::SectionTheme), glass_rows));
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
                            true,
                            loc::t(loc::Key::SurfaceDock).to_owned(),
                            self.settings.dock_background,
                            |settings, value| settings.dock_background = value,
                        )),
                    )
                    .into_any_element(),
                    self.highlight_target(
                        "DockOpacity",
                        t,
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .child(disabled_hint_with_state(
                                SharedString::from("hint-opacity-0"),
                                t,
                                self.settings.dock_background == SurfaceBackground::None,
                                loc::t(loc::Key::DisabledReasonOpacityNeedsSurface),
                                |enabled, cx| {
                                    self.surface_opacity_row(
                                        t,
                                        cx,
                                        "SurfaceOpacityLabel:Dock",
                                        "surf-op-dock",
                                        enabled,
                                        SurfaceKind::Dock,
                                        loc::t(loc::Key::SurfaceOpacityLabel).to_owned(),
                                        self.settings.dock_background,
                                        self.settings.dock_opacity,
                                    )
                                },
                                self.disabled_hint_state(),
                                cx,
                            )),
                    )
                    .into_any_element(),
                    0usize,
                    "border-dock",
                    "SurfaceBorderDock",
                    loc::t(loc::Key::SurfaceDock),
                    self.settings.dock_border_thickness,
                    self.settings.dock_border_color.clone(),
                ),
                ThemeSurfaceTab::Menu => (
                    self.surface_row(
                        t,
                        cx,
                        "surf-menu",
                        "SurfaceMenu",
                        true,
                        loc::t(loc::Key::SurfaceMenu).to_owned(),
                        self.settings.menu_background,
                        |settings, value| settings.menu_background = value,
                    ),
                    self.highlight_target(
                        "SurfaceOpacityLabel:Surfaces",
                        t,
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .child(disabled_hint_with_state(
                                SharedString::from("hint-opacity-1"),
                                t,
                                self.settings.menu_background == SurfaceBackground::None,
                                loc::t(loc::Key::DisabledReasonOpacityNeedsSurface),
                                |enabled, cx| {
                                    self.surface_opacity_row(
                                        t,
                                        cx,
                                        "SurfaceOpacityLabel:Menu",
                                        "surf-op-menu",
                                        enabled,
                                        SurfaceKind::Menu,
                                        loc::t(loc::Key::SurfaceOpacityLabel).to_owned(),
                                        self.settings.menu_background,
                                        self.settings.menu_opacity,
                                    )
                                },
                                self.disabled_hint_state(),
                                cx,
                            )),
                    )
                    .into_any_element(),
                    1usize,
                    "border-menu",
                    "SurfaceBorderMenu",
                    loc::t(loc::Key::SurfaceMenu),
                    self.settings.menu_border_thickness,
                    self.settings.menu_border_color.clone(),
                ),
                ThemeSurfaceTab::Widget => (
                    self.surface_row(
                        t,
                        cx,
                        "surf-widget",
                        "SurfaceWidget",
                        true,
                        loc::t(loc::Key::SurfaceWidget).to_owned(),
                        self.settings.widget_background,
                        |settings, value| settings.widget_background = value,
                    ),
                    disabled_hint_with_state(
                        SharedString::from("hint-opacity-2"),
                        t,
                        self.settings.widget_background == SurfaceBackground::None,
                        loc::t(loc::Key::DisabledReasonOpacityNeedsSurface),
                        |enabled, cx| {
                            self.surface_opacity_row(
                                t,
                                cx,
                                "SurfaceOpacityLabel:Widget",
                                "surf-op-widget",
                                enabled,
                                SurfaceKind::Widget,
                                loc::t(loc::Key::SurfaceOpacityLabel).to_owned(),
                                self.settings.widget_background,
                                self.settings.widget_opacity,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    2usize,
                    "border-widget",
                    "SurfaceBorderWidget",
                    loc::t(loc::Key::SurfaceWidget),
                    self.settings.widget_border_thickness,
                    self.settings.widget_border_color.clone(),
                ),
                ThemeSurfaceTab::Settings => (
                    self.surface_row(
                        t,
                        cx,
                        "surf-settings",
                        "SurfaceSettings",
                        true,
                        loc::t(loc::Key::SurfaceSettings).to_owned(),
                        self.settings.settings_background,
                        |settings, value| settings.settings_background = value,
                    ),
                    disabled_hint_with_state(
                        SharedString::from("hint-opacity-3"),
                        t,
                        self.settings.settings_background == SurfaceBackground::None,
                        loc::t(loc::Key::DisabledReasonOpacityNeedsSurface),
                        |enabled, cx| {
                            self.surface_opacity_row(
                                t,
                                cx,
                                "SurfaceOpacityLabel:Settings",
                                "surf-op-settings",
                                enabled,
                                SurfaceKind::Settings,
                                loc::t(loc::Key::SurfaceOpacityLabel).to_owned(),
                                self.settings.settings_background,
                                self.settings.settings_opacity,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    3usize,
                    "border-settings",
                    "SurfaceBorderSettings",
                    loc::t(loc::Key::SurfaceSettings),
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
                SharedString::from(format!("{surf_border_thickness:.1}")),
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
                true,
                surf_border_color.as_deref().and_then(parse_hex_color),
                surf_border_color.unwrap_or_else(|| loc::t(loc::Key::Automatic).to_owned()),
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
                loc::t(
                    loc::Key::BorderStyleRowLabel
                        .args(&[surf_border_label, loc::t(loc::Key::BorderStyleLabel)]),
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
                        loc::t(loc::Key::ShellStyleFloatingPill),
                        DockShellStyle::FloatingPill,
                    ),
                    (
                        loc::t(loc::Key::ShellStyleSplitIslands),
                        DockShellStyle::SplitIslands,
                    ),
                    (
                        loc::t(loc::Key::ShellStyleFullWidthBar),
                        DockShellStyle::FullWidthBar,
                    ),
                    (loc::t(loc::Key::ShellStyleBare), DockShellStyle::Bare),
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
                    (loc::t(loc::Key::CornerStyleTheme), DockCornerStyle::Theme),
                    (
                        loc::t(loc::Key::CornerStyleCapsule),
                        DockCornerStyle::Capsule,
                    ),
                    (
                        loc::t(loc::Key::CornerStyleSquircle),
                        DockCornerStyle::Squircle,
                    ),
                    (loc::t(loc::Key::CornerStyleSubtle), DockCornerStyle::Subtle),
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
                || loc::t(loc::Key::Automatic).to_owned(),
                |r| loc::t(loc::Key::PixelsValue.arg(&r.to_string())),
            );
            let icon_container_dd = self.enum_dropdown_win(
                "themes-icon-container",
                t,
                vec![
                    (
                        loc::t(loc::Key::IconContainerNone),
                        IconContainerStyle::None,
                    ),
                    (
                        loc::t(loc::Key::IconContainerFrostedBubble),
                        IconContainerStyle::FrostedBubble,
                    ),
                    (
                        loc::t(loc::Key::IconContainerSolidBubble),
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
                    (
                        loc::t(loc::Key::ActiveIndicatorDot),
                        ActiveIndicatorStyle::Dot,
                    ),
                    (
                        loc::t(loc::Key::ActiveIndicatorBar),
                        ActiveIndicatorStyle::Bar,
                    ),
                    (
                        loc::t(loc::Key::ActiveIndicatorTile),
                        ActiveIndicatorStyle::Tile,
                    ),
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
                    loc::t(loc::Key::ShellStyleLabel),
                    None,
                    shell_style_dd,
                    SettingRowLayout::Inline,
                ),
                disabled_hint_with_state(
                    SharedString::from("hint-page-0"),
                    t,
                    self.settings.dock_shell_style != DockShellStyle::SplitIslands,
                    loc::t(loc::Key::DisabledReasonSplitIslands),
                    |enabled, cx| {
                        self.setting_row(
                            None,
                            t,
                            None,
                            loc::t(loc::Key::IslandGapLabel),
                            None,
                            self.setting_slider_with_state(
                                "island-gap",
                                t,
                                enabled,
                                island_gap as f32 / 64.0,
                                65,
                                loc::t(loc::Key::PixelsValue.arg(&island_gap.to_string())),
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
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t(loc::Key::CornerStyleLabel),
                    None,
                    corner_style_dd,
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("DockCornerRadius"),
                    t,
                    None,
                    loc::t(loc::Key::DockCornerRadius),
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
                                loc::t(loc::Key::Automatic),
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
                    loc::t(loc::Key::IconContainerLabel),
                    None,
                    icon_container_dd,
                    SettingRowLayout::Inline,
                ),
                disabled_hint_with_state(
                    SharedString::from("hint-page-1"),
                    t,
                    self.settings.icon_container_style == IconContainerStyle::None,
                    loc::t(loc::Key::DisabledReasonIconContainerNone),
                    |enabled, cx| {
                        self.setting_row(
                            None,
                            t,
                            None,
                            loc::t(loc::Key::IconContainerOpacityLabel),
                            None,
                            self.setting_slider_with_state(
                                "icon-bubble-opacity",
                                t,
                                enabled,
                                self.settings.icon_container_opacity.clamp(0.0, 1.0) as f32,
                                21,
                                loc::t(loc::Key::OpacityPercent.arg(&container_pct.to_string())),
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
                        )
                    },
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element(),
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t(loc::Key::ActiveIndicatorLabel),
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
                                    .text_size(px(fonts::scaled_role_size(TypeRole::SectionHeader)))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(rgba(t.text_primary))
                                    .child(loc::t(loc::Key::SectionSurfaces)),
                            )
                            .child(surface_tabs),
                    )
                    .child(surface_card)
                    .into_any_element(),
            );

            out.push(self.render_icon_appearance(t, is_dark, cx));

            // Shell button icon colors
            out.push(setting_section(
                loc::t(loc::Key::SectionShellButtonColors),
                vec![
                    self.setting_row(
                        Some("StartButtonColor"),
                        t,
                        None,
                        loc::t(loc::Key::StartButtonColor),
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
                        loc::t(loc::Key::SearchButtonColor),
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
                        loc::t(loc::Key::TaskViewButtonColor),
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
                            loc::t(loc::Key::WirelessBatteryAlertOff),
                            loc::t(loc::Key::Percent.arg("0"))
                        )
                    } else {
                        loc::t(loc::Key::Percent.arg(&value.to_string()))
                    };
                    (label, value)
                })
                .collect();
            let shift_minutes = self.settings.burn_in_shift_minutes.clamp(5, 120);

            out.push(setting_section(
                loc::t(loc::Key::ThemeSectionTypography),
                vec![
                    self.setting_row(
                        Some("UiFontFamily"),
                        t,
                        None,
                        loc::t(loc::Key::UiFontFamily),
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
                        loc::t(loc::Key::UiFontSize),
                        None,
                        self.setting_slider(
                            "ui-font-size",
                            t,
                            (self.settings.ui_font_size - 9.0) / 15.0,
                            16,
                            loc::t(
                                loc::Key::PixelsValue
                                    .arg(&(self.settings.ui_font_size.round() as i32).to_string()),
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
                        loc::t(loc::Key::SectionDisplayCare),
                        vec![
                            self.setting_row(
                                Some("OledReduceGlow"),
                                t,
                                None,
                                loc::t(loc::Key::OledReduceGlow),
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
                                loc::t(loc::Key::BurnInShift),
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
                            disabled_hint_with_state(
                                SharedString::from("hint-page-6"),
                                t,
                                !self.settings.burn_in_shift_enabled,
                                loc::t(
                                    loc::Key::DisabledReasonEnableAbove
                                        .arg(loc::t(loc::Key::BurnInShift)),
                                ),
                                |enabled, cx| {
                                    self.setting_row(
                                        Some("BurnInShiftInterval"),
                                        t,
                                        None,
                                        loc::t(loc::Key::BurnInShiftInterval),
                                        None,
                                        self.setting_slider_with_state(
                                            "burn-in-interval",
                                            t,
                                            enabled,
                                            (shift_minutes - 5) as f32 / 115.0,
                                            116,
                                            loc::t(
                                                loc::Key::MinutesShort
                                                    .arg(&shift_minutes.to_string()),
                                            ),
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
                                    )
                                },
                                self.disabled_hint_state(),
                                cx,
                            )
                            .into_any_element(),
                            self.setting_row(
                                Some("OledAutoTrigger"),
                                t,
                                None,
                                loc::t(loc::Key::OledAutoTrigger),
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
                            disabled_hint_with_state(
                                SharedString::from("hint-page-7"),
                                t,
                                !self.settings.oled_auto_trigger_enabled,
                                loc::t(
                                    loc::Key::DisabledReasonEnableAbove
                                        .arg(loc::t(loc::Key::OledAutoTrigger)),
                                ),
                                |enabled, cx| {
                                    self.setting_row(
                                        Some("OledLowBatteryThreshold"),
                                        t,
                                        None,
                                        loc::t(loc::Key::OledLowBatteryThreshold),
                                        None,
                                        self.enum_dropdown_with_state(
                                            "oled-low-battery-threshold",
                                            t,
                                            enabled,
                                            threshold_options,
                                            self.settings.oled_low_battery_threshold,
                                            |this, value, cx| {
                                                this.settings.oled_low_battery_threshold = value;
                                                this.auto_save(cx);
                                            },
                                            cx,
                                        ),
                                        SettingRowLayout::Inline,
                                    )
                                },
                                self.disabled_hint_state(),
                                cx,
                            )
                            .into_any_element(),
                            self.setting_row(
                                Some("OledAutoOnNightLight"),
                                t,
                                None,
                                loc::t(loc::Key::OledAutoOnNightLight),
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
                                loc::t(loc::Key::AmbientMode),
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
