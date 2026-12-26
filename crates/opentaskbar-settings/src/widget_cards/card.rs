// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::redundant_closure_for_method_calls, clippy::unreadable_literal)]
use std::path::PathBuf;

use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CustomWidgetAction {
    OpenFolder,
    Edit,
    Remove,
}

impl CustomWidgetAction {
    const ALL: [Self; 3] = [Self::OpenFolder, Self::Edit, Self::Remove];

    fn suffix(self) -> &'static str {
        match self {
            Self::OpenFolder => "wfolder",
            Self::Edit => "wedit",
            Self::Remove => "wremove",
        }
    }

    fn log_name(self) -> &'static str {
        match self {
            Self::OpenFolder => "open folder",
            Self::Edit => "open editor",
            Self::Remove => "remove folder",
        }
    }

    fn label(self) -> String {
        match self {
            Self::OpenFolder => loc::t(loc::Key::OpenFolder).to_owned(),
            Self::Edit => loc::t(loc::Key::Edit).to_owned(),
            Self::Remove => loc::t(loc::Key::WidgetRemove).to_owned(),
        }
    }

    fn button_variant(self) -> ButtonVariant {
        match self {
            Self::OpenFolder | Self::Edit => ButtonVariant::Secondary,
            Self::Remove => ButtonVariant::DangerSubtle,
        }
    }

    fn error_message(self) -> String {
        match self {
            Self::OpenFolder => loc::t(loc::Key::ErrorWidgetOpenFolder).to_owned(),
            Self::Edit => loc::t(loc::Key::ErrorWidgetOpenEditor).to_owned(),
            Self::Remove => loc::t(loc::Key::ErrorWidgetRemove).to_owned(),
        }
    }

    fn target_path(self, dir: &Path) -> PathBuf {
        match self {
            Self::Edit => dir.join("widget.json"),
            Self::OpenFolder | Self::Remove => dir.to_path_buf(),
        }
    }
}

/// Drops cached custom-widget action errors for widgets that were removed externally
/// or replaced with a different manifest under the same ID.
pub(crate) fn prune_stale_custom_widget_errors(
    errors: &mut HashMap<String, (Option<String>, String)>,
    mut current_hash: impl FnMut(&str) -> Option<String>,
) {
    errors.retain(|wid, (recorded_hash, _)| {
        current_hash(wid).is_some_and(|live| recorded_hash.as_deref() == Some(live.as_str()))
    });
}

#[allow(clippy::too_many_arguments)]
fn run_custom_widget_action_with<FOpen, FEdit, FRemove, FReload>(
    wid: &str,
    action: CustomWidgetAction,
    widget_dir: Option<PathBuf>,
    manifest_hash: Option<String>,
    errors: &mut HashMap<String, (Option<String>, String)>,
    open_folder: FOpen,
    open_editor: FEdit,
    remove_dir: FRemove,
    reload_widgets: FReload,
) -> bool
where
    FOpen: FnOnce(&Path) -> std::io::Result<()>,
    FEdit: FnOnce(&Path) -> std::io::Result<()>,
    FRemove: FnOnce(&Path) -> std::io::Result<()>,
    FReload: FnOnce(),
{
    let Some(dir) = widget_dir else {
        opentaskbar_core::log::warn(format!(
            "Custom widget '{}' {} failed: widget directory could not be resolved.",
            wid,
            action.log_name()
        ));
        errors.insert(wid.to_owned(), (manifest_hash, action.error_message()));
        return false;
    };
    let target = action.target_path(&dir);
    let result = match action {
        CustomWidgetAction::OpenFolder => {
            if !target.is_dir() {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "widget folder does not exist",
                ))
            } else {
                open_folder(&target)
            }
        }
        CustomWidgetAction::Edit => {
            if !target.is_file() {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "widget.json does not exist",
                ))
            } else {
                open_editor(&target)
            }
        }
        CustomWidgetAction::Remove => remove_dir(&target),
    };
    match result {
        Ok(()) => {
            errors.remove(wid);
            if action == CustomWidgetAction::Remove {
                reload_widgets();
            }
            true
        }
        Err(err) => {
            opentaskbar_core::log::warn(format!(
                "Custom widget '{}' {} failed for '{}': {err}",
                wid,
                action.log_name(),
                target.display()
            ));
            errors.insert(wid.to_owned(), (manifest_hash, action.error_message()));
            false
        }
    }
}

