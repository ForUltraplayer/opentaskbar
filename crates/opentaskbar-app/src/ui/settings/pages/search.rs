// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::redundant_closure_for_method_calls)]
use crate::ui::settings::*;

impl SettingsView {
    /// Catalog built from the live settings so conditionally rendered rows
    /// are searchable only while their row is actually rendered.
    pub(crate) fn search_catalog(&self) -> Vec<SettingsSearchEntry> {
        let has_selected_display =
            crate::ui::settings::pages::displays::resolve_selected_display_index(
                self.selected_display.as_deref(),
                &self.display_monitors,
                &self.settings,
            )
            .is_some();
        settings_search::catalog(
            &self.settings,
            has_selected_display,
            &crate::ui::search_widget_refs(),
            crate::platform::uri_protocol::is_supported(),
        )
    }

    pub(crate) fn open_search_result(
        &mut self,
        entry: SettingsSearchEntry,
        cx: &mut Context<Self>,
    ) {
        self.cancel_hotkey_recording(0, cx);
        self.clear_search();
        self.open_dropdown = None;
        self.finish_stepper_edit(cx);
        self.page = entry.page;
        if self.page == SettingsPage::Displays {
            self.refresh_display_monitors(cx);
        }
        if self.page == SettingsPage::Widgets {
            self.widget_category = "All";
            let widget = entry.expand_widget.or_else(|| {
                let id = entry.row_id.strip_prefix("widget-")?;
                widgets::catalog_widgets()
                    .find(|w| w.id == id)
                    .map(|w| w.id)
            });
            self.open_widget_editor(
                widget.map_or(WidgetEditor::General, WidgetEditor::Widget),
                cx,
            );
        }
        if self.page == SettingsPage::Themes {
            self.theme_nav_filter = ThemeNavFilter::All;
            self.theme_surface_tab = match entry.row_id.as_str() {
                "SurfaceMenu"
                | "SurfaceOpacityLabel:Menu"
                | "SurfaceOpacityLabel:Surfaces"
                | "SurfaceBorderMenu" => ThemeSurfaceTab::Menu,
                "SurfaceWidget" | "SurfaceOpacityLabel:Widget" | "SurfaceBorderWidget" => {
                    ThemeSurfaceTab::Widget
                }
                "SurfaceSettings" | "SurfaceOpacityLabel:Settings" | "SurfaceBorderSettings" => {
                    ThemeSurfaceTab::Settings
                }
                _ => ThemeSurfaceTab::Dock,
            };
            if matches!(
                entry.row_id.as_str(),
                "ThemeStudio" | "ThemeTokens" | "ThemeBrushPicker"
            ) {
                self.theme_studio_open = true;
                if matches!(entry.row_id.as_str(), "ThemeTokens" | "ThemeBrushPicker") {
                    self.advanced_tokens_open = true;
                }
            }
        }
        self.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
        // A fresh anchor is attached to the target row on the next render. Prepaint records
        // that row's origin; the scroll scheduled in `render` then aligns it with the top of
        // the viewport. This works for nested rows, unlike index-based scroll APIs.
        self.highlight_row = Some(entry.row_id.clone());
        let handle = self
            .widget_panel
            .as_ref()
            .map_or(&self.scroll_handle, |panel| &panel.scroll);
        self.scroll_anchor = Some(ScrollAnchor::for_handle(handle.clone()));
        cx.notify();

        // Give GPUI a frame to lay out the new page/filter, force the frame that applies the
        // anchor offset, then let the highlight fade so it never sticks around forever.
        let target = entry.row_id;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            // `spawn` hands us an app context; refresh_windows schedules the frame that
            // runs the anchor callback registered during render.
            let _ = cx.update(|app| app.refresh_windows());
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.highlight_row.as_deref() == Some(target.as_str()) {
                    view.highlight_row = None;
                    view.scroll_anchor = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn render_search_results(
        &self,
        query: &str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let catalog = self.search_catalog();
        let matches = settings_search::search(&catalog, query);
        if matches.is_empty() {
            return vec![
                div()
                    .w_full()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(rgba(t.border))
                    .bg(rgba(t.surface))
                    .px(px(18.0))
                    .py(px(22.0))
                    .text_size(px(fonts::scaled_size(13.0)))
                    .text_color(rgba(t.text_secondary))
                    .child(loc::t("SettingsSearchEmpty"))
                    .into_any_element(),
            ];
        }

        let mut blocks: Vec<AnyElement> = vec![
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(fonts::scaled_size(13.0)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(loc::t("SettingsSearchResults")),
                )
                .child(badge(t, matches.len().to_string(), true))
                .into_any_element(),
        ];

        let hover_bg = t.surface_hover;
        let hover_border = t.line_strong;
        for (index, entry) in matches.into_iter().enumerate() {
            let target = entry.clone();
            let title = entry.title.clone();
            let location = loc::t_fmt(
                "SettingsSearchResultLocation",
                &[&entry.page.title(), &entry.section],
            );
            blocks.push(
                div()
                    .id(SharedString::from(format!("search-result-{index}")))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(14.0))
                    .py(px(11.0))
                    .rounded(px(10.0))
                    .bg(rgba(t.surface))
                    .border_1()
                    .border_color(rgba(t.border))
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgba(hover_bg)).border_color(rgba(hover_border)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_search_result(target.clone(), cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(fonts::scaled_size(13.0)))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgba(t.text_primary))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(fonts::scaled_size(11.0)))
                                    .text_color(rgba(t.text_secondary))
                                    .child(location),
                            ),
                    )
                    .child(icon_glyph("\u{E76B}", 12.0, t.text_secondary))
                    .into_any_element(),
            );
        }
        blocks
    }
}
