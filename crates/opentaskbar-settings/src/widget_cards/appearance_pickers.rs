//! Accessible appearance picker grids with live miniature chip previews for the
//! Date & Time (`clock`), Power Mode (`powermode`), and AI usage widgets.
//!
//! Follows the exact radio-group pattern established by Wireless Battery appearances:
//! roving `tab_index`/`tab_stop`, arrow/Home/End navigation ignoring modifier chords,
//! `SemanticRole::RadioGroup` / `SemanticRole::RadioButton` accessibility metadata,
//! and cached offscreen D2D miniature previews.

use std::rc::Rc;

use opentaskbar_core::settings::{
    AiWidgetFamily, AiWidgetStyle, ChipLookFamily, ClockAppearance, PowerModeAppearance,
};
use plainui::accessibility::{
    AccessibilityInfo, SemanticRole, wrap_accessible, wrap_accessible_with_actions,
};
use plainui::semantic_actions::{ActionError, SemanticAction};

use crate::*;

pub(crate) struct AppearanceOption {
    pub(crate) key: &'static str,
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) preview: AnyElement,
}

/// Option reached from `index` with an unmodified `key` in the two-column picker grid,
/// or `None` when the picker does not handle the key.
fn appearance_key_target(
    key: &str,
    index: usize,
    count: usize,
    lead_full_width: bool,
) -> Option<usize> {
    Some(match key {
        "space" | "enter" => index,
        "left" => (index + count - 1) % count,
        "right" => (index + 1) % count,
        "up" => {
            if lead_full_width && index <= 2 {
                0
            } else if index >= 2 {
                index - 2
            } else {
                count - 1
            }
        }
        "down" => {
            if lead_full_width && index == 0 {
                1.min(count - 1)
            } else if index + 2 < count {
                index + 2
            } else {
                0
            }
        }
        "home" => 0,
        "end" => count - 1,
        _ => return None,
    })
}

/// Folder names of repositories; repositories in folders of the same name keep their path.
fn repository_labels(paths: &[String]) -> Vec<String> {
    let folder = |path: &String| {
        std::path::Path::new(path)
            .file_name()
            .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned())
    };
    paths
        .iter()
        .map(|path| {
            let name = folder(path);
            let shared = paths.iter().filter(|other| folder(other) == name).count() > 1;
            if shared { path.clone() } else { name }
        })
        .collect()
}

/// Look IDs and labels of a widget whose first chip keeps the plain widget ID.
fn numbered_look_items(wid: &str, ids: Vec<String>, labels: Vec<String>) -> Vec<(String, String)> {
    ids.into_iter()
        .zip(labels)
        .map(|(id, label)| {
            let id = if id == wid {
                format!("{wid}@primary")
            } else {
                id
            };
            let label = if label.is_empty() {
                opentaskbar_widgets_ui::widget_name(wid)
            } else {
                label
            };
            (id, label)
        })
        .collect()
}

// An explicit part layout replaces the clock face, even with all parts in
// their default order. Selecting a preset hands layout back to the clock.
fn select_clock_appearance(settings: &mut DockSettings, next: ClockAppearance) -> bool {
    if settings.clock_appearance == next
        && !opentaskbar_widgets_ui::personalize::has_layout(settings, "clock")
    {
        return false;
    }
    settings.set_chip_part_layout("clock", None);
    settings.clock_appearance = next;
    true
}

#[test]
fn clock_presets_replace_a_composed_dock_clock_even_on_reselection() {
    use opentaskbar_core::settings::{ChipPartLayout, WidgetGlass};
    use opentaskbar_ui::chip_spec::WidgetChipSpec;

    let mut settings = DockSettings::default();
    let runtime = opentaskbar_widgets_ui::WidgetRuntime::with_settings(&settings);
    let glass = WidgetGlass::new("#a1b2c3", 60);
    settings.set_widget_glass("clock", glass.clone());
    settings.set_chip_part_layout("stats", Some(ChipPartLayout::default()));
    for choice in ClockAppearance::ALL {
        settings.set_chip_part_layout("clock", Some(ChipPartLayout::default()));
        assert!(select_clock_appearance(&mut settings, choice));
        let saved = serde_json::to_value(&settings).unwrap();
        settings = serde_json::from_value(saved).unwrap();
        assert!(matches!(
            runtime.dock_chip_spec("clock", &settings, false),
            WidgetChipSpec::Clock { appearance, .. } if appearance == choice
        ));
        assert!(!select_clock_appearance(&mut settings, choice));
        assert_eq!(settings.widget_personal("clock").unwrap().glass, glass);
        assert!(opentaskbar_widgets_ui::personalize::has_layout(
            &settings, "stats"
        ));
    }
}