fn spawn_command_checked(program: &str, path: &Path) -> std::io::Result<()> {
    std::process::Command::new(program)
        .arg(path)
        .spawn()
        .map(|_| ())
}

/// Widget id carried by a dock-order entry (`widget:<id>` tokens) or a plain id.
fn widget_entry_id(entry: &str) -> &str {
    let entry = entry.trim();
    match entry.split_once(':') {
        Some((prefix, id)) if prefix.eq_ignore_ascii_case("widget") => id.trim(),
        _ => entry,
    }
}

fn is_widget_entry(entry: &str, wid: &str) -> bool {
    settings::canonical_widget_order_id(widget_entry_id(entry))
        == settings::canonical_widget_order_id(wid)
}

/// Drops every reference to `wid` from an in-memory settings snapshot:
/// enabled/installed membership, dock and island ordering, density and island
/// placement maps, pinned order, chip look and the recorded consent hash. The widget card
/// is gone after a removal, so none of these could be cleared by the user any
/// more; leaving them would resurrect a widget whose folder no longer exists.
pub(crate) fn purge_custom_widget(settings: &mut DockSettings, wid: &str) {
    settings
        .enabled_widgets
        .retain(|entry| !is_widget_entry(entry, wid));
    settings
        .installed_widgets
        .retain(|entry| !is_widget_entry(entry, wid));
    settings
        .widget_order
        .retain(|entry| !is_widget_entry(entry, wid));
    settings
        .dock_item_order
        .retain(|entry| !is_widget_entry(entry, wid));
    settings
        .widget_density_overrides
        .retain(|entry, _| !is_widget_entry(entry, wid));
    settings
        .dynamic_island_placements
        .retain(|entry, _| !is_widget_entry(entry, wid));
    for order in settings.dynamic_island_widget_orders.values_mut() {
        order.retain(|entry| !is_widget_entry(entry, wid));
    }
    if let Some(pin_order) = &mut settings.pin_order {
        pin_order.retain(|entry| !is_widget_entry(entry, wid));
    }
    settings
        .chip_looks
        .retain(|entry, _| !is_widget_entry(entry, wid));
    // Consent hash and icon override are keyed by widget id; the card that
    // could clear them is gone after the removal.
    for key_name in ["CustomWidgetConsent", "CustomWidgetIcons"] {
        if let Some((_, value)) = settings
            .extra
            .iter_mut()
            .find(|(key, _)| key.eq_ignore_ascii_case(key_name))
            && let Some(object) = value.as_object_mut()
        {
            object.retain(|key, _| !key.eq_ignore_ascii_case(wid));
        }
    }
}

