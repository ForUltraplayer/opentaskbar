// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use crate::components::DisabledReasons;
use crate::*;
use plainui::components::{
    Button, ButtonSize as PlainButtonSize, ButtonVariant as PlainButtonVariant,
};

fn list_remove_button(
    id: impl Into<gpui::ElementId>,
    t: &UiTheme,
    row_context: &str,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Button {
    let remove_label = loc::t(loc::Key::WidgetRemove);
    let accessible_name = format!("{remove_label}: {row_context}");
    Button::with_id(id, remove_label)
        .variant(PlainButtonVariant::Secondary)
        .size(PlainButtonSize::Md)
        .disabled(!enabled)
        .style_override(crate::plainui_theme::secondary_button_override(t))
        .accessible_label(accessible_name)
        // Match the legacy disabled look so the last world clock row reads as
        // inactive instead of a normal secondary button.
        .disabled_style(|style| {
            style
                .opacity(crate::components::DISABLED_OPACITY)
                .cursor(gpui::CursorStyle::Arrow)
        })
        .on_click(on_click)
}

impl SettingsView {
    fn wireless_appearance_picker(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        use opentaskbar_core::settings::WirelessBatteryAppearance as Look;
        use plainui::accessibility::{
            AccessibilityInfo, SemanticRole, wrap_accessible, wrap_accessible_with_actions,
        };
        use plainui::semantic_actions::{ActionError, SemanticAction};
        use std::rc::Rc;
        let options = [
            (
                Look::Classic,
                "WirelessBatteryClassic",
                loc::t("WirelessBatteryClassic"),
                loc::t("WirelessBatteryClassicDescription"),
            ),
            (
                Look::RingPercent,
                "WirelessBatteryRingPercent",
                loc::t("WirelessBatteryRingPercent"),
                loc::t("WirelessBatteryRingPercentDescription"),
            ),
            (
                Look::SingleFocus,
                "WirelessBatterySingleFocus",
                loc::t("WirelessBatterySingleFocus"),
                loc::t("WirelessBatterySingleFocusDescription"),
            ),
            (
                Look::CompactColumns,
                "WirelessBatteryCompactColumns",
                loc::t("WirelessBatteryCompactColumns"),
                loc::t("WirelessBatteryCompactColumnsDescription"),
            ),
        ];
        let active = self.settings.wireless_battery_appearance.resolved();
        let handles = options.each_ref().map(|(choice, key, _, _)| {
            self.switch_focus_handle(&(*key).into(), cx)
                .tab_index(0)
                .tab_stop(active == *choice)
        });
        let targets = options.each_ref().map(|(choice, _, _, _)| *choice);
        let focus_targets = handles.clone();
        let select = Rc::new(cx.listener(move |this, index: &usize, window, cx| {
            focus_targets[*index].focus(window, cx);
            let next = targets[*index];
            if this.settings.wireless_battery_appearance != next {
                this.settings.wireless_battery_appearance = next;
                this.auto_save(cx);
                cx.notify();
            }
        }));
        let count = options.len();
        let mut grid = div().w_full().flex().flex_col().gap(px(7.));
        for (row_index, pair) in options.chunks(2).enumerate() {
            let mut row = div().w_full().flex().gap(px(7.));
            for (column, (choice, key, title, description)) in pair.iter().enumerate() {
                let index = row_index * 2 + column;
                let selected = active == *choice;
                let focus = handles[index].clone();
                let click = select.clone();
                let key_select = select.clone();
                let invoke = select.clone();
                let hover = style_card_hover(t);
                let accent = t.accent;
                let border = t.line_strong;
                let selected_hover = t.accent_hover;
                let indicator = div()
                    .size(px(15.))
                    .flex_shrink_0()
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(if selected { accent } else { t.switch_off }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |dot| {
                        dot.bg(rgba(accent))
                            .child(icon_glyph("\u{E73E}", 11., t.accent_fg))
                    });
                let labels = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::Compact,
                            )))
                            .line_height(px(fonts::scaled_role_line_height(
                                opentaskbar_design::tokens::TypeRole::Compact,
                            )))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgba(t.text_primary))
                            .child(*title),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(fonts::scaled_role_size(
                                opentaskbar_design::tokens::TypeRole::Metadata,
                            )))
                            .line_height(px(fonts::scaled_role_line_height(
                                opentaskbar_design::tokens::TypeRole::Metadata,
                            )))
                            .text_color(rgba(t.text_secondary))
                            .child(*description),
                    );
                let preview = div()
                    .w_full()
                    .h(px(38.))
                    .flex_shrink_0()
                    .rounded(px(7.))
                    .bg(rgba(t.canvas_bg))
                    .border_1()
                    .border_color(rgba(t.separator))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .max_w_full()
                            .min_w_0()
                            .rounded(px(7.))
                            .bg(rgba(t.surface_muted))
                            .overflow_hidden()
                            .child(self.render_chip_preview(
                                "bluetoothbattery",
                                key,
                                Some(*choice),
                            )),
                    );
                let frame = apply_focus_ring(
                    div()
                        .id(*key)
                        .track_focus(&focus)
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(7.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgba(if selected { accent } else { t.border }))
                        .bg(rgba(if selected {
                            t.accent_soft
                        } else {
                            t.surface_muted
                        }))
                        .cursor_pointer()
                        .hover(move |style| {
                            if selected {
                                style.border_color(rgba(selected_hover))
                            } else {
                                style.bg(rgba(hover)).border_color(rgba(border))
                            }
                        }),
                    t,
                    FocusPolicy::FocusVisible,
                )
                .child(preview)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(labels)
                        .child(indicator),
                )
                .on_click(move |_, win, app| click(&index, win, app))
                .on_key_down(move |event: &gpui::KeyDownEvent, win, app| {
                    let modifiers = &event.keystroke.modifiers;
                    if modifiers.control
                        || modifiers.alt
                        || modifiers.platform
                        || modifiers.function
                        || modifiers.shift
                    {
                        return;
                    }
                    let next = match event.keystroke.key.as_str() {
                        "space" | "enter" => index,
                        "left" => (index + count - 1) % count,
                        "right" => (index + 1) % count,
                        "up" => (index + count - 2) % count,
                        "down" => (index + 2) % count,
                        "home" => 0,
                        "end" => count - 1,
                        _ => return,
                    };
                    key_select(&next, win, app);
                    app.stop_propagation();
                });
                let mut info = AccessibilityInfo::for_role(SemanticRole::RadioButton);
                info.name = Some((*title).into());
                info.description = Some((*description).into());
                info.checked = Some(selected);
                info.selected = Some(selected);
                row = row.child(wrap_accessible_with_actions(
                    frame.into_any_element(),
                    info,
                    Some(focus),
                    Rc::new(move |action, _, win, app| match action {
                        SemanticAction::Select
                        | SemanticAction::AddToSelection
                        | SemanticAction::Invoke => {
                            invoke(&index, win, app);
                            Ok(())
                        }
                        _ => Err(ActionError::Unsupported),
                    }),
                ));
            }
            grid = grid.child(row);
        }
        let title = loc::t("WirelessBatteryAppearance");
        let mut info = AccessibilityInfo::for_role(SemanticRole::RadioGroup);
        info.name = Some((*title).into());
        info.selection_required = true;
        let group = wrap_accessible(grid.into_any_element(), info, None);
        div()
            .w_full()
            .flex_shrink_0()
            .border_t_1()
            .border_b_1()
            .border_color(rgba(t.separator))
            .child(self.setting_row(
                None,
                t,
                Some("\u{E790}"),
                title,
                None,
                group,
                SettingRowLayout::Stack,
            ))
            .into_any_element()
    }

    fn apply_widget_placement_choice(
        &mut self,
        wid: &str,
        placement_target: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.open_dropdown = None;
        if let Some(placement_target) = placement_target {
            // Placing the widget enables it, so AI providers with a local CLI
            // sign-in still use the existing consent gate.
            let action_wid = wid.to_owned();
            self.with_ai_local_consent(wid, cx, move |this, cx| {
                if !apply_widget_island_placement(
                    &mut this.settings,
                    &action_wid,
                    Some(placement_target.as_str()),
                ) {
                    cx.notify();
                    return;
                }
                this.auto_save(cx);
            });
        } else if apply_widget_island_placement(&mut self.settings, wid, None) {
            self.auto_save(cx);
        } else {
            cx.notify();
        }
    }

    fn render_widget_placement_display_dropdown(
        &self,
        id: String,
        wid: &str,
        surface: WidgetPlacementSurface,
        current_targets: &WidgetPlacementTargets,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let current_target = match surface {
            WidgetPlacementSurface::Dock => &current_targets.dock,
            WidgetPlacementSurface::DynamicIsland => &current_targets.island,
            WidgetPlacementSurface::Both => &current_targets.dock,
        };
        let current_display = widget_placement_display(current_target);
        let current_scope = widget_placement_scope_label(
            current_target,
            &self.display_monitors,
            &self.display_friendly_names,
        );
        let current_is_multi = current_scope.is_some();
        let display_choices = widget_placement_display_choices(
            &self.display_monitors,
            &self.display_friendly_names,
            current_display,
        );
        let display_label = current_scope.unwrap_or_else(|| {
            display_choices
                .iter()
                .find(|(target, _)| match (current_display, target.as_deref()) {
                    (None, None) => true,
                    (Some(current), Some(target)) => widget_placement_matches(current, target),
                    _ => false,
                })
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| loc::t(loc::Key::DynamicIslandAllDisplays).to_owned())
        });
        let display_options = display_choices
            .into_iter()
            .map(|(display, label)| {
                let selected = !current_is_multi
                    && match (current_display, display.as_deref()) {
                        (None, None) => true,
                        (Some(current), Some(target)) => widget_placement_matches(current, target),
                        _ => false,
                    };
                let mut next_targets = current_targets.clone();
                let next_target = widget_placement_target(display.as_deref());
                match surface {
                    WidgetPlacementSurface::Dock => next_targets.dock = next_target,
                    WidgetPlacementSurface::DynamicIsland => next_targets.island = next_target,
                    WidgetPlacementSurface::Both => {}
                }
                let target = join_widget_placement_targets(&next_targets);
                let entity = cx.entity().downgrade();
                let wid = wid.to_owned();
                DropdownOption {
                    label: SharedString::from(label),
                    flag_path: None,
                    glyph: None,
                    selected,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let placement_target = target.clone();
                        let _ = entity.update(app, |this, cx| {
                            this.apply_widget_placement_choice(&wid, placement_target, cx);
                        });
                    }),
                }
            })
            .collect();
        let mut control = div().flex().flex_col().gap(px(2.0));
        if current_targets.dock != WidgetPlacementTarget::Disabled
            && current_targets.island != WidgetPlacementTarget::Disabled
        {
            control = control.child(
                div()
                    .text_size(px(fonts::scaled_role_size(
                        opentaskbar_design::tokens::TypeRole::Metadata,
                    )))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgba(t.text_secondary))
                    .child(widget_placement_surface_label(surface)),
            );
        }
        control.child(self.make_dropdown_labeled(id, display_label, t, display_options, cx))
    }

    /// Widget placement control used by the central Widgets page.
    pub(crate) fn render_period_progress_drawer(
        &self,
        wid: &'static str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use opentaskbar_core::settings::PeriodProgressChipMode;
        let current = self.settings.period_progress_chip_mode(wid);
        let modes = [
            (
                "both",
                PeriodProgressChipMode::Both,
                "PeriodProgressChipModeBoth",
            ),
            (
                "bar",
                PeriodProgressChipMode::Bar,
                "PeriodProgressChipModeBar",
            ),
            (
                "percent",
                PeriodProgressChipMode::Percent,
                "PeriodProgressChipModePercent",
            ),
        ];
        let selected = modes
            .iter()
            .position(|(_, mode, _)| *mode == current)
            .unwrap_or_default();
        let select = cx.listener(move |this, index: &usize, _, cx| {
            let Some(&(_, mode, _)) = modes.get(*index) else {
                return;
            };
            if this.settings.period_progress_chip_mode(wid) != mode {
                this.settings.set_period_progress_chip_mode(wid, mode);
                this.auto_save(cx);
                cx.notify();
            }
        });
        let control = segmented_item(
            t,
            self.resolve_is_dark(),
            loc::t(loc::Key::PeriodProgressChipMode),
            self.switch_focus_handle(
                &SharedString::from(format!("period-progress-mode-{wid}")).into(),
                cx,
            ),
            selected,
            modes.map(|(slug, _, key)| {
                (
                    SharedString::from(format!("period-progress-mode-{wid}-{slug}")),
                    loc::t(key),
                )
            }),
            move |index, win, app| select(&index, win, app),
        );
        let mut rows = self.chip_look_rows(wid, t, cx);
        rows.push(self.setting_row(
            Some("PeriodProgressChipMode"),
            t,
            Some("\u{E916}"),
            loc::t(loc::Key::PeriodProgressChipMode),
            None,
            control,
            SettingRowLayout::Inline,
        ));
        rows
    }

    /// Widget placement control used by the central Widgets page.
    pub(crate) fn render_widget_placement_dropdown(
        &self,
        id: String,
        wid: &str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current_placement = self
            .settings
            .dynamic_island_placements
            .iter()
            .find(|(k, _)| dynamic_island::same_widget_id(k, wid))
            .map(|(_, v)| v.clone());
        let current_targets = split_widget_placement_targets(current_placement.as_deref());
        let current_surface = widget_placement_surface_for_targets(&current_targets);
        let surface_options = [
            WidgetPlacementSurface::Dock,
            WidgetPlacementSurface::DynamicIsland,
            WidgetPlacementSurface::Both,
        ]
        .into_iter()
        .map(|surface| {
            let next_targets = widget_placement_targets_for_surface(&current_targets, surface);
            let target = join_widget_placement_targets(&next_targets);
            let selected = surface == current_surface;
            let entity = cx.entity().downgrade();
            let wid = wid.to_owned();
            DropdownOption {
                label: SharedString::from(widget_placement_surface_label(surface)),
                flag_path: None,
                glyph: None,
                selected,
                on_select: std::rc::Rc::new(move |_win, app| {
                    let placement_target = target.clone();
                    let _ = entity.update(app, |this, cx| {
                        this.apply_widget_placement_choice(&wid, placement_target, cx);
                    });
                }),
            }
        })
        .collect();

        let mut display_controls = div().flex().flex_wrap().items_end().gap(px(6.0));
        if current_surface == WidgetPlacementSurface::Both {
            display_controls = display_controls
                .child(self.render_widget_placement_display_dropdown(
                    format!("{id}-dock-display"),
                    wid,
                    WidgetPlacementSurface::Dock,
                    &current_targets,
                    t,
                    cx,
                ))
                .child(self.render_widget_placement_display_dropdown(
                    format!("{id}-island-display"),
                    wid,
                    WidgetPlacementSurface::DynamicIsland,
                    &current_targets,
                    t,
                    cx,
                ));
        } else {
            display_controls =
                display_controls.child(self.render_widget_placement_display_dropdown(
                    format!("{id}-display"),
                    wid,
                    current_surface,
                    &current_targets,
                    t,
                    cx,
                ));
        }

        div()
            .flex()
            .flex_wrap()
            .items_end()
            .gap(px(6.0))
            .child(self.make_dropdown_labeled(
                format!("{id}-surface"),
                widget_placement_surface_label(current_surface),
                t,
                surface_options,
                cx,
            ))
            .child(display_controls)
            .into_any_element()
    }

    /// Per-widget density control used by the central Widgets page when the density scope is
    /// per-widget. `Auto` follows the current global density.
    pub(crate) fn render_widget_density_dropdown(
        &self,
        wid: &str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let canonical = settings::canonical_widget_setting_id(wid);
        let current = read_density_override(&self.settings, &canonical);
        let canonical_for_write = canonical;
        self.enum_dropdown(
            format!("widget-density-{wid}"),
            t,
            vec![
                (
                    loc::t(loc::Key::WidgetDensityFollowGlobal),
                    WidgetDensityMode::Auto,
                ),
                (
                    loc::t(loc::Key::WidgetDensityCompact),
                    WidgetDensityMode::Compact,
                ),
                (loc::t(loc::Key::WidgetDensityFull), WidgetDensityMode::Full),
            ],
            current,
            move |this, value, cx| {
                write_density_override(&mut this.settings, &canonical_for_write, value);
                this.auto_save(cx);
            },
            cx,
        )
        .into_any_element()
    }

    pub(crate) fn render_widget_shared_drawer_rows(
        &self,
        wid: &str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !self.settings.widget_density_per_widget() {
            return rows;
        }
        let density_control = self.render_widget_density_dropdown(wid, t, cx);
        let density_target = match wid {
            "clock" => Some("WidgetDensityOverrideClock"),
            "weather" => Some("WidgetDensityOverrideWeather"),
            "stats" => Some("WidgetDensityOverrideStats"),
            _ => None,
        };
        rows.push(if let Some(target_id) = density_target {
            self.setting_row(
                Some(target_id),
                t,
                Some("\u{E80A}"),
                loc::t(loc::Key::WidgetDensity),
                None,
                density_control,
                SettingRowLayout::Inline,
            )
        } else {
            self.setting_row(
                None,
                t,
                Some("\u{E80A}"),
                loc::t(loc::Key::WidgetDensity),
                Some(loc::t(loc::Key::SettingDescWidgetDensity).into()),
                density_control,
                SettingRowLayout::Inline,
            )
            .into_any_element()
        });

        rows
    }

    pub(crate) fn render_widget_inline_settings(
        &self,
        wid: &str,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(wid) = widgets::builtin_widget_id(wid) else {
            let mut rows = self.chip_look_rows(wid, t, cx);
            rows.extend(self.render_widget_shared_drawer_rows(wid, t, cx));
            return rows;
        };
        let mut rows: Vec<AnyElement> = match wid {
            "aiusage_claude" | "aiusage_codex" | "aiusage_opencode" | "aiusage_copilot"
            | "aiusage_deepseek" | "aiusage_kimi" | "aiusage_ollama" | "aiusage_openrouter"
            | "aiusage_cursor" => self.render_ai_provider_drawer(wid, t, window, cx),
            id if let Some(widget) = widgets::telemetry::DeveloperWidget::from_id(id) => {
                let mut rows = self.chip_look_rows(wid, t, cx);
                rows.extend(self.render_developer_drawer(widget, t, window, cx));
                rows
            }
            "dev_plausible" | "dev_datafast" | "dev_dub" => {
                let mut rows = self.chip_look_rows(wid, t, cx);
                rows.extend(self.render_analytics_provider_drawer(wid, t, window, cx));
                rows
            }
            "social_youtube" => {
                let mut rows = self.chip_look_rows(wid, t, cx);
                rows.extend(self.render_social_widget_drawer(wid, t, window, cx));
                rows
            }
            "social_twitch" | "social_kick" | "social_instagram" | "social_x" => {
                let mut rows = self.chip_look_rows(wid, t, cx);
                rows.extend(self.render_social_follower_drawer(wid, t, window, cx));
                rows
            }
            "dayprogress" | "weekprogress" | "monthprogress" | "yearprogress" => {
                self.render_period_progress_drawer(wid, t, cx)
            }
            "prayer" => {
                let mut rows = self.chip_look_rows(wid, t, cx);
                rows.extend(self.render_prayer_picker(t, window, cx));
                rows
            }
            "stopwatch" | "battery" | "quicksettings" | "keyboard" | "screenshot" => {
                self.chip_look_rows(wid, t, cx)
            }
            "email" => {
                let mut rows = self.chip_look_rows(wid, t, cx);
                rows.extend(self.render_email_drawer(t, window, cx));
                rows
            }
            "worldclock" => {
                let mut rows = self.chip_look_rows(wid, t, cx);
                rows.extend(self.render_worldclock_watchlist(t, cx));
                rows
            }
            "clock" => vec![
                self.clock_appearance_picker(t, cx),
                self.setting_row(
                    Some("CalendarRegion"),
                    t,
                    Some("\u{E787}"),
                    loc::t(loc::Key::CalendarRegion),
                    None,
                    {
                        use opentaskbar_core::settings::HolidayRegion;
                        self.enum_dropdown(
                            "calendar-region",
                            t,
                            vec![
                                (loc::t(loc::Key::CalendarSystem), HolidayRegion::System),
                                (
                                    loc::t(loc::Key::CalendarMainland),
                                    HolidayRegion::MainlandChina,
                                ),
                                (loc::t(loc::Key::CalendarHongKong), HolidayRegion::HongKong),
                                (loc::t(loc::Key::CalendarJapan), HolidayRegion::Japan),
                                (
                                    loc::t(loc::Key::CalendarSouthKorea),
                                    HolidayRegion::SouthKorea,
                                ),
                                (
                                    loc::t(loc::Key::CalendarSingapore),
                                    HolidayRegion::Singapore,
                                ),
                                (
                                    loc::t(loc::Key::CalendarUnitedStates),
                                    HolidayRegion::UnitedStates,
                                ),
                                (loc::t(loc::Key::CalendarFrance), HolidayRegion::France),
                                (loc::t(loc::Key::CalendarGermany), HolidayRegion::Germany),
                            ],
                            self.settings.calendar.region,
                            |this, region, cx| {
                                this.settings.calendar.region = region;
                                this.auto_save(cx);
                            },
                            cx,
                        )
                    },
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("CalendarFestivals"),
                    t,
                    None,
                    loc::t(loc::Key::CalendarFestivals),
                    None,
                    self.bool_switch(
                        "calendar-festivals",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.calendar.festivals,
                            field: |s| &mut s.calendar.festivals,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("CalendarLunar"),
                    t,
                    None,
                    loc::t(loc::Key::CalendarLunar),
                    None,
                    self.bool_switch(
                        "calendar-lunar",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.calendar.lunar,
                            field: |s| &mut s.calendar.lunar,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("CalendarTerms"),
                    t,
                    None,
                    loc::t(loc::Key::CalendarTerms),
                    None,
                    self.bool_switch(
                        "calendar-terms",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.calendar.terms,
                            field: |s| &mut s.calendar.terms,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("CalendarSchedule"),
                    t,
                    None,
                    loc::t(loc::Key::CalendarSchedule),
                    None,
                    self.bool_switch(
                        "calendar-schedule",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.calendar.schedule,
                            field: |s| &mut s.calendar.schedule,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("CalendarAutoUpdate"),
                    t,
                    None,
                    loc::t(loc::Key::CalendarAutoUpdate),
                    None,
                    self.bool_switch(
                        "calendar-auto-update",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.calendar.auto_update,
                            field: |s| &mut s.calendar.auto_update,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                {
                    let region =
                        widgets::telemetry::holidays::resolve(self.settings.calendar.region);
                    let report = self.holiday_reports.iter().find(|(r, _)| *r == region);
                    let description = if self.holiday_busy {
                        loc::t(loc::Key::QuickLoading).to_owned()
                    } else if let Some((_, report)) = report {
                        let coverage =
                            loc::t(loc::Key::CalendarCoverage.args(&[&report.years, &report.last]));
                        if report.failed {
                            format!("{} {coverage}", loc::t(loc::Key::UpdateFailed))
                        } else {
                            coverage
                        }
                    } else {
                        loc::t(loc::Key::CalendarUnsupported).to_owned()
                    };
                    self.setting_row(
                        Some("CalendarData"),
                        t,
                        None,
                        loc::t(loc::Key::CalendarData),
                        Some(description.into()),
                        button_with_state(
                            "calendar-check",
                            t,
                            loc::t(loc::Key::CheckForUpdates),
                            ButtonVariant::Secondary,
                            !self.isolated_preview && !self.holiday_busy && report.is_some(),
                            cx.listener(|this, _, _, cx| this.check_holidays(true, cx)),
                        ),
                        SettingRowLayout::Inline,
                    )
                },
                self.setting_row(
                    Some("ClockFormat24Hour"),
                    t,
                    Some("\u{E823}"),
                    loc::t(loc::Key::ClockFormat24Hour),
                    None,
                    self.bool_switch(
                        "sw-24h",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.clock_24_hour,
                            field: |s| &mut s.clock_24_hour,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("ClockShowSeconds"),
                    t,
                    Some("\u{E916}"),
                    loc::t(loc::Key::ClockShowSeconds),
                    None,
                    self.bool_switch(
                        "sw-seconds",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.clock_show_seconds,
                            field: |s| &mut s.clock_show_seconds,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("DateStyleDayShort"),
                    t,
                    Some("\u{E787}"),
                    loc::t(loc::Key::ClockDateStyleLabel),
                    None,
                    self.enum_dropdown(
                        "clock-date-style",
                        t,
                        vec![
                            (
                                loc::t(loc::Key::DateStyleDayShort),
                                ClockDateStyle::DayAndShortDate,
                            ),
                            (
                                loc::t(loc::Key::DateStyleShort),
                                ClockDateStyle::ShortDateOnly,
                            ),
                            (
                                loc::t(loc::Key::DateStyleMonthDayWeekday),
                                ClockDateStyle::MonthDayWeekday,
                            ),
                            (
                                loc::t(loc::Key::DateStyleNumeric),
                                ClockDateStyle::NumericDate,
                            ),
                            (loc::t(loc::Key::DateStyleHidden), ClockDateStyle::Hidden),
                        ],
                        self.settings.date_style,
                        |this, style, cx| {
                            this.settings.date_style = style;
                            this.auto_save(cx);
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("ClockDateLayout"),
                    t,
                    Some("\u{E8A1}"),
                    loc::t(loc::Key::ClockDateLayout),
                    None,
                    self.enum_dropdown(
                        "clock-date-layout",
                        t,
                        vec![
                            (
                                loc::t(loc::Key::ClockDateLayoutBeside),
                                ClockDateLayout::Beside,
                            ),
                            (
                                loc::t(loc::Key::ClockDateLayoutDateFirst),
                                ClockDateLayout::DateFirst,
                            ),
                            (
                                loc::t(loc::Key::ClockDateLayoutBelow),
                                ClockDateLayout::Below,
                            ),
                        ],
                        self.settings.clock_date_layout,
                        |this, layout, cx| {
                            this.settings.clock_date_layout = layout;
                            this.auto_save(cx);
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("ClockDateFormat"),
                    t,
                    Some("\u{E8BF}"),
                    loc::t(loc::Key::ClockDateFormat),
                    None,
                    self.enum_dropdown(
                        "clock-date-format",
                        t,
                        vec![
                            (loc::t(loc::Key::DateFormatSystem), ClockDateFormat::System),
                            (
                                loc::t(loc::Key::DateFormatDdMmYyyy),
                                ClockDateFormat::DdMmYyyy,
                            ),
                            (
                                loc::t(loc::Key::DateFormatYyyyMmDd),
                                ClockDateFormat::YyyyMmDd,
                            ),
                        ],
                        self.settings.date_format,
                        |this, fmt, cx| {
                            this.settings.date_format = fmt;
                            this.auto_save(cx);
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
            ],
            "weather" => {
                let mut weather_rows = vec![
                    self.weather_appearance_picker(t, cx),
                    self.weather_detail_mode_row(t, cx),
                ];
                weather_rows.extend(self.render_weather_picker(t, cx));
                weather_rows.extend(self.render_weather_extra_cities(t, window, cx));
                weather_rows.push(self.setting_row(
                    Some("WeatherCompactMode"),
                    t,
                    Some("\u{E753}"),
                    loc::t(loc::Key::WeatherCompactMode),
                    None,
                    self.bool_switch(
                        "sw-weather-compact",
                        t,
                        BoolSwitchBinding::Extra {
                            key: "WeatherCompactMode".into(),
                            default: false,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ));
                weather_rows
            }
            "stats" => self.stats_drawer_rows(t, cx),
            "bluetoothbattery" => {
                // Typed field is the single authority for the ignored list
                // (legacy `extra` copies are retired on load).
                let ignored_count = self.settings.ignored_wireless_devices.len();
                vec![
                    self.wireless_appearance_picker(t, cx),
                    self.setting_row(
                        Some("WirelessBatteryLowThreshold"),
                        t,
                        Some("\u{E850}"),
                        loc::t(loc::Key::WirelessBatteryAlertLabel),
                        None,
                        self.enum_dropdown(
                            "bt-low-threshold",
                            t,
                            low_threshold_options(loc::language()),
                            self.settings.wireless_battery_low_threshold,
                            |this, threshold, cx| {
                                this.settings.wireless_battery_low_threshold = threshold;
                                this.auto_save(cx);
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("WirelessBatteryPollSeconds"),
                        t,
                        Some("\u{E916}"),
                        loc::t(
                            loc::Key::WirelessBatteryPollInterval
                                .arg(&self.settings.wireless_battery_poll_seconds.to_string()),
                        ),
                        None,
                        self.enum_dropdown(
                            "bt-poll-interval",
                            t,
                            [15, 30, 60, 120, 300]
                                .into_iter()
                                .map(|secs| {
                                    (loc::t(loc::Key::SecondsValue.arg(&secs.to_string())), secs)
                                })
                                .collect(),
                            self.settings.wireless_battery_poll_seconds,
                            |this, secs, cx| {
                                this.settings.wireless_battery_poll_seconds = secs;
                                this.auto_save(cx);
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("WirelessBatteryListenOnly"),
                        t,
                        Some("\u{E702}"),
                        loc::t(loc::Key::WirelessBatteryListenOnly.arg(loc::t(
                            if self.settings.wireless_battery_listen_only {
                                "WirelessBatteryListenOnlyOn"
                            } else {
                                "WirelessBatteryListenOnlyOff"
                            },
                        ))),
                        None,
                        self.bool_switch(
                            "sw-bt-listen-only",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.wireless_battery_listen_only,
                                field: |s| &mut s.wireless_battery_listen_only,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("RestoreIgnoredDevices"),
                        t,
                        Some("\u{E777}"),
                        loc::t(loc::Key::RestoreIgnoredDevices),
                        None,
                        button_with_state(
                            "btn-bt-restore-ignored",
                            t,
                            if ignored_count > 0 {
                                loc::t(loc::Key::RestoreIgnoredCount.args(&[
                                    loc::t(loc::Key::WirelessBatteryRestoreAction),
                                    &ignored_count.to_string(),
                                ]))
                            } else {
                                loc::t(loc::Key::WirelessBatteryRestoreAction).to_owned()
                            },
                            ButtonVariant::Secondary,
                            ignored_count > 0,
                            cx.listener(|this, _, _, cx| {
                                this.settings.ignored_wireless_devices.clear();
                                this.auto_save(cx);
                            }),
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("WirelessMultiBrandEnabled"),
                        t,
                        Some("\u{E702}"),
                        loc::t(loc::Key::WirelessMultiBrandEnabled),
                        None,
                        self.bool_switch(
                            "sw-bt-multi-brand",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: self.settings.wireless_multi_brand_enabled(),
                                on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                    let next = !this.settings.wireless_multi_brand_enabled();
                                    this.settings.set_wireless_multi_brand_enabled(next);
                                    this.auto_save(cx);
                                }),
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                ]
            }
            "netspeed" => self.render_netspeed_drawer(t, cx),
            "storage" => self.storage_drawer_rows(t, cx),
            "media" => {
                let adaptive_on = self.settings.media_adaptive_background_enabled();
                let animated_on = self.settings.media_animated_gradient_enabled();
                let speed = self.settings.media_animation_speed();
                let intensity = self.settings.media_color_intensity();
                let pause_idle = self.settings.media_pause_animation_when_idle();
                let speed_label = if (speed - speed.round()).abs() < 1e-4 {
                    format!("{speed:.0}x")
                } else if ((speed * 10.0) - (speed * 10.0).round()).abs() < 1e-4 {
                    format!("{speed:.1}x")
                } else {
                    format!("{speed:.2}x")
                };
                let speed_ratio = ((speed - DockSettings::MEDIA_ANIMATION_SPEED_MIN)
                    / (DockSettings::MEDIA_ANIMATION_SPEED_MAX
                        - DockSettings::MEDIA_ANIMATION_SPEED_MIN))
                    as f32;
                let intensity_ratio = intensity as f32 / 100.0;

                let mut rows = self.render_media_appearance_controls(t, cx);
                rows.extend([
                    self.setting_row(
                        Some("MediaAdaptiveBackground"),
                        t,
                        Some("\u{E790}"),
                        loc::t(loc::Key::MediaAdaptiveBackground),
                        Some(loc::t(loc::Key::MediaAdaptiveBackgroundDescription).into()),
                        self.bool_switch(
                            "sw-media-adaptive-bg",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: adaptive_on,
                                on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                    let next = !this.settings.media_adaptive_background_enabled();
                                    this.settings.set_media_adaptive_background_enabled(next);
                                    this.auto_save(cx);
                                }),
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    disabled_hint_with_state(
                        SharedString::from("hint-drawer-0"),
                        t,
                        !adaptive_on,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::MediaAdaptiveBackground)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("MediaAnimatedGradient"),
                                t,
                                Some("\u{E945}"),
                                loc::t(loc::Key::MediaAnimatedGradient),
                                Some(loc::t(loc::Key::MediaAnimatedGradientDescription).into()),
                                self.bool_switch_with_state(
                                    "sw-media-animated-gradient",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: animated_on,
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            if !this.settings.media_adaptive_background_enabled() {
                                                return;
                                            }
                                            let next =
                                                !this.settings.media_animated_gradient_enabled();
                                            this.settings.set_media_animated_gradient_enabled(next);
                                            this.auto_save(cx);
                                        }),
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
                    disabled_hint_with_state(
                        SharedString::from("hint-drawer-1"),
                        t,
                        !adaptive_on || !animated_on,
                        DisabledReasons::from_reasons(
                            [
                                (!adaptive_on).then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::MediaAdaptiveBackground)),
                                    )
                                }),
                                (!animated_on).then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::MediaAnimatedGradient)),
                                    )
                                }),
                            ]
                            .into_iter()
                            .flatten(),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("MediaAnimationSpeed"),
                                t,
                                Some("\u{EC4A}"),
                                loc::t(loc::Key::MediaAnimationSpeed),
                                Some(loc::t(loc::Key::MediaAnimationSpeedDescription).into()),
                                self.setting_slider_with_state(
                                    "sl-media-anim-speed",
                                    t,
                                    enabled,
                                    speed_ratio,
                                    12,
                                    speed_label,
                                    |this, i, _, cx| {
                                        if !this.settings.media_adaptive_background_enabled()
                                            || !this.settings.media_animated_gradient_enabled()
                                        {
                                            return;
                                        }
                                        let next = DockSettings::MEDIA_ANIMATION_SPEED_MIN
                                            + (i as f64) * DockSettings::MEDIA_ANIMATION_SPEED_STEP;
                                        if (this.settings.media_animation_speed() - next).abs()
                                            > 1e-4
                                        {
                                            this.settings.set_media_animation_speed(next);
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
                    disabled_hint_with_state(
                        SharedString::from("hint-drawer-2"),
                        t,
                        !adaptive_on,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::MediaAdaptiveBackground)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("MediaColorIntensity"),
                                t,
                                Some("\u{E7B3}"),
                                loc::t(loc::Key::MediaColorIntensity),
                                Some(loc::t(loc::Key::MediaColorIntensityDescription).into()),
                                self.setting_slider_with_state(
                                    "sl-media-color-intensity",
                                    t,
                                    enabled,
                                    intensity_ratio,
                                    21,
                                    loc::t(loc::Key::Percent.arg(&intensity.to_string())),
                                    |this, i, _, cx| {
                                        if !this.settings.media_adaptive_background_enabled() {
                                            return;
                                        }
                                        let next =
                                            (i as u32) * DockSettings::MEDIA_COLOR_INTENSITY_STEP;
                                        if this.settings.media_color_intensity() != next {
                                            this.settings.set_media_color_intensity(next);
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
                    disabled_hint_with_state(
                        SharedString::from("hint-drawer-3"),
                        t,
                        !adaptive_on || !animated_on,
                        DisabledReasons::from_reasons(
                            [
                                (!adaptive_on).then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::MediaAdaptiveBackground)),
                                    )
                                }),
                                (!animated_on).then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::MediaAnimatedGradient)),
                                    )
                                }),
                            ]
                            .into_iter()
                            .flatten(),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("MediaPauseWhenIdle"),
                                t,
                                Some("\u{E769}"),
                                loc::t(loc::Key::MediaPauseWhenIdle),
                                Some(loc::t(loc::Key::MediaPauseWhenIdleDescription).into()),
                                self.bool_switch_with_state(
                                    "sw-media-pause-idle",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: pause_idle,
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            if !this.settings.media_adaptive_background_enabled()
                                                || !this.settings.media_animated_gradient_enabled()
                                            {
                                                return;
                                            }
                                            let next =
                                                !this.settings.media_pause_animation_when_idle();
                                            this.settings.set_media_pause_animation_when_idle(next);
                                            this.auto_save(cx);
                                        }),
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
                        Some("MediaWaveformEnabled"),
                        t,
                        Some("\u{E9D2}"),
                        loc::t(loc::Key::MediaWaveformEnabled),
                        None,
                        self.bool_switch(
                            "sw-media-waveform",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: self.settings.media_waveform_enabled(),
                                on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                    let next = !this.settings.media_waveform_enabled();
                                    this.settings.set_media_waveform_enabled(next);
                                    this.auto_save(cx);
                                }),
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("MediaLyricsEnabled"),
                        t,
                        Some("\u{E8D6}"),
                        loc::t(loc::Key::MediaLyricsEnabled),
                        None,
                        self.bool_switch(
                            "sw-media-lyrics",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: self.settings.media_lyrics_enabled(),
                                on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                    let next = !this.settings.media_lyrics_enabled();
                                    this.settings.set_media_lyrics_enabled(next);
                                    this.auto_save(cx);
                                }),
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("MediaLyricsPillEnabled"),
                        t,
                        Some("\u{E8A1}"),
                        loc::t(loc::Key::MediaLyricsPillEnabled),
                        None,
                        self.bool_switch(
                            "sw-media-lyrics-pill",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: self.settings.media_lyrics_pill_enabled(),
                                on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                    let next = !this.settings.media_lyrics_pill_enabled();
                                    this.settings.set_media_lyrics_pill_enabled(next);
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
                        Some("\u{ED1A}"),
                        loc::t(loc::Key::MediaHideWhenIdle),
                        Some(loc::t(loc::Key::MediaHideWhenIdleDescription).into()),
                        self.bool_switch(
                            "sw-media-hide-idle",
                            t,
                            BoolSwitchBinding::Extra {
                                key: widgets::MEDIA_HIDE_WHEN_IDLE_SETTING.into(),
                                default: false,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        Some("ResetMediaAmbient"),
                        t,
                        Some("\u{E777}"),
                        loc::t(loc::Key::ResetDefaults),
                        None,
                        button(
                            "btn-reset-media-ambient",
                            t,
                            loc::t(loc::Key::Reset),
                            ButtonVariant::Secondary,
                            cx.listener(|this, _, _, cx| {
                                this.settings.reset_media_ambient_settings();
                                this.settings.reset_media_style_settings();
                                this.auto_save(cx);
                            }),
                        ),
                        SettingRowLayout::Inline,
                    ),
                ]);
                rows
            }
            "audio" => vec![
                self.setting_row(
                    Some("WheelVolume"),
                    t,
                    Some("\u{E767}"),
                    loc::t(loc::Key::WheelVolume),
                    Some(loc::t(loc::Key::WheelVolumeDescription).into()),
                    self.bool_switch(
                        "sw-audio-wheel-volume",
                        t,
                        BoolSwitchBinding::Extra {
                            key: widgets::AUDIO_WHEEL_VOLUME_SETTING.into(),
                            default: true,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    None,
                    t,
                    Some("\u{E767}"),
                    loc::t(loc::Key::VolumeWheelStep),
                    None,
                    self.number_stepper_with_suffix(
                        "audio-wheel-step",
                        t,
                        widgets::volume_wheel_step(&self.settings) as i32,
                        "%",
                        1,
                        widgets::VOLUME_WHEEL_STEP_MAX as i32,
                        1,
                        |s| widgets::volume_wheel_step(s) as i32,
                        |s, value| {
                            widgets::set_setting(
                                s,
                                widgets::VOLUME_WHEEL_STEP_SETTING,
                                serde_json::json!(value),
                            );
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            ],
            "brightness" => vec![
                self.setting_row(
                    Some("BrightnessUnison"),
                    t,
                    Some("\u{E71B}"),
                    loc::t(loc::Key::BrightnessUnison),
                    Some(loc::t(loc::Key::BrightnessUnisonDescription).into()),
                    self.bool_switch(
                        "sw-brightness-unison",
                        t,
                        BoolSwitchBinding::Custom {
                            checked: self.settings.brightness_unison(),
                            on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                let next = !this.settings.brightness_unison();
                                this.settings.set_brightness_unison(next);
                                this.auto_save(cx);
                            }),
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("BrightnessShowPercent"),
                    t,
                    Some("\u{E706}"),
                    loc::t(loc::Key::BrightnessShowPercent),
                    Some(loc::t(loc::Key::BrightnessShowPercentDescription).into()),
                    self.bool_switch(
                        "sw-brightness-show-percent",
                        t,
                        BoolSwitchBinding::Custom {
                            checked: self.settings.brightness_show_percent(),
                            on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                let next = !this.settings.brightness_show_percent();
                                this.settings.set_brightness_show_percent(next);
                                this.auto_save(cx);
                            }),
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("BrightnessWheelEnabled"),
                    t,
                    Some("\u{E962}"),
                    loc::t(loc::Key::BrightnessWheel),
                    Some(loc::t(loc::Key::BrightnessWheelDescription).into()),
                    self.bool_switch(
                        "sw-brightness-wheel-enabled",
                        t,
                        BoolSwitchBinding::Custom {
                            checked: self.settings.brightness_wheel_enabled(),
                            on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                let next = !this.settings.brightness_wheel_enabled();
                                this.settings.set_brightness_wheel_enabled(next);
                                this.auto_save(cx);
                            }),
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("BrightnessWheelStep"),
                    t,
                    Some("\u{E706}"),
                    loc::t(loc::Key::BrightnessWheelStep),
                    None,
                    self.number_stepper_with_suffix(
                        "brightness-wheel-step",
                        t,
                        self.settings.brightness_wheel_step() as i32,
                        "%",
                        DockSettings::BRIGHTNESS_WHEEL_STEP_MIN as i32,
                        DockSettings::BRIGHTNESS_WHEEL_STEP_MAX as i32,
                        1,
                        |s| s.brightness_wheel_step() as i32,
                        |s, value| {
                            s.set_brightness_wheel_step(
                                u32::try_from(value)
                                    .unwrap_or(DockSettings::BRIGHTNESS_WHEEL_STEP_DEFAULT),
                            );
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
            ],
            "focus" => {
                let rows = vec![
                    self.setting_row(
                        Some("FocusMinutes"),
                        t,
                        Some("\u{E7C8}"),
                        loc::t(loc::Key::FocusMinutesLabel),
                        None,
                        self.number_stepper(
                            "focus-minutes",
                            t,
                            self.settings.focus_minutes,
                            1,
                            FOCUS_MINUTES_MAX,
                            |s| s.focus_minutes,
                            |s, value| s.focus_minutes = value,
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("FocusBreakMinutes"),
                        t,
                        Some("\u{E7C8}"),
                        loc::t(loc::Key::FocusBreakMinutesLabel),
                        None,
                        self.number_stepper(
                            "focus-break-minutes",
                            t,
                            self.settings.focus_break_minutes,
                            1,
                            FOCUS_BREAK_MINUTES_MAX,
                            |s| s.focus_break_minutes,
                            |s, value| s.focus_break_minutes = value,
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("FocusSessions"),
                        t,
                        Some("\u{E7C8}"),
                        loc::t(loc::Key::FocusSessionsLabel),
                        None,
                        self.number_stepper(
                            "focus-sessions",
                            t,
                            self.settings.focus_sessions,
                            1,
                            FOCUS_SESSIONS_MAX,
                            |s| s.focus_sessions,
                            |s, value| s.focus_sessions = value,
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                ];
                let mut looks = self.chip_look_rows(wid, t, cx);
                looks.extend(rows);
                looks
            }
            "twitch" => {
                let current = widgets::twitch_channels(&self.settings);
                let placeholder = if current.is_empty() {
                    loc::t(loc::Key::TwitchChannelsPlaceholder).to_owned()
                } else {
                    current.join(", ")
                };
                let can_save = !self
                    .text_field_ref(ActiveTextField::WidgetInput(
                        widgets::TWITCH_CHANNELS_SETTING,
                    ))
                    .0
                    .trim()
                    .is_empty();
                let can_clear = !current.is_empty();
                let controls = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(6.0))
                    .child(self.render_widget_text_field(
                        widgets::TWITCH_CHANNELS_SETTING,
                        placeholder,
                        false,
                        t,
                        window,
                        cx,
                    ))
                    .child(button_with_state(
                        SharedString::from("twitch-save"),
                        t,
                        loc::t(loc::Key::TwitchSave),
                        ButtonVariant::Primary,
                        can_save,
                        cx.listener(|this, _, _, cx| {
                            let raw = this
                                .text_field_ref(ActiveTextField::WidgetInput(
                                    widgets::TWITCH_CHANNELS_SETTING,
                                ))
                                .0
                                .to_owned();
                            let channels = widgets::telemetry::twitch_channels_from_value(Some(
                                &serde_json::json!(raw),
                            ));
                            widgets::set_setting(
                                &mut this.settings,
                                widgets::TWITCH_CHANNELS_SETTING,
                                serde_json::json!(channels),
                            );
                            this.widget_input_buffers.remove("TwitchChannels");
                            this.widget_input_selections.remove("TwitchChannels");
                            this.auto_save(cx);
                        }),
                    ))
                    .child(button_with_state(
                        SharedString::from("twitch-clear"),
                        t,
                        loc::t(loc::Key::TwitchClear),
                        ButtonVariant::Secondary,
                        can_clear,
                        cx.listener(|this, _, _, cx| {
                            widgets::set_setting(
                                &mut this.settings,
                                widgets::TWITCH_CHANNELS_SETTING,
                                serde_json::json!([]),
                            );
                            this.widget_input_buffers.remove("TwitchChannels");
                            this.widget_input_selections.remove("TwitchChannels");
                            this.auto_save(cx);
                        }),
                    ));
                vec![self.setting_row(
                    Some("TwitchChannels"),
                    t,
                    Some("\u{E7C4}"),
                    loc::t(loc::Key::TwitchChannelsLabel),
                    Some(loc::t(loc::Key::SettingDescTwitchChannels).into()),
                    controls,
                    SettingRowLayout::Inline,
                )]
            }
            "quicknotes" => vec![
                self.setting_row(
                    None,
                    t,
                    Some("\u{E8A5}"),
                    loc::t(loc::Key::QuickNotesShowTitle),
                    Some(loc::t(loc::Key::QuickNotesShowTitleDescription).into()),
                    self.bool_switch(
                        "sw-quicknotes-show-title",
                        t,
                        BoolSwitchBinding::Extra {
                            key: "QuickNotesShowTitle".into(),
                            default: true,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            ],
            "filedrop" => vec![
                self.setting_row(
                    None,
                    t,
                    Some("\u{E9E9}"),
                    loc::t(loc::Key::ShelfMaxItems),
                    Some(loc::t(loc::Key::FileDropMaxItemsDescription).into()),
                    self.number_stepper(
                        "filedrop-max-items",
                        t,
                        self.settings.shelf_max_items() as i32,
                        4,
                        32,
                        |s| s.shelf_max_items() as i32,
                        |s, value| s.set_shelf_max_items(value.clamp(4, 32) as usize),
                        cx,
                    ),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
                self.setting_row(
                    None,
                    t,
                    Some("\u{E73A}"),
                    loc::t(loc::Key::FileDropConfirmClear),
                    Some(loc::t(loc::Key::FileDropConfirmClearDescription).into()),
                    self.bool_switch(
                        "sw-filedrop-confirm-clear",
                        t,
                        BoolSwitchBinding::Extra {
                            key: "ShelfConfirmClear".into(),
                            default: true,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            ],
            "clipboardhistory" => {
                let excluded_apps = self.settings.clipboard_excluded_apps();
                let excluded_summary = if excluded_apps.is_empty() {
                    loc::t(loc::Key::ClipboardExcludedAppsDescription).to_owned()
                } else {
                    format!(
                        "{}: {}",
                        loc::t(loc::Key::ClipboardExcludedAppsDescription).to_owned(),
                        excluded_apps.join(", ")
                    )
                };
                vec![
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8C8}"),
                        loc::t(loc::Key::ClipboardCollection),
                        Some(loc::t(loc::Key::ClipboardConsentBody).into()),
                        self.bool_switch(
                            "sw-clipboard-history-collection",
                            t,
                            BoolSwitchBinding::Extra {
                                key: "ClipboardHistoryEnabled".into(),
                                default: false,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8D7}"),
                        loc::t(loc::Key::ClipboardRetention),
                        Some(loc::t(loc::Key::ClipboardRetentionDescription).into()),
                        self.number_stepper_with_suffix(
                            "clipboard-retention-days",
                            t,
                            self.settings.clipboard_retention_days() as i32,
                            loc::t(loc::Key::ClipboardDaysSuffix),
                            1,
                            30,
                            1,
                            |s| s.clipboard_retention_days() as i32,
                            |s, value| s.set_clipboard_retention_days(value.clamp(1, 30) as u32),
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E9D2}"),
                        loc::t(loc::Key::ClipboardMaxItems),
                        Some(loc::t(loc::Key::ClipboardMaxItemsDescription).into()),
                        self.number_stepper(
                            "clipboard-max-items",
                            t,
                            self.settings.clipboard_max_items() as i32,
                            5,
                            50,
                            |s| s.clipboard_max_items() as i32,
                            |s, value| s.set_clipboard_max_items(value.clamp(5, 50) as usize),
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8D7}"),
                        loc::t(loc::Key::ClipboardExcludedApps),
                        Some(excluded_summary.into()),
                        button(
                            "clipboard-excluded-apps-manage",
                            t,
                            loc::t(loc::Key::ClipboardManageExcludedApps),
                            ButtonVariant::Secondary,
                            cx.listener(|_this, _, _, cx| {
                                let title = loc::t(loc::Key::ClipboardSelectExcludedApp);
                                let filter_name = loc::t(loc::Key::Application);
                                run_modal_then(
                                    cx,
                                    move || prompt::open_file(title, filter_name, "*.exe"),
                                    |this, picked, cx| {
                                        let Some(name) = picked
                                            .and_then(|path| {
                                                path.file_name().map(|name| name.to_owned())
                                            })
                                            .and_then(|name| name.to_str().map(str::to_owned))
                                        else {
                                            return;
                                        };
                                        let mut excluded = this.settings.clipboard_excluded_apps();
                                        if let Some(index) = excluded
                                            .iter()
                                            .position(|app| app.eq_ignore_ascii_case(&name))
                                        {
                                            excluded.remove(index);
                                        } else {
                                            excluded.push(name);
                                        }
                                        this.settings.set_clipboard_excluded_apps(excluded);
                                        this.auto_save(cx);
                                    },
                                );
                            }),
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                ]
            }
            "currency" => {
                if !self.isolated_preview {
                    widgets::telemetry::ensure_currency_catalog_loaded();
                }
                let (catalog_status, mut currencies) =
                    widgets::telemetry::currency_catalog_snapshot();
                let base = self.settings.currency_base();
                let quote = self.settings.currency_quote();
                for code in [&base, &quote] {
                    if !code.is_empty() && !currencies.iter().any(|c| c == code) {
                        currencies.push(code.clone());
                    }
                }
                currencies.sort();
                let base_index = currencies
                    .iter()
                    .position(|code| *code == base && *code != quote)
                    .or_else(|| currencies.iter().position(|code| *code != quote))
                    .unwrap_or(0);
                let quote_index = currencies
                    .iter()
                    .position(|code| *code == quote && *code != base)
                    .or_else(|| currencies.iter().position(|code| *code != base))
                    .unwrap_or(0);
                let currency_options = |except: &str| {
                    currencies
                        .iter()
                        .enumerate()
                        .filter(|(_, code)| code.as_str() != except)
                        .map(|(index, code)| (code.clone(), index))
                        .collect::<Vec<_>>()
                };
                let base_codes = currencies.clone();
                let quote_codes = currencies.clone();
                let mut base_controls =
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(self.enum_dropdown(
                            "currency-base",
                            t,
                            currency_options(&quote),
                            base_index,
                            move |this, index, cx| {
                                if let Some(code) = base_codes.get(index) {
                                    this.settings.set_currency_base(code.clone());
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ));
                if catalog_status == widgets::telemetry::SymbolCatalogStatus::Failed {
                    base_controls = base_controls.child(button(
                        "btn-currency-catalog-retry",
                        t,
                        loc::t(loc::Key::AiUsageRefresh),
                        ButtonVariant::Secondary,
                        cx.listener(|_, _, _, cx| {
                            widgets::telemetry::reload_currency_catalog();
                            cx.notify();
                        }),
                    ));
                }
                let mut rows = vec![
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8C7}"),
                        loc::t(loc::Key::CurrencyBase),
                        (catalog_status == widgets::telemetry::SymbolCatalogStatus::Loading)
                            .then(|| SharedString::from(loc::t(loc::Key::CurrencyLoading))),
                        base_controls,
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8C7}"),
                        loc::t(loc::Key::CurrencyQuote),
                        None,
                        self.enum_dropdown(
                            "currency-quote",
                            t,
                            currency_options(&base),
                            quote_index,
                            move |this, index, cx| {
                                if let Some(code) = quote_codes.get(index) {
                                    this.settings.set_currency_quote(code.clone());
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                ];
                rows.extend(self.render_currency_extra_pairs(&currencies, t, cx));
                rows.extend([
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E895}"),
                        loc::t(loc::Key::CurrencyRefresh),
                        Some(loc::t(loc::Key::CurrencyRefreshDescription).into()),
                        self.enum_dropdown(
                            "currency-refresh",
                            t,
                            [15_u32, 30, 60, 120]
                                .into_iter()
                                .map(|minutes| {
                                    (
                                        loc::t(
                                            loc::Key::CurrencyRefreshEvery
                                                .arg(&minutes.to_string()),
                                        ),
                                        minutes,
                                    )
                                })
                                .collect(),
                            self.settings.currency_refresh_minutes(),
                            |this, minutes, cx| {
                                this.settings.set_currency_refresh_minutes(minutes);
                                this.auto_save(cx);
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E73E}"),
                        loc::t(loc::Key::CurrencyShowChange),
                        Some(loc::t(loc::Key::CurrencyShowChangeDescription).into()),
                        self.bool_switch(
                            "sw-currency-show-change",
                            t,
                            BoolSwitchBinding::Extra {
                                key: "CurrencyShowChange".into(),
                                default: true,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                ]);
                rows
            }
            "crypto" => {
                if !self.isolated_preview {
                    widgets::telemetry::ensure_crypto_catalog_loaded();
                }
                let (catalog_status, catalog) = widgets::telemetry::crypto_catalog_snapshot();
                let watchlist = self.settings.crypto_watchlist();
                let quote = self.settings.crypto_quote();
                let mut quotes = catalog.quotes.clone();
                if !quote.is_empty() && !quotes.iter().any(|q| q == &quote) {
                    quotes.insert(0, quote.clone());
                }
                let mut available_assets: Vec<String> = catalog.assets_for_quote(&quote).to_vec();
                for sym in &watchlist {
                    if !available_assets.iter().any(|a| a == sym) {
                        available_assets.insert(0, sym.clone());
                    }
                }
                let watchlist_summary = if watchlist.len() > 2 {
                    loc::t(loc::Key::CryptoWatchlistSelected.arg(&watchlist.len().to_string()))
                } else {
                    watchlist.join(", ")
                };
                let entity = cx.entity().downgrade();
                let watchlist_options = available_assets
                    .into_iter()
                    .map(|symbol| {
                        let selected = watchlist.iter().any(|item| item == &symbol);
                        let entity = entity.clone();
                        let selected_symbol = symbol.clone();
                        DropdownOption {
                            label: SharedString::from(symbol),
                            flag_path: None,
                            glyph: None,
                            selected,
                            on_select: std::rc::Rc::new(move |_win, app| {
                                let selected_symbol = selected_symbol.clone();
                                let _ = entity.update(app, |this, cx| {
                                    this.open_dropdown = None;
                                    let mut watchlist = this.settings.crypto_watchlist();
                                    let changed = if let Some(index) =
                                        watchlist.iter().position(|item| item == &selected_symbol)
                                    {
                                        if watchlist.len() > 1 {
                                            watchlist.remove(index);
                                            true
                                        } else {
                                            false
                                        }
                                    } else if watchlist.len()
                                        < opentaskbar_core::settings::MAX_CRYPTO_WATCHLIST
                                    {
                                        watchlist.push(selected_symbol);
                                        true
                                    } else {
                                        false
                                    };
                                    if changed {
                                        this.settings.set_crypto_watchlist(watchlist);
                                        this.auto_save(cx);
                                    }
                                    cx.notify();
                                });
                            }),
                        }
                    })
                    .collect();
                let quote_index = quotes
                    .iter()
                    .position(|option| option == &quote)
                    .unwrap_or(0);
                let mut watchlist_controls =
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(self.make_dropdown_labeled(
                            "crypto-watchlist",
                            SharedString::from(watchlist_summary),
                            t,
                            watchlist_options,
                            cx,
                        ));
                if catalog_status == widgets::telemetry::SymbolCatalogStatus::Failed {
                    watchlist_controls = watchlist_controls.child(button(
                        "btn-crypto-catalog-retry",
                        t,
                        loc::t(loc::Key::AiUsageRefresh),
                        ButtonVariant::Secondary,
                        cx.listener(|_, _, _, cx| {
                            widgets::telemetry::reload_crypto_catalog();
                            cx.notify();
                        }),
                    ));
                }
                let catalog_desc = match catalog_status {
                    widgets::telemetry::SymbolCatalogStatus::Loading => {
                        Some(SharedString::from(loc::t(loc::Key::CryptoLoading)))
                    }
                    widgets::telemetry::SymbolCatalogStatus::Failed => {
                        Some(SharedString::from(loc::t(loc::Key::CryptoFailed)))
                    }
                    _ => None,
                };
                vec![
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E945}"),
                        loc::t(loc::Key::CryptoWatchlist),
                        catalog_desc,
                        watchlist_controls,
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E8C7}"),
                        loc::t(loc::Key::CryptoQuote),
                        None,
                        self.enum_dropdown(
                            "crypto-quote",
                            t,
                            quotes
                                .iter()
                                .cloned()
                                .enumerate()
                                .map(|(index, value)| (value, index))
                                .collect(),
                            quote_index,
                            move |this, index, cx| {
                                if let Some(quote) = quotes.get(index) {
                                    this.settings.set_crypto_quote(quote.clone());
                                    this.auto_save(cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E895}"),
                        loc::t(loc::Key::CryptoRefresh),
                        Some(loc::t(loc::Key::CryptoRefreshDescription).into()),
                        self.enum_dropdown(
                            "crypto-refresh",
                            t,
                            [5_u32, 15, 30, 60]
                                .into_iter()
                                .map(|minutes| {
                                    (
                                        loc::t(loc::Key::MinutesShort.arg(&minutes.to_string())),
                                        minutes,
                                    )
                                })
                                .collect(),
                            self.settings.crypto_refresh_minutes(),
                            |this, minutes, cx| {
                                this.settings.set_crypto_refresh_minutes(minutes);
                                this.auto_save(cx);
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        None,
                        t,
                        Some("\u{E823}"),
                        loc::t(loc::Key::CryptoPeriod),
                        Some(loc::t(loc::Key::CryptoPeriodDescription).into()),
                        self.enum_dropdown(
                            "crypto-period",
                            t,
                            [
                                (loc::t(loc::Key::CryptoPeriodHour), 1_u32),
                                (loc::t(loc::Key::CryptoPeriodDay), 24),
                                (loc::t(loc::Key::CryptoPeriodWeek), 168),
                            ]
                            .to_vec(),
                            self.settings.crypto_period_hours(),
                            |this, period, cx| {
                                this.settings.set_crypto_period_hours(period);
                                this.auto_save(cx);
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                ]
            }
            "gitstatus" => self.render_git_status_drawer(t, cx),
            "githubactivity" => self.render_github_activity_drawer(t, window, cx),
            "stockmarket" => self.render_stock_market_drawer(t, window, cx),
            "awake" => {
                let options = opentaskbar_core::settings::AWAKE_DURATION_PRESETS
                    .iter()
                    .map(|&minutes| {
                        let label = if minutes == 0 {
                            loc::t(loc::Key::AwakeIndefinite).to_owned()
                        } else {
                            widgets::awake::duration_label(u64::from(minutes))
                        };
                        (label, minutes)
                    })
                    .collect();
                vec![
                    self.setting_row(
                        Some("AwakeKeepDisplay"),
                        t,
                        Some("\u{E7F4}"),
                        loc::t(loc::Key::AwakeKeepDisplay),
                        None,
                        self.bool_switch(
                            "sw-awake-display",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.awake_keep_display,
                                field: |s| &mut s.awake_keep_display,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("AwakeDefaultMinutes"),
                        t,
                        Some(widgets::awake::AWAKE_GLYPH_STR),
                        loc::t(loc::Key::AwakeDefaultDuration),
                        None,
                        self.enum_dropdown(
                            "awake-default-minutes",
                            t,
                            options,
                            self.settings.awake_default_minutes,
                            |view, minutes, cx| {
                                view.settings.awake_default_minutes = minutes;
                                view.auto_save(cx);
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                ]
            }
            "powermode" => {
                let mut rows = Vec::new();
                if opentaskbar_core::settings::PowerModeAppearance::ALL.len() > 1 {
                    rows.push(self.power_mode_appearance_picker(t, cx));
                }
                rows.push(self.setting_row(
                    Some("PowerModeLabelMode"),
                    t,
                    Some("\u{E8D2}"),
                    loc::t("PowerModeLabelMode"),
                    None,
                    self.enum_dropdown(
                        "power-mode-label-mode",
                        t,
                        vec![
                            (
                                loc::t("PowerModeLabelModeShort"),
                                opentaskbar_core::settings::PowerModeLabelMode::Short,
                            ),
                            (
                                loc::t("PowerModeLabelModeFull"),
                                opentaskbar_core::settings::PowerModeLabelMode::Full,
                            ),
                            (
                                loc::t("PowerModeLabelModePlan"),
                                opentaskbar_core::settings::PowerModeLabelMode::Plan,
                            ),
                        ],
                        self.settings.power_mode_label_mode.resolved(),
                        |this, mode, cx| {
                            this.settings.power_mode_label_mode = mode;
                            this.auto_save(cx);
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ));
                rows.push(self.setting_row(
                    Some("PowerModeColorEmphasis"),
                    t,
                    Some("\u{E790}"),
                    loc::t("PowerModeColorEmphasis"),
                    None,
                    self.bool_switch(
                        "sw-power-mode-emphasis",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.power_mode_color_emphasis,
                            field: |s| &mut s.power_mode_color_emphasis,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ));
                rows
            }
            "screentime" => self.render_screen_time_drawer(t, cx),
            "kick" => {
                let current = widgets::kick_channels(&self.settings);
                let placeholder = if current.is_empty() {
                    loc::t(loc::Key::KickChannelsPlaceholder).to_owned()
                } else {
                    current.join(", ")
                };
                let can_save = !self
                    .text_field_ref(ActiveTextField::WidgetInput(widgets::KICK_CHANNELS_SETTING))
                    .0
                    .trim()
                    .is_empty();
                let can_clear = !current.is_empty();
                let controls = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(6.0))
                    .child(self.render_widget_text_field(
                        widgets::KICK_CHANNELS_SETTING,
                        placeholder,
                        false,
                        t,
                        window,
                        cx,
                    ))
                    .child(button_with_state(
                        SharedString::from("kick-save"),
                        t,
                        loc::t(loc::Key::KickSave),
                        ButtonVariant::Primary,
                        can_save,
                        cx.listener(|this, _, _, cx| {
                            let raw = this
                                .text_field_ref(ActiveTextField::WidgetInput(
                                    widgets::KICK_CHANNELS_SETTING,
                                ))
                                .0
                                .to_owned();
                            let channels = widgets::telemetry::kick_channels_from_value(Some(
                                &serde_json::json!(raw),
                            ));
                            widgets::set_setting(
                                &mut this.settings,
                                widgets::KICK_CHANNELS_SETTING,
                                serde_json::json!(channels),
                            );
                            this.widget_input_buffers
                                .remove(widgets::KICK_CHANNELS_SETTING);
                            this.widget_input_selections
                                .remove(widgets::KICK_CHANNELS_SETTING);
                            this.auto_save(cx);
                        }),
                    ))
                    .child(button_with_state(
                        SharedString::from("kick-clear"),
                        t,
                        loc::t(loc::Key::KickClear),
                        ButtonVariant::Secondary,
                        can_clear,
                        cx.listener(|this, _, _, cx| {
                            widgets::set_setting(
                                &mut this.settings,
                                widgets::KICK_CHANNELS_SETTING,
                                serde_json::json!([]),
                            );
                            this.widget_input_buffers
                                .remove(widgets::KICK_CHANNELS_SETTING);
                            this.widget_input_selections
                                .remove(widgets::KICK_CHANNELS_SETTING);
                            this.auto_save(cx);
                        }),
                    ));
                vec![self.setting_row(
                    Some("KickChannels"),
                    t,
                    Some("\u{E7C4}"),
                    loc::t(loc::Key::KickChannelsLabel),
                    Some(loc::t(loc::Key::SettingDescKickChannels).into()),
                    controls,
                    SettingRowLayout::Inline,
                )]
            }
            "countdown" => {
                let rows = vec![self.setting_row(
                    Some("CountdownDefaultMinutes"),
                    t,
                    Some("\u{EA8F}"),
                    loc::t(loc::Key::CountdownDefaultMinutes),
                    None,
                    self.number_stepper_with_suffix(
                        "countdown-default-minutes",
                        t,
                        self.settings.countdown_default_minutes() as i32,
                        loc::t(loc::Key::MinutesSuffix),
                        1,
                        180,
                        1,
                        |s| s.countdown_default_minutes() as i32,
                        |s, value| s.set_countdown_default_minutes(value.clamp(1, 180) as u32),
                        cx,
                    ),
                    SettingRowLayout::Inline,
                )];
                let mut looks = self.chip_look_rows(wid, t, cx);
                looks.extend(rows);
                looks
            }
            _ => Vec::new(),
        };
        if matches!(
            wid,
            "audio"
                | "brightness"
                | "awake"
                | "currency"
                | "crypto"
                | "stockmarket"
                | "gitstatus"
                | "githubactivity"
                | "twitch"
                | "kick"
                | "quicknotes"
                | "stickynotes"
                | "todo"
                | "filedrop"
                | "clipboardhistory"
        ) {
            rows.splice(0..0, self.chip_look_rows(wid, t, cx));
        }
        rows.extend(self.render_insight_rows(wid, t, window, cx));
        rows.extend(self.render_widget_shared_drawer_rows(wid, t, cx));
        rows
    }

    /// Shared header + per-item rows for the add/remove list editors (extra
    /// currency pairs, weather cities, world-clock watchlist, GitHub entries):
    /// callers build the header controls (add button/input/dropdown) and each
    /// row's controls; caps and validation stay with the callers.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn list_editor_rows<T>(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
        header_id: Option<&'static str>,
        header_glyph: Option<&'static str>,
        header_title: String,
        header_description: Option<SharedString>,
        header_controls: AnyElement,
        header_layout: SettingRowLayout,
        items: &[T],
        row_glyph: Option<&'static str>,
        row_label: impl Fn(&T, usize) -> (String, Option<SharedString>),
        make_row_controls: impl Fn(&mut Context<Self>, &T, usize) -> AnyElement,
    ) -> Vec<AnyElement> {
        let mut rows = vec![self.setting_row(
            header_id,
            t,
            header_glyph,
            header_title,
            header_description,
            header_controls,
            header_layout,
        )];
        for (index, item) in items.iter().enumerate() {
            let (title, description) = row_label(item, index);
            rows.push(self.setting_row(
                None,
                t,
                row_glyph,
                title,
                description,
                make_row_controls(cx, item, index),
                SettingRowLayout::Inline,
            ));
        }
        rows
    }

    /// Additional currency pairs: one row per pair (base, quote, remove) and an Add button.
    /// Each pair becomes its own `currency:<BASE>-<QUOTE>` chip on the dock.
    fn render_currency_extra_pairs(
        &self,
        currencies: &[String],
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let pairs = self.settings.currency_extra_pairs();
        let can_add = pairs.len() + 1 < opentaskbar_core::settings::MAX_CURRENCY_PAIRS
            && currencies.len() >= 2;
        let add_currencies = currencies.to_vec();
        let add_btn = button_with_state(
            "btn-currency-add-pair",
            t,
            loc::t(loc::Key::CurrencyAddPair),
            ButtonVariant::Secondary,
            can_add,
            cx.listener(move |this, _, _, cx| {
                let mut pairs = this.settings.currency_extra_pairs();
                let configured = this.settings.currency_pairs();
                let quote = this.settings.currency_quote();
                let next = add_currencies
                    .iter()
                    .map(|base| (base.clone(), quote.clone()))
                    .find(|pair| pair.0 != pair.1 && !configured.contains(pair));
                if let Some(pair) = next {
                    pairs.push(pair);
                    this.settings.set_currency_extra_pairs(&pairs);
                    this.auto_save(cx);
                }
            }),
        )
        .into_any_element();
        let currencies = currencies.to_vec();
        self.list_editor_rows(
            t,
            cx,
            None,
            Some("\u{E710}"),
            loc::t(loc::Key::CurrencyExtraPairs).to_owned(),
            None,
            add_btn,
            SettingRowLayout::Inline,
            &pairs,
            Some("\u{E8C7}"),
            |_, row| {
                (
                    loc::t(loc::Key::CurrencyPairNumber.arg(&(row + 2).to_string())),
                    None,
                )
            },
            |cx, pair, row| {
                let (base, quote) = pair;
                let pair_label = loc::t(loc::Key::CurrencyPairNumber.arg(&(row + 2).to_string()));
                let remove_context = format!("{pair_label} ({base}/{quote})");
                let options_for = |except: &str| {
                    currencies
                        .iter()
                        .enumerate()
                        .filter(|(_, code)| code.as_str() != except)
                        .map(|(index, code)| (code.clone(), index))
                        .collect::<Vec<_>>()
                };
                let index_of = |code: &str| {
                    currencies
                        .iter()
                        .position(|known| known == code)
                        .unwrap_or(0)
                };
                let dropdown = |kind: &str,
                                selected: &str,
                                except: &str,
                                apply: fn(&mut (String, String), &String),
                                cx: &mut Context<Self>| {
                    let codes = currencies.clone();
                    self.enum_dropdown(
                        format!("currency-extra-{kind}-{row}"),
                        t,
                        options_for(except),
                        index_of(selected),
                        move |this, index, cx| {
                            if let Some(code) = codes.get(index) {
                                let mut pairs = this.settings.currency_extra_pairs();
                                if let Some(pair) = pairs.get_mut(row) {
                                    apply(pair, code);
                                    this.settings.set_currency_extra_pairs(&pairs);
                                    this.auto_save(cx);
                                }
                            }
                        },
                        cx,
                    )
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(dropdown(
                        "base",
                        base,
                        quote,
                        |pair, code| pair.0.clone_from(code),
                        cx,
                    ))
                    .child(dropdown(
                        "quote",
                        quote,
                        base,
                        |pair, code| pair.1.clone_from(code),
                        cx,
                    ))
                    .child(
                        list_remove_button(
                            SharedString::from(format!("btn-currency-remove-pair-{row}")),
                            t,
                            &remove_context,
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let mut pairs = this.settings.currency_extra_pairs();
                                if row < pairs.len() {
                                    pairs.remove(row);
                                    this.settings.set_currency_extra_pairs(&pairs);
                                    this.auto_save(cx);
                                }
                            }),
                        )
                        .into_any_element(),
                    )
                    .into_any_element()
            },
        )
    }

    /// Additional weather cities: one text row per extra city (each its own
    /// `weather@<slug>` chip) plus an input + add button (at most 4 locations).
    fn render_weather_extra_cities(
        &self,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        const KEY: &str = "weather-extra-city";
        let extras = self.settings.weather_extra_cities();
        let can_add = extras.len() + 1 < opentaskbar_core::settings::MAX_WEATHER_LOCATIONS;
        let controls = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(self.render_widget_text_field(
                KEY,
                loc::t(loc::Key::WeatherCityProvince).to_owned(),
                false,
                t,
                window,
                cx,
            ))
            .child(button_with_state(
                "btn-weather-add-city",
                t,
                loc::t(loc::Key::Apply),
                ButtonVariant::Secondary,
                can_add,
                cx.listener(move |this, _, _, cx| {
                    let raw = this
                        .text_field_ref(ActiveTextField::WidgetInput(KEY))
                        .0
                        .trim()
                        .to_owned();
                    if raw.is_empty() || raw.len() > 80 {
                        return;
                    }
                    let mut cities = this.settings.weather_extra_cities();
                    let before = cities.len();
                    cities.push(raw);
                    this.settings.set_weather_extra_cities(&cities);
                    if this.settings.weather_extra_cities().len() > before {
                        this.widget_input_buffers.remove(KEY);
                        this.widget_input_selections.remove(KEY);
                        this.auto_save(cx);
                        cx.notify();
                    }
                }),
            ));
        self.list_editor_rows(
            t,
            cx,
            None,
            Some("\u{E710}"),
            loc::t(loc::Key::WeatherExtraCities).to_owned(),
            None,
            controls.into_any_element(),
            SettingRowLayout::Inline,
            &extras,
            Some("\u{E823}"),
            |city, _| (city.clone(), None),
            |cx, city, idx| {
                let city_val = city.clone();
                list_remove_button(
                    SharedString::from(format!("btn-weather-remove-city-{idx}")),
                    t,
                    city,
                    true,
                    cx.listener(move |this, _, _, cx| {
                        let mut cities = this.settings.weather_extra_cities();
                        cities.retain(|c| !c.eq_ignore_ascii_case(&city_val));
                        this.settings.set_weather_extra_cities(&cities);
                        this.auto_save(cx);
                    }),
                )
                .into_any_element()
            },
        )
    }

    fn render_worldclock_watchlist(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tracked = widgets::telemetry::tracked_world_cities(&self.settings);
        let tracked_ids: Vec<&'static str> = tracked.iter().map(|c| c.id).collect();
        let summary = if tracked.len() > 2 {
            loc::t(loc::Key::CryptoWatchlistSelected.arg(&tracked.len().to_string()))
        } else {
            tracked
                .iter()
                .map(|c| c.code)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let entity = cx.entity().downgrade();
        let options = widgets::telemetry::WORLD_CITIES
            .iter()
            .map(|city| {
                let city_id = city.id;
                let selected = tracked_ids.contains(&city_id);
                let entity = entity.clone();
                DropdownOption {
                    label: SharedString::from(format!("{} · {}", city.code, city.name)),
                    flag_path: None,
                    glyph: None,
                    selected,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            let mut list: Vec<String> =
                                widgets::telemetry::tracked_world_cities(&this.settings)
                                    .into_iter()
                                    .map(|c| c.id.to_owned())
                                    .collect();
                            let changed =
                                if let Some(pos) = list.iter().position(|id| id == city_id) {
                                    if list.len() > 1 {
                                        list.remove(pos);
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    list.push(city_id.to_owned());
                                    true
                                };
                            if changed {
                                this.settings.worldclock_cities = list;
                                this.auto_save(cx);
                            }
                            cx.notify();
                        });
                    }),
                }
            })
            .collect();
        let can_remove = tracked.len() > 1;
        let dropdown = self
            .make_dropdown_labeled(
                "worldclock-cities",
                SharedString::from(summary),
                t,
                options,
                cx,
            )
            .into_any_element();
        self.list_editor_rows(
            t,
            cx,
            Some("WorldClockWatchlist"),
            Some("\u{E774}"),
            loc::t(loc::Key::WorldClockWatchlist).to_owned(),
            None,
            dropdown,
            SettingRowLayout::Inline,
            &tracked,
            Some("\u{E823}"),
            |city, _| (format!("{} · {}", city.code, city.name), None),
            |cx, city, idx| {
                let city_id = city.id;
                let city_label = format!("{} · {}", city.code, city.name);
                list_remove_button(
                    SharedString::from(format!("btn-worldclock-remove-{idx}")),
                    t,
                    &city_label,
                    can_remove,
                    cx.listener(move |this, _, _, cx| {
                        let mut list: Vec<String> =
                            widgets::telemetry::tracked_world_cities(&this.settings)
                                .into_iter()
                                .map(|c| c.id.to_owned())
                                .collect();
                        if list.len() > 1
                            && let Some(pos) = list.iter().position(|id| id == city_id)
                        {
                            list.remove(pos);
                            this.settings.worldclock_cities = list;
                            this.auto_save(cx);
                        }
                    }),
                )
                .into_any_element()
            },
        )
    }
}

impl SettingsView {
    /// Shared single-line display for a social handle/id field: paints the
    /// UTF-16 selection and the caret through the common text editor.
    fn social_id_display(
        &self,
        wid: &'static str,
        raw_id: &str,
        placeholder: String,
        focused: bool,
        t: &UiTheme,
    ) -> AnyElement {
        let caret = SharedString::from(format!("social-id-caret-{wid}"));
        if raw_id.is_empty() {
            return div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .when(focused, |line| {
                    line.child(opentaskbar_ui::text_input::blinking_caret(
                        caret,
                        t.text_primary,
                        focused,
                    ))
                })
                .child(
                    div()
                        .text_size(px(fonts::scaled_role_size(
                            opentaskbar_design::tokens::TypeRole::Caption,
                        )))
                        .text_color(rgba(t.text_secondary))
                        .child(placeholder),
                )
                .into_any_element();
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .child(opentaskbar_ui::text_input::selected_text_line(
                caret,
                raw_id,
                self.social_id_selections.get(wid).cloned().unwrap_or(0..0),
                focused,
                fonts::scaled_role_size(opentaskbar_design::tokens::TypeRole::Caption),
                t.text_primary,
                t.accent_soft,
            ))
            .into_any_element()
    }

    pub(crate) fn render_social_follower_drawer(
        &self,
        wid: &'static str,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if self.page != SettingsPage::AiAccounts && matches!(wid, "social_instagram" | "social_x") {
            return vec![self.account_link_row(
                wid,
                opentaskbar_widgets_ui::widget_name(wid),
                t,
                cx,
            )];
        }
        let saved_target = match wid {
            "social_twitch" => self.settings.social_twitch_handle.trim(),
            "social_kick" => self.settings.social_kick_handle.trim(),
            "social_instagram" => self.settings.social_instagram_handle.trim(),
            "social_x" => self.settings.social_x_handle.trim(),
            _ => "",
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(id_focus) = self.social_id_focus.get(wid).cloned() {
            let raw_id = self
                .social_id_buffers
                .get(wid)
                .map(String::as_str)
                .unwrap_or("");
            let is_focused = id_focus.is_focused(window);
            let dirty = raw_id.trim() != saved_target;

            let id_display = self.social_id_display(
                wid,
                raw_id,
                loc::t(loc::Key::SocialHandlePlaceholder).to_owned(),
                is_focused,
                t,
            );

            let focus_for_click = id_focus.clone();
            let focus_for_keys = id_focus.clone();
            let id_inner = apply_focus_ring(
                div()
                    .id(SharedString::from(format!("social-id-input-{wid}")))
                    .track_focus(&id_focus)
                    .tab_index(0)
                    .w(px(190.0))
                    .min_w(px(140.0))
                    .max_w(px(220.0))
                    .h(px(28.0))
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .rounded(px(7.0))
                    .bg(rgba(t.surface))
                    .border_1()
                    .border_color(rgba(if is_focused {
                        t.focus_indicator
                    } else {
                        t.border
                    }))
                    .cursor_text(),
                t,
                FocusPolicy::Always,
            )
            .on_click(cx.listener(move |_, _, window, cx| {
                focus_for_click.focus(window, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !focus_for_keys.is_focused(window) {
                    return;
                }
                if this.handle_text_field_key_down(ActiveTextField::SocialId(wid), event, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(id_display);

            let id_input = self.accessible_text_field(
                TextInput::new(id_inner, id_focus.clone(), cx.entity()),
                ActiveTextField::SocialId(wid),
                loc::t(loc::Key::SocialHandlePlaceholder),
                id_focus,
                cx,
            );
            let id_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(id_input)
                .child(button_with_state(
                    SharedString::from(format!("social-id-save-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageApiKeySave),
                    ButtonVariant::Primary,
                    dirty,
                    cx.listener(move |this, _, _, cx| {
                        let next: String = this
                            .social_id_buffers
                            .get(wid)
                            .map(|s| s.trim().chars().take(128).collect())
                            .unwrap_or_default();
                        match wid {
                            "social_twitch" => this.settings.social_twitch_handle.clone_from(&next),
                            "social_kick" => this.settings.social_kick_handle.clone_from(&next),
                            "social_instagram" => {
                                this.settings.social_instagram_handle.clone_from(&next);
                            }
                            "social_x" => this.settings.social_x_handle.clone_from(&next),
                            _ => {}
                        }
                        let len = next.encode_utf16().count();
                        this.social_id_buffers.insert(wid, next);
                        this.social_id_selections.insert(wid, len..len);
                        this.social_test_status.remove(wid);
                        this.auto_save(cx);
                    }),
                ));

            // Per-widget row ids: the search catalog keys each social
            // widget's handle row separately (row ids must be unique).
            let row_id = match wid {
                "social_twitch" => "SocialHandleLabelTwitch",
                "social_kick" => "SocialHandleLabelKick",
                "social_instagram" => "SocialHandleLabelInstagram",
                "social_x" => "SocialHandleLabelX",
                _ => "SocialHandleLabelX",
            };
            let handle_desc = matches!(wid, "social_twitch" | "social_kick")
                .then(|| loc::t(loc::Key::SocialSetupNoKeyHint).into());
            rows.push(self.setting_row(
                Some(row_id),
                t,
                Some("\u{E77B}"),
                loc::t(loc::Key::SocialHandleLabel),
                handle_desc,
                id_controls,
                SettingRowLayout::Inline,
            ));
        }
        rows
    }

    pub(crate) fn render_social_widget_drawer(
        &self,
        wid: &'static str,
        t: &UiTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if self.page != SettingsPage::AiAccounts {
            return vec![self.account_link_row(
                wid,
                opentaskbar_widgets_ui::widget_name(wid),
                t,
                cx,
            )];
        }
        let is_youtube = wid == widgets::telemetry::SOCIAL_YOUTUBE_ID;
        let Some(secret_key) = widgets::telemetry::social_secret_key(wid) else {
            return Vec::new();
        };
        let id_placeholder_key = "SocialYoutubeChannelPlaceholder";
        let secret_placeholder_key = if is_youtube {
            "SocialYoutubeApiKeyPlaceholder"
        } else {
            "SocialFollowerTokenPlaceholder"
        };
        let saved_target = match wid {
            widgets::telemetry::SOCIAL_YOUTUBE_ID => self.settings.youtube_channel_id.trim(),
            widgets::telemetry::SOCIAL_INSTAGRAM_ID => self.settings.social_instagram_handle.trim(),
            widgets::telemetry::SOCIAL_X_ID => self.settings.social_x_handle.trim(),
            _ => "",
        };
        let has_target = widgets::telemetry::normalize_social_handle(saved_target).is_some();
        let has_secret = !self.isolated_preview && widgets::telemetry::has_dpapi_secret(secret_key);
        let configured = has_target && has_secret;
        let is_testing = self.social_testing.contains(wid);

        let mut rows: Vec<AnyElement> = Vec::new();

        let status_label = if configured {
            loc::t(loc::Key::SocialStatusConnected)
        } else if has_target {
            loc::t(loc::Key::SocialStatusApiKeyRequired)
        } else {
            loc::t(loc::Key::SocialStatusConfigure)
        };
        let status_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .child(badge(t, status_label, configured))
            .child(button_with_state(
                SharedString::from(format!("social-test-{wid}")),
                t,
                loc::t(loc::Key::AiUsageTestConnection),
                ButtonVariant::Secondary,
                configured && !is_testing,
                cx.listener(move |this, _, _, cx| {
                    if this.isolated_preview || this.social_testing.contains(wid) {
                        return;
                    }
                    let target = match wid {
                        widgets::telemetry::SOCIAL_YOUTUBE_ID => {
                            this.settings.youtube_channel_id.trim().to_owned()
                        }
                        widgets::telemetry::SOCIAL_INSTAGRAM_ID => {
                            this.settings.social_instagram_handle.trim().to_owned()
                        }
                        widgets::telemetry::SOCIAL_X_ID => {
                            this.settings.social_x_handle.trim().to_owned()
                        }
                        _ => String::new(),
                    };
                    this.social_testing.insert(wid);
                    this.social_test_status.remove(wid);
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        let result = cx
                            .background_executor()
                            .spawn(async move {
                                widgets::telemetry::test_social_connection(wid, &target)
                            })
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            view.social_testing.remove(wid);
                            view.social_test_status.insert(wid, result);
                            cx.notify();
                        });
                    })
                    .detach();
                }),
            ));
        if is_youtube && let Some(id_focus) = self.social_id_focus.get(wid).cloned() {
            let raw_id = self
                .social_id_buffers
                .get(wid)
                .map(String::as_str)
                .unwrap_or("");
            let is_focused = id_focus.is_focused(window);
            let dirty = raw_id.trim() != saved_target;

            let id_display = self.social_id_display(
                wid,
                raw_id,
                loc::t(id_placeholder_key).to_owned(),
                is_focused,
                t,
            );

            let focus_for_click = id_focus.clone();
            let focus_for_keys = id_focus.clone();
            let id_inner = apply_focus_ring(
                div()
                    .id(SharedString::from(format!("social-id-input-{wid}")))
                    .track_focus(&id_focus)
                    .tab_index(0)
                    .w(px(190.0))
                    .min_w(px(140.0))
                    .max_w(px(220.0))
                    .h(px(28.0))
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .rounded(px(7.0))
                    .bg(rgba(t.surface))
                    .border_1()
                    .border_color(rgba(if is_focused {
                        t.focus_indicator
                    } else {
                        t.border
                    }))
                    .cursor_text(),
                t,
                FocusPolicy::Always,
            )
            .on_click(cx.listener(move |_, _, window, cx| {
                focus_for_click.focus(window, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !focus_for_keys.is_focused(window) {
                    return;
                }
                if this.handle_text_field_key_down(ActiveTextField::SocialId(wid), event, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(id_display);

            let id_input = self.accessible_text_field(
                TextInput::new(id_inner, id_focus.clone(), cx.entity()),
                ActiveTextField::SocialId(wid),
                loc::t(id_placeholder_key),
                id_focus,
                cx,
            );
            let id_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(id_input)
                .child(button_with_state(
                    SharedString::from(format!("social-id-save-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageApiKeySave),
                    ButtonVariant::Primary,
                    dirty,
                    cx.listener(move |this, _, _, cx| {
                        let next: String = this
                            .social_id_buffers
                            .get(wid)
                            .map(|s| s.trim().chars().take(128).collect())
                            .unwrap_or_default();
                        this.settings.youtube_channel_id.clone_from(&next);
                        let len = next.encode_utf16().count();
                        this.social_id_buffers.insert(wid, next);
                        this.social_id_selections.insert(wid, len..len);
                        this.social_test_status.remove(wid);
                        this.auto_save(cx);
                    }),
                ));

            rows.push(self.setting_row(
                Some("SocialYoutubeChannelLabel"),
                t,
                Some("\u{E77B}"),
                loc::t(loc::Key::SocialYoutubeChannelLabel),
                None,
                id_controls,
                SettingRowLayout::Inline,
            ));
        }

        if let Some(secret_focus) = self.social_secret_focus.get(wid).cloned() {
            let raw_secret = self
                .social_secret_buffers
                .get(wid)
                .map(String::as_str)
                .unwrap_or("");
            let has_input = !raw_secret.trim().is_empty();

            let placeholder = if has_secret {
                loc::t(loc::Key::AiUsageApiKeySaved)
            } else {
                loc::t(secret_placeholder_key)
            };
            let secret_input = self.render_secret_input(
                SharedString::from(format!("social-secret-input-{wid}")),
                190.0,
                140.0,
                220.0,
                secret_focus,
                ActiveTextField::SocialSecret(wid),
                raw_secret,
                placeholder.to_owned(),
                Some(SharedString::from(format!("social-secret-caret-{wid}"))),
                t,
                window,
                cx,
            );
            let (hint, portal) = match wid {
                widgets::telemetry::SOCIAL_YOUTUBE_ID => (
                    "SocialYoutubeKeyHint",
                    "https://console.cloud.google.com/apis/credentials",
                ),
                widgets::telemetry::SOCIAL_INSTAGRAM_ID => (
                    "SocialInstagramTokenHint",
                    "https://developers.facebook.com/apps/",
                ),
                _ => ("SocialSetupTokenHint", "https://console.x.com/"),
            };
            let secret_controls = div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .child(button(
                    SharedString::from(format!("social-portal-{wid}")),
                    t,
                    loc::t(if is_youtube {
                        "SocialCreateKey"
                    } else {
                        "SocialCreateToken"
                    }),
                    ButtonVariant::Secondary,
                    cx.listener(move |_, _, _, _| pins::launch(portal.to_owned())),
                ))
                .child(secret_input)
                .child(button_with_state(
                    SharedString::from(format!("social-secret-save-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageApiKeySave),
                    ButtonVariant::Primary,
                    has_input && !is_testing,
                    cx.listener(move |this, _, _, cx| {
                        if this.isolated_preview {
                            return;
                        }
                        let trimmed = this
                            .social_secret_buffers
                            .get(wid)
                            .map(|s| s.trim().to_owned())
                            .unwrap_or_default();
                        if trimmed.is_empty() {
                            return;
                        }
                        if widgets::telemetry::save_dpapi_secret(secret_key, &trimmed) {
                            this.social_secret_buffers.remove(wid);
                            this.social_secret_selections.remove(wid);
                            this.social_test_status.remove(wid);
                            notify_docks_reload();
                            let target = match wid {
                                widgets::telemetry::SOCIAL_YOUTUBE_ID => {
                                    this.settings.youtube_channel_id.trim().to_owned()
                                }
                                widgets::telemetry::SOCIAL_INSTAGRAM_ID => {
                                    this.settings.social_instagram_handle.trim().to_owned()
                                }
                                widgets::telemetry::SOCIAL_X_ID => {
                                    this.settings.social_x_handle.trim().to_owned()
                                }
                                _ => String::new(),
                            };
                            if !target.is_empty() {
                                this.social_testing.insert(wid);
                                cx.notify();
                                cx.spawn(async move |this, cx| {
                                    let result = cx
                                        .background_executor()
                                        .spawn(async move {
                                            widgets::telemetry::test_social_connection(wid, &target)
                                        })
                                        .await;
                                    let _ = this.update(cx, |view, cx| {
                                        view.social_testing.remove(wid);
                                        view.social_test_status.insert(wid, result);
                                        notify_docks_reload();
                                        cx.notify();
                                    });
                                })
                                .detach();
                            } else {
                                cx.notify();
                            }
                        } else {
                            this.social_test_status.insert(
                                wid,
                                (false, loc::t(loc::Key::ErrorAiUsageApiKey).to_owned()),
                            );
                            cx.notify();
                        }
                    }),
                ))
                .child(button_with_state(
                    SharedString::from(format!("social-secret-clear-{wid}")),
                    t,
                    loc::t(loc::Key::AiUsageApiKeyClear),
                    ButtonVariant::DangerSubtle,
                    has_secret || !raw_secret.is_empty(),
                    cx.listener(move |this, _, _, cx| {
                        if this.isolated_preview {
                            return;
                        }
                        widgets::telemetry::clear_dpapi_secret(secret_key);
                        this.social_secret_buffers.remove(wid);
                        this.social_secret_selections.remove(wid);
                        this.social_test_status.remove(wid);
                        notify_docks_reload();
                        cx.notify();
                    }),
                ));

            rows.push(self.setting_row(
                is_youtube.then_some("SocialYoutubeApiKeyLabel"),
                t,
                Some("\u{E8D7}"),
                loc::t(if is_youtube {
                    "SocialYoutubeApiKeyLabel"
                } else {
                    "SocialFollowerTokenLabel"
                }),
                Some(loc::t(hint).into()),
                secret_controls,
                SettingRowLayout::Inline,
            ));
        }

        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E774}"),
                loc::t(loc::Key::WidgetDetailStatus),
                None,
                status_controls,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );

        if let Some((ok, msg)) = self.social_test_status.get(wid) {
            rows.push(
                div()
                    .w_full()
                    .px(px(14.0))
                    .py(px(6.0))
                    .child(status_banner(
                        t,
                        if *ok {
                            StatusBannerKind::Success
                        } else {
                            StatusBannerKind::Error
                        },
                        msg.clone(),
                        None,
                    ))
                    .into_any_element(),
            );
        }

        rows
    }
}

fn low_threshold_options(language: &str) -> Vec<(String, i32)> {
    let off = loc::t(loc::Key::WirelessBatteryAlertOff.locale(language));
    let option = |value: i32| {
        (
            loc::t(loc::Key::Percent.arg(&value.to_string()).locale(language)),
            value,
        )
    };
    vec![(off.to_owned(), 0), option(10), option(20), option(30)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_threshold_options_follow_the_locale_percent_pattern() {
        let english_off = loc::t(loc::Key::WirelessBatteryAlertOff.locale("en-US"));
        let english = low_threshold_options("en-US");
        let turkish_off = loc::t(loc::Key::WirelessBatteryAlertOff.locale("tr-TR"));
        let turkish = low_threshold_options("tr-TR");

        assert_eq!(english[0], (english_off.to_owned(), 0));
        assert_eq!(
            english
                .iter()
                .skip(1)
                .map(|(label, _)| label.as_str())
                .collect::<Vec<_>>(),
            ["10%", "20%", "30%"]
        );
        assert_eq!(turkish[0], (turkish_off.to_owned(), 0));
        assert_eq!(
            turkish
                .iter()
                .skip(1)
                .map(|(label, _)| label.as_str())
                .collect::<Vec<_>>(),
            ["%10", "%20", "%30"]
        );
        assert_eq!(
            turkish
                .iter()
                .skip(1)
                .map(|(_, value)| *value)
                .collect::<Vec<_>>(),
            [10, 20, 30]
        );
    }
}