impl SettingsView {
    /// Renders the accessible radio group of an appearance picker.
    ///
    /// When `lead_full_width` is true, index `0` renders as a full-width card above
    /// the 2-column grid of remaining options (used by Clock so `Original` stands
    /// cleanly above the 2x3 opt-in appearance grid).
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    pub(crate) fn render_appearance_options(
        &self,
        title: String,
        options: Vec<AppearanceOption>,
        active_index: usize,
        lead_full_width: bool,
        on_select: Rc<dyn Fn(&usize, &mut Window, &mut App)>,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = options.len();
        let handles: Vec<gpui::FocusHandle> = options
            .iter()
            .enumerate()
            .map(|(i, opt)| {
                self.switch_focus_handle(&opt.key.into(), cx)
                    .tab_index(0)
                    .tab_stop(i == active_index)
            })
            .collect();
        let focus_targets = handles.clone();
        type SelectCallback = Rc<dyn Fn(&usize, &mut Window, &mut App)>;
        let select: SelectCallback =
            Rc::new(move |index: &usize, window: &mut Window, app: &mut App| {
                if let Some(handle) = focus_targets.get(*index) {
                    handle.focus(window, app);
                }
                on_select(index, window, app);
            });

        let build_card = |index: usize, opt: AppearanceOption| -> AnyElement {
            let selected = index == active_index;
            let focus = handles[index].clone();
            let click = select.clone();
            let key_select = select.clone();
            let invoke = select.clone();
            let hover = style_card_hover(t);
            let accent = t.accent;
            let border = t.line_strong;
            let selected_hover = t.accent_hover;

            let indicator = div()
                .size(px(15.0))
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(rgba(if selected { accent } else { t.switch_off }))
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |dot| {
                    dot.bg(rgba(accent))
                        .child(icon_glyph("\u{E73E}", 11.0, t.accent_fg))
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
                        .text_size(px(fonts::scaled_size(12.0)))
                        .line_height(px(fonts::scaled_size(15.0)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgba(t.text_primary))
                        .child(opt.title.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(fonts::scaled_size(11.0)))
                        .line_height(px(fonts::scaled_size(14.0)))
                        .text_color(rgba(t.text_secondary))
                        .child(opt.description.clone()),
                );

            let preview = div()
                .w_full()
                .h(px(46.0))
                .px(px(6.0))
                .rounded(px(7.0))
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
                        .rounded(px(7.0))
                        .bg(rgba(t.surface_muted))
                        .overflow_hidden()
                        .child(opt.preview),
                );

            let frame = apply_focus_ring(
                div()
                    .id(opt.key)
                    .track_focus(&focus)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(7.0))
                    .rounded(px(9.0))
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
                    .gap(px(6.0))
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
                let Some(next) = appearance_key_target(
                    event.keystroke.key.as_str(),
                    index,
                    count,
                    lead_full_width,
                ) else {
                    return;
                };
                key_select(&next, win, app);
                app.stop_propagation();
            });

