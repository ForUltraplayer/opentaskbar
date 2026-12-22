//! Troubleshooting / diagnostics page: creates a local diagnostic package,
//! previews its exact contents and saves it through the native file dialog.
//!
//! The preview is a `DiagnosticSnapshot` held in memory. Saving derives the
//! archive from that same snapshot, so the bytes the user inspected are the
//! bytes written; changing a section selection discards the preview.

use plainui::components::{Button, ButtonSize, ButtonVariant as PlainButtonVariant};

use opentaskbar_core::i18n::StrTranslationExt;

use crate::components::setting_section;
use crate::*;

use opentaskbar_platform::diagnostics::{DiagnosticSnapshot, RedactionTerms, Section};

opentaskbar_core::translation_bundle! {
    struct TroubleshootingStrings {
        page_title: loc::Key::Troubleshooting,
        include_system: loc::Key::DiagnosticIncludeSystem,
        include_settings: loc::Key::DiagnosticIncludeSettings,
        include_logs: loc::Key::DiagnosticIncludeLogs,
        include_crash: loc::Key::DiagnosticIncludeCrash,
        include_journal: loc::Key::DiagnosticIncludeJournal,
        create_preview: loc::Key::DiagnosticCreatePreview,
        save_package: loc::Key::DiagnosticSavePackage,
        preview_files: loc::Key::DiagnosticPreviewFiles,
        preview_content: loc::Key::DiagnosticPreviewContent,
        preview_empty: loc::Key::PreviewUnavailable,
        no_selection: loc::Key::DiagnosticNoSelection,
        collect_failed: loc::Key::DiagnosticCollectFailed,
        save_failed: loc::Key::DiagnosticSaveFailed,
        saved: loc::Key::DiagnosticSaved,
        sensitive_warning: loc::Key::DiagnosticSensitiveWarning,
        no_network: loc::Key::DiagnosticNoNetwork,
        redaction_notice: loc::Key::DiagnosticRedactionNotice,
        safe_mode_title: loc::Key::DiagnosticSafeModeTitle,
        safe_mode_body: loc::Key::DiagnosticSafeModeBody,
        archive_failed: loc::Key::DiagnosticArchiveFailed,
        save_title: loc::Key::DiagnosticSavePackage,
        archive_filter: loc::Key::DiagnosticArchiveFilter,
    }
}

