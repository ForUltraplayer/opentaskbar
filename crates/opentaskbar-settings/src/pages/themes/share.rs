//! Sharing the look of the dock as a file: export, import with a before/after list, apply
//! and undo. Applying only stages the settings, so the footer's Save still decides.

use crate::components::setting_section;
use crate::pages::themes::icon_effect_label_key;
use crate::*;
use opentaskbar_core::settings::{
    APPEARANCE_FILE_EXTENSION, ActiveIndicatorStyle, AppearEffect, AppearanceShareError,
    DockCornerStyle, DockGlassMaterial, DockShellStyle, EventAnimation, GlassRimStyle,
    IconContainerStyle, SharedAppearance, VanishEffect,
};
use opentaskbar_design::tokens::TypeRole;

#[derive(Default)]
pub(crate) struct AppearanceShare {
    /// An imported look waiting for Apply or Cancel.
    pending: Option<SharedAppearance>,
    undo: Option<AppearanceUndo>,
    /// Result of the last export or failed import.
    pub(crate) status: Option<&'static str>,
}

struct AppearanceUndo {
    before: SharedAppearance,
    preset_before: Option<String>,
    applied: SharedAppearance,
}

impl AppearanceUndo {
    /// Applies `look` and remembers what it replaced.
    fn apply(settings: &mut DockSettings, look: SharedAppearance) -> Self {
        let undo = Self {
            before: SharedAppearance::capture(settings),
            preset_before: settings.active_shell_preset.take(),
            applied: look,
        };
        undo.applied.apply_to(settings);
        undo
    }

    /// Later edits must not be thrown away, so undo is offered only while the look is still
    /// exactly the imported one.
    fn is_available(&self, settings: &DockSettings) -> bool {
        SharedAppearance::capture(settings) == self.applied
    }

    fn restore(self, settings: &mut DockSettings) {
        self.before.apply_to(settings);
        settings.active_shell_preset = self.preset_before;
    }
}

fn error_text(error: AppearanceShareError, exporting: bool) -> &'static str {
    match error {
        AppearanceShareError::NewerVersion => loc::t(loc::Key::AppearanceShareNewer),
        AppearanceShareError::Io | AppearanceShareError::Invalid if exporting => {
            loc::t(loc::Key::AppearanceShareWriteFailed)
        }
        AppearanceShareError::Io => loc::t(loc::Key::AppearanceShareReadFailed),
        AppearanceShareError::Invalid => loc::t(loc::Key::AppearanceShareInvalid),
    }
}

fn percent(value: f64) -> String {
    loc::t(loc::Key::Percent.arg(&((value * 100.0).round() as i32).to_string()))
}

fn whole_percent(value: i32) -> String {
    loc::t(loc::Key::Percent.arg(&value.to_string()))
}

fn pixels(value: f64) -> String {
    // Border widths may be fractional; whole numbers print without a decimal part.
    let rounded = (value * 10.0).round() / 10.0;
    loc::t(loc::Key::PixelsValue.arg(&rounded.to_string()))
}

fn switch(on: bool) -> String {
    loc::t(if on {
        loc::Key::QuickOn
    } else {
        loc::Key::QuickOff
    })
    .to_owned()
}

fn color(value: Option<&String>) -> String {
    value.map_or_else(
        || loc::t(loc::Key::Automatic).to_owned(),
        |hex| hex.to_uppercase(),
    )
}

fn surface(value: SurfaceBackground) -> String {
    loc::t(match value {
        SurfaceBackground::Glass | SurfaceBackground::Unknown => loc::Key::SurfaceGlass,
        SurfaceBackground::Solid => loc::Key::SurfaceSolid,
        SurfaceBackground::None => loc::Key::SurfaceNone,
        SurfaceBackground::TrueBlack => loc::Key::SurfaceTrueBlack,
    })
    .to_owned()
}

/// "Effect · 100% · 600 ms": the values an animation card shows, on one line.
fn animation(effect: &str, strength: i32, duration_ms: i32) -> String {
    format!(
        "{effect} \u{b7} {} \u{b7} {duration_ms}{}",
        whole_percent(strength),
        loc::t(loc::Key::MillisecondsSuffix)
    )
}

fn event(value: EventAnimation) -> String {
    format!(
        "{} \u{b7} \u{d7}{}",
        animation(
            loc::t(icon_effect_label_key(value.effect)),
            value.strength,
            value.duration_ms
        ),
        value.repeat
    )
}

