// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::assigning_clones, clippy::redundant_closure_for_method_calls)]
use crate::*;
use plainui::components::{ButtonSize as PlainButtonSize, ButtonStyleOverride, IconButton};
use plainui::style::{Style, StyleColor};

use crate::pages::themes::ThemeCardSpec;

/// Background for one resolved preview brush. Linear gradients keep their
/// direction and alpha; GPUI only supports two stops, so a multi-stop gradient
/// is drawn from its first to its last stop (all stops stay available in
/// `PreviewSwatch::Gradient`). Radial gradients use the documented summary,
/// and a brush that is fully transparent (every stop at alpha 0) renders as a
/// hatch instead of an invisible fill.
fn swatch_background(swatch: &theme_packs::PreviewSwatch) -> gpui::Background {
    if swatch.is_transparent() {
        return gpui::pattern_slash(rgba(0x80_80_80_40), 1.0, 4.0);
    }
    if let theme_packs::PreviewSwatch::Gradient(gradient) = swatch
        && let (Some(first), Some(last)) = (gradient.stops.first(), gradient.stops.last())
        && let Some(angle) = swatch.linear_angle_deg()
    {
        return gpui::linear_gradient(
            angle,
            gpui::linear_color_stop(rgba(first.color.to_gpui()), first.position as f32),
            gpui::linear_color_stop(rgba(last.color.to_gpui()), last.position as f32),
        );
    }
    gpui::solid_background(rgba(swatch.summary_rgba().to_gpui()))
}

/// Theme-card tool button: PlainUI `IconButton` with its small control height
/// set to the card's 26 px, so the toolbar keeps its size.
pub(crate) fn theme_tool_button(
    t: &UiTheme,
    id: String,
    glyph: &'static str,
    glyph_color: u32,
    name: String,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let hsla = crate::plainui_theme::rgba_u32_to_hsla;
    // Every colour is overridden below, so the theme polarity is irrelevant.
    let mut theme = crate::plainui_theme::from_ui_theme(t, false);
    theme.tokens.control_sm = 26.0;
    let ring = if t.focus_visible {
        t.focus_indicator
    } else {
        0
    };
    IconButton::new(SharedString::from(id), icon_glyph(glyph, 12.0, glyph_color))
        .size(PlainButtonSize::Sm)
        .theme(theme)
        .label(name)
        .style_override(ButtonStyleOverride {
            background: Some(hsla(0)),
            border_color: Some(hsla(0)),
            hover_background: Some(hsla(t.surface_hover)),
            active_background: Some(hsla(t.surface_hover)),
            ..ButtonStyleOverride::default()
        })
        .style(Style::new().px(0.0).rounded(6.0))
        .focus_style(
            Style::new()
                .border_width(1.0)
                .border_color(StyleColor::from(hsla(ring))),
        )
        .on_click(on_click)
        .into_any_element()
}

impl SettingsView {
    pub(crate) fn snapshot_theme_for_undo(&mut self) {
        if self.theme_prev_snapshot.is_none() {
            self.theme_prev_snapshot = Some(self.settings.clone());
        }
    }

