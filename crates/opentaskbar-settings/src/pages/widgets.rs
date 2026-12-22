use opentaskbar_design::tokens::{ModalScrim, TypeRole};
use plainui::components::{
    Button, ButtonSize as PlainButtonSize, ButtonStyleOverride,
    ButtonVariant as PlainButtonVariant, IconButton, Typography,
};
use plainui::semantic::SemanticColor;
use plainui::style::Style;
use plainui::tokens::Weight;

use crate::plainui_theme::rgba_u32_to_hsla;
use crate::*;

// Keep the registry order used for dock placement independent of the catalog.
fn pair_live_cards(cards: &mut [widgets::WidgetDescriptorHandle]) {
    for platform in ["twitch", "kick"] {
        let Some(live) = cards.iter().position(|card| card.id == platform) else {
            continue;
        };
        let Some(follower) = cards
            .iter()
            .position(|card| card.id.strip_prefix("social_") == Some(platform))
        else {
            continue;
        };
        if follower < live {
            cards[follower..=live].rotate_left(1);
        } else {
            cards[live + 1..=follower].rotate_right(1);
        }
    }
}

fn should_dismiss_widget_panel_on_backdrop_click(dropdown_open: bool) -> bool {
    !dropdown_open
}

fn widget_editor_heading_title(title: impl Into<SharedString>) -> impl IntoElement {
    div().flex_1().min_w_0().child(
        Typography::title(title)
            .weight(Weight::SemiBold)
            .color(SemanticColor::SurfaceElevatedForeground)
            .style(
                Style::new()
                    .font_size(fonts::scaled_role_size(TypeRole::SectionTitle))
                    .line_height(fonts::scaled_role_line_height(TypeRole::SectionTitle)),
            ),
    )
}

pub(crate) fn widget_grid_columns(available_width: f32, font_scale: f32) -> usize {
    if !available_width.is_finite() {
        return 1;
    }
    let width = available_width / font_scale.max(1.0);
    if width >= 1060.0 {
        4
    } else if width >= 719.0 {
        3
    } else if width >= 471.0 {
        2
    } else {
        1
    }
}

pub(crate) fn widget_grid_layout(width: f32, font_scale: f32, list: bool) -> (usize, f32) {
    if !width.is_finite() || width <= 0.0 {
        return (1, 0.0);
    }
    let columns = if list {
        1
    } else {
        widget_grid_columns(width, font_scale)
    };
    let gaps = widget_card::COLUMN_GAP * (columns - 1) as f32;
    (columns, (width - gaps) / columns as f32)
}