/// Every shared preference under the label its own control uses.
fn look_rows(look: &SharedAppearance) -> Vec<(String, String)> {
    let under =
        |group: &str, label: &str| loc::t(loc::Key::BorderStyleRowLabel.args(&[group, label]));
    let plain = |key: loc::Key| loc::t(key).to_owned();
    let mut rows = vec![(
        plain(loc::Key::Theme),
        plain(match look.theme {
            AppTheme::System | AppTheme::Unknown => loc::Key::ThemeSystem,
            AppTheme::Light => loc::Key::Light,
            AppTheme::Dark => loc::Key::Dark,
        }),
    )];
    for (group, background, opacity, thickness, border_color) in [
        (
            loc::t(loc::Key::SurfaceDock),
            look.dock_background,
            look.dock_opacity,
            look.dock_border_thickness,
            look.dock_border_color.as_ref(),
        ),
        (
            loc::t(loc::Key::SurfaceMenu),
            look.menu_background,
            look.menu_opacity,
            look.menu_border_thickness,
            look.menu_border_color.as_ref(),
        ),
        (
            loc::t(loc::Key::SurfaceWidget),
            look.widget_background,
            look.widget_opacity,
            look.widget_border_thickness,
            look.widget_border_color.as_ref(),
        ),
        (
            loc::t(loc::Key::SurfaceSettings),
            look.settings_background,
            look.settings_opacity,
            look.settings_border_thickness,
            look.settings_border_color.as_ref(),
        ),
    ] {
        rows.extend([
            (group.to_owned(), surface(background)),
            (
                under(group, loc::t(loc::Key::SurfaceOpacityLabel)),
                percent(opacity),
            ),
            (
                under(group, loc::t(loc::Key::BorderStyleLabel)),
                pixels(thickness),
            ),
            (
                under(group, loc::t(loc::Key::BorderColorLabel)),
                color(border_color),
            ),
        ]);
    }
    let island = loc::t(loc::Key::DynamicIslandTitle);
    rows.extend([
        (
            under(island, loc::t(loc::Key::DynamicIslandUseTheme)),
            switch(look.dynamic_island_use_theme),
        ),
        (island.to_owned(), surface(look.dynamic_island_background)),
        (
            under(island, loc::t(loc::Key::DynamicIslandBackground)),
            color(look.dynamic_island_background_color.as_ref()),
        ),
        (
            under(island, loc::t(loc::Key::SurfaceOpacityLabel)),
            percent(look.dynamic_island_opacity),
        ),
        (
            plain(loc::Key::ShellStyleLabel),
            plain(match look.dock_shell_style {
                DockShellStyle::FloatingPill | DockShellStyle::Unknown => {
                    loc::Key::ShellStyleFloatingPill
                }
                DockShellStyle::SplitIslands => loc::Key::ShellStyleSplitIslands,
                DockShellStyle::FullWidthBar => loc::Key::ShellStyleFullWidthBar,
                DockShellStyle::Bare => loc::Key::ShellStyleBare,
            }),
        ),
        (
            plain(loc::Key::IslandGapLabel),
            pixels(f64::from(look.island_gap_dips)),
        ),
        (
            plain(loc::Key::CornerStyleLabel),
            plain(match look.dock_corner_style {
                DockCornerStyle::Theme | DockCornerStyle::Unknown => loc::Key::CornerStyleTheme,
                DockCornerStyle::Capsule => loc::Key::CornerStyleCapsule,
                DockCornerStyle::Squircle => loc::Key::CornerStyleSquircle,
                DockCornerStyle::Subtle => loc::Key::CornerStyleSubtle,
            }),
        ),
        (
            plain(loc::Key::DockCornerRadius),
            look.dock_corner_radius.map_or_else(
                || plain(loc::Key::Automatic),
                |radius| pixels(f64::from(radius)),
            ),
        ),
        (
            plain(loc::Key::IconContainerLabel),
            plain(match look.icon_container_style {
                IconContainerStyle::None | IconContainerStyle::Unknown => {
                    loc::Key::IconContainerNone
                }
                IconContainerStyle::FrostedBubble => loc::Key::IconContainerFrostedBubble,
                IconContainerStyle::SolidBubble => loc::Key::IconContainerSolidBubble,
            }),
        ),
        (
            plain(loc::Key::IconContainerOpacityLabel),
            percent(look.icon_container_opacity),
        ),
        (
            plain(loc::Key::IconStyleLabel),
            loc::t(look.icon_style.resolved().label_key()).to_owned(),
        ),
        (
            plain(loc::Key::ActiveIndicatorLabel),
            plain(match look.active_indicator_style {
                ActiveIndicatorStyle::Dot | ActiveIndicatorStyle::Unknown => {
                    loc::Key::ActiveIndicatorDot
                }
                ActiveIndicatorStyle::Bar => loc::Key::ActiveIndicatorBar,
                ActiveIndicatorStyle::Tile => loc::Key::ActiveIndicatorTile,
            }),
        ),
        (
            plain(loc::Key::GlassMaterialLabel),
            plain(match look.dock_glass_material {
                DockGlassMaterial::Original | DockGlassMaterial::Unknown => {
                    loc::Key::GlassMaterialOriginal
                }
                DockGlassMaterial::ThinClear => loc::Key::GlassMaterialThinClear,
                DockGlassMaterial::LensEdge => loc::Key::GlassMaterialLensEdge,
                DockGlassMaterial::LightFrost => loc::Key::GlassMaterialLightFrost,
            }),
        ),
        (
            plain(loc::Key::GlassRimLabel),
            plain(match look.glass_rim_style {
                GlassRimStyle::Sheen | GlassRimStyle::Unknown => loc::Key::GlassRimSheen,
                GlassRimStyle::GradientRim => loc::Key::GlassRimGradientRim,
                GlassRimStyle::SoftHalo => loc::Key::GlassRimSoftHalo,
                GlassRimStyle::None => loc::Key::GlassRimNone,
            }),
        ),
        (
            plain(loc::Key::GlassBlurLabel),
            pixels(look.glass_blur_sigma),
        ),
        (
            plain(loc::Key::GlassSaturationLabel),
            percent(look.glass_saturation),
        ),
        (
            plain(loc::Key::GlassEdgeGlowLabel),
            percent(look.glass_edge_glow),
        ),
        (
            plain(loc::Key::GlassPointerLightLabel),
            switch(look.glass_pointer_light),
        ),
        (plain(loc::Key::GlassNoiseLabel), percent(look.glass_noise)),
        (
            plain(loc::Key::GlassReadabilityLabel),
            percent(look.glass_readability),
        ),
        (plain(loc::Key::SmartGlass), switch(look.smart_glass)),
        (
            plain(loc::Key::MicroAnimations),
            switch(look.micro_animations),
        ),
    ]);

    let motion = &look.icon_animations;
    rows.extend([
        (
            plain(loc::Key::AnimMagnifySize),
            motion
                .magnify_size
                .map_or_else(|| plain(loc::Key::Automatic), whole_percent),
        ),
        (
            plain(loc::Key::AnimMagnifyRange),
            whole_percent(motion.magnify_range),
        ),
        (
            plain(loc::Key::AnimMagnifySpeed),
            whole_percent(motion.magnify_speed),
        ),
        (
            plain(loc::Key::AnimMagnifyLift),
            pixels(f64::from(motion.magnify_lift)),
        ),
        (
            plain(loc::Key::AnimPressDepth),
            whole_percent(motion.press_depth),
        ),
        (
            plain(loc::Key::AnimMouseoverSection),
            event(motion.mouseover),
        ),
        (
            under(
                loc::t(loc::Key::AnimMouseoverSection),
                loc::t(loc::Key::AnimLoop),
            ),
            switch(motion.mouseover_loops),
        ),
        (plain(loc::Key::AnimLaunchSection), event(motion.launch)),
        (plain(loc::Key::AnimRestoreSection), event(motion.restore)),
        (
            plain(loc::Key::AnimAttentionSection),
            event(motion.attention),
        ),
        (
            plain(loc::Key::AnimAppearSection),
            animation(
                loc::t(match motion.appear.effect {
                    AppearEffect::GrowRise | AppearEffect::Unknown => loc::Key::AnimEffectGrowRise,
                    AppearEffect::Fade => loc::Key::AnimEffectFade,
                    AppearEffect::Pop => loc::Key::AnimEffectPop,
                    AppearEffect::Spin => loc::Key::AnimEffectSpin,
                    AppearEffect::None => loc::Key::AnimEffectNone,
                }),
                motion.appear.strength,
                motion.appear.duration_ms,
            ),
        ),
        (
            plain(loc::Key::AnimVanishSection),
            animation(
                loc::t(match motion.vanish.effect {
                    VanishEffect::ShrinkFade | VanishEffect::Unknown => {
                        loc::Key::AnimEffectShrinkFade
                    }
                    VanishEffect::Fade => loc::Key::AnimEffectFade,
                    VanishEffect::Drop => loc::Key::AnimEffectDrop,
                    VanishEffect::Spin => loc::Key::AnimEffectSpin,
                    VanishEffect::None => loc::Key::AnimEffectNone,
                }),
                motion.vanish.strength,
                motion.vanish.duration_ms,
            ),
        ),
    ]);
    rows
}