            let mut info = AccessibilityInfo::for_role(SemanticRole::RadioButton);
            info.name = Some(opt.title.into());
            info.description = Some(opt.description.into());
            info.checked = Some(selected);
            info.selected = Some(selected);
            wrap_accessible_with_actions(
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
            )
        };

        let mut grid = div().w_full().flex().flex_col().gap(px(7.0));
        let mut iter = options.into_iter().enumerate();
        if lead_full_width && let Some((idx, lead)) = iter.next() {
            grid = grid.child(div().w_full().flex().child(build_card(idx, lead)));
        }
        while let Some((i0, opt0)) = iter.next() {
            let mut row = div()
                .w_full()
                .flex()
                .gap(px(7.0))
                .child(build_card(i0, opt0));
            if let Some((i1, opt1)) = iter.next() {
                row = row.child(build_card(i1, opt1));
            }
            grid = grid.child(row);
        }

        let mut group_info = AccessibilityInfo::for_role(SemanticRole::RadioGroup);
        group_info.name = Some(title.into());
        group_info.selection_required = true;
        wrap_accessible(grid.into_any_element(), group_info, None)
    }

    /// Renders an accessible stacked appearance picker row: a header above
    /// [`Self::render_appearance_options`].
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn render_appearance_picker(
        &self,
        title: String,
        glyph: &'static str,
        options: Vec<AppearanceOption>,
        active_index: usize,
        lead_full_width: bool,
        on_select: Rc<dyn Fn(&usize, &mut Window, &mut App)>,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = self.render_appearance_options(
            title.clone(),
            options,
            active_index,
            lead_full_width,
            on_select,
            t,
            cx,
        );
        div()
            .w_full()
            .flex_shrink_0()
            .py(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(28.0))
                            .rounded(px(7.0))
                            .bg(rgba(t.accent_soft))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_glyph(glyph, 14.0, t.accent)),
                    )
                    .child(
                        div()
                            .text_size(px(fonts::scaled_size(13.0)))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgba(t.text_primary))
                            .child(title),
                    ),
            )
            .child(group)
            .into_any_element()
    }

    /// Appearance picker for the Date & Time (`clock`) widget:
    /// `Original` (default) + the six opt-in appearances from `clock.html`.
    pub(crate) fn clock_appearance_picker(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.settings.clock_appearance.resolved();
        let active_index = ClockAppearance::ALL
            .iter()
            .position(|&c| c == active)
            .unwrap_or(0);
        let options: Vec<AppearanceOption> = ClockAppearance::ALL
            .into_iter()
            .map(|choice| AppearanceOption {
                key: choice.label_key(),
                title: loc::t(choice.label_key()).to_owned(),
                description: loc::t(choice.desc_key()).to_owned(),
                preview: self.render_clock_appearance_preview(choice),
            })
            .collect();
        let on_select = Rc::new(cx.listener(|this, index: &usize, _, cx| {
            let Some(&next) = ClockAppearance::ALL.get(*index) else {
                return;
            };
            if select_clock_appearance(&mut this.settings, next) {
                this.auto_save(cx);
                cx.notify();
            }
        }));
        self.render_appearance_picker(
            loc::t("ClockAppearance").to_owned(),
            "\u{E790}",
            options,
            active_index,
            true,
            on_select,
            t,
            cx,
        )
    }

    /// Appearance picker of one AI usage widget: `Original` (default) and the layouts
    /// its data can fill. The choice is stored for that provider only.
    pub(crate) fn ai_appearance_picker(
        &self,
        wid: &'static str,
        family: AiWidgetFamily,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let choices = family.appearances();
        let active = self.settings.ai_widget_style(wid).appearance;
        let active_index = choices.iter().position(|&c| c == active).unwrap_or(0);
        let options: Vec<AppearanceOption> = choices
            .iter()
            .map(|&choice| {
                let (title, description) = choice.text_keys(family);
                AppearanceOption {
                    key: title,
                    title: loc::t(title).to_owned(),
                    description: loc::t(description).to_owned(),
                    preview: self.render_ai_appearance_preview(wid, choice),
                }
            })
            .collect();
        let on_select = Rc::new(cx.listener(move |this, index: &usize, _, cx| {
            let Some(&appearance) = choices.get(*index) else {
                return;
            };
            let style = this.settings.ai_widget_style(wid);
            if style.appearance != appearance {
                this.settings.set_ai_widget_style(
                    wid,
                    AiWidgetStyle {
                        appearance,
                        ..style
                    },
                );
                this.auto_save(cx);
                cx.notify();
            }
        }));
        self.render_appearance_picker(
            loc::t("OpenCodeAppearance").to_owned(),
            "\u{E790}",
            options,
            active_index,
            false,
            on_select,
            t,
            cx,
        )
    }

    /// Locations, currency pairs or symbols of a widget that can keep a look of their own,
    /// as `(id, name)`; the first one is the plain widget chip.
    fn chip_look_items(&self, wid: &str, family: ChipLookFamily) -> Vec<(String, String)> {
        use opentaskbar_core::settings::{
            crypto_instance_id, currency_instance_id, stock_market_instance_id,
        };
        match family {
            ChipLookFamily::Quote => match wid {
                "currency" => self
                    .settings
                    .currency_pairs()
                    .into_iter()
                    .map(|(base, quote)| {
                        (
                            currency_instance_id(&base, &quote),
                            format!("{base}/{quote}"),
                        )
                    })
                    .collect(),
                "crypto" => {
                    // A pinned symbol takes the plain chip and may repeat on its own chip.
                    let mut symbols: Vec<String> = Vec::new();
                    for id in self.settings.crypto_instance_ids() {
                        if let Some(symbol) = self.settings.crypto_symbol_for_widget(&id)
                            && !symbols.contains(&symbol)
                        {
                            symbols.push(symbol);
                        }
                    }
                    symbols
                        .into_iter()
                        .map(|symbol| (crypto_instance_id(&symbol), symbol))
                        .collect()
                }
                _ => self
                    .settings
                    .stock_market_symbols()
                    .into_iter()
                    .map(|symbol| (stock_market_instance_id(&symbol), symbol))
                    .collect(),
            },
            ChipLookFamily::WorldClock => widgets::telemetry::tracked_world_cities(&self.settings)
                .into_iter()
                .map(|city| (format!("worldclock@{}", city.id), city.name.to_owned()))
                .collect(),
            ChipLookFamily::Prayer => {
                let Some(primary) = self.settings.primary_prayer_look_id() else {
                    return Vec::new();
                };
                std::iter::once(primary)
                    .chain(self.settings.prayer_instance_ids().into_iter().skip(1))
                    .filter_map(|id| {
                        let (_, city) = self.settings.prayer_location_for_widget(&id)?;
                        Some((id, city))
                    })
                    .collect()
            }
            ChipLookFamily::Repo => {
                let mut paths = vec![self.settings.git_status_repo_path()];
                paths.extend(self.settings.git_status_extra_repo_paths());
                let ids = self.settings.git_status_instance_ids();
                numbered_look_items(wid, ids, repository_labels(&paths))
            }
            ChipLookFamily::Pulls if wid == "githubactivity" => {
                let primary = self.settings.github_activity_repositories();
                let mut labels = vec![primary.into_iter().next().unwrap_or_default()];
                let extras = self.settings.github_activity_extra_usernames();
                labels.extend(extras.iter().map(|username| format!("@{username}")));
                numbered_look_items(wid, self.settings.github_activity_instance_ids(), labels)
            }
            _ => Vec::new(),
        }
    }

    /// Appearance rows of a widget with opt-in chip looks: `Original` (default) and the
    /// looks its data can fill. Widgets showing several locations, pairs, symbols,
    /// repositories or accounts add a scope row.
    pub(crate) fn chip_look_rows(
        &self,
        wid: &str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(family) = ChipLookFamily::for_widget(wid) else {
            return Vec::new();
        };
        let looks = ChipLookFamily::looks_for_widget(wid);
        if looks.len() <= 1 {
            return Vec::new();
        }
        let mut locations = self.chip_look_items(wid, family);
        if locations.len() < 2 {
            locations.clear();
        }
        let (all, scope_glyph) = match family {
            ChipLookFamily::Quote => ("ChipLookAllSymbols", "\u{E8FD}"),
            ChipLookFamily::Repo => ("ChipLookAllRepositories", "\u{E8FD}"),
            ChipLookFamily::Pulls => ("ChipLookAllAccounts", "\u{E8FD}"),
            _ => ("ChipLookAllLocations", "\u{E774}"),
        };
        let scope = self
            .chip_look_scope
            .as_ref()
            .and_then(|scope| locations.iter().position(|(id, _)| id == scope));
        let mut rows = Vec::new();
        if !locations.is_empty() {
            let entity = cx.entity().downgrade();
            let all = loc::t(all).to_owned();
            let label = scope.map_or_else(|| all.clone(), |index| locations[index].1.clone());
            let options = std::iter::once((None, all))
                .chain(
                    locations
                        .iter()
                        .map(|(id, name)| (Some(id.clone()), name.clone())),
                )
                .map(|(id, name)| {
                    let entity = entity.clone();
                    DropdownOption {
                        label: name.into(),
                        flag_path: None,
                        glyph: None,
                        selected: id.as_ref() == scope.map(|index| &locations[index].0),
                        on_select: Rc::new(move |_, app| {
                            // The window may close while its popover is still open.
                            drop(entity.update(app, |this, cx| {
                                this.open_dropdown = None;
                                this.chip_look_scope.clone_from(&id);
                                cx.notify();
                            }));
                        }),
                    }
                })
                .collect();
            let dropdown = self
                .make_dropdown_labeled(format!("chip-look-scope-{wid}"), label, t, options, cx)
                .into_any_element();
            rows.push(self.setting_row(
                None,
                t,
                Some(scope_glyph),
                loc::t("ChipLookScope"),
                None,
                dropdown,
                SettingRowLayout::Inline,
            ));
        }
        // Chip shown on the cards, and the ID its look is stored under.
        let (chip_id, target) = match scope {
            None => (wid.to_owned(), wid.to_owned()),
            Some(0) => (wid.to_owned(), locations[0].0.clone()),
            Some(index) => (locations[index].0.clone(), locations[index].0.clone()),
        };
        let active = if scope.is_some() {
            self.settings.chip_look(&target)
        } else {
            self.settings.widget_chip_look(wid)
        };
        let active_index = looks.iter().position(|&look| look == active).unwrap_or(0);
        let options = looks
            .iter()
            .map(|&look| {
                let (title, description) = look.text_keys(family);
                AppearanceOption {
                    key: title,
                    title: loc::t(title).to_owned(),
                    description: loc::t(description).to_owned(),
                    preview: self.render_chip_look_preview(&chip_id, look),
                }
            })
            .collect();
        let on_select = Rc::new(cx.listener(move |this, index: &usize, _, cx| {
            let Some(&look) = looks.get(*index) else {
                return;
            };
            let before = this.settings.chip_looks.clone();
            this.settings.set_chip_look(&target, look);
            if this.settings.chip_looks != before {
                this.auto_save(cx);
                cx.notify();
            }
        }));
        rows.push(self.render_appearance_picker(
            loc::t("OpenCodeAppearance").to_owned(),
            "\u{E790}",
            options,
            active_index,
            false,
            on_select,
            t,
            cx,
        ));
        rows
    }

    /// Appearance picker for the Power Mode (`powermode`) widget:
    /// six approved appearances from `power.html`.
    pub(crate) fn power_mode_appearance_picker(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = self.settings.power_mode_appearance.resolved();
        let active_index = PowerModeAppearance::ALL
            .iter()
            .position(|&c| c == active)
            .unwrap_or(0);
        let options: Vec<AppearanceOption> = PowerModeAppearance::ALL
            .into_iter()
            .map(|choice| AppearanceOption {
                key: choice.label_key(),
                title: loc::t(choice.label_key()).to_owned(),
                description: loc::t(choice.desc_key()).to_owned(),
                preview: self.render_power_mode_appearance_preview(choice),
            })
            .collect();
        let on_select = Rc::new(cx.listener(|this, index: &usize, _, cx| {
            let Some(&next) = PowerModeAppearance::ALL.get(*index) else {
                return;
            };
            if this.settings.power_mode_appearance != next {
                this.settings.power_mode_appearance = next;
                this.auto_save(cx);
                cx.notify();
            }
        }));
        self.render_appearance_picker(
            loc::t("PowerModeAppearance").to_owned(),
            "\u{E790}",
            options,
            active_index,
            false,
            on_select,
            t,
            cx,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::ChipLook;

    #[test]
    fn keys_walk_the_grid_below_a_full_width_lead_card() {
        // Rows: 0 / 1 2 / 3 4 / 5 6, as in the Clock and Media pickers.
        let target = |key, index| appearance_key_target(key, index, 7, true);
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6].map(|i| target("up", i)),
            [0, 0, 0, 1, 2, 3, 4].map(Some)
        );
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 6].map(|i| target("down", i)),
            [1, 3, 4, 5, 6, 0, 0].map(Some)
        );
        assert_eq!([0, 6].map(|i| target("left", i)), [6, 5].map(Some));
        assert_eq!([0, 6].map(|i| target("right", i)), [1, 0].map(Some));
        assert_eq!([target("home", 5), target("end", 1)], [Some(0), Some(6)]);
        assert_eq!([target("space", 3), target("enter", 3)], [Some(3), Some(3)]);
        assert_eq!(target("a", 3), None);
    }

    #[test]
    fn scope_items_name_every_repository_and_store_the_first_one_on_its_own() {
        let mut settings = DockSettings::default();
        let paths = [r"C:\Work\api", r"D:\Site", r"D:\Old\api"].map(str::to_owned);
        settings.set_git_status_extra_repo_paths(paths.to_vec());
        let mut names = vec![String::new()];
        names.extend(settings.git_status_extra_repo_paths());
        let items = numbered_look_items(
            "gitstatus",
            settings.git_status_instance_ids(),
            repository_labels(&names),
        );
        let labels: Vec<_> = items.iter().map(|(_, label)| label.as_str()).collect();
        let widget = opentaskbar_widgets_ui::widget_name("gitstatus");
        assert_eq!(
            labels,
            [widget.as_str(), paths[0].as_str(), "Site", &paths[2]]
        );
        // Every row stores a look of its own.
        for (index, (id, _)) in items.iter().enumerate() {
            settings.set_chip_look(id, ChipLook::Commit);
            assert_eq!(settings.chip_looks.len(), index + 1, "{id}");
        }
        assert!(settings.widget_chip_look("gitstatus").is_original());
    }
}
