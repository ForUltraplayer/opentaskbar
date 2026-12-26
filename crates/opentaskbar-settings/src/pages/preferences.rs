// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::assigning_clones,
    clippy::cast_lossless,
    clippy::map_unwrap_or,
    clippy::unreadable_literal
)]
use opentaskbar_design::tokens::TypeRole;
use plainui::components::{
    Button, ButtonSize, ButtonVariant as PlainButtonVariant, IconButton, Kbd,
};
use plainui::style::Style;

use crate::components::{control_paint, setting_section, square_icon_button};
use crate::plainui_theme::rgba_u32_to_hsla;
use crate::*;

pub(crate) fn hotkey_clear_button(
    id: &'static str,
    t: &UiTheme,
    title: &str,
    on_clear: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> IconButton {
    square_icon_button(id, icon_glyph("\u{E711}", 10.0, t.text_secondary), 28.0)
        .label(format!("{}: {title}", loc::t(loc::Key::WidgetRemove)))
        .style(
            Style::new()
                .rounded(7.0)
                .bg(control_paint(0))
                .border_width(0.0),
        )
        .hover_style(Style::new().bg(control_paint(t.destructive_soft)))
        .active_style(Style::new().bg(control_paint(t.destructive_soft)))
        .focus_style(Style::new().border_width(1.0).border_color(control_paint(
            if t.focus_visible {
                t.focus_indicator
            } else {
                0
            },
        )))
        .on_click(on_clear)
}

impl SettingsView {
    pub(crate) fn shortcuts_card(&self, t: &UiTheme, cx: &mut Context<Self>) -> AnyElement {
        let warn_fg = t.warning_fg;
        let warn_bg = t.warning_soft;
        let warn_bd = (t.warning & 0xFFFF_FF00) | 0x66;
        let hotkey_conflicts = self.settings.detect_hotkey_conflicts();
        let conflict_for_slot = |slot: HotkeySlot| -> Option<String> {
            hotkey_conflicts.iter().find_map(|(a, b)| {
                let a_slot = HotkeySlot::from_settings_key(a)?;
                let b_slot = HotkeySlot::from_settings_key(b)?;
                let other = if a_slot == slot {
                    b_slot
                } else if b_slot == slot {
                    a_slot
                } else {
                    return None;
                };
                Some(loc::t(
                    loc::Key::HotkeyConflict.arg(loc::t(other.title_key())),
                ))
            })
        };

        let mut idle_caps = plainui::theme::global_theme().unwrap_or_default();
        idle_caps.colors.muted = rgba_u32_to_hsla(t.surface);
        idle_caps.colors.foreground = rgba_u32_to_hsla(t.text_primary);
        idle_caps.colors.border = rgba_u32_to_hsla(0);
        let mut live_theme = idle_caps.clone();
        live_theme.colors.muted = rgba_u32_to_hsla(t.accent_soft);
        live_theme.colors.foreground = rgba_u32_to_hsla(t.accent);
        let render_keycap = |label: String, live: bool| {
            Kbd::new(label).theme(if live { &live_theme } else { &idle_caps }.clone())
        };

        // Honours Focus Mode and the OS client-area animation setting, not just the app toggle.
        let animations_enabled = !self.settings_motion_reduced();
        let hotkey_control = |slot: HotkeySlot,
                              btn_id: &'static str,
                              clear_id: &'static str,
                              cx: &mut Context<Self>|
         -> AnyElement {
            let binding = slot.binding(&self.settings);
            let has_binding = binding.is_some();
            let recording = self.recording_hotkey.filter(|rec| rec.slot == slot);
            let has_error = self.hotkey_error.as_ref().is_some_and(|(s, _)| *s == slot);
            let has_conflict = conflict_for_slot(slot).is_some();

            let title = loc::t(slot.title_key());
            let recorder = Button::with_id(btn_id, title)
                .variant(PlainButtonVariant::Secondary)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.start_hotkey_recording(slot, window, cx);
                }));
            let recorder_pill: AnyElement = if let Some(rec) = recording {
                let live_caps = hotkey::keycap_labels(rec.modifiers as u32, None);
                let content = div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .children(live_caps.into_iter().map(|cap| render_keycap(cap, true)))
                    .child(
                        div()
                            .text_size(px(fonts::scaled_role_size(TypeRole::StatusText)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgba(t.accent))
                            .child(loc::t(loc::Key::HotkeyRecording)),
                    );
                // Keep the animated border outside the button so focus and hover
                // cannot override its alpha during recording.
                let pill = div()
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(rgba(t.line_strong))
                    .bg(rgba(t.surface_hover))
                    .on_mouse_down_out(cx.listener(
                        move |this, _: &gpui::MouseDownEvent, window, cx| {
                            this.cancel_hotkey_recording(Self::window_hwnd(window) as isize, cx);
                        },
                    ))
                    .child(
                        recorder
                            .content(content)
                            .style(
                                Style::new()
                                    .min_w(146.0)
                                    .h(32.0)
                                    .px(10.0)
                                    .py(0.0)
                                    .rounded(8.0)
                                    .border_width(0.0)
                                    .bg(control_paint(0)),
                            )
                            .hover_style(Style::new().bg(control_paint(0)))
                            .active_style(Style::new().bg(control_paint(0)))
                            .focus_style(Style::new().border_width(0.0)),
                    );

                if animations_enabled {
                    let ring_rgb = t.line_strong & 0xFFFF_FF00;
                    pill.with_animation(
                        SharedString::from(format!("{btn_id}-pulse")),
                        Animation::new(Duration::from_millis(1400))
                            .repeat()
                            .with_easing(pulsating_between(0.42, 1.0)),
                        move |el, delta| {
                            let alpha = (delta.clamp(0.0, 1.0) * 255.0).round() as u32;
                            el.border_color(rgba(ring_rgb | alpha))
                        },
                    )
                    .into_any_element()
                } else {
                    pill.into_any_element()
                }
            } else {
                let hover_bg = t.surface_hover;
                let hover_border = t.line_strong;
                let idle_border = if has_error {
                    t.destructive
                } else if has_conflict {
                    warn_bd
                } else {
                    0x00000000
                };
                let mut pill = div()
                    .min_w(px(126.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(7.0));
                if let Some(binding) = binding {
                    let caps = hotkey::keycap_labels(binding.modifiers, Some(binding.virtual_key));
                    pill = pill.children(caps.into_iter().map(|cap| render_keycap(cap, false)));
                } else {
                    pill = pill.child(
                        div()
                            .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                            .text_color(rgba(t.text_secondary))
                            .child(loc::t(loc::Key::HotkeyDisabled)),
                    );
                }
                pill = pill.child(icon_glyph("\u{E70F}", 12.0, t.text_secondary));
                recorder
                    .content(pill)
                    .style(
                        Style::new()
                            .min_w(148.0)
                            .h(34.0)
                            .px(10.0)
                            .py(0.0)
                            .rounded(9.0)
                            .bg(control_paint(t.surface_muted))
                            .border_width(1.0)
                            .border_color(control_paint(idle_border)),
                    )
                    .hover_style(
                        Style::new()
                            .bg(control_paint(hover_bg))
                            .border_color(control_paint(hover_border)),
                    )
                    .active_style(Style::new().bg(control_paint(hover_bg)))
                    .focus_style(Style::new().border_width(1.0).border_color(control_paint(
                        if t.focus_visible && !has_error && !has_conflict {
                            t.focus_indicator
                        } else {
                            idle_border
                        },
                    )))
                    .into_any_element()
            };

            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(recorder_pill)
                .when(has_binding, |row| {
                    row.child(hotkey_clear_button(
                        clear_id,
                        t,
                        title,
                        cx.listener(move |this, _, window, cx| {
                            this.clear_hotkey(slot, window, cx);
                        }),
                    ))
                })
                .into_any_element()
        };

        let wrap_hotkey_row = |slot: HotkeySlot, row: AnyElement| -> AnyElement {
            let notice =
                if let Some((_, msg)) = self.hotkey_error.as_ref().filter(|(s, _)| *s == slot) {
                    Some((
                        msg.clone(),
                        t.destructive,
                        t.destructive_soft,
                        t.destructive,
                        "\u{E783}",
                    ))
                } else {
                    conflict_for_slot(slot).map(|msg| (msg, warn_fg, warn_bg, warn_bd, "\u{E7BA}"))
                };
            if let Some((msg, fg, bg, bd, glyph)) = notice {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(row)
                    .child(
                        div().w_full().px(px(16.0)).pb(px(10.0)).child(
                            div()
                                .w_full()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(7.0))
                                .bg(rgba(bg))
                                .border_1()
                                .border_color(rgba(bd))
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .child(icon_glyph(glyph, 12.0, fg))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(fonts::scaled_role_size(
                                            TypeRole::StatusText,
                                        )))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rgba(fg))
                                        .child(msg),
                                ),
                        ),
                    )
                    .into_any_element()
            } else {
                row
            }
        };

        let mut hotkey_rows: Vec<AnyElement> = vec![
            div()
                .w_full()
                .px(px(16.0))
                .py(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon_glyph("\u{E946}", 12.0, t.text_secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t(loc::Key::HotkeyCaptureHint)),
                )
                .into_any_element(),
            wrap_hotkey_row(
                HotkeySlot::Launcher,
                self.setting_row(
                    Some("LauncherHotkey"),
                    t,
                    Some("\u{E721}"),
                    loc::t(loc::Key::LauncherHotkey),
                    None,
                    hotkey_control(
                        HotkeySlot::Launcher,
                        "btn-hotkey-launcher",
                        "btn-hotkey-launcher-clear",
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
            ),
            wrap_hotkey_row(
                HotkeySlot::Dock,
                self.setting_row(
                    Some("DockHotkey"),
                    t,
                    Some("\u{E765}"),
                    loc::t(loc::Key::DockHotkey),
                    None,
                    hotkey_control(
                        HotkeySlot::Dock,
                        "btn-hotkey-dock",
                        "btn-hotkey-dock-clear",
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
            ),
            wrap_hotkey_row(
                HotkeySlot::IslandToggle,
                self.setting_row(
                    Some("HotkeyIslandToggle"),
                    t,
                    Some("\u{E8A1}"),
                    loc::t(loc::Key::HotkeyIslandToggle),
                    None,
                    hotkey_control(
                        HotkeySlot::IslandToggle,
                        "btn-hotkey-island-toggle",
                        "btn-hotkey-island-toggle-clear",
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
            ),
        ];
        if !hotkey_conflicts.is_empty() {
            let detail = hotkey_conflicts
                .iter()
                .map(|(a, b)| {
                    let a_name = HotkeySlot::from_settings_key(a)
                        .map(|s| loc::t(s.title_key()))
                        .unwrap_or(a.as_str());
                    let b_name = HotkeySlot::from_settings_key(b)
                        .map(|s| loc::t(s.title_key()))
                        .unwrap_or(b.as_str());
                    loc::t(loc::Key::HotkeyConflictPair.args(&[a_name, b_name]))
                })
                .collect::<Vec<_>>()
                .join(" · ");
            hotkey_rows.push(
                div()
                    .w_full()
                    .px(px(16.0))
                    .py(px(8.0))
                    .child(
                        div()
                            .w_full()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .bg(rgba(warn_bg))
                            .border_1()
                            .border_color(rgba(warn_bd))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon_glyph("\u{E7BA}", 13.0, warn_fg))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(fonts::scaled_role_size(TypeRole::StatusText)))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgba(warn_fg))
                                    .child(loc::t(loc::Key::HotkeyConflictWithDetail.args(&[
                                        loc::t(loc::Key::HotkeyConflictWarning),
                                        &detail,
                                    ]))),
                            ),
                    )
                    .into_any_element(),
            );
        }

        // Win+D ownership lives beside the other shortcuts. The default keeps
        // the native, global Windows Show Desktop.
        let mode_options: Vec<(String, ShowDesktopMode)> = ShowDesktopMode::ALL
            .into_iter()
            .map(|mode| (loc::t(mode.locale_key()).to_owned(), mode))
            .collect();
        hotkey_rows.push(self.setting_row(
            Some("SettingShowDesktopMode"),
            t,
            Some("\u{E7F4}"),
            loc::t(loc::Key::SettingShowDesktopMode),
            Some(loc::t(loc::Key::SettingDescShowDesktopMode).into()),
            self.enum_dropdown(
                "show-desktop-mode",
                t,
                mode_options,
                self.settings.show_desktop_mode,
                |this, mode, cx| {
                    this.settings.show_desktop_mode = mode;
                    this.auto_save(cx);
                },
                cx,
            ),
            SettingRowLayout::Inline,
        ));

        setting_section(loc::t(loc::Key::SectionHotkeys), hotkey_rows)
    }

    pub(crate) fn render_preferences(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let lang_opts: Vec<DropdownOption> = LANGUAGES
            .iter()
            .map(|(tag, _name)| {
                let chosen = *tag;
                let entity = cx.entity().downgrade();
                let flag =
                    fonts::flag_bytes(chosen).map(|_| SharedString::from(fonts::flag_path(chosen)));
                DropdownOption {
                    label: SharedString::from(loc::display_name(chosen)),
                    flag_path: flag,
                    glyph: None,
                    selected: self.settings.language.eq_ignore_ascii_case(chosen),
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.settings.language = chosen.to_owned();
                            loc::set_language(chosen);
                            this.auto_save(cx);
                        });
                    }),
                }
            })
            .collect();

        let out = vec![
            self.shortcuts_card(t, cx),
            if opentaskbar_platform::app_identity::is_packaged() {
                setting_section(
                    loc::t(loc::Key::CheckForUpdates),
                    vec![self.setting_row(
                        Some("StoreUpdates"),
                        t,
                        Some("\u{E895}"),
                        loc::t(loc::Key::StoreUpdates),
                        None,
                        {
                            let entity = cx.entity().downgrade();
                            Button::with_id(
                                "btn-store-updates",
                                loc::t(loc::Key::OpenMicrosoftStore),
                            )
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(move |_, window, app| {
                                let _ =
                                    entity.update(app, |this, cx| this.check_updates(window, cx));
                            })
                        },
                        SettingRowLayout::Inline,
                    )],
                )
            } else {
                setting_section(
                    loc::t(loc::Key::CheckForUpdates),
                    vec![
                        self.setting_row(
                            Some("CheckUpdatesSetting"),
                            t,
                            Some("\u{E895}"),
                            loc::t(loc::Key::CheckUpdatesSetting),
                            None,
                            self.bool_switch(
                                "sw-check-updates",
                                t,
                                BoolSwitchBinding::Field {
                                    checked: self.settings.check_updates,
                                    field: |s| &mut s.check_updates,
                                },
                                cx,
                            ),
                            SettingRowLayout::Inline,
                        ),
                        self.setting_row(
                            Some("AutoUpdateSetting"),
                            t,
                            Some("\u{E896}"),
                            loc::t(loc::Key::AutoUpdateSetting),
                            Some(loc::t(loc::Key::AutoUpdateSettingDescription).into()),
                            self.bool_switch(
                                "sw-auto-update",
                                t,
                                BoolSwitchBinding::Field {
                                    checked: self.settings.auto_update,
                                    field: |s| &mut s.auto_update,
                                },
                                cx,
                            ),
                            SettingRowLayout::Inline,
                        ),
                        {
                            let mut controls = div()
                                .w_full()
                                .px(px(16.0))
                                .py(px(10.0))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child({
                                    let entity = cx.entity().downgrade();
                                    Button::with_id(
                                        "btn-check-update",
                                        loc::t(loc::Key::CheckForUpdates),
                                    )
                                    .variant(PlainButtonVariant::Secondary)
                                    .size(ButtonSize::Md)
                                    .style_override(
                                        crate::plainui_theme::secondary_button_override(t),
                                    )
                                    .on_click(
                                        move |_, window, app| {
                                            let _ = entity.update(app, |this, cx| {
                                                this.check_updates(window, cx);
                                            });
                                        },
                                    )
                                })
                                .when(!self.update_status.is_empty(), |row| {
                                    row.child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(fonts::scaled_role_size(
                                                TypeRole::Caption,
                                            )))
                                            .text_color(rgba(t.text_secondary))
                                            .child(self.update_status.clone()),
                                    )
                                });
                            if let Some(release) = &self.update_release {
                                let entity = cx.entity().downgrade();
                                controls = controls.child(
                                    Button::with_id(
                                        "btn-download-update",
                                        loc::t(loc::Key::UpdateDownload.arg(&release.version)),
                                    )
                                    .variant(PlainButtonVariant::Secondary)
                                    .size(ButtonSize::Md)
                                    .style_override(
                                        crate::plainui_theme::secondary_button_override(t),
                                    )
                                    .on_click(
                                        move |_, window, app| {
                                            let _ = entity.update(app, |this, cx| {
                                                this.download_update(window, cx);
                                            });
                                        },
                                    ),
                                );
                            }
                            controls.into_any_element()
                        },
                    ],
                )
            }
            .into_any_element(),
            setting_section(loc::t(loc::Key::SectionSystem), {
                let mut rows: Vec<AnyElement> = vec![
                    self.setting_row(
                        Some("Language"),
                        t,
                        Some("\u{E774}"),
                        loc::t(loc::Key::Language),
                        Some(loc::t(loc::Key::LanguageDescription).into()),
                        self.make_dropdown("prefs-language", t, lang_opts, cx),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("ReplaceWindowsTaskbar"),
                        t,
                        Some("\u{E8FB}"),
                        loc::t(loc::Key::ReplaceWindowsTaskbar),
                        Some(loc::t(loc::Key::SettingDescReplaceWindowsTaskbar).into()),
                        self.bool_switch(
                            "sw-replace-windows-taskbar",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.replace_windows_taskbar,
                                field: |s| &mut s.replace_windows_taskbar,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("Startup"),
                        t,
                        Some("\u{E7E8}"),
                        loc::t(loc::Key::Startup),
                        None,
                        self.bool_switch(
                            "sw-startup",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: self.startup_enabled,
                                on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                    let next = !this.startup_enabled;
                                    // set_enabled writes either the portable Run key (honouring
                                    // StartupApproved) or the MSIX StartupTask. sync_all only repairs
                                    // an existing registration and must stay on the startup path.
                                    let write_error = startup_registration::set_enabled(next);
                                    let observed = startup_registration::read();
                                    let (enabled, error) =
                                        resolve_startup_toggle(next, write_error, observed);
                                    this.startup_enabled = enabled;
                                    this.startup_elevated =
                                        enabled && startup_registration::elevated();
                                    this.startup_status =
                                        error.map(loc::t).unwrap_or_default().to_owned();
                                    cx.notify();
                                }),
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                ];
                if self.startup_enabled && startup_registration::supports_elevated_startup() {
                    rows.push(self.setting_row(
                        None,
                        t,
                        Some("\u{EA18}"),
                        loc::t(loc::Key::StartupElevated),
                        Some(loc::t(loc::Key::StartupElevatedDescription).into()),
                        self.bool_switch(
                            "sw-startup-elevated",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: self.startup_elevated,
                                on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                    let next = !this.startup_elevated;
                                    let write_error = startup_registration::set_elevated(next);
                                    let (enabled, read_error) = startup_registration::read();
                                    if read_error.is_none() {
                                        this.startup_enabled = enabled;
                                    }
                                    let observed = (
                                        this.startup_enabled && startup_registration::elevated(),
                                        None,
                                    );
                                    let (elevated, error) =
                                        resolve_startup_toggle(next, write_error, observed);
                                    this.startup_elevated = elevated;
                                    this.startup_status = error
                                        .or(read_error)
                                        .map(loc::t)
                                        .unwrap_or_default()
                                        .to_owned();
                                    cx.notify();
                                }),
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ));
                }
                if !self.startup_status.is_empty() {
                    rows.push(
                        div()
                            .w_full()
                            .px(px(16.0))
                            .pb(px(8.0))
                            .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                            .text_color(rgba(t.text_secondary))
                            .child(self.startup_status.clone())
                            .into_any_element(),
                    );
                }
                rows.push(self.setting_row(
                    Some("CommandPaletteCompat"),
                    t,
                    Some("\u{E756}"),
                    loc::t(loc::Key::CommandPaletteCompat),
                    Some(loc::t(loc::Key::SettingDescCommandPaletteCompat).into()),
                    self.bool_switch(
                        "sw-command-palette-compat",
                        t,
                        BoolSwitchBinding::Field {
                            checked: self.settings.command_palette_compat_enabled,
                            field: |s| &mut s.command_palette_compat_enabled,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ));
                if opentaskbar_platform::uri_protocol::is_supported()
                    || opentaskbar_platform::app_identity::is_packaged()
                {
                    rows.push(self.setting_row(
                        Some("UriProtocolRegistration"),
                        t,
                        Some("\u{E71B}"),
                        loc::t(loc::Key::UriProtocolRegistration),
                        Some(loc::t(loc::Key::SettingDescUriProtocolRegistration).into()),
                        self.bool_switch(
                            "sw-uri-protocol",
                            t,
                            BoolSwitchBinding::Custom {
                                checked: self.settings.uri_protocol_enabled(),
                                on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                    // One pending preference in every channel, like
                                    // every other setting: the switch reflects the
                                    // in-memory `UriProtocolEnabled` value, Cancel
                                    // reverts it, and Save persists it. The HKCU
                                    // registration (unpackaged) is synced to the
                                    // saved value in `finish_save`; packaged builds
                                    // are gated by the preference itself because the
                                    // manifest registration cannot be withdrawn.
                                    // Never drive the switch from `is_registered()`:
                                    // packaged, that is permanently true.
                                    let next = !this.settings.uri_protocol_enabled();
                                    this.settings.set_uri_protocol_enabled(next);
                                    this.uri_protocol_status = loc::t(if next {
                                        "UriProtocolEnablePendingSave"
                                    } else {
                                        "UriProtocolDisablePendingSave"
                                    })
                                    .to_owned();
                                    this.auto_save(cx);
                                }),
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ));
                    if !self.uri_protocol_status.is_empty() {
                        rows.push(
                            div()
                                .w_full()
                                .px(px(16.0))
                                .pb(px(8.0))
                                .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                                .text_color(rgba(t.text_secondary))
                                .child(self.uri_protocol_status.clone())
                                .into_any_element(),
                        );
                    }
                }
                rows
            }),
            setting_section(loc::t(loc::Key::Backup), {
                let mut backup_rows: Vec<AnyElement> = vec![
                            self.setting_row(
                                Some("SettingsBackup"),
                                t,
                                Some("\u{EDE1}"),
                                loc::t(loc::Key::SettingsBackup),
                                None,
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child({
                                        let entity = cx.entity().downgrade();
                                        Button::with_id("btn-export", loc::t(loc::Key::ExportSettings))
                                            .variant(PlainButtonVariant::Secondary)
                                            .size(ButtonSize::Md)
                                            .style_override(
                                                crate::plainui_theme::secondary_button_override(t),
                                            )
                                            // The file picker is a blocking Win32 modal; see `run_modal_then`.
                                            .on_click(move |_, _, app| {
                                                let _ = entity.update(app, |this, cx| {
                                                    if this.isolated_preview {
                                                        loc::t(loc::Key::WidgetPreviewSampleData)
                                                            .clone_into(&mut this.backup_status);
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let exported = this.settings_for_export();
                                                    let filter = loc::t(loc::Key::SettingsBackup);
                                                    run_modal_then(
                                                        cx,
                                                        move || {
                                                            prompt::save_file(
                                                                loc::t(loc::Key::ExportSettings),
                                                                "opentaskbar-settings.json",
                                                                filter,
                                                                "*.json",
                                                            )
                                                        },
                                                        move |this, path, cx| {
                                                            let Some(path) = path else {
                                                                return;
                                                            };
                                                            this.backup_status =
                                                                match settings::save_to(
                                                                    &path, &exported,
                                                                ) {
                                                                    Ok(()) => loc::t(loc::Key::BackupExported.arg(path
                                                                            .to_string_lossy()
                                                                            .as_ref())),
                                                                    Err(err) => loc::t(loc::Key::BackupExportFailed.arg(&err.to_string())),
                                                                };
                                                            cx.notify();
                                                        },
                                                    );
                                                });
                                            })
                                    })
                                    .child({
                                        let entity = cx.entity().downgrade();
                                        Button::with_id("btn-import", loc::t(loc::Key::ImportSettings))
                                            .variant(PlainButtonVariant::Secondary)
                                            .size(ButtonSize::Md)
                                            .style_override(
                                                crate::plainui_theme::secondary_button_override(t),
                                            )
                                            .on_click(move |_, _, app| {
                                                let _ = entity.update(app, |this, cx| {
                                                    if this.isolated_preview {
                                                        loc::t(loc::Key::WidgetPreviewSampleData)
                                                            .clone_into(&mut this.backup_status);
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let filter = loc::t(loc::Key::SettingsBackup);
                                                    run_modal_then(
                                                        cx,
                                                        move || {
                                                            prompt::open_file(
                                                                loc::t(loc::Key::ImportSettings),
                                                                filter,
                                                                "*.json",
                                                            )
                                                        },
                                                        move |this, path, cx| {
                                                            let Some(path) = path else {
                                                                return;
                                                            };
                                                            match settings::try_load_from(&path) {
                                                                Ok(imported) => {
                                                                    // Confirm before the replace:
                                                                    // importing overwrites every
                                                                    // setting (and any pending
                                                                    // edits) and saves at once.
                                                                    let has_pending = this.settings
                                                                        != this.saved_settings;
                                                                    let title = loc::t(
                                                                        "SettingImportConfirmTitle",
                                                                    );
                                                                    let message =
                                                                        loc::t(if has_pending {
                                                                            "SettingImportConfirmPendingMessage"
                                                                        } else {
                                                                            "SettingImportConfirmMessage"
                                                                        });
                                                                    run_modal_then(
                                                                        cx,
                                                                        move || {
                                                                            prompt::confirm_replace(
                                                                                title, message,
                                                                            )
                                                                        },
                                                                        move |this,
                                                                              confirmed,
                                                                              cx| {
                                                                            if !confirmed {
                                                                                return;
                                                                            }
                                                                            if this
                                                                                .replace_settings(
                                                                                    imported, cx,
                                                                                )
                                                                            {
                                                                                this.backup_status =
                                                                                    loc::t(loc::Key::BackupImported.arg(path
                                                                                            .to_string_lossy()
                                                                                            .as_ref()));
                                                                            } else if let Some(
                                                                                err,
                                                                            ) = &this.save_error
                                                                            {
                                                                                this.backup_status =
                                                                                    loc::t(loc::Key::BackupImportFailed.arg(err));
                                                                            }
                                                                            cx.notify();
                                                                        },
                                                                    );
                                                                }
                                                                Err(err) => {
                                                                    this.backup_status = loc::t(loc::Key::BackupImportFailed.arg(&err.to_string()));
                                                                }
                                                            }
                                                            cx.notify();
                                                        },
                                                    );
                                                });
                                            })
                                    }),
                                SettingRowLayout::Inline,
                            )
                            .into_any_element(),
                            self.setting_row(
                                Some("ResetDefaults"),
                                t,
                                Some("\u{E777}"),
                                loc::t(loc::Key::ResetDefaults),
                                None,
                                {
                                    let entity = cx.entity().downgrade();
                                    Button::with_id("btn-reset-all", loc::t(loc::Key::Reset))
                                        .variant(PlainButtonVariant::Destructive)
                                        .size(ButtonSize::Md)
                                        .on_click(move |_, _, app| {
                                            let _ = entity.update(app, |_this, cx| {
                                                let title =
                                                    loc::t(loc::Key::SettingResetDefaultsConfirmTitle);
                                                let message =
                                                    loc::t(loc::Key::SettingResetDefaultsConfirmMessage);
                                                run_modal_then(
                                                    cx,
                                                    move || {
                                                        prompt::confirm_replace(title, message)
                                                    },
                                                    move |this, confirmed, cx| {
                                                        if confirmed
                                                            && this.reset_settings(cx)
                                                        {
                                                            this.custom_theme_name.clear();
                                                            this.custom_theme_name_selection = 0..0;
                                                            this.theme_status.clear();
                                                            this.token_apply_status.clear();
                                                        }
                                                    },
                                                );
                                            });
                                        })
                                },
                                SettingRowLayout::Inline,
                            )
                            .into_any_element(),
                        ];
                backup_rows.extend(self.render_backup_ui(t, cx));
                // One shared status line for both backup mechanisms and reset,
                // so a JSON export result never appears under the archive card.
                backup_rows.push(
                    div()
                        .w_full()
                        .px(px(16.0))
                        .pb(px(8.0))
                        .child(status_banner(
                            t,
                            StatusBannerKind::Info,
                            if self.backup_status.is_empty() {
                                loc::t(loc::Key::BackupNoOperation).to_owned()
                            } else {
                                self.backup_status.clone()
                            },
                            None,
                        ))
                        .into_any_element(),
                );
                backup_rows
            }),
        ];
        out
    }
}