// Reset only settings owned by this editor. Account links, saved credentials,
// shared repositories and the enable switch are independent of presentation.
fn reset_widget_settings(s: &mut DockSettings, editor: WidgetEditor) {
    let defaults = DockSettings::default();
    let WidgetEditor::Widget(id) = editor else {
        s.global_widget_density = defaults.global_widget_density;
        s.widget_flyout_trigger = defaults.widget_flyout_trigger;
        s.extra.remove("WidgetDensityPerWidget");
        if s.widget_density_per_widget() != defaults.widget_density_per_widget() {
            // Legacy profiles infer the scope from overrides when the flag is absent.
            s.set_widget_density_per_widget(defaults.widget_density_per_widget());
        }
        s.extra.remove("ShrinkPriority");
        return;
    };
    s.dynamic_island_placements
        .retain(|key, _| !dynamic_island::same_widget_id(key, id.as_str()));
    write_density_override(
        s,
        &settings::canonical_widget_setting_id(id.as_str()),
        WidgetDensityMode::Auto,
    );
    let keys: &[&str] = match id.as_str() {
        "clock" => {
            s.clock_24_hour = defaults.clock_24_hour;
            s.clock_show_seconds = defaults.clock_show_seconds;
            s.date_style = defaults.date_style;
            s.clock_date_layout = defaults.clock_date_layout;
            s.date_format = defaults.date_format;
            &[]
        }
        "weather" => {
            s.weather_city = defaults.weather_city;
            s.weather_place = defaults.weather_place;
            s.weather_unit = defaults.weather_unit;
            &["WeatherCompactMode"]
        }
        "prayer" => {
            s.prayer_country = defaults.prayer_country;
            s.prayer_city = defaults.prayer_city;
            s.prayer_method = defaults.prayer_method;
            s.prayer_reminder_enabled = defaults.prayer_reminder_enabled;
            s.prayer_reminder_lead_minutes = defaults.prayer_reminder_lead_minutes;
            &[widgets::telemetry::PRAYER_COUNTDOWN_HOURS_SETTING]
        }
        "worldclock" => {
            s.worldclock_cities = defaults.worldclock_cities;
            &[]
        }
        "stats" => {
            s.stats_meters = defaults.stats_meters;
            &[]
        }
        "bluetoothbattery" => {
            s.wireless_battery_appearance = defaults.wireless_battery_appearance;
            s.wireless_battery_low_threshold = defaults.wireless_battery_low_threshold;
            s.wireless_battery_poll_seconds = defaults.wireless_battery_poll_seconds;
            s.wireless_battery_listen_only = defaults.wireless_battery_listen_only;
            s.ignored_wireless_devices.clear();
            &["WirelessMultiBrandEnabled"]
        }
        "media" => {
            s.reset_media_ambient_settings();
            &[
                "MediaWaveformEnabled",
                "MediaLyricsEnabled",
                "MediaLyricsPillEnabled",
                widgets::MEDIA_HIDE_WHEN_IDLE_SETTING,
            ]
        }
        "focus" => {
            s.focus_minutes = defaults.focus_minutes;
            s.focus_break_minutes = defaults.focus_break_minutes;
            s.focus_sessions = defaults.focus_sessions;
            &[]
        }
        "awake" => {
            s.awake_default_minutes = defaults.awake_default_minutes;
            s.awake_keep_display = defaults.awake_keep_display;
            &[]
        }
        "markets" => {
            s.markets_primary_symbol = defaults.markets_primary_symbol;
            &["MarketsExtraSymbols"]
        }
        "screentime" => &[opentaskbar_core::settings::DockSettings::SCREEN_TIME_TRACKING_SETTING],
        "storage" => &["StorageCompactMode"],
        "netspeed" => &["NetSpeedCompactMode", "NetSpeedPerAppUsage"],
        "audio" => &[
            widgets::AUDIO_WHEEL_VOLUME_SETTING,
            widgets::VOLUME_WHEEL_STEP_SETTING,
        ],
        "brightness" => &[
            "BrightnessUnison",
            "BrightnessShowPercent",
            "BrightnessWheelEnabled",
            "BrightnessWheelStep",
        ],
        "quicknotes" => &["QuickNotesShowTitle"],
        "filedrop" => &["ShelfMaxItems", "ShelfConfirmClear"],
        "clipboardhistory" => &[
            "ClipboardHistoryEnabled",
            "ClipboardRetentionDays",
            "ClipboardMaxItems",
            "ClipboardExcludedApps",
        ],
        "currency" => &[
            "CurrencyBase",
            "CurrencyQuote",
            "CurrencyExtraPairs",
            "CurrencyRefreshMinutes",
            "CurrencyShowChange",
        ],
        "crypto" => &[
            "CryptoWatchlist",
            "CryptoQuote",
            "CryptoRefreshMinutes",
            "CryptoPeriodHours",
        ],
        "stockmarket" => &[
            "StockMarketSymbol",
            "StockMarketExtraSymbols",
            "StockMarketExchange",
            "StockMarketRefreshMinutes",
        ],
        "gitstatus" => &[
            "GitStatusRepoPath",
            "GitStatusRefreshSeconds",
            "GitStatusShowBranch",
            "GitStatusShowChanges",
        ],
        "githubactivity" => &["GitHubActivityRefreshMinutes", "GitHubActivityReviewAlerts"],
        "twitch" => &[widgets::TWITCH_CHANNELS_SETTING],
        "kick" => &[widgets::KICK_CHANNELS_SETTING],
        "countdown" => &["CountdownDefaultMinutes"],
        id if widgets::telemetry::ai_provider_meta(id).is_some() => {
            use widgets::telemetry as ai;
            if let Some(rings) = s
                .extra
                .get_mut("AiUsageRingOverrides")
                .and_then(serde_json::Value::as_object_mut)
            {
                rings.remove(widgets::canonical_widget_id(id));
                if rings.is_empty() {
                    s.extra.remove("AiUsageRingOverrides");
                }
            }
            for key in [
                ai::AI_SHOW_PERCENT_SETTING,
                ai::AI_RESET_NOTIFY_SETTING,
                ai::AI_RESET_BLINK_SETTING,
            ] {
                s.extra.remove(&ai::provider_setting_key(key, id));
            }
            if id == "aiusage_claude" {
                s.extra.remove(ai::AI_CLAUDE_OPEN_APP_SETTING);
            }
            &[]
        }
        _ => &[],
    };
    for key in keys {
        s.extra.remove(*key);
    }
}