/// `(label, before, after)` for every preference that would visibly change.
fn look_changes(
    before: &SharedAppearance,
    after: &SharedAppearance,
) -> Vec<(String, String, String)> {
    look_rows(before)
        .into_iter()
        .zip(look_rows(after))
        .filter(|((_, old), (_, new))| old != new)
        .map(|((label, old), (_, new))| (label, old, new))
        .collect()
}

impl SettingsView {
    pub(crate) fn export_appearance(&mut self, cx: &mut Context<Self>) {
        if self.isolated_preview {
            self.appearance_share.status = Some(loc::t(loc::Key::WidgetPreviewSampleData));
            cx.notify();
            return;
        }
        let title = loc::t(loc::Key::AppearanceShareSaveFile);
        let filter_name = loc::t(loc::Key::AppearanceShare);
        let look = SharedAppearance::capture(&self.settings);
        run_modal_then(
            cx,
            move || {
                let picked = prompt::save_file(
                    title,
                    &format!("OpenTaskbar.{APPEARANCE_FILE_EXTENSION}"),
                    filter_name,
                    &format!("*.{APPEARANCE_FILE_EXTENSION}"),
                )?;
                Some(look.save(&picked))
            },
            |this, saved, cx| {
                let Some(saved) = saved else {
                    return;
                };
                this.appearance_share.status = Some(match saved {
                    Ok(()) => loc::t(loc::Key::AppearanceShareExported),
                    Err(error) => error_text(error, true),
                });
                cx.notify();
            },
        );
    }

