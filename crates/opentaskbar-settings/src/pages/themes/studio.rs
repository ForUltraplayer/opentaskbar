// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::assigning_clones, clippy::map_unwrap_or)]
use crate::*;

use crate::pages::themes::resolved_theme_token_rgba;
use opentaskbar_design::tokens::ModalScrim;
use opentaskbar_design::tokens::TypeRole;
use plainui::components::{
    ButtonSize as PlainButtonSize, ButtonStyleOverride, ButtonVariant as PlainButtonVariant,
    IconButton,
};
use plainui::style::Style;

/// Focuses the control saved when a modal layer opened and clears the slot, so
/// a later layer captures its own opener.
pub(crate) fn restore_overlay_focus(
    slot: &mut Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(prev) = slot.take() {
        prev.focus(window, cx);
    }
}

/// Key of the Theme Studio session record stored inside the session baseline
/// (`theme_prev_snapshot.extra`), never inside the live settings.
const THEME_STUDIO_SESSION: &str = "ThemeStudioSession";
const THEME_STUDIO_COPY_SOURCE: &str = "copy_source";
const THEME_STUDIO_NAME: &str = "custom_theme_name";
const THEME_STUDIO_CREATE_NEW: &str = "create_new";

impl SettingsView {
    /// Records the draft the studio opened on. Closing the studio restores it;
    /// saving commits it. The snapshot also carries the studio session record
    /// (copy source, name and create-new intent) so no extra view state is needed.
    pub(crate) fn begin_theme_studio_session(
        &mut self,
        copy_source: Option<&str>,
        create_new: bool,
    ) {
        if self.theme_studio_session().is_some() {
            // An already open studio keeps its original baseline.
            return;
        }
        // A record can only linger here if a snapshot was restored outside the
        // studio; drop it so it can never be written to settings.json.
        self.settings.extra.remove(THEME_STUDIO_SESSION);
        let mut snapshot = self.settings.clone();
        let mut session = Map::new();
        if let Some(source) = copy_source {
            session.insert(
                THEME_STUDIO_COPY_SOURCE.to_owned(),
                Value::String(source.to_owned()),
            );
        }
        session.insert(
            THEME_STUDIO_NAME.to_owned(),
            Value::String(self.custom_theme_name.clone()),
        );
        session.insert(THEME_STUDIO_CREATE_NEW.to_owned(), Value::Bool(create_new));
        snapshot
            .extra
            .insert(THEME_STUDIO_SESSION.to_owned(), Value::Object(session));
        self.theme_prev_snapshot = Some(snapshot);
    }

    fn theme_studio_session(&self) -> Option<&Map<String, Value>> {
        self.theme_prev_snapshot
            .as_ref()?
            .extra
            .get(THEME_STUDIO_SESSION)?
            .as_object()
    }

    fn theme_studio_copy_source(&self) -> Option<&str> {
        self.theme_studio_session()?
            .get(THEME_STUDIO_COPY_SOURCE)?
            .as_str()
    }

    /// True when the studio was opened from "New theme". A create-new session
    /// must never update the custom theme that happens to be active behind it.
    fn theme_studio_create_new(&self) -> bool {
        self.theme_studio_session()
            .and_then(|session| session.get(THEME_STUDIO_CREATE_NEW))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// Ends the studio session. With `restore`, the draft values the studio
    /// changed (theme pack and manual token overrides) are put back and the live
    /// theme is re-resolved; without it the session is just committed/discarded.
    pub(crate) fn end_theme_studio_session(&mut self, restore: bool) -> bool {
        let Some(snapshot) = self.theme_prev_snapshot.take() else {
            return false;
        };
        let Some(session) = snapshot.extra.get(THEME_STUDIO_SESSION) else {
            // Not a studio session: leave it untouched.
            self.theme_prev_snapshot = Some(snapshot);
            return false;
        };
        if !restore {
            return true;
        }
        let name = session
            .get(THEME_STUDIO_NAME)
            .and_then(Value::as_str)
            .map(str::to_owned);
        self.settings.theme_pack = snapshot.theme_pack.clone();
        match snapshot.extra.get("ThemeTokens") {
            Some(tokens) => {
                self.settings
                    .extra
                    .insert("ThemeTokens".to_owned(), tokens.clone());
            }
            None => {
                self.settings.extra.remove("ThemeTokens");
            }
        }
        if let Some(name) = name {
            let len = name.encode_utf16().count();
            self.custom_theme_name = name;
            self.custom_theme_name_selection = len..len;
        }
        sync_from_settings(&self.settings);
        true
    }

    fn show_theme_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_studio_open = true;
        self.theme_studio_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
        self.custom_theme_name_focus.focus(window, cx);
        cx.notify();
    }

