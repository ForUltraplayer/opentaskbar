//! Icon appearance section on the Themes page: global look picker cards,
//! per-app look overrides, and high-contrast notice.

use std::rc::Rc;

use opentaskbar_core::settings::IconStyle;
use opentaskbar_design::tokens::TypeRole;
use opentaskbar_platform::icon_style::IconLook;

use crate::components::setting_section;
use crate::icon_previews::{CARD_PREVIEW_MAX_APPS, IconPreviews, effective_app_style};
use crate::*;

const CARD_ICON_PX: f32 = 28.0;
const ROW_ICON_PX: f32 = 24.0;

fn dock_tone_bg(is_dark: bool) -> u32 {
    let surface = opentaskbar_design::active_palette(is_dark).surface;
    opentaskbar_design::gpui_rgba(surface, 0xff)
}

fn neutral_placeholder(size_px: f32, t: &UiTheme) -> AnyElement {
    div()
        .size(px(size_px))
        .flex_shrink_0()
        .rounded(px(6.0))
        .bg(rgba(t.surface_hover))
        .into_any_element()
}

fn card_preview_strip(
    previews: &IconPreviews,
    look: IconLook,
    is_dark: bool,
    t: &UiTheme,
) -> AnyElement {
    let sources = previews.card_sources();
    let icons: Vec<AnyElement> = if sources.is_empty() {
        (0..CARD_PREVIEW_MAX_APPS)
            .map(|_| neutral_placeholder(CARD_ICON_PX, t))
            .collect()
    } else {
        sources
            .iter()
            .take(CARD_PREVIEW_MAX_APPS)
            .map(|source| match previews.image_for(source, look) {
                Some(image) => img(image)
                    .size(px(CARD_ICON_PX))
                    .flex_shrink_0()
                    .into_any_element(),
                None => neutral_placeholder(CARD_ICON_PX, t),
            })
            .collect()
    };

    div()
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(7.0))
        .bg(rgba(dock_tone_bg(is_dark)))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .children(icons)
        .into_any_element()
}

impl SettingsView {
    /// Renders the `SectionIconAppearance` section on the Themes page.
    pub(crate) fn render_icon_appearance(
        &self,
        t: &UiTheme,
        is_dark: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (high_contrast, apps_loaded, app_rows, card_options) = {
            let mut slot = self.icon_previews.borrow_mut();
            let previews = slot.get_or_insert_with(IconPreviews::new);
            previews.sync(&self.settings, is_dark, cx);

            let options: Vec<AppearanceOption> = IconStyle::ALL
                .into_iter()
                .map(|style| {
                    let look = IconLook::new(style, is_dark);
                    AppearanceOption {
                        key: style.label_key(),
                        title: loc::t(style.label_key()).to_owned(),
                        description: loc::t(style.desc_key()).to_owned(),
                        preview: card_preview_strip(previews, look, is_dark, t),
                    }
                })
                .collect();

            let rows: Vec<(String, String, Option<std::sync::Arc<gpui::RenderImage>>)> = previews
                .apps()
                .iter()
                .map(|app| {
                    let effective = effective_app_style(&self.settings, &app.spec);
                    let image = previews.app_image(&app.spec, IconLook::new(effective, is_dark));
                    (app.spec.clone(), app.name.clone(), image)
                })
                .collect();

            (
                previews.high_contrast(),
                previews.apps_loaded(),
                rows,
                options,
            )
        };

        let active_style = self.settings.icon_style.resolved();
        let active_index = IconStyle::ALL
            .iter()
            .position(|&style| style == active_style)
            .unwrap_or(0);
        let on_select = Rc::new(cx.listener(|this, index: &usize, _, cx| {
            let Some(&next) = IconStyle::ALL.get(*index) else {
                return;
            };
            if this.settings.icon_style != next {
                this.settings.icon_style = next;
                this.auto_save(cx);
            }
        }));
        let style_picker = self.render_appearance_options(
            loc::t("IconStyleLabel").to_owned(),
            card_options,
            active_index,
            false,
            on_select,
            t,
            cx,
        );

        let app_list_control = self.render_app_icon_styles_control(t, apps_loaded, app_rows, cx);

        let mut rows = Vec::with_capacity(3);
        if high_contrast {
            rows.push(
                div()
                    .w_full()
                    .px(px(16.0))
                    .py(px(10.0))
                    .child(status_banner(
                        t,
                        StatusBannerKind::Info,
                        loc::t("IconStyleHighContrastNote"),
                        None,
                    ))
                    .into_any_element(),
            );
        }
        rows.push(self.setting_row(
            Some("IconStyle"),
            t,
            None,
            loc::t("IconStyleLabel"),
            None,
            style_picker,
            SettingRowLayout::Stack,
        ));
        rows.push(self.setting_row(
            Some("AppIconStyles"),
            t,
            None,
            loc::t("AppIconStylesLabel"),
            None,
            app_list_control,
            SettingRowLayout::Stack,
        ));

        setting_section(loc::t("SectionIconAppearance"), rows)
    }