    pub(crate) fn import_appearance(&mut self, cx: &mut Context<Self>) {
        if self.isolated_preview {
            self.appearance_share.status = Some(loc::t(loc::Key::WidgetPreviewSampleData));
            cx.notify();
            return;
        }
        let title = loc::t(loc::Key::AppearanceShareChooseFile);
        let filter_name = loc::t(loc::Key::AppearanceShare);
        run_modal_then(
            cx,
            move || {
                let picked = prompt::open_file(
                    title,
                    filter_name,
                    &format!("*.{APPEARANCE_FILE_EXTENSION}"),
                )?;
                Some(SharedAppearance::load(&picked))
            },
            |this, loaded, cx| {
                let Some(loaded) = loaded else {
                    return;
                };
                let share = &mut this.appearance_share;
                match loaded {
                    Ok(look) => {
                        share.pending = Some(look);
                        share.status = None;
                    }
                    Err(error) => {
                        share.pending = None;
                        share.status = Some(error_text(error, false));
                    }
                }
                cx.notify();
            },
        );
    }

    fn apply_imported_appearance(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(look) = self.appearance_share.pending.take() else {
            return;
        };
        self.appearance_share.undo = Some(AppearanceUndo::apply(&mut self.settings, look));
        self.appearance_share.status = None;
        self.apply_theme_change(Some(window), cx);
    }

    fn undo_imported_appearance(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(undo) = self.appearance_share.undo.take() else {
            return;
        };
        self.appearance_share.status = None;
        // A click can race an edit made since the button was drawn.
        if undo.is_available(&self.settings) {
            undo.restore(&mut self.settings);
            self.apply_theme_change(Some(window), cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn render_appearance_share(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let share = &self.appearance_share;
        let can_undo = share
            .undo
            .as_ref()
            .is_some_and(|undo| undo.is_available(&self.settings));
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .when(can_undo, |row| {
                row.child(compact_card_button(
                    "btn-look-undo",
                    t,
                    loc::t(loc::Key::AppearanceShareUndo),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, win, cx| this.undo_imported_appearance(win, cx)),
                ))
            })
            .child(compact_card_button(
                "btn-look-import",
                t,
                loc::t(loc::Key::ThemePackImport),
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| this.import_appearance(cx)),
            ))
            .child(compact_card_button(
                "btn-look-export",
                t,
                loc::t(loc::Key::ThemePackExport),
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| this.export_appearance(cx)),
            ));
        let mut rows = vec![self.setting_row(
            Some("AppearanceShare"),
            t,
            Some("\u{E72D}"),
            loc::t(loc::Key::AppearanceShare),
            None,
            actions,
            SettingRowLayout::Inline,
        )];
        let caption = |text: SharedString| {
            div()
                .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                .text_color(rgba(t.text_secondary))
                .child(text)
        };
        let applied = can_undo.then(|| loc::t(loc::Key::AppearanceShareApplied));
        if let Some(status) = share.status.or(applied) {
            rows.push(
                caption(SharedString::new_static(status))
                    .px(px(16.0))
                    .py(px(10.0))
                    .into_any_element(),
            );
        }
        if let Some(look) = &share.pending {
            rows.push(self.render_appearance_preview(look, t, cx));
        }
        setting_section(loc::t(loc::Key::AppearanceShareSection), rows)
    }