    /// Opens the studio from a path without a window (search navigation); the
    /// next render reconciles focus. Still starts the session so closing the
    /// studio rolls its edits back.
    pub(crate) fn open_theme_studio_without_focus(&mut self) {
        self.begin_theme_studio_session(None, false);
        self.theme_studio_open = true;
        self.theme_studio_scroll
            .set_offset(gpui::point(px(0.0), px(0.0)));
    }

    pub(crate) fn open_theme_studio(
        &mut self,
        create_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_dropdown = None;
        self.begin_theme_studio_session(None, create_new);
        if create_new {
            self.custom_theme_name = loc::t(loc::Key::ThemePackNewDefault).to_owned();
            let len = self.custom_theme_name.encode_utf16().count();
            self.custom_theme_name_selection = len..len;
        }
        self.show_theme_studio(window, cx);
    }

    /// Opens Theme Studio on a copy that only exists as a draft: the source pack
    /// is previewed, nothing is written to disk, and closing the studio restores
    /// the previously active theme. The copy is created when the user saves.
    pub(crate) fn open_theme_studio_for_copy(
        &mut self,
        source_id: &str,
        source_title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_dropdown = None;
        self.begin_theme_studio_session(Some(source_id), false);
        self.settings.theme_pack = source_id.to_owned();
        self.custom_theme_name = loc::t(loc::Key::ThemeNewEditableName.arg(source_title));
        let len = self.custom_theme_name.encode_utf16().count();
        self.custom_theme_name_selection = len..len;
        self.apply_theme_change(Some(window), cx);
        self.show_theme_studio(window, cx);
    }