    fn render_app_icon_styles_control(
        &self,
        t: &UiTheme,
        apps_loaded: bool,
        app_rows: Vec<(String, String, Option<std::sync::Arc<gpui::RenderImage>>)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rtl = loc::direction().is_rtl();
        let has_overrides = !self.settings.app_icon_styles.is_empty();
        let mut container = div().w_full().min_w_0().flex().flex_col().gap(px(8.0));

        if has_overrides {
            container = container.child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .when(rtl, gpui::Styled::justify_start)
                    .child(compact_card_button(
                        "btn-app-icon-styles-reset-all",
                        t,
                        loc::t("AppIconStylesResetAll"),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            if !this.settings.app_icon_styles.is_empty() {
                                this.settings.app_icon_styles.clear();
                                this.auto_save(cx);
                            }
                        }),
                    )),
            );
        }

        if app_rows.is_empty() {
            if apps_loaded {
                container = container.child(
                    div()
                        .w_full()
                        .py(px(8.0))
                        .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t("AppIconStylesEmpty")),
                );
            } else {
                container = container.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .py(px(4.0))
                        .child(neutral_placeholder(ROW_ICON_PX, t))
                        .child(
                            div()
                                .w(px(120.0))
                                .h(px(12.0))
                                .rounded(px(4.0))
                                .bg(rgba(t.surface_hover)),
                        ),
                );
            }
            return container.into_any_element();
        }

        let mut list = div().w_full().min_w_0().flex().flex_col().gap(px(6.0));
        for (index, (spec, name, image)) in app_rows.into_iter().enumerate() {
            let current = self.settings.app_icon_style(&spec).map(IconStyle::resolved);
            let mut options: Vec<(String, Option<IconStyle>)> =
                Vec::with_capacity(IconStyle::ALL.len() + 1);
            options.push((loc::t("AppIconStyleUseGlobal").to_owned(), None));
            for style in IconStyle::ALL {
                options.push((loc::t(style.label_key()).to_owned(), Some(style)));
            }

            let dropdown = self.enum_dropdown(
                format!("app-icon-style-{index}"),
                t,
                options,
                current,
                move |this, choice, cx| {
                    let changed = match choice {
                        None => this.settings.reset_app_icon_style(&spec),
                        Some(style) => this.settings.set_app_icon_style(&spec, style),
                    };
                    if changed {
                        this.auto_save(cx);
                    }
                },
                cx,
            );

            let icon_el = match image {
                Some(image) => img(image)
                    .size(px(ROW_ICON_PX))
                    .flex_shrink_0()
                    .into_any_element(),
                None => neutral_placeholder(ROW_ICON_PX, t),
            };

            list = list.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .when(rtl, gpui::Styled::flex_row_reverse)
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .when(rtl, gpui::Styled::flex_row_reverse)
                            .items_center()
                            .gap(px(10.0))
                            .child(icon_el)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
                                    .text_color(rgba(t.text_primary))
                                    .child(name),
                            ),
                    )
                    .child(div().flex_shrink_0().child(dropdown)),
            );
        }

        container.child(list).into_any_element()
    }
}