    fn render_appearance_preview(
        &self,
        look: &SharedAppearance,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let changes = look_changes(&SharedAppearance::capture(&self.settings), look);
        let has_changes = !changes.is_empty();
        let heading = if has_changes {
            loc::t(loc::Key::AppearanceSharePreview.arg(&changes.len().to_string()))
        } else {
            loc::t(loc::Key::AppearanceShareNoChanges).to_owned()
        };
        let rtl = opentaskbar_ui::direction::direction().is_rtl();
        let list = changes.into_iter().map(|(label, before, after)| {
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .when(rtl, gpui::Styled::flex_row_reverse)
                .justify_between()
                .gap(px(8.0))
                .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                .child(div().text_color(rgba(t.text_secondary)).child(label))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .when(rtl, gpui::Styled::flex_row_reverse)
                        .gap(px(6.0))
                        .text_color(rgba(t.text_primary))
                        .child(before)
                        .child(opentaskbar_ui::direction::glyph("\u{2192}"))
                        .child(after),
                )
        });
        div()
            .w_full()
            .px(px(16.0))
            .py(px(12.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(fonts::scaled_role_size(TypeRole::RowTitle)))
                    .text_color(rgba(t.text_primary))
                    .child(heading),
            )
            .children(list)
            .child(
                div()
                    .pt(px(6.0))
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(6.0))
                    .child(compact_card_button(
                        "btn-look-cancel",
                        t,
                        loc::t(loc::Key::Cancel),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.appearance_share.pending = None;
                            cx.notify();
                        }),
                    ))
                    .when(has_changes, |row| {
                        row.child(compact_card_button(
                            "btn-look-apply",
                            t,
                            loc::t(loc::Key::Apply),
                            ButtonVariant::Primary,
                            cx.listener(|this, _, win, cx| {
                                this.apply_imported_appearance(win, cx);
                            }),
                        ))
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_preference_has_its_own_label() {
        let rows = look_rows(&SharedAppearance::capture(&DockSettings::default()));
        let labels: HashSet<&str> = rows.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels.len(), rows.len());
        assert!(rows.iter().all(|(_, value)| !value.trim().is_empty()));
    }

    #[test]
    fn the_preview_lists_only_what_changes() {
        let before = SharedAppearance::capture(&DockSettings::default());
        assert_eq!(look_changes(&before, &before), []);

        let mut after = before.clone();
        after.smart_glass = true;
        after.dock_opacity = 0.35;
        after.icon_animations.launch.repeat = 3;
        let changes = look_changes(&before, &after);
        assert_eq!(changes.len(), 3, "{changes:?}");
        assert!(changes.iter().all(|(_, old, new)| old != new));
    }

    #[test]
    fn undo_restores_the_look_and_its_preset() {
        let mut settings = DockSettings {
            active_shell_preset: Some("preset".to_owned()),
            dock_opacity: 0.8,
            ..DockSettings::default()
        };
        let original = settings.clone();
        let mut look = SharedAppearance::capture(&settings);
        look.dock_opacity = 0.2;

        let undo = AppearanceUndo::apply(&mut settings, look);
        assert_eq!(settings.dock_opacity, 0.2);
        assert_eq!(settings.active_shell_preset, None);
        assert!(undo.is_available(&settings));
        undo.restore(&mut settings);
        assert_eq!(settings, original);
    }

    #[test]
    fn undo_is_withdrawn_after_a_later_edit() {
        let mut settings = DockSettings::default();
        let mut look = SharedAppearance::capture(&settings);
        look.glass_noise = 0.4;
        let undo = AppearanceUndo::apply(&mut settings, look);
        // Unrelated settings do not matter; another visual edit does.
        settings.app_volume_control = true;
        assert!(undo.is_available(&settings));
        settings.dock_opacity = 0.1;
        assert!(!undo.is_available(&settings));
    }
}