impl SettingsView {
    fn reset_widget_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.widget_panel.as_ref().map(|panel| panel.editor.clone()) else {
            return;
        };
        self.cancel_stepper_edit(cx);
        self.open_dropdown = None;
        reset_widget_settings(&mut self.settings, editor.clone());
        self.sync_widget_editor_inputs(editor, cx);
        self.auto_save(cx);
    }

    fn render_general_widget_rows(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let per_widget = self.settings.widget_density_per_widget();
        let select = cx.listener(|this, index: &usize, _, cx| {
            let per_widget = *index == 1;
            if this.settings.widget_density_per_widget() != per_widget {
                this.settings.set_widget_density_per_widget(per_widget);
                this.auto_save(cx);
                cx.notify();
            }
        });
        let scope = segmented_item(
            t,
            self.resolve_is_dark(),
            loc::t(loc::Key::WidgetDensity),
            self.switch_focus_handle(&"widget-density-scope".into(), cx),
            usize::from(per_widget),
            [
                ("widget-density-scope-general", loc::t(loc::Key::General)),
                (
                    "widget-density-scope-per-widget",
                    loc::t(loc::Key::WidgetDensityPerWidget),
                ),
            ],
            move |index, win, app| select(&index, win, app),
        );
        let mut density_rows: Vec<AnyElement> = vec![
            self.setting_row(
                None,
                t,
                Some("\u{E8B0}"),
                loc::t(loc::Key::WidgetDensity),
                Some(loc::t(loc::Key::SettingDescWidgetDensityScope).into()),
                scope,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        ];
        if !per_widget {
            let density_opts: Vec<DropdownOption> = [
                (WidgetDensityMode::Auto, loc::t(loc::Key::WidgetDensityAuto)),
                (
                    WidgetDensityMode::Compact,
                    loc::t(loc::Key::WidgetDensityCompact),
                ),
                (WidgetDensityMode::Full, loc::t(loc::Key::WidgetDensityFull)),
            ]
            .into_iter()
            .map(|(mode, label)| {
                let entity = cx.entity().downgrade();
                DropdownOption {
                    label: SharedString::from(label),
                    flag_path: None,
                    glyph: None,
                    selected: self.settings.global_widget_density == mode,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.settings.global_widget_density = mode;
                            this.auto_save(cx);
                        });
                    }),
                }
            })
            .collect();
            density_rows.push(self.setting_row(
                Some("WidgetDensityCompact"),
                t,
                Some("\u{E80A}"),
                loc::t(loc::Key::General),
                None,
                self.make_dropdown("widget-density", t, density_opts, cx),
                SettingRowLayout::Inline,
            ));
        }

        let trigger_opts: Vec<DropdownOption> = [
            (
                opentaskbar_core::settings::WidgetFlyoutTrigger::Click,
                loc::t(loc::Key::WidgetFlyoutTriggerClick),
            ),
            (
                opentaskbar_core::settings::WidgetFlyoutTrigger::Hover,
                loc::t(loc::Key::WidgetFlyoutTriggerHover),
            ),
        ]
        .into_iter()
        .map(|(mode, label)| {
            let entity = cx.entity().downgrade();
            DropdownOption {
                label: SharedString::from(label),
                flag_path: None,
                glyph: None,
                selected: self.settings.widget_flyout_trigger == mode,
                on_select: std::rc::Rc::new(move |_win, app| {
                    let _ = entity.update(app, |this, cx| {
                        this.open_dropdown = None;
                        this.settings.widget_flyout_trigger = mode;
                        this.auto_save(cx);
                    });
                }),
            }
        })
        .collect();
        density_rows.push(self.setting_row(
            Some("WidgetFlyoutTrigger"),
            t,
            Some("\u{E8B0}"),
            loc::t(loc::Key::WidgetFlyoutTrigger),
            Some(loc::t(loc::Key::SettingDescWidgetFlyoutTrigger).into()),
            self.make_dropdown("widget-flyout-trigger", t, trigger_opts, cx),
            SettingRowLayout::Inline,
        ));
        let shrink_priority = self.number_stepper(
            "shrink-priority",
            t,
            self.settings.shrink_priority_bias(),
            -10,
            10,
            DockSettings::shrink_priority_bias,
            DockSettings::set_shrink_priority_bias,
            cx,
        );
        density_rows.push(self.setting_row(
            Some("ShrinkPriority"),
            t,
            Some("\u{E80A}"),
            loc::t(loc::Key::ShrinkPriority),
            Some(loc::t(loc::Key::ShrinkPriorityDesc).into()),
            shrink_priority,
            SettingRowLayout::Inline,
        ));
        density_rows
    }

    pub(crate) fn render_widgets(
        &mut self,
        t: &UiTheme,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let (columns, slot_width) =
            widget_grid_layout(width, fonts::scaled_size(1.0), self.widget_list_view);
        let mut out = Vec::new();
        let query = if self.search_transition.active {
            ""
        } else {
            self.search_text.trim()
        };
        use crate::search_motion::{Key, Slot};
        let now = std::time::Instant::now();
        let scroll = self.scroll_handle.offset();
        let mut grid = std::mem::take(&mut self.widget_grid);
        grid.begin(
            query,
            self.settings_motion_reduced() || self.search_transition.active,
        );
        let entries = (!query.is_empty()).then(|| self.search_catalog());
        let mut matches: HashSet<String> = HashSet::new();
        if let Some(entries) = &entries {
            let mut general = false;
            for entry in settings_search::search_widgets(entries, query) {
                if let Some(id) = entry
                    .expand_widget
                    .clone()
                    .or_else(|| entry.row_id.strip_prefix("widget-").map(str::to_owned))
                {
                    matches.insert(id);
                } else {
                    general = true;
                }
            }
            if general {
                let slot = grid.show(Key::General, now);
                let opacity = slot.opacity;
                out.push(
                    slot.wrap(
                        div().w_full().opacity(opacity).child(
                            Button::with_id(
                                "widget-general-result",
                                loc::t(loc::Key::WidgetGeneralSettings),
                            )
                            .variant(PlainButtonVariant::Secondary)
                            .size(PlainButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_widget_editor(WidgetEditor::General, cx);
                            }))
                            .into_any_element(),
                        ),
                        scroll,
                    ),
                );
            }
        }
        for &cat in widgets::WIDGET_CATEGORIES.iter() {
            if !matches!(self.widget_category, "All" | "Active") && self.widget_category != cat {
                continue;
            }
            let mut items: Vec<widgets::WidgetDescriptorHandle> = widgets::catalog_widgets()
                .filter(|w| w.category == cat)
                .filter(|w| entries.is_none() || matches.contains(w.id.as_ref()))
                .filter(|w| {
                    self.widget_category != "Active"
                        || self.settings.is_widget_enabled(w.id.as_ref())
                })
                .collect();
            if cat == "Productivity" {
                pair_live_cards(&mut items);
            }
            if items.is_empty() {
                continue;
            }
            let slot = grid.show(Key::Heading(cat.to_owned()), now);
            let opacity = slot.opacity;
            out.push(
                slot.wrap(
                    div()
                        .opacity(opacity)
                        .w_full()
                        .pt(px(10.0))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            Typography::heading(category_label(cat))
                                .weight(Weight::SemiBold)
                                .color(SemanticColor::Foreground)
                                .style(
                                    Style::new()
                                        .font_size(fonts::scaled_role_size(TypeRole::SectionHeader))
                                        .line_height(fonts::scaled_role_line_height(
                                            TypeRole::SectionHeader,
                                        )),
                                ),
                        )
                        .child(badge(t, items.len().to_string(), false))
                        .into_any_element(),
                    scroll,
                ),
            );

            for cards in items.chunks(columns) {
                let mut row = div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .gap(px(widget_card::COLUMN_GAP));
                // Give GPUI a definite measurement width even on a partially filled row.
                for widget in cards {
                    let slot = grid.show(Key::Card(widget.id.to_string()), now);
                    let opacity = slot.opacity;
                    row = row.child(
                        slot.wrap(
                            div()
                                .opacity(opacity)
                                .w(px(slot_width))
                                .min_w_0()
                                .flex()
                                .child(self.render_widget_card(widget.id.as_ref(), 1.0, t, cx)),
                            scroll,
                        ),
                    );
                }
                out.push(row.into_any_element());
            }
        }
        if out.is_empty() {
            out.push(
                Typography::new(loc::t(loc::Key::SettingsSearchEmpty))
                    .color(SemanticColor::MutedForeground)
                    .style(
                        Style::new()
                            .font_size(fonts::scaled_role_size(TypeRole::Body))
                            .line_height(fonts::scaled_role_line_height(TypeRole::Body)),
                    )
                    .into_any_element(),
            );
        }
        // Paint departing cards behind live results, outside the new layout.
        let mut exits = Vec::new();
        if grid.finish(now, |id, position, alpha| {
            let scale = 0.955 + 0.045 * alpha;
            let inset = (1.0 - scale) * 0.5;
            let height = if self.widget_list_view { 66.0 } else { 158.0 };
            let origin = position + gpui::point(px(slot_width * inset), px(height * inset));
            exits.push(
                Slot::exiting(origin).wrap(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .w(px(slot_width * scale))
                        .flex()
                        .opacity(alpha)
                        .child(self.render_widget_card(id, scale, t, cx))
                        .child(div().absolute().inset_0().block_mouse_except_scroll()),
                    scroll,
                ),
            );
        }) {
            window.request_animation_frame();
        }
        self.widget_grid = grid;
        if !exits.is_empty() {
            exits.append(&mut out);
            return exits;
        }
        out
    }

    pub(crate) fn render_widget_panel_overlay(
        &self,
        t: &UiTheme,
        is_dark: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let panel = self.widget_panel.as_ref()?;
        let mut heading = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(12.0))
            .px(px(20.0))
            .py(px(14.0))
            .border_b_1()
            .border_color(rgba(t.border));
        let mut body = div()
            .id("widget-editor-scroll")
            .w_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&panel.scroll);
        let mut rows = Vec::new();
        match &panel.editor {
            WidgetEditor::General => {
                heading = heading.child(widget_editor_heading_title(loc::t(
                    loc::Key::WidgetGeneralSettings,
                )));
                rows = self.render_general_widget_rows(t, cx);
            }
            WidgetEditor::Widget(id) => {
                heading = heading
                    .child(widget_card_icon(id, &self.settings, t, is_dark))
                    .child(widget_editor_heading_title(widgets::widget_name(id)))
                    .child(self.widget_enable_switch(id, true, t, cx));
                body = body.child(self.widget_preview_stage(id, true, 1.0, t));
                if widgets::custom_widgets::is_custom(id) {
                    rows.push(self.custom_widget_controls(id, t, cx));
                }
                rows.push(
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8A1}"),
                        loc::t(loc::Key::DynamicIslandWidgetLocation),
                        None,
                        self.render_widget_placement_dropdown(
                            format!("widget-placement-{id}"),
                            id,
                            t,
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                );
                rows.extend(self.render_widget_inline_settings(id, t, window, cx));
            }
        }
        heading = heading.child(
            IconButton::new(
                "widget-editor-close",
                icon_glyph("\u{E711}", 15.0, t.text_secondary),
            )
            .variant(PlainButtonVariant::Ghost)
            .size(PlainButtonSize::Md)
            .style_override(ButtonStyleOverride {
                hover_background: Some(rgba_u32_to_hsla(t.surface_hover)),
                ..ButtonStyleOverride::default()
            })
            .style(Style::new().rounded(6.0))
            .accessible_label(loc::t(loc::Key::Cancel))
            .on_click(
                cx.listener(|this, _, window, cx| this.finish_widget_editor(false, window, cx)),
            ),
        );
        body = body.child(div().w_full().flex().flex_col().px(px(18.0)).children(rows));
        let actions = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(8.0))
            .p(px(16.0))
            .border_t_1()
            .border_color(rgba(t.border))
            .child(
                Button::with_id("widget-editor-reset", loc::t(loc::Key::ThemeEditorReset))
                    .variant(PlainButtonVariant::Secondary)
                    .size(PlainButtonSize::Md)
                    .style_override(crate::plainui_theme::secondary_button_override(t))
                    .on_click(cx.listener(|this, _, _, cx| this.reset_widget_editor(cx))),
            )
            .child(div().flex_1())
            .child(
                Button::with_id("widget-editor-cancel", loc::t(loc::Key::Cancel))
                    .variant(PlainButtonVariant::Secondary)
                    .size(PlainButtonSize::Md)
                    .style_override(crate::plainui_theme::secondary_button_override(t))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.finish_widget_editor(false, window, cx);
                    })),
            )
            .child(
                Button::with_id("widget-editor-apply", loc::t(loc::Key::Ok))
                    .variant(PlainButtonVariant::Solid)
                    .size(PlainButtonSize::Md)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.finish_widget_editor(true, window, cx);
                    })),
            );
        // Keep the centered modal shell owned by SettingsView rather than PlainUI's
        // `Dialog` (`AnchoredLayer`): PlainUI 33bd15b captures Escape/Tab/outside-click
        // on the window at deferred priority 6 with a 150 ms exit fade, which would
        // conflict with root layer ordering, `ViewportPopover` (priority 1), and the
        // `widget_panel_focus` tab trap.
        let dismiss_on_backdrop =
            should_dismiss_widget_panel_on_backdrop_click(self.open_dropdown.is_some());
        Some(
            div()
                .id("widget-panel-host")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(crate::components::modal_scrim(
                    t,
                    ModalScrim::Panel.alpha(),
                )))
                .when(dismiss_on_backdrop, |host| {
                    host.on_click(cx.listener(|this, _, window, cx| {
                        this.finish_widget_editor(false, window, cx);
                    }))
                })
                .child(
                    div()
                        .id("widget-panel-card")
                        .track_focus(&self.widget_panel_focus)
                        .tab_group()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .w(px(fonts::scaled_size(565.0).max(565.0)))
                        .max_w(window.viewport_size().width - px(28.0))
                        .max_h(window.viewport_size().height * 0.92)
                        .flex()
                        .flex_col()
                        .rounded(px(14.0))
                        .overflow_hidden()
                        .shadow_lg()
                        .bg(rgba(t.popover_bg))
                        .border_1()
                        .border_color(rgba(t.border))
                        .child(heading)
                        .child(body)
                        .child(actions),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_cards_are_followed_by_their_follower_cards() {
        let mut cards: Vec<_> = widgets::catalog_widgets()
            .filter(|card| card.category == "Productivity")
            .collect();
        pair_live_cards(&mut cards);
        for platform in ["twitch", "kick"] {
            let index = cards.iter().position(|card| card.id == platform).unwrap();
            assert_eq!(cards[index + 1].id, format!("social_{platform}"));
        }
    }

    #[test]
    fn reset_restores_only_the_selected_widget_and_preserves_activation() {
        let mut settings = DockSettings::default();
        settings.set_widget_enabled("clock", true);
        settings.set_widget_density_per_widget(true);
        settings.set_shrink_priority_bias(7);
        settings.set_git_status_show_changes(false);
        let expected = settings.clone();
        settings.clock_show_seconds = !expected.clock_show_seconds;
        settings.clock_24_hour = !expected.clock_24_hour;
        settings
            .dynamic_island_placements
            .insert("Clock".into(), "island".into());
        write_density_override(&mut settings, "Clock", WidgetDensityMode::Compact);
        reset_widget_settings(&mut settings, WidgetEditor::Widget("clock".to_owned()));
        assert_eq!(settings, expected);
    }

    #[test]
    fn wireless_reset_restores_classic() {
        let mut settings = DockSettings {
            wireless_battery_appearance:
                opentaskbar_core::settings::WirelessBatteryAppearance::Ring,
            ..DockSettings::default()
        };
        reset_widget_settings(
            &mut settings,
            WidgetEditor::Widget("bluetoothbattery".to_owned()),
        );
        assert_eq!(
            settings.wireless_battery_appearance,
            opentaskbar_core::settings::WirelessBatteryAppearance::Classic
        );
    }

    #[test]
    fn resetting_general_settings_keeps_individual_widget_preferences() {
        let mut settings = DockSettings::default();
        write_density_override(&mut settings, "Clock", WidgetDensityMode::Full);
        settings.set_widget_density_per_widget(false);
        let expected = settings.clone();
        settings.set_shrink_priority_bias(-5);
        settings.set_widget_density_per_widget(true);
        reset_widget_settings(&mut settings, WidgetEditor::General);
        assert_eq!(settings, expected);
    }

    #[test]
    fn backdrop_click_yields_to_open_dropdown_before_dismissing_editor() {
        assert!(!should_dismiss_widget_panel_on_backdrop_click(true));
        assert!(should_dismiss_widget_panel_on_backdrop_click(false));
    }
}