impl SettingsView {
    fn include_label(&self, s: &TroubleshootingStrings, section: Section) -> &'static str {
        match section {
            Section::SystemInfo => s.include_system,
            Section::Settings => s.include_settings,
            Section::Logs => s.include_logs,
            Section::CrashSummary => s.include_crash,
            Section::RecoveryJournal => s.include_journal,
        }
    }

    fn toggle_diagnostic_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.diagnostic_sections = if self.diagnostic_sections.contains(section) {
            self.diagnostic_sections.without(section)
        } else {
            self.diagnostic_sections.with(section)
        };
        // A saved package must match what the preview showed.
        self.diagnostic_preview = None;
        self.diagnostic_selected_file = 0;
        self.diagnostic_status.clear();
        cx.notify();
    }

    fn diagnostic_switch(
        &self,
        id: &'static str,
        section: Section,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.bool_switch(
            id,
            t,
            BoolSwitchBinding::Custom {
                checked: self.diagnostic_sections.contains(section),
                on_toggle: std::rc::Rc::new(move |this, _window, cx| {
                    this.toggle_diagnostic_section(section, cx);
                }),
            },
            cx,
        )
    }

    /// Collects the selected sections synchronously (bounded local I/O) and
    /// keeps the snapshot for preview and save.
    pub(crate) fn collect_diagnostic_preview(&mut self, cx: &mut Context<Self>) {
        let s = loc::t(TroubleshootingStrings::BUNDLE);
        if self.diagnostic_sections.is_empty() {
            s.no_selection.clone_into(&mut self.diagnostic_status);
            self.diagnostic_preview = None;
            cx.notify();
            return;
        }
        match DiagnosticSnapshot::collect(self.diagnostic_sections) {
            Ok(snapshot) => {
                self.diagnostic_preview = Some(snapshot);
                self.diagnostic_selected_file = 0;
                self.diagnostic_status.clear();
            }
            Err(error) => {
                self.diagnostic_preview = None;
                let message = RedactionTerms::from_environment().redact(&error.to_string());
                self.diagnostic_status = loc::t(s.collect_failed.arg(&message));
            }
        }
        cx.notify();
    }

    /// Discards the preview without writing anything.
    pub(crate) fn cancel_diagnostic_preview(&mut self, cx: &mut Context<Self>) {
        self.diagnostic_preview = None;
        self.diagnostic_selected_file = 0;
        self.diagnostic_status.clear();
        cx.notify();
    }

    /// Opens the native save dialog and writes the archive derived from the
    /// current preview. The archive bytes are captured before the dialog opens
    /// so a later selection change cannot alter what is saved.
    pub(crate) fn save_diagnostic_package(&mut self, cx: &mut Context<Self>) {
        let s = loc::t(TroubleshootingStrings::BUNDLE);
        let Some(preview) = self.diagnostic_preview.clone() else {
            s.preview_empty.clone_into(&mut self.diagnostic_status);
            cx.notify();
            return;
        };
        let archive = match preview.archive_bytes() {
            Ok(bytes) => bytes,
            Err(error) => {
                let message = RedactionTerms::from_environment().redact(&error.to_string());
                self.diagnostic_status = loc::t(s.archive_failed.arg(&message));
                cx.notify();
                return;
            }
        };
        let title = s.save_title.to_owned();
        let filter = s.archive_filter.to_owned();
        run_modal_then(
            cx,
            move || prompt::save_file(&title, "opentaskbar-diagnostics.zip", &filter, "*.zip"),
            move |this, path, cx| {
                let Some(path) = path else {
                    return;
                };
                let s = loc::t(TroubleshootingStrings::BUNDLE);
                this.diagnostic_status = match std::fs::write(&path, &archive) {
                    Ok(()) => loc::t(s.saved.arg(path.to_string_lossy().as_ref())),
                    Err(error) => loc::t(
                        s.save_failed
                            .args(&[path.to_string_lossy().as_ref(), &error.to_string()]),
                    ),
                };
                cx.notify();
            },
        );
    }

    pub(crate) fn render_troubleshooting(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = loc::t(TroubleshootingStrings::BUNDLE);
        // Each row is written out literally: the search catalog jumps to these
        // ids, and the settings catalog test verifies every catalogued row id
        // appears as a literal anchor in the rendered sources.
        let include_rows = vec![
            self.setting_row(
                Some("sw-diagnostic-system"),
                t,
                None,
                self.include_label(&s, Section::SystemInfo),
                None,
                self.diagnostic_switch("sw-diagnostic-system", Section::SystemInfo, t, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("sw-diagnostic-settings"),
                t,
                None,
                self.include_label(&s, Section::Settings),
                None,
                self.diagnostic_switch("sw-diagnostic-settings", Section::Settings, t, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("sw-diagnostic-logs"),
                t,
                None,
                self.include_label(&s, Section::Logs),
                None,
                self.diagnostic_switch("sw-diagnostic-logs", Section::Logs, t, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("sw-diagnostic-crash-summary"),
                t,
                None,
                self.include_label(&s, Section::CrashSummary),
                None,
                self.diagnostic_switch("sw-diagnostic-crash-summary", Section::CrashSummary, t, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("sw-diagnostic-recovery-journal"),
                t,
                None,
                self.include_label(&s, Section::RecoveryJournal),
                None,
                self.diagnostic_switch(
                    "sw-diagnostic-recovery-journal",
                    Section::RecoveryJournal,
                    t,
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
        ];

        let warning = div()
            .w_full()
            .px(px(16.0))
            .py(px(10.0))
            .rounded(px(8.0))
            .bg(rgba(t.warning_soft))
            .text_size(px(fonts::scaled_size(12.0)))
            .text_color(rgba(t.warning_fg))
            .child(s.sensitive_warning)
            .into_any_element();

        let has_preview = self.diagnostic_preview.is_some();
        let preview_entity = cx.entity().downgrade();
        let save_entity = cx.entity().downgrade();
        let cancel_entity = cx.entity().downgrade();
        let action_row = div()
            .w_full()
            .px(px(16.0))
            .py(px(10.0))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                self.highlight_target(
                    "btn-diagnostic-preview",
                    t,
                    div().child(
                        Button::new(s.create_preview)
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .disabled(self.diagnostic_sections.is_empty())
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(move |_, _, app| {
                                let _ = preview_entity.update(app, |this, cx| {
                                    this.collect_diagnostic_preview(cx);
                                });
                            }),
                    ),
                ),
            )
            .child(
                self.highlight_target(
                    "btn-diagnostic-save",
                    t,
                    div().child(
                        Button::new(s.save_package)
                            .variant(PlainButtonVariant::Solid)
                            .size(ButtonSize::Md)
                            .disabled(!has_preview)
                            .on_click(move |_, _, app| {
                                let _ = save_entity.update(app, |this, cx| {
                                    this.save_diagnostic_package(cx);
                                });
                            }),
                    ),
                ),
            )
            .child(
                Button::with_id("btn-diagnostic-cancel", loc::t(loc::Key::Cancel))
                    .variant(PlainButtonVariant::Secondary)
                    .size(ButtonSize::Md)
                    .disabled(!has_preview)
                    .style_override(crate::plainui_theme::secondary_button_override(t))
                    .on_click(move |_, _, app| {
                        let _ = cancel_entity.update(app, |this, cx| {
                            this.cancel_diagnostic_preview(cx);
                        });
                    }),
            )
            .into_any_element();

        let mut package_rows = vec![warning, action_row];
        if !self.diagnostic_status.is_empty() {
            package_rows.push(
                div()
                    .w_full()
                    .px(px(16.0))
                    .pb(px(8.0))
                    .text_size(px(fonts::scaled_size(12.0)))
                    .text_color(rgba(t.text_secondary))
                    .child(self.diagnostic_status.clone())
                    .into_any_element(),
            );
        }

        let mut blocks = vec![
            setting_section(s.page_title, include_rows),
            setting_section(loc::t(loc::Key::Diagnostics), package_rows),
        ];

        if let Some(preview) = &self.diagnostic_preview {
            let files = preview.files();
            let selected = self
                .diagnostic_selected_file
                .min(files.len().saturating_sub(1));
            let file_buttons: Vec<AnyElement> = files
                .iter()
                .enumerate()
                .map(|(index, file)| {
                    let entity = cx.entity().downgrade();
                    Button::with_id(
                        SharedString::from(format!("diag-file-{index}")),
                        file.name.clone(),
                    )
                    .variant(if index == selected {
                        PlainButtonVariant::Solid
                    } else {
                        PlainButtonVariant::Secondary
                    })
                    .size(ButtonSize::Sm)
                    .on_click(move |_, _, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.diagnostic_selected_file = index;
                            cx.notify();
                        });
                    })
                    .into_any_element()
                })
                .collect();
            let content = files.get(selected).map_or_else(String::new, |file| {
                let full = String::from_utf8_lossy(&file.bytes);
                let mut text: String = full.chars().take(4_000).collect();
                if full.chars().count() > 4_000 {
                    text.push('…');
                }
                text
            });
            blocks.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .py(px(8.0))
                    .child(
                        div()
                            .px(px(16.0))
                            .text_size(px(fonts::scaled_size(12.0)))
                            .text_color(rgba(t.text_secondary))
                            .child(s.no_network),
                    )
                    .child(
                        div()
                            .px(px(16.0))
                            .text_size(px(fonts::scaled_size(12.0)))
                            .text_color(rgba(t.text_secondary))
                            .child(s.redaction_notice),
                    )
                    .child(
                        div()
                            .px(px(16.0))
                            .flex()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(fonts::scaled_size(11.0)))
                                    .text_color(rgba(t.text_secondary))
                                    .child(s.preview_files),
                            )
                            .children(file_buttons),
                    )
                    .child(
                        div()
                            .px(px(16.0))
                            .text_size(px(fonts::scaled_size(11.0)))
                            .text_color(rgba(t.text_secondary))
                            .child(s.preview_content),
                    )
                    .child(
                        div()
                            .id("diagnostic-preview-content")
                            .mx(px(16.0))
                            .max_h(px(300.0))
                            .overflow_y_scroll()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(rgba(t.border))
                            .bg(rgba(t.popover_bg))
                            .p(px(10.0))
                            .text_size(px(fonts::scaled_size(11.0)))
                            .text_color(rgba(t.text_primary))
                            .child(content),
                    )
                    .into_any_element(),
            );
        }

        blocks.push(setting_section(
            s.safe_mode_title,
            vec![
                self.highlight_target(
                    "DiagnosticSafeModeTitle",
                    t,
                    div()
                        .w_full()
                        .px(px(16.0))
                        .py(px(8.0))
                        .text_size(px(fonts::scaled_size(12.0)))
                        .text_color(rgba(t.text_secondary))
                        .child(s.safe_mode_body),
                )
                .into_any_element(),
            ],
        ));
        blocks
    }
}
