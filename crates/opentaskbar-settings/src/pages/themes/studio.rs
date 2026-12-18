// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::assigning_clones, clippy::map_unwrap_or)]
use crate::*;

use crate::pages::themes::resolved_theme_token_rgba;
use plainui::components::{
    ButtonSize as PlainButtonSize, ButtonStyleOverride, ButtonVariant as PlainButtonVariant,
    IconButton,
};
use plainui::style::Style;

fn relative_luminance(c: TokenRgba) -> f64 {
    let channel = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

pub(crate) fn contrast_ratio(a: TokenRgba, b: TokenRgba) -> f64 {
    let l1 = relative_luminance(a);
    let l2 = relative_luminance(b);
    (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
}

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
/// Undo snapshot that the studio baseline replaced when it opened.
const THEME_STUDIO_PRIOR: &str = "prior_snapshot";

impl SettingsView {
    /// Records the draft the studio opened on. Closing the studio restores it;
    /// saving commits it. The snapshot also carries the studio session record
    /// (copy source, name and the undo snapshot it displaced) so no extra view
    /// state is needed.
    pub(crate) fn begin_theme_studio_session(&mut self, copy_source: Option<&str>) {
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
        // `theme_prev_snapshot` is also the one-level theme undo slot. Keep
        // its previous value in the session so ending the studio restores it.
        if let Some(mut prior) = self.theme_prev_snapshot.take() {
            prior.extra.remove(THEME_STUDIO_SESSION);
            if let Ok(value) = serde_json::to_value(&prior) {
                session.insert(THEME_STUDIO_PRIOR.to_owned(), value);
            }
        }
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

    /// Ends the studio session. With `restore`, the draft values the studio
    /// changed (theme pack and manual token overrides) are put back and the live
    /// theme is re-resolved; without it the session is just committed/discarded.
    pub(crate) fn end_theme_studio_session(&mut self, restore: bool) -> bool {
        let Some(snapshot) = self.theme_prev_snapshot.take() else {
            return false;
        };
        let Some(session) = snapshot.extra.get(THEME_STUDIO_SESSION) else {
            // Not a studio session (theme undo snapshot): leave it untouched.
            self.theme_prev_snapshot = Some(snapshot);
            return false;
        };
        // Put back the undo snapshot the studio displaced when it opened.
        self.theme_prev_snapshot = session
            .get(THEME_STUDIO_PRIOR)
            .and_then(|value| serde_json::from_value::<DockSettings>(value.clone()).ok());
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
        self.begin_theme_studio_session(None);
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
        self.begin_theme_studio_session(None);
        if create_new {
            self.custom_theme_name = loc::t("ThemePackNewDefault");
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
        self.begin_theme_studio_session(Some(source_id));
        self.settings.theme_pack = source_id.to_owned();
        self.custom_theme_name = loc::t_fmt("ThemeNewEditableName", &[source_title]);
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
            loc::t("ThemePackNewDefault")
        };

        let mut widgets: WidgetPackManifest = source_pack
            .as_ref()
            .and_then(|pack| pack.widgets.clone())
            .unwrap_or_default();
        widgets.name = Some(format!(
            "{} {}",
            display_name,
            loc::t("ThemeWidgetPackSuffix")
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
                self.theme_status = loc::t("ThemeSavedMessage");
                self.theme_studio_open = false;
                self.apply_theme_change(Some(window), cx);
            }
            Err(err) => {
                self.theme_status = loc::t_fmt("ThemeSaveFailed", &[&localize_theme_error(&err)]);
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
        let ratio = contrast_ratio(surf_col, text_col);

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
                    .rounded(px(12.0))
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
                            .text_size(px(fonts::scaled_size(11.5)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgba(text_col.to_gpui()))
                            .child(loc::t("SurfaceDock")),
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
                        .text_size(px(fonts::scaled_size(12.5)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t("ThemePackNewDefault")),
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
                    fonts::scaled_size(12.5),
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
            loc::t("ThemeNameField"),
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
        let mut token_grid = div().w_full().flex().flex_col().gap(px(8.0));
        for pair in quick_tokens.chunks(2) {
            let mut row = div().w_full().flex().gap(px(8.0));
            for &(token_key, label_key) in pair {
                let resolved = resolved_theme_token_rgba(token_key, pal.accent);
                row = row.child(div().flex_1().min_w_0().child(color_field(
                    SharedString::from(format!("studio-pick-{token_key}")),
                    t,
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

        // Collapsible advanced token inspector
        let tokens_map: Map<String, Value> = self
            .settings
            .extra
            .get("ThemeTokens")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let force_open = matches!(
            self.highlight_row.as_deref(),
            Some("ThemeTokens" | "ThemeBrushPicker")
        );
        let show_advanced = self.advanced_tokens_open || force_open;

        let mut adv_rows: Vec<AnyElement> = Vec::new();
        if show_advanced {
            let cat_opts: Vec<DropdownOption> = THEME_TOKEN_CATEGORIES
                .iter()
                .enumerate()
                .map(|(i, name)| {
                    let entity = cx.entity().downgrade();
                    DropdownOption {
                        label: SharedString::from(loc::t(name)),
                        flag_path: None,
                        glyph: None,
                        selected: self.theme_category == i,
                        on_select: std::rc::Rc::new(move |_win, app| {
                            let _ = entity.update(app, |this, cx| {
                                this.open_dropdown = None;
                                this.theme_category = i;
                                let keys = editor_tokens_for_category(i);
                                if let Some(first) = keys.first() {
                                    this.token_name = (*first).to_owned();
                                }
                                cx.notify();
                            });
                        }),
                    }
                })
                .collect();
            let category_keys = editor_tokens_for_category(self.theme_category);
            let selected_token = if category_keys
                .iter()
                .any(|k| k.eq_ignore_ascii_case(&self.token_name))
            {
                self.token_name.clone()
            } else {
                category_keys
                    .first()
                    .copied()
                    .unwrap_or("AccentBrush")
                    .to_owned()
            };
            let token_opts: Vec<DropdownOption> = category_keys
                .iter()
                .map(|&key| {
                    let entity = cx.entity().downgrade();
                    DropdownOption {
                        label: SharedString::from(key),
                        flag_path: None,
                        glyph: None,
                        selected: selected_token.eq_ignore_ascii_case(key),
                        on_select: std::rc::Rc::new(move |_win, app| {
                            let _ = entity.update(app, |this, cx| {
                                this.open_dropdown = None;
                                this.token_name = key.to_owned();
                                cx.notify();
                            });
                        }),
                    }
                })
                .collect();

            let active_token_color = ThemeManager::resolve(&selected_token)
                .and_then(|val| opentaskbar_design::theme::token_rgba(&val))
                .unwrap_or_else(|| self.brush_active_color());
            let pick_token = selected_token.clone();
            let brush_trigger = color_field(
                "btn-open-brush-picker",
                t,
                Some(active_token_color.to_gpui()),
                active_token_color.hex(),
                None,
                false,
                cx.listener(move |this, _, _, cx| {
                    this.open_token_brush_picker(&pick_token, cx);
                }),
                None::<fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>,
            );

            adv_rows.push(
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("ThemeTokenCategory"),
                    None,
                    self.make_dropdown("token-cat", t, cat_opts, cx),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
            adv_rows.push(
                self.setting_row(
                    None,
                    t,
                    None,
                    loc::t("ThemeTokenName"),
                    None,
                    self.make_dropdown("token-key", t, token_opts, cx),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
            adv_rows.push(self.setting_row(
                Some("ThemeBrushPicker"),
                t,
                None,
                loc::t("ThemeBrushPicker"),
                None,
                brush_trigger,
                SettingRowLayout::Inline,
            ));

            let mut saved: Vec<(String, String)> = tokens_map
                .iter()
                .map(|(k, v)| {
                    let text = match v {
                        Value::String(s) => s.clone(),
                        _ => v.to_string(),
                    };
                    (k.clone(), text)
                })
                .collect();
            saved.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, value) in saved.into_iter().take(24) {
                let sw_u32 = parse_hex_color(&value).unwrap_or(t.accent);
                let remove_key = name.clone();
                let edit_key = name.clone();
                adv_rows.push(
                    self.setting_row(
                        None,
                        t,
                        None,
                        name.clone(),
                        None,
                        color_field(
                            SharedString::from(format!("tok-sw-{name}")),
                            t,
                            Some(sw_u32),
                            value,
                            None,
                            false,
                            cx.listener(move |this, _, _, cx| {
                                this.open_token_brush_picker(&edit_key, cx);
                            }),
                            Some(cx.listener(move |this, _, win, cx| {
                                let mut map = this
                                    .settings
                                    .extra
                                    .get("ThemeTokens")
                                    .and_then(Value::as_object)
                                    .cloned()
                                    .unwrap_or_default();
                                map.remove(&remove_key);
                                persist_theme_tokens(&mut this.settings, map);
                                this.sync_settings_glass(win);
                                this.auto_save(cx);
                            })),
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                );
            }
        }

        let is_active_custom = !self.settings.theme_pack.trim().is_empty()
            && !theme_packs::is_built_in(&self.settings.theme_pack)
            && self.theme_studio_copy_source().is_none();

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
            .child(token_grid)
            .child(
                self.highlight_target(
                    "ThemeTokens",
                    t,
                    div()
                        .w_full()
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(rgba(t.border))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(fonts::scaled_size(12.5)))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgba(t.text_primary))
                                        .child(loc::t("ThemeAdvancedTokens")),
                                )
                                .child(compact_card_button(
                                    "btn-toggle-advanced-tokens",
                                    t,
                                    if show_advanced {
                                        loc::t("Close")
                                    } else {
                                        loc::t("Open")
                                    },
                                    ButtonVariant::Secondary,
                                    cx.listener(|this, _, _, cx| {
                                        this.advanced_tokens_open = !this.advanced_tokens_open;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .children(adv_rows),
                ),
            );

        let contrast_color = if ratio >= 4.5 {
            t.text_secondary
        } else {
            t.destructive
        };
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
            .child(
                div()
                    .mr_auto()
                    .text_size(px(fonts::scaled_size(12.0)))
                    .text_color(rgba(contrast_color))
                    .child(format!("{ratio:.1}:1")),
            )
            .child(button(
                "btn-theme-reset-overrides",
                t,
                loc::t("ThemeEditorReset"),
                ButtonVariant::Secondary,
                cx.listener(|this, _, win, cx| {
                    persist_theme_tokens(&mut this.settings, Map::new());
                    this.token_apply_status = loc::t("TokenApplyHint");
                    this.apply_theme_change(Some(win), cx);
                }),
            ))
            .when(is_active_custom, |bar| {
                bar.child(button(
                    "btn-theme-update-custom",
                    t,
                    loc::t("ThemeUpdateCustom"),
                    ButtonVariant::Secondary,
                    cx.listener(|this, _, win, cx| this.save_studio_custom_theme(true, win, cx)),
                ))
            })
            .child(button(
                "btn-theme-save-new",
                t,
                loc::t("ThemeSaveAsNew"),
                ButtonVariant::Primary,
                cx.listener(|this, _, win, cx| this.save_studio_custom_theme(false, win, cx)),
            ));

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
                        return;
                    }
                    if this.brush_picker_open {
                        this.close_brush_picker(window, cx);
                        return;
                    }
                    this.close_theme_studio(window, cx);
                    cx.stop_propagation();
                }))
                .w(px(560.0))
                .max_w(px(580.0))
                .max_h(px(620.0))
                .rounded(px(14.0))
                .bg(rgba(t.surface))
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
                                .text_size(px(fonts::scaled_size(15.0)))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgba(t.text_primary))
                                .child(format!(
                                    "{} \u{00B7} {}",
                                    loc::t("ThemeStudioTitle"),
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
                            .accessible_label(loc::t("Close"))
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
                .bg(rgba(crate::components::modal_scrim(t, 0xc0)))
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

#[cfg(test)]
mod tests {
    use super::contrast_ratio;
    use opentaskbar_design::tokens::Rgba as TokenRgba;

    #[test]
    fn contrast_ratio_matches_wcag_extremes() {
        let black = TokenRgba::from_rgb(0, 0, 0);
        let white = TokenRgba::from_rgb(255, 255, 255);
        assert!((contrast_ratio(black, white) - 21.0).abs() < 0.05);
        assert!((contrast_ratio(black, black) - 1.0).abs() < 0.01);
    }
}
