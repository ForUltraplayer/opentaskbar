// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::assigning_clones, clippy::redundant_closure_for_method_calls)]
use crate::ui::settings::*;

use crate::ui::settings::pages::themes::ThemeCardSpec;

impl SettingsView {
    pub(crate) fn snapshot_theme_for_undo(&mut self) {
        if self.theme_prev_snapshot.is_none() {
            self.theme_prev_snapshot = Some(self.settings.clone());
        }
    }

    pub(crate) fn render_theme_card(
        &self,
        t: &UiTheme,
        spec: ThemeCardSpec,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ThemeCardSpec {
            id,
            title,
            is_built_in,
            swatches,
        } = spec;
        let active = match &id {
            None => self.settings.theme_pack.trim().is_empty(),
            Some(pack_id) => self.settings.theme_pack.eq_ignore_ascii_case(pack_id),
        };
        let card_id = id.as_deref().unwrap_or("windows-default").to_owned();
        let hover_bg = t.surface_hover;
        let active_border = if active { t.accent } else { t.border };

        let apply_id = id.clone();
        let apply_title = title.clone();
        let mini_dock = div()
            .flex()
            .items_center()
            .gap(px(5.0))
            .px(px(9.0))
            .py(px(6.0))
            .rounded(px(9.0))
            .bg(rgba(swatches.surface.to_gpui()))
            .border_1()
            .border_color(rgba(swatches.border.to_gpui()))
            .child(
                div()
                    .size(px(13.0))
                    .rounded(px(4.0))
                    .bg(rgba(swatches.accent.to_gpui())),
            )
            .child(
                div()
                    .size(px(13.0))
                    .rounded(px(4.0))
                    .bg(rgba(swatches.card.to_gpui())),
            )
            .child(
                div()
                    .size(px(13.0))
                    .rounded(px(4.0))
                    .bg(rgba(swatches.card.to_gpui())),
            )
            .child(
                div()
                    .w(px(30.0))
                    .h(px(13.0))
                    .rounded(px(5.0))
                    .bg(rgba(swatches.card.to_gpui()))
                    .border_1()
                    .border_color(rgba(swatches.border.to_gpui())),
            );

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
        .on_click(cx.listener(move |this, _, win, cx| {
            this.open_dropdown = None;
            this.snapshot_theme_for_undo();
            let pre_action = this.settings.clone();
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
            this.apply_theme_change_immediate(Some(win), &pre_action, cx);
        }))
        .child(mini_dock);

        let mut tools = div().flex().items_center().gap(px(2.0)).flex_shrink_0();
        if let Some(pack_id) = id {
            let dup_id = pack_id.clone();
            let dup_title = title.clone();
            tools = tools.child(
                apply_focus_ring(
                    div()
                        .id(SharedString::from(format!("theme-dup-{pack_id}")))
                        .tab_index(0)
                        .size(px(26.0))
                        .rounded(px(6.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgba(hover_bg))),
                    t,
                    FocusPolicy::FocusVisible,
                )
                .child(icon_glyph("\u{E8C8}", 12.0, t.text_secondary))
                .on_click(cx.listener(move |this, _, win, cx| {
                    this.open_dropdown = None;
                    let clone_name = loc::t_fmt("ThemeNewEditableName", &[&dup_title]);
                    match theme_packs::create_theme_named(&clone_name, None, Some(&dup_id)) {
                        Ok(cloned) => {
                            this.snapshot_theme_for_undo();
                            let pre_action = this.settings.clone();
                            this.settings.theme_pack = cloned.id.clone();
                            this.custom_theme_name = cloned.display_name().to_owned();
                            let len = this.custom_theme_name.encode_utf16().count();
                            this.custom_theme_name_selection = len..len;
                            this.theme_status = loc::t("ThemePackDuplicated");
                            this.apply_theme_change_immediate(Some(win), &pre_action, cx);
                            this.open_theme_studio(false, win, cx);
                        }
                        Err(err) => {
                            this.theme_status =
                                loc::t_fmt("ThemeCreationFailed", &[&localize_theme_error(&err)]);
                            cx.notify();
                        }
                    }
                })),
            );

            if !is_built_in {
                let exp_id = pack_id.clone();
                let edit_id = pack_id.clone();
                let edit_title = title.clone();
                let del_id = pack_id.clone();
                let del_title = title.clone();

                tools = tools
                    .child(
                        apply_focus_ring(
                            div()
                                .id(SharedString::from(format!("theme-exp-{pack_id}")))
                                .tab_index(0)
                                .size(px(26.0))
                                .rounded(px(6.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgba(hover_bg))),
                            t,
                            FocusPolicy::FocusVisible,
                        )
                        .child(icon_glyph("\u{EDE1}", 12.0, t.text_secondary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_dropdown = None;
                            this.export_theme(&exp_id, cx);
                        })),
                    )
                    .child(
                        apply_focus_ring(
                            div()
                                .id(SharedString::from(format!("theme-edit-{pack_id}")))
                                .tab_index(0)
                                .size(px(26.0))
                                .rounded(px(6.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgba(hover_bg))),
                            t,
                            FocusPolicy::FocusVisible,
                        )
                        .child(icon_glyph("\u{E70F}", 12.0, t.text_secondary))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.open_dropdown = None;
                            let pre_action = this.settings.clone();
                            this.settings.theme_pack = edit_id.clone();
                            this.custom_theme_name = edit_title.clone();
                            let len = this.custom_theme_name.encode_utf16().count();
                            this.custom_theme_name_selection = len..len;
                            this.apply_theme_change_immediate(Some(win), &pre_action, cx);
                            this.open_theme_studio(false, win, cx);
                        })),
                    )
                    .child(
                        apply_focus_ring(
                            div()
                                .id(SharedString::from(format!("theme-del-{pack_id}")))
                                .tab_index(0)
                                .size(px(26.0))
                                .rounded(px(6.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgba(hover_bg))),
                            t,
                            FocusPolicy::FocusVisible,
                        )
                        .child(icon_glyph("\u{E74D}", 12.0, t.destructive))
                        .on_click(cx.listener(move |this, _, _, cx| {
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
                        })),
                    );
            }
        }

        div()
            .id(SharedString::from(format!("theme-card-{card_id}")))
            .w(px(width))
            .flex_shrink_0()
            .rounded(px(12.0))
            .bg(rgba(t.surface))
            .border_1()
            .border_color(rgba(active_border))
            .overflow_hidden()
            .flex()
            .flex_col()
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
                            .child(title),
                    )
                    .child(tools),
            )
            .into_any_element()
    }
}