/// Removes `wid` from the settings file under the settings write lock before
/// its folder is deleted, so no orphan entry can survive a Cancel or a close.
fn purge_custom_widget_from_disk(wid: &str) -> std::io::Result<()> {
    settings::update_settings(&settings::settings_path(), |loaded| {
        let mut latest = match loaded {
            Ok(latest) => latest,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        purge_custom_widget(&mut latest, wid);
        Ok(Some(latest))
    })?;
    Ok(())
}

impl SettingsView {
    pub(crate) fn custom_widget_controls(
        &self,
        wid: &str,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut meta = div().w_full().py(px(12.0)).flex().flex_col().gap(px(8.0));
        let widgets_trusted = widgets::custom_widgets::user_content_trusted();
        let custom_actions = if widgets::custom_widgets::is_custom(wid) {
            let approved = widgets::custom_widgets::is_approved(wid, &self.settings);
            let mut row = div().flex().flex_wrap().items_center().gap(px(spacing::MD));
            if !approved && widgets_trusted {
                let wid = wid.to_owned();
                row = row.child(compact_card_button(
                    SharedString::from(format!("wapprove-{wid}")),
                    t,
                    loc::t(loc::Key::WidgetApprove),
                    ButtonVariant::Primary,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        widgets::custom_widgets::approve(&mut this.settings, &wid);
                        this.auto_save(cx);
                    }),
                ));
            }
            for action in CustomWidgetAction::ALL {
                let wid = wid.to_owned();
                let suffix = action.suffix();
                row = row.child(compact_card_button(
                    SharedString::from(format!("{suffix}-{wid}")),
                    t,
                    action.label(),
                    action.button_variant(),
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if this.isolated_preview {
                            return;
                        }
                        let succeeded = run_custom_widget_action_with(
                            &wid,
                            action,
                            widgets::custom_widgets::widget_dir(&wid),
                            widgets::custom_widgets::manifest_hash(&wid),
                            &mut this.custom_widget_errors,
                            |path| spawn_command_checked("explorer.exe", path),
                            |path| spawn_command_checked("notepad.exe", path),
                            |path| {
                                // Settings are committed first, under the settings
                                // write lock: if that fails the widget stays fully
                                // configured. If the folder delete fails afterwards,
                                // only an inert folder is left that no setting
                                // references, and the user can retry the removal.
                                // Restoring the entries instead could resurrect a
                                // half-deleted widget, so the committed cleanup is
                                // kept on purpose.
                                purge_custom_widget_from_disk(&wid)?;
                                std::fs::remove_dir_all(path)
                            },
                            || {
                                let _ = widgets::custom_widgets::reload();
                            },
                        );
                        if succeeded && action == CustomWidgetAction::Remove {
                            // Mirror the persisted cleanup into both editor snapshots
                            // so neither a later Save nor a Cancel can write the
                            // orphaned id back.
                            purge_custom_widget(&mut this.settings, &wid);
                            purge_custom_widget(&mut this.saved_settings, &wid);
                            this.finish_widget_editor(true, window, cx);
                            // Let every dock drop the removed widget now instead of on
                            // its next restart.
                            crate::notify_docks_reload();
                        }
                        cx.notify();
                    }),
                ));
            }
            Some(row)
        } else {
            None
        };

        let icon_button = if widgets::custom_widgets::is_custom(wid) {
            let wid = wid.to_owned();
            Some(card_button(
                SharedString::from(format!("wicon-{wid}")),
                t,
                Some("\u{E91B}"),
                loc::t(loc::Key::ThemeSectionIcons),
                false,
                cx.listener(move |_this, _, _, cx| {
                    cx.stop_propagation();
                    // The icon picker is a blocking Win32 modal: defer it so its message pump
                    // never runs under the `AppCell` borrow this click listener holds.
                    let wid = wid.clone();
                    run_modal_then(
                        cx,
                        move || {
                            opentaskbar_ui::prompt::open_file(
                                loc::t(loc::Key::ChooseWidgetIcon),
                                loc::t(loc::Key::WidgetIconFilterName),
                                "*.png",
                            )
                        },
                        move |this, picked, cx| {
                            let Some(path) = picked else {
                                return;
                            };
                            let mut overrides =
                                widgets::setting_value(&this.settings, "CustomWidgetIcons")
                                    .and_then(|v| v.as_object().cloned())
                                    .unwrap_or_default();
                            overrides
                                .insert(wid.clone(), serde_json::json!(path.to_string_lossy()));
                            widgets::set_setting(
                                &mut this.settings,
                                "CustomWidgetIcons",
                                serde_json::Value::Object(overrides),
                            );
                            this.auto_save(cx);
                        },
                    );
                }),
            ))
        } else {
            None
        };

        let action_error = self
            .custom_widget_errors
            .get(wid)
            .map(|(_, msg)| msg.clone());
        let is_action_error = action_error.is_some();
        let status = action_error.or_else(|| {
            if widgets::custom_widgets::is_custom(wid) && !widgets_trusted {
                Some(loc::t(loc::Key::SystemDataUnavailable).to_owned())
            } else if !widgets::custom_widgets::is_approved(wid, &self.settings) {
                Some(loc::t(loc::Key::ApprovalRequired).to_owned())
            } else {
                widgets::custom_widgets::error(wid)
            }
        });
        if let Some(status) = status {
            meta = meta.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(fonts::scaled_size(widget_card::STATUS_SIZE)))
                    .text_color(rgba(if is_action_error {
                        t.destructive
                    } else {
                        t.text_secondary
                    }))
                    .child(status),
            );
        }

        let custom_bar = (custom_actions.is_some() || icon_button.is_some()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(spacing::MD))
                .when_some(custom_actions, |bar, actions| bar.child(actions))
                .when_some(icon_button, |bar, btn| bar.child(btn))
        });

        meta.children(custom_bar).into_any_element()
    }

    pub(crate) fn widget_enable_switch(
        &self,
        wid: &str,
        in_editor: bool,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let enabled = self.settings.is_widget_enabled(wid);
        let wid = wid.to_owned();
        self.bool_switch(
            SharedString::from(format!("wsw-{in_editor}-{wid}")),
            t,
            BoolSwitchBinding::Custom {
                checked: enabled,
                on_toggle: std::rc::Rc::new(move |this, _win, cx| {
                    cx.stop_propagation();
                    let next = !this.settings.is_widget_enabled(&wid);
                    if next && !widgets::registry::hardware_install_allowed(&wid) {
                        return;
                    }
                    if !next {
                        this.settings.set_widget_enabled(&wid, false);
                        this.auto_save(cx);
                        return;
                    }
                    // AI providers with a local CLI sign-in ask for consent
                    // first; declining leaves the widget off and asks again on
                    // the next activation attempt.
                    let action_wid = wid.clone();
                    this.with_ai_local_consent(&wid, cx, move |this, cx| {
                        if this.settings.focus_mode
                            && action_wid != "clock"
                            && action_wid != "focus"
                        {
                            this.settings.focus_mode = false;
                        }
                        this.settings.set_widget_enabled(&action_wid, true);
                        this.auto_save(cx);
                    });
                }),
            },
            cx,
        )
    }

    pub(crate) fn widget_preview_stage(
        &self,
        wid: &str,
        in_editor: bool,
        scale: f32,
        t: &UiTheme,
    ) -> AnyElement {
        div()
            .relative()
            .w_full()
            .h(px(if in_editor { 116.0 } else { 104.0 * scale }))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .when(!in_editor, |stage| {
                stage.rounded_t(px(widget_card::RADIUS - 1.0))
            })
            .border_b_1()
            .border_color(rgba(t.border))
            .bg(rgba(t.surface_muted))
            .child(self.render_widget_preview(wid))
            .into_any_element()
    }

    pub(crate) fn render_widget_card(
        &self,
        wid: &str,
        scale: f32,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list = self.widget_list_view;
        let enabled = self.settings.is_widget_enabled(wid);
        let available = widgets::registry::hardware_install_allowed(wid);
        let hover = style_card_hover(t);
        let edge = if enabled {
            (t.accent & 0xffff_ff00) | 0x80
        } else {
            t.border
        };
        let title = div()
            .flex_1()
            .min_w_0()
            .text_size(px(fonts::scaled_role_size(
                opentaskbar_design::tokens::TypeRole::Control,
            )))
            .font_weight(gpui::FontWeight::MEDIUM)
            .child(div().w_full().child(widgets::widget_name(wid)));
        let caption = div()
            .w_full()
            .flex()
            .items_center()
            .flex_1()
            .min_h(px((if list { 64.0 } else { 52.0 }) * scale))
            .gap(px(10.0))
            .px(px(14.0))
            .py(px(8.0))
            .child(title)
            .when(list, |row| {
                row.child(
                    div()
                        .min_w_0()
                        .max_w(gpui::relative(0.45))
                        .overflow_hidden()
                        .child(self.render_widget_preview(wid)),
                )
            })
            .when(!available && !enabled, |row| {
                row.child(
                    div()
                        .text_color(rgba(t.text_secondary))
                        .text_size(px(fonts::scaled_role_size(
                            opentaskbar_design::tokens::TypeRole::Metadata,
                        )))
                        .child(loc::t(loc::Key::WidgetUnavailable)),
                )
            })
            .when(available || enabled, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .child(self.widget_enable_switch(wid, false, t, cx)),
                )
            });
        let card_row_id = format!("widget-{wid}");
        let highlighted = self.highlight_row.as_deref() == Some(card_row_id.as_str());
        let anchor = if highlighted {
            self.scroll_anchor.clone()
        } else {
            None
        };
        let id = SharedString::from(card_row_id);
        let focus = self.switch_focus_handle(&id.clone().into(), cx);
        let mut card = plainui::components::Card::new()
            .padding_steps(0.0)
            .style(
                plainui::style::Style::new()
                    .border_width(0.0)
                    .rounded(widget_card::RADIUS - 1.0)
                    .gap(0.0),
            )
            .background(crate::plainui_theme::rgba_u32_to_hsla(t.surface))
            .hover_style(
                plainui::style::Style::new()
                    .bg(crate::plainui_theme::rgba_u32_to_hsla(hover).into()),
            );
        if !list {
            card = card.child(self.widget_preview_stage(wid, false, scale, t));
        }
        let open_wid = wid.to_owned();
        let open = cx.listener(move |this, (): &(), _, cx| {
            this.open_widget_editor(WidgetEditor::Widget(open_wid.clone()), cx);
        });
        widget_card_button(
            t,
            id,
            focus,
            edge,
            anchor,
            widgets::widget_name(wid).into(),
            card.child(caption),
            move |win, app| open(&(), win, app),
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn widget_card_button(
    t: &UiTheme,
    id: SharedString,
    focus: FocusHandle,
    edge: u32,
    anchor: Option<ScrollAnchor>,
    name: SharedString,
    card: plainui::components::Card,
    open: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    use plainui::accessibility::{AccessibilityInfo, SemanticRole, wrap_accessible_with_actions};
    use plainui::semantic_actions::{ActionError, SemanticAction};
    use std::rc::Rc;
    let open = Rc::new(open);
    let click = open.clone();
    let frame = apply_focus_ring(
        div()
            .id(id)
            .anchor_scroll(anchor)
            .track_focus(&focus)
            .tab_index(0)
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(px(widget_card::RADIUS))
            .border_1()
            .border_color(rgba(edge))
            .cursor_pointer(),
        t,
        FocusPolicy::FocusVisible,
    )
    .child(card)
    .on_click(move |_, win, app| click(win, app));
    let mut info = AccessibilityInfo::for_role(SemanticRole::Button);
    info.name = Some(name);
    wrap_accessible_with_actions(
        frame.into_any_element(),
        info,
        Some(focus),
        Rc::new(move |action, _, win, app| {
            if action != SemanticAction::Invoke {
                return Err(ActionError::Unsupported);
            }
            open(win, app);
            Ok(())
        }),
    )
}

#[cfg(test)]
mod custom_widget_action_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_temp_widget_dir(tag: &str, with_manifest: bool) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ot_custom_widget_action_{tag}_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp widget dir");
        if with_manifest {
            std::fs::write(dir.join("widget.json"), r#"{"id":"demo"}"#)
                .expect("write temp widget.json");
        }
        dir
    }

    #[test]
    fn open_folder_success_clears_previous_error() {
        let dir = make_temp_widget_dir("open_ok", true);
        let mut errors = HashMap::from([(
            "custom_demo".to_owned(),
            (Some("hash-v1".to_owned()), "stale".to_owned()),
        )]);
        let mut opened = None;
        let ok = run_custom_widget_action_with(
            "custom_demo",
            CustomWidgetAction::OpenFolder,
            Some(dir.clone()),
            Some("hash-v1".to_owned()),
            &mut errors,
            |p| {
                opened = Some(p.to_path_buf());
                Ok(())
            },
            |_| unreachable!("edit must not run"),
            |_| unreachable!("remove must not run"),
            || unreachable!("reload must not run"),
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ok);
        assert_eq!(opened, Some(dir));
        assert!(!errors.contains_key("custom_demo"));
    }

    #[test]
    fn open_folder_spawn_failure_records_localized_error() {
        let dir = make_temp_widget_dir("open_err", true);
        let mut errors = HashMap::new();
        let ok = run_custom_widget_action_with(
            "custom_demo",
            CustomWidgetAction::OpenFolder,
            Some(dir.clone()),
            Some("hash-v1".to_owned()),
            &mut errors,
            |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "blocked",
                ))
            },
            |_| unreachable!("edit must not run"),
            |_| unreachable!("remove must not run"),
            || unreachable!("reload must not run"),
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!ok);
        assert_eq!(
            errors.get("custom_demo").map(|(_, msg)| msg.as_str()),
            Some(loc::t(loc::Key::ErrorWidgetOpenFolder))
        );
    }

    #[test]
    fn open_folder_missing_dir_fails_without_spawning() {
        let missing = std::env::temp_dir().join(format!(
            "ot_custom_widget_missing_folder_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&missing);
        let mut errors = HashMap::new();
        let ok = run_custom_widget_action_with(
            "custom_demo",
            CustomWidgetAction::OpenFolder,
            Some(missing),
            Some("hash-v1".to_owned()),
            &mut errors,
            |_| unreachable!("explorer must not spawn for missing dir"),
            |_| unreachable!("edit must not run"),
            |_| unreachable!("remove must not run"),
            || unreachable!("reload must not run"),
        );
        assert!(!ok);
        assert_eq!(
            errors.get("custom_demo").map(|(_, msg)| msg.as_str()),
            Some(loc::t(loc::Key::ErrorWidgetOpenFolder))
        );
    }

    #[test]
    fn edit_success_targets_widget_json_and_clears_previous_error() {
        let dir = make_temp_widget_dir("edit_ok", true);
        let mut errors = HashMap::from([(
            "custom_demo".to_owned(),
            (Some("hash-v1".to_owned()), "stale".to_owned()),
        )]);
        let mut edited = None;
        let ok = run_custom_widget_action_with(
            "custom_demo",
            CustomWidgetAction::Edit,
            Some(dir.clone()),
            Some("hash-v1".to_owned()),
            &mut errors,
            |_| unreachable!("open must not run"),
            |p| {
                edited = Some(p.to_path_buf());
                Ok(())
            },
            |_| unreachable!("remove must not run"),
            || unreachable!("reload must not run"),
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(ok);
        assert_eq!(edited, Some(dir.join("widget.json")));
        assert!(!errors.contains_key("custom_demo"));
    }

    #[test]
    fn edit_missing_manifest_fails_without_spawning() {
        let dir = make_temp_widget_dir("edit_missing_json", false);
        let mut errors = HashMap::new();
        let ok = run_custom_widget_action_with(
            "custom_demo",
            CustomWidgetAction::Edit,
            Some(dir.clone()),
            Some("hash-v1".to_owned()),
            &mut errors,
            |_| unreachable!("open must not run"),
            |_| unreachable!("editor must not spawn when widget.json is missing"),
            |_| unreachable!("remove must not run"),
            || unreachable!("reload must not run"),
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!ok);
        assert_eq!(
            errors.get("custom_demo").map(|(_, msg)| msg.as_str()),
            Some(loc::t(loc::Key::ErrorWidgetOpenEditor))
        );
    }

    #[test]
    fn edit_spawn_failure_records_localized_error() {
        let dir = make_temp_widget_dir("edit_err", true);
        let mut errors = HashMap::new();
        let ok = run_custom_widget_action_with(
            "custom_demo",
            CustomWidgetAction::Edit,
            Some(dir.clone()),
            Some("hash-v1".to_owned()),
            &mut errors,
            |_| unreachable!("open must not run"),
            |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no notepad",
                ))
            },
            |_| unreachable!("remove must not run"),
            || unreachable!("reload must not run"),
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!ok);
        assert_eq!(
            errors.get("custom_demo").map(|(_, msg)| msg.as_str()),
            Some(loc::t(loc::Key::ErrorWidgetOpenEditor))
        );
    }

    #[test]
    fn remove_success_reloads_widgets_and_clears_error() {
        let dir = make_temp_widget_dir("remove_ok", true);
        let mut errors = HashMap::from([(
            "custom_demo".to_owned(),
            (Some("hash-v1".to_owned()), "stale".to_owned()),
        )]);
        let reloads = AtomicUsize::new(0);
        let ok = run_custom_widget_action_with(
            "custom_demo",
            CustomWidgetAction::Remove,
            Some(dir.clone()),
            Some("hash-v1".to_owned()),
            &mut errors,
            |_| unreachable!("open must not run"),
            |_| unreachable!("edit must not run"),
            |path| std::fs::remove_dir_all(path),
            || {
                reloads.fetch_add(1, Ordering::Relaxed);
            },
        );
        assert!(ok);
        assert!(!dir.exists());
        assert_eq!(reloads.load(Ordering::Relaxed), 1);
        assert!(!errors.contains_key("custom_demo"));
    }

    #[test]
    fn remove_failure_does_not_reload_widgets_and_records_localized_error() {
        let dir = make_temp_widget_dir("remove_err", true);
        let mut errors = HashMap::new();
        let reloads = AtomicUsize::new(0);
        let ok = run_custom_widget_action_with(
            "custom_demo",
            CustomWidgetAction::Remove,
            Some(dir.clone()),
            Some("hash-v1".to_owned()),
            &mut errors,
            |_| unreachable!("open must not run"),
            |_| unreachable!("edit must not run"),
            |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "file locked",
                ))
            },
            || {
                reloads.fetch_add(1, Ordering::Relaxed);
            },
        );
        let still_exists = dir.exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!ok);
        assert!(still_exists);
        assert_eq!(reloads.load(Ordering::Relaxed), 0);
        assert_eq!(
            errors.get("custom_demo").map(|(_, msg)| msg.as_str()),
            Some(loc::t(loc::Key::ErrorWidgetRemove))
        );
    }

    #[test]
    fn missing_widget_dir_records_error_without_invoking_handlers_or_reload() {
        for action in CustomWidgetAction::ALL {
            let mut errors = HashMap::new();
            let ok = run_custom_widget_action_with(
                "custom_demo",
                action,
                None,
                None,
                &mut errors,
                |_| unreachable!("open must not run"),
                |_| unreachable!("edit must not run"),
                |_| unreachable!("remove must not run"),
                || unreachable!("reload must not run"),
            );
            assert!(!ok);
            assert_eq!(
                errors.get("custom_demo").map(|(_, msg)| msg.as_str()),
                Some(action.error_message().as_str())
            );
        }
    }

    /// Source-order contract for the AI local-credential consent gate:
    /// enabling an AI widget from its card switch or its placement dropdown
    /// must ask for consent before the widget is enabled, and declining
    /// (the helper's `if accepted` branch) must not enable anything.
    #[test]
    fn ai_widget_activation_asks_for_consent_before_enabling() {
        // Production part only: the full source contains this test's own
        // needle literals, which would seal the ordering assertions.
        let card = include_str!("card.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        let enable_gate = card
            .find("with_ai_local_consent(&wid, cx")
            .expect("card switch must route activation through the consent gate");
        let enable = card
            .find("set_widget_enabled(&action_wid, true)")
            .expect("card switch must enable the widget after consent");
        assert!(
            enable_gate < enable,
            "consent must be requested before the widget is enabled"
        );
        let disable = card
            .find("set_widget_enabled(&wid, false)")
            .expect("disabling must stay ungated");
        assert!(
            disable < enable_gate,
            "the disable path must not go through the consent dialog"
        );

        let drawer = include_str!("drawer.rs");
        let placement_gate = drawer
            .find("with_ai_local_consent(wid, cx")
            .expect("placement dropdown must route activation through the consent gate");
        assert!(
            drawer[placement_gate..].contains("apply_widget_island_placement("),
            "the placement must be applied only inside the consent-approved callback"
        );

        let helpers = include_str!("../model/helpers.rs");
        let accepted = helpers
            .find("if accepted {")
            .expect("the consent helper must branch on the dialog answer");
        let record = helpers[accepted..]
            .find("record_ai_local_consent(&mut this.settings, &wid)")
            .map(|offset| accepted + offset)
            .expect("accepting must record the consent");
        let then = helpers[accepted..]
            .find("then(this, cx);")
            .map(|offset| accepted + offset)
            .expect("the gated action must run after acceptance");
        assert!(record < then, "consent is recorded before the action runs");
    }

    #[test]
    fn prune_removes_error_when_widget_is_removed_externally() {
        let mut errors = HashMap::from([
            (
                "custom_removed".to_owned(),
                (
                    Some("hash-v1".to_owned()),
                    loc::t(loc::Key::ErrorWidgetRemove).to_owned(),
                ),
            ),
            (
                "custom_kept".to_owned(),
                (
                    Some("hash-keep".to_owned()),
                    loc::t(loc::Key::ErrorWidgetOpenFolder).to_owned(),
                ),
            ),
        ]);
        prune_stale_custom_widget_errors(&mut errors, |wid| match wid {
            "custom_kept" => Some("hash-keep".to_owned()),
            _ => None,
        });
        assert!(!errors.contains_key("custom_removed"));
        assert!(errors.contains_key("custom_kept"));
    }

    #[test]
    fn prune_removes_error_when_widget_id_is_recreated_with_new_manifest_hash() {
        let mut errors = HashMap::from([(
            "custom_demo".to_owned(),
            (
                Some("hash-v1".to_owned()),
                loc::t(loc::Key::ErrorWidgetRemove).to_owned(),
            ),
        )]);
        prune_stale_custom_widget_errors(&mut errors, |_| Some("hash-v2".to_owned()));
        assert!(!errors.contains_key("custom_demo"));
    }

    #[test]
    fn prune_retains_error_while_same_widget_instance_is_present() {
        let mut errors = HashMap::from([(
            "custom_demo".to_owned(),
            (
                Some("hash-v1".to_owned()),
                loc::t(loc::Key::ErrorWidgetOpenEditor).to_owned(),
            ),
        )]);
        prune_stale_custom_widget_errors(&mut errors, |_| Some("hash-v1".to_owned()));
        assert_eq!(
            errors.get("custom_demo").map(|(_, msg)| msg.as_str()),
            Some(loc::t(loc::Key::ErrorWidgetOpenEditor))
        );
    }

    #[test]
    fn removing_a_custom_widget_drops_only_its_own_chip_look() {
        use opentaskbar_core::settings::ChipLook;
        let mut settings = DockSettings::default();
        settings.set_chip_look("custom:foobar", ChipLook::Stripe);
        settings.set_chip_look("email", ChipLook::Badge);
        let expected = settings.clone();
        settings.set_chip_look("custom:foo", ChipLook::Ring);
        purge_custom_widget(&mut settings, "custom:foo");
        assert_eq!(settings, expected);
    }
}