    /// Closes the theme studio and returns focus to the control that held it
    /// before the studio opened. Unsaved studio edits are rolled back.
    pub(crate) fn close_theme_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restored = self.end_theme_studio_session(true);
        self.theme_studio_open = false;
        if restored {
            self.sync_settings_glass(window);
        }
        restore_overlay_focus(&mut self.overlay_return_focus, window, cx);
        cx.notify();
    }

    pub(crate) fn save_studio_custom_theme(
        &mut self,
        update_existing: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.isolated_preview {
            loc::t(loc::Key::WidgetPreviewSampleData).clone_into(&mut self.theme_status);
            cx.notify();
            return;
        }
        let active_id = self.settings.theme_pack.trim().to_owned();
        let copy_source = self.theme_studio_copy_source().map(str::to_owned);
        // A duplicated theme is still a draft: "Update custom" must never
        // overwrite the source it was copied from.
        let target_id = if copy_source.is_none()
            && update_existing
            && !active_id.is_empty()
            && !theme_packs::is_built_in(&active_id)
        {
            Some(active_id.clone())
        } else {
            None
        };
        let source_id = copy_source.as_deref().unwrap_or(&active_id);
        let source_pack = if source_id.is_empty() {
            None
        } else {
            theme_packs::ThemePack::load(&Self::themes_root().join(source_id)).ok()
        };
        let raw_name = self.custom_theme_name.trim().to_owned();
        let display_name = if !raw_name.is_empty() {
            raw_name
        } else if let Some(pack) = source_pack.as_ref() {
            pack.display_name().to_owned()
        } else {
            loc::t(loc::Key::ThemePackNewDefault).to_owned()
        };

        let mut widgets: WidgetPackManifest = source_pack
            .as_ref()
            .and_then(|pack| pack.widgets.clone())
            .unwrap_or_default();
        widgets.name = Some(format!(
            "{} {}",
            display_name,
            loc::t(loc::Key::ThemeWidgetPackSuffix)
        ));

        // Deliberate save scope: the studio previews one variant (the title
        // shows which one), so the edited tokens are folded into that variant
        // only. The other variant and the shared `tokens` layer keep the source
        // pack's own values - light colors are never copied into dark. Global
        // overrides are cleared afterwards because they have just been saved.
        let is_dark = self.is_dark();
        let theme_layer = if is_dark {
            &mut widgets.dark
        } else {
            &mut widgets.light
        };
        if let Some(overrides) = self
            .settings
            .extra
            .get("ThemeTokens")
            .and_then(Value::as_object)
        {
            for (k, v) in overrides {
                theme_layer.insert(k.clone(), v.clone());
            }
        }

        let metadata = |field: fn(&theme_packs::ThemeManifest) -> &str| {
            source_pack
                .as_ref()
                .map(|pack| field(&pack.manifest).trim().to_owned())
                .filter(|text| !text.is_empty())
        };
        let manifest = ThemePackManifest {
            name: Some(display_name.clone()),
            author: metadata(|m| &m.author),
            description: metadata(|m| &m.description),
        };
        if self.isolated_preview {
            loc::t(loc::Key::WidgetPreviewSampleData).clone_into(&mut self.theme_status);
            cx.notify();
            return;
        }
        match theme_packs::save_custom_theme_from(
            &Self::themes_root(),
            source_pack.as_ref().map(|pack| pack.id.as_str()),
            target_id.as_deref(),
            &manifest,
            &widgets,
        ) {
            Ok(saved) => {
                self.theme_packs_cache = None;
                self.settings.theme_pack = saved.id.clone();
                self.custom_theme_name = saved.display_name().to_owned();
                let len = self.custom_theme_name.encode_utf16().count();
                self.custom_theme_name_selection = len..len;
                self.end_theme_studio_session(false);
                persist_theme_tokens(&mut self.settings, Map::new());
                self.theme_status = loc::t(loc::Key::ThemeSavedMessage).to_owned();
                self.theme_studio_open = false;
                self.apply_theme_change(Some(window), cx);
            }
            Err(err) => {
                self.theme_status =
                    loc::t(loc::Key::ThemeSaveFailed.arg(&localize_theme_error(&err)));
                cx.notify();
            }
        }
    }

    pub(crate) fn render_theme_studio_overlay(
        &self,
        t: &UiTheme,
        is_dark: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.theme_studio_open {
            return None;
        }
        let pal = opentaskbar_design::active_palette(is_dark);
        let surf_col = resolved_theme_token_rgba("DockMaterial", pal.dock_pill);
        let card_col = resolved_theme_token_rgba("WidgetCard", pal.elevated);
        let accent_col = resolved_theme_token_rgba("AccentBrush", pal.accent);
        let text_col = resolved_theme_token_rgba("TextPrimary", pal.text_primary);
        let border_col = resolved_theme_token_rgba("DockBorderMaterial", pal.border_rgb);

        let preview_strip = div()
            .w_full()
            .h(px(82.0))
            .bg(rgba(t.surface_muted))
            .border_b_1()
            .border_color(rgba(t.border))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(crate::components::CARD_RADIUS))
                    .bg(rgba(surf_col.to_gpui()))
                    .border_1()
                    .border_color(rgba(border_col.to_gpui()))
                    .child(
                        div()
                            .size(px(20.0))
                            .rounded(px(6.0))
                            .bg(rgba(accent_col.to_gpui())),
                    )
                    .child(
                        div()
                            .size(px(20.0))
                            .rounded(px(6.0))
                            .bg(rgba(card_col.to_gpui())),
                    )
                    .child(
                        div()
                            .px(px(9.0))
                            .py(px(3.0))
                            .rounded(px(6.0))
                            .bg(rgba(card_col.to_gpui()))
                            .border_1()
                            .border_color(rgba(border_col.to_gpui()))
                            .text_size(px(fonts::scaled_role_size(TypeRole::StatusText)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgba(text_col.to_gpui()))
                            .child(loc::t(loc::Key::SurfaceDock)),
                    ),
            );

        // Name input
        let name_focused = self.custom_theme_name_focus.is_focused(window);
        let name_display = if self.custom_theme_name.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .when(name_focused, |line| {
                    line.child(opentaskbar_ui::text_input::blinking_caret(
                        "studio-theme-name-caret",
                        t.text_primary,
                        name_focused,
                    ))
                })
                .child(
                    div()
                        .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t(loc::Key::ThemePackNewDefault)),
                )
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(opentaskbar_ui::text_input::selected_text_line(
                    "studio-theme-name-caret",
                    &self.custom_theme_name,
                    self.custom_theme_name_selection.clone(),
                    name_focused,
                    fonts::scaled_role_size(TypeRole::Caption),
                    t.text_primary,
                    t.accent_soft,
                ))
        };
        let name_input_inner = apply_focus_ring(
            div()
                .id("studio-theme-name-input")
                .track_focus(&self.custom_theme_name_focus)
                .tab_index(0)
                .flex_1()
                .min_w(px(180.0))
                .h(px(INPUT_HEIGHT))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(rgba(t.surface_muted))
                .border_1()
                .border_color(rgba(if name_focused {
                    t.focus_indicator
                } else {
                    t.border
                }))
                .flex()
                .items_center()
                .cursor_text(),
            t,
            FocusPolicy::Always,
        )
        .on_click(cx.listener(|this, _, win, cx| {
            this.custom_theme_name_focus.focus(win, cx);
            cx.notify();
        }))
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, win, cx| {
            if !this.custom_theme_name_focus.is_focused(win) {
                return;
            }
            if this.handle_text_field_key_down(ActiveTextField::CustomThemeName, event, cx) {
                cx.stop_propagation();
            }
        }))
        .child(name_display);
        let name_input = self.accessible_text_field(
            TextInput::new(
                name_input_inner,
                self.custom_theme_name_focus.clone(),
                cx.entity(),
            ),
            ActiveTextField::CustomThemeName,
            loc::t(loc::Key::ThemeNameField),
            self.custom_theme_name_focus.clone(),
            cx,
        );

        // 8 core color tokens (2-column grid); clicking opens the full Solid/Gradient Brush Picker.
        let quick_tokens: [(&str, &str); 8] = [
            ("DockMaterial", "ThemeFieldDockMaterial"),
            ("WidgetCard", "ThemeFieldWidgetCard"),
            ("AccentBrush", "ThemeFieldAccentBrush"),
            ("TextPrimary", "ThemeFieldTextPrimary"),
            ("DockBorderMaterial", "ThemeFieldDockBorderMaterial"),
            ("MenuMaterial", "ThemeFieldMenuMaterial"),
            ("TextSecondary", "ThemeFieldTextSecondary"),
            ("SettingsBackground", "ThemeFieldSettingsBackground"),
        ];
        let mut token_grid = div().w_full().flex().flex_col().gap(px(spacing::LG));
        for pair in quick_tokens.chunks(2) {
            let mut row = div().w_full().flex().items_stretch().gap(px(spacing::LG));
            for &(token_key, label_key) in pair {
                let resolved = resolved_theme_token_rgba(token_key, pal.accent);
                row = row.child(div().flex_1().min_w_0().child(color_field(
                    SharedString::from(format!("studio-pick-{token_key}")),
                    t,
                    true,
                    Some(resolved.to_gpui()),
                    loc::t(label_key),
                    Some(SharedString::from(resolved.hex())),
                    true,
                    cx.listener(move |this, _, _, cx| {
                        this.open_token_brush_picker(token_key, cx);
                    }),
                    None::<fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>,
                )));
            }
            token_grid = token_grid.child(row);
        }

        let has_token_overrides = self
            .settings
            .extra
            .get("ThemeTokens")
            .and_then(Value::as_object)
            .is_some_and(|tokens| !tokens.is_empty());

        let is_active_custom = !self.settings.theme_pack.trim().is_empty()
            && !theme_packs::is_built_in(&self.settings.theme_pack)
            && self.theme_studio_copy_source().is_none();
        // "New theme" opens the studio over whatever pack is active. Even when
        // that pack is a custom one, the primary action must create a copy
        // instead of silently overwriting it.
        let update_existing = is_active_custom && !self.theme_studio_create_new();

        let body = div()
            .id("theme-studio-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.theme_studio_scroll)
            .px(px(18.0))
            .py(px(14.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(name_input),
            )
            .child(self.highlight_target(
                "ThemeBrushPicker",
                t,
                div().child(self.highlight_target("ThemeTokens", t, token_grid)),
            ));

        let footer = div()
            .w_full()
            .px(px(18.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(rgba(t.border))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .when(has_token_overrides, |bar| {
                bar.child(button(
                    "btn-theme-reset-overrides",
                    t,
                    loc::t(loc::Key::ThemeEditorReset),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, win, cx| {
                        persist_theme_tokens(&mut this.settings, Map::new());
                        this.token_apply_status = loc::t(loc::Key::TokenApplyHint).to_owned();
                        this.apply_theme_change(Some(win), cx);
                    }),
                ))
            })
            .child(div().flex_1())
            .child(if update_existing {
                button(
                    "btn-theme-update-custom",
                    t,
                    loc::t(loc::Key::ThemeUpdateCustom),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, win, cx| this.save_studio_custom_theme(true, win, cx)),
                )
                .into_any_element()
            } else {
                button(
                    "btn-theme-save-new",
                    t,
                    loc::t(loc::Key::ThemeSaveAsNew),
                    ButtonVariant::Primary,
                    cx.listener(|this, _, win, cx| this.save_studio_custom_theme(false, win, cx)),
                )
                .into_any_element()
            });

        let dialog = self.highlight_target(
            "ThemeStudio",
            t,
            div()
                .track_focus(&self.theme_studio_focus)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // Escape is a close: roll the session back before the root
                // handler can hide the studio without restoring it, keeping
                // the same top-most-layer priority as the root handler.
                .on_action(cx.listener(|this, _: &CloseWidgetPanel, window, cx| {
                    if this.open_dropdown.take().is_some() {
                        cx.notify();
                        cx.stop_propagation();
                        return;
                    }
                    if this.brush_picker_open {
                        this.close_brush_picker(window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    this.close_theme_studio(window, cx);
                    cx.stop_propagation();
                }))
                .w(px(560.0))
                .max_w(px(580.0))
                .max_h(px(620.0))
                .rounded(px(crate::components::DIALOG_RADIUS))
                .bg(rgba(t.surface | 0xff))
                .border_1()
                .border_color(rgba(t.border))
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .w_full()
                        .px(px(18.0))
                        .py(px(13.0))
                        .border_b_1()
                        .border_color(rgba(t.border))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(fonts::scaled_role_size(TypeRole::Subheading)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgba(t.text_primary))
                                .child(format!(
                                    "{} \u{00B7} {}",
                                    loc::t(loc::Key::ThemeStudioTitle),
                                    loc::t(if is_dark { "Dark" } else { "Light" })
                                )),
                        )
                        .child(
                            IconButton::new(
                                "theme-studio-close",
                                icon_glyph("\u{E711}", 12.0, t.text_secondary),
                            )
                            .variant(PlainButtonVariant::Ghost)
                            .size(PlainButtonSize::Sm)
                            .style_override(ButtonStyleOverride {
                                hover_background: Some(crate::plainui_theme::rgba_u32_to_hsla(
                                    t.surface_hover,
                                )),
                                ..ButtonStyleOverride::default()
                            })
                            .style(Style::new().rounded(6.0))
                            .accessible_label(loc::t(loc::Key::Close))
                            .on_click(cx.listener(
                                |this, _, win, cx| {
                                    this.close_theme_studio(win, cx);
                                },
                            )),
                        ),
                )
                .child(preview_strip)
                .child(body)
                .child(footer),
        );

        // The studio keeps its own modal shell instead of PlainUI's `Dialog`.
        // PlainUI 33bd15b paints dialog content as a deferred layer (priority 6),
        // so the brush picker that opens on top of the studio from a root-level
        // overlay would sit underneath it; its window-level Escape/outside-click
        // capture also runs before the dropdown and brush-picker layers get a
        // chance to close first, and its fixed surface padding would inset the
        // studio's edge-to-edge header and footer rules.
        Some(
            div()
                .id("theme-studio-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(crate::components::modal_scrim(
                    t,
                    ModalScrim::Studio.alpha(),
                )))
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, win, cx| this.close_theme_studio(win, cx)),
                )
                .child(dialog)
                .into_any_element(),
        )
    }
}