    pub(crate) fn render_theme_card(
        &self,
        t: &UiTheme,
        spec: &ThemeCardSpec,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ThemeCardSpec {
            id,
            title,
            is_built_in,
            swatches,
        } = spec;
        let active = match id {
            None => self.settings.theme_pack.trim().is_empty(),
            Some(pack_id) => self.settings.theme_pack.eq_ignore_ascii_case(pack_id),
        };
        let card_id = id.as_deref().unwrap_or("windows-default").to_owned();
        let active_border = if active { t.accent } else { t.border };

        let apply_id = id.clone();
        let apply_title = title.to_owned();
        let mini_dock = div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .px(px(9.0))
            .py(px(6.0))
            .rounded(px(9.0))
            .bg(swatch_background(&swatches.detail.surface))
            .border_1()
            .border_color(rgba(swatches.border.to_gpui()))
            .child(
                div()
                    .size(px(13.0))
                    .rounded(px(4.0))
                    .bg(swatch_background(&swatches.detail.accent)),
            )
            .child(
                div()
                    .size(px(13.0))
                    .rounded(px(4.0))
                    .bg(swatch_background(&swatches.detail.card)),
            )
            .child(
                div()
                    .size(px(13.0))
                    .rounded(px(4.0))
                    .bg(swatch_background(&swatches.detail.card)),
            )
            .child(
                div()
                    .w(px(30.0))
                    .h(px(13.0))
                    .rounded(px(5.0))
                    .bg(swatch_background(&swatches.detail.card))
                    .border_1()
                    .border_color(rgba(swatches.border.to_gpui())),
            );

        let apply = std::rc::Rc::new(cx.listener(move |this, _: &gpui::ClickEvent, win, cx| {
            this.open_dropdown = None;
            this.snapshot_theme_for_undo();
            this.settings.theme_pack = apply_id.clone().unwrap_or_default();
            if let Some(ref pid) = apply_id
                && !theme_packs::is_built_in(pid)
            {
                this.custom_theme_name = apply_title.clone();
                let len = this.custom_theme_name.encode_utf16().count();
                this.custom_theme_name_selection = len..len;
            } else {
                this.custom_theme_name.clear();
                this.custom_theme_name_selection = 0..0;
            }
            persist_theme_tokens(&mut this.settings, Map::new());
            this.apply_theme_change(Some(win), cx);
        }));
        let click = apply.clone();
        let stage = apply_focus_ring(
            div()
                .id(SharedString::from(format!("theme-apply-{card_id}")))
                .tab_index(0)
                .w_full()
                .h(px(76.0))
                .bg(rgba(t.surface_muted))
                .border_b_1()
                .border_color(rgba(t.border))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer(),
            t,
            FocusPolicy::FocusVisible,
        )
        .on_click(move |event, win, cx| click(event, win, cx))
        .child(mini_dock);
        // The preview stage applies the theme: a selectable item named after the
        // theme whose Invoke/Select applies it like a click.
        let stage_id: gpui::ElementId = SharedString::from(format!("theme-apply-{card_id}")).into();
        let mut stage_info = plainui::accessibility::AccessibilityInfo::for_role(
            plainui::accessibility::SemanticRole::ListItem,
        );
        stage_info.name = Some(title.to_owned().into());
        stage_info.selected = Some(active);
        let stage = crate::a11y::focus_tracked(stage_id, move |_, focus, _, _| {
            use plainui::semantic_actions::{ActionError, SemanticAction};
            plainui::accessibility::wrap_accessible_with_actions(
                stage.track_focus(&focus).into_any_element(),
                stage_info,
                Some(focus),
                std::rc::Rc::new(move |action, bounds, win, cx| match action {
                    SemanticAction::Select | SemanticAction::Invoke => {
                        apply(
                            &gpui::ClickEvent::Keyboard(gpui::KeyboardClickEvent {
                                button: gpui::KeyboardButton::Enter,
                                bounds,
                            }),
                            win,
                            cx,
                        );
                        Ok(())
                    }
                    _ => Err(ActionError::Unsupported),
                }),
            )
        });

        let mut tools = div().flex().items_center().gap(px(2.0)).flex_shrink_0();
        if let Some(pack_id) = id {
            let dup_id = pack_id.to_owned();
            let dup_title = title.to_owned();
            tools = tools.child(theme_tool_button(
                t,
                format!("theme-dup-{pack_id}"),
                "\u{E8C8}",
                t.text_secondary,
                loc::t("ThemePackDuplicate"),
                cx.listener(move |this, _, win, cx| {
                    this.open_dropdown = None;
                    // A duplicate is only a draft until it is saved: no folder
                    // is created and closing the studio keeps the old theme.
                    this.open_theme_studio_for_copy(&dup_id, &dup_title, win, cx);
                }),
            ));

            if !*is_built_in {
                let exp_id = pack_id.to_owned();
                let edit_id = pack_id.to_owned();
                let edit_title = title.to_owned();
                let del_id = pack_id.to_owned();
                let del_title = title.to_owned();

                tools = tools
                    .child(theme_tool_button(
                        t,
                        format!("theme-exp-{pack_id}"),
                        "\u{EDE1}",
                        t.text_secondary,
                        loc::t("ThemePackExport"),
                        cx.listener(move |this, _, _, cx| {
                            this.open_dropdown = None;
                            this.export_theme(&exp_id, cx);
                        }),
                    ))
                    .child(theme_tool_button(
                        t,
                        format!("theme-edit-{pack_id}"),
                        "\u{E70F}",
                        t.text_secondary,
                        loc::t("Edit"),
                        cx.listener(move |this, _, win, cx| {
                            this.open_dropdown = None;
                            this.settings.theme_pack = edit_id.clone();
                            this.custom_theme_name = edit_title.clone();
                            let len = this.custom_theme_name.encode_utf16().count();
                            this.custom_theme_name_selection = len..len;
                            this.apply_theme_change(Some(win), cx);
                            this.open_theme_studio(false, win, cx);
                        }),
                    ))
                    .child(theme_tool_button(
                        t,
                        format!("theme-del-{pack_id}"),
                        "\u{E74D}",
                        t.destructive,
                        loc::t("ThemePackDelete"),
                        cx.listener(move |this, _, _, cx| {
                            this.open_dropdown = None;
                            let title_text = loc::t("ThemePackDeleteConfirmTitle");
                            let message =
                                loc::t_fmt("ThemePackDeleteConfirmMessage", &[&del_title]);
                            let pid = del_id.clone();
                            run_modal_then(
                                cx,
                                move || prompt::confirm_replace(&title_text, &message),
                                move |this, confirmed, cx| {
                                    if confirmed {
                                        this.delete_theme(&pid, None, cx);
                                    }
                                },
                            );
                            cx.notify();
                        }),
                    ));
            }
        }

        div()
            .id(SharedString::from(format!("theme-card-{card_id}")))
            .flex_1()
            .min_w_0()
            .child(
                plainui::components::Card::new()
                    .padding_steps(0.0)
                    .background(crate::plainui_theme::rgba_u32_to_hsla(t.surface))
                    .style(
                        plainui::style::Style::new()
                            .rounded(12.0)
                            .border_width(1.0)
                            .border_color(
                                crate::plainui_theme::rgba_u32_to_hsla(active_border).into(),
                            )
                            .gap(0.0),
                    )
                    .child(stage)
                    .child(
                        div()
                            .w_full()
                            .min_h(px(42.0))
                            .px(px(12.0))
                            .py(px(7.0))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .text_size(px(fonts::scaled_size(12.5)))
                                    .font_weight(if active {
                                        gpui::FontWeight::SEMIBOLD
                                    } else {
                                        gpui::FontWeight::MEDIUM
                                    })
                                    .text_color(rgba(t.text_primary))
                                    .child(title.to_owned()),
                            )
                            .child(tools),
                    ),
            )
            .into_any_element()
    }
}
