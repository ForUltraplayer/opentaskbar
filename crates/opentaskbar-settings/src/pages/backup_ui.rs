#![allow(clippy::implicit_clone, clippy::map_unwrap_or)]
use crate::*;
use opentaskbar_design::tokens::TypeRole;

impl SettingsView {
    pub(crate) fn render_backup_ui(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Every button here opens a blocking Win32 file picker. It must never run inside the
        // click listener, where `AppCell` is borrowed and the picker's own message pump would
        // dispatch pending tasks straight into a `RefCell already borrowed` panic.
        let action_bar = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(button(
                "btn-backup-export",
                t,
                loc::t(loc::Key::ThemePackExport),
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| {
                    if this.isolated_preview {
                        loc::t(loc::Key::WidgetPreviewSampleData)
                            .clone_into(&mut this.backup_status);
                        cx.notify();
                        return;
                    }
                    let data = match try_build_backup(&this.settings_for_export()) {
                        Ok(data) => data,
                        Err(err) => {
                            this.backup_status = format!("{}: {err}", loc::t(loc::Key::BackupExportFailed));
                            cx.notify();
                            return;
                        }
                    };
                    let filter = loc::t(loc::Key::BackupArchiveName);
                    run_modal_then(
                        cx,
                        move || {
                            prompt::save_file(
                                loc::t(loc::Key::FullBackupExport),
                                "opentaskbar-backup.otbackup",
                                filter,
                                "*.otbackup",
                            )
                        },
                        move |this, path, cx| {
                            let Some(path) = path else {
                                return;
                            };
                            this.backup_status = match std::fs::write(&path, data) {
                                Ok(()) => {
                                    loc::t(loc::Key::BackupExported.arg(path.to_string_lossy().as_ref()))
                                }
                                Err(err) => loc::t(loc::Key::BackupErrorWithPath.args(&[path.to_string_lossy().as_ref(), &err.to_string()])),
                            };
                            cx.notify();
                        },
                    );
                }),
            ))
            .child(button(
                "btn-backup-inspect",
                t,
                loc::t(loc::Key::FullBackupInspect),
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| {
                    if this.isolated_preview {
                        loc::t(loc::Key::WidgetPreviewSampleData)
                            .clone_into(&mut this.backup_status);
                        cx.notify();
                        return;
                    }
                    let filter = loc::t(loc::Key::BackupArchiveName);
                    run_modal_then(
                        cx,
                        move || {
                            prompt::open_file(loc::t(loc::Key::FullBackupInspect), filter, "*.otbackup")
                        },
                        move |this, path, cx| {
                            let Some(path) = path else {
                                return;
                            };
                            match read_backup_file(&path) {
                                Ok(data) => {
                                    let preview = inspect_backup(&data);
                                    this.backup_status = if preview.valid {
                                        loc::t(loc::Key::BackupValid.arg(path.to_string_lossy().as_ref()))
                                    } else {
                                        loc::t(loc::Key::BackupErrorWithPath.args(&[
                                                path.to_string_lossy().as_ref(),
                                                preview.error.as_deref().unwrap_or_default(),
                                            ]))
                                    };
                                    this.backup_preview = Some(preview);
                                }
                                Err(err) => {
                                    this.backup_status = loc::t(loc::Key::BackupReadFailed.arg(&err));
                                }
                            }
                            cx.notify();
                        },
                    );
                }),
            ))
            .child(button(
                "btn-backup-import",
                t,
                loc::t(loc::Key::ThemePackImport),
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| {
                    if this.isolated_preview {
                        loc::t(loc::Key::WidgetPreviewSampleData)
                            .clone_into(&mut this.backup_status);
                        cx.notify();
                        return;
                    }
                    let filter = loc::t(loc::Key::BackupArchiveName);
                    run_modal_then(
                        cx,
                        move || {
                            prompt::open_file(loc::t(loc::Key::FullBackupImport), filter, "*.otbackup")
                        },
                        move |this, path, cx| {
                            let Some(path) = path else {
                                return;
                            };
                            // Confirm before parsing: the import overwrites
                            // every setting (incl. pending edits). Theme files
                            // are only staged here and committed after the
                            // settings write succeeds (see below).
                            let has_pending = this.settings != this.saved_settings;
                            let title = loc::t(loc::Key::SettingImportConfirmTitle);
                            let message = loc::t(if has_pending {
                                "SettingImportConfirmPendingMessage"
                            } else {
                                "SettingImportConfirmMessage"
                            });
                            run_modal_then(
                                cx,
                                move || prompt::confirm_replace(title, message),
                                move |this, confirmed, cx| {
                                    if !confirmed {
                                        return;
                                    }
                                    match read_backup_file(&path).and_then(|data| {
                                        PreparedBackupImport::prepare(&data, &theme_folder())
                                    }) {
                                        Ok(prepared) => {
                                            // Themes first, settings second:
                                            // the guard rolls the theme writes
                                            // back unless the settings save
                                            // succeeds and finalizes it.
                                            let settings = prepared.settings().clone();
                                            match prepared.commit_themes_guarded() {
                                                Ok(guard) => {
                                                    if this.replace_settings(settings, cx) {
                                                        guard.finalize();
                                                        this.backup_status = loc::t(loc::Key::BackupImported.arg(path.to_string_lossy().as_ref()));
                                                    } else {
                                                        let save_error =
                                                            this.save_error.clone();
                                                        match guard.rollback() {
                                                            Ok(()) => {
                                                                this.backup_status =
                                                                    save_error.map_or_else(
                                                                        || {
                                                                            loc::t(
                                                                                "BackupImportFailed",
                                                                            )
                                                                            .to_owned()
                                                                        },
                                                                        |err| {
                                                                            loc::t(loc::Key::BackupImportFailed.arg(&err))
                                                                        },
                                                                    );
                                                            }
                                                            Err(err) => {
                                                                // Recovery files
                                                                // remain on disk;
                                                                // the message names
                                                                // their location.
                                                                this.backup_status = err;
                                                            }
                                                        }
                                                    }
                                                }
                                                Err(err) => {
                                                    this.backup_status =
                                                        loc::t(loc::Key::BackupImportFailed.arg(&err));
                                                }
                                            }
                                        }
                                        Err(err) => {
                                            this.backup_status = loc::t(loc::Key::BackupImportFailed.arg(&err.to_string()));
                                        }
                                    }
                                    cx.notify();
                                },
                            );
                        },
                    );
                }),
            ));

        let mut rows: Vec<AnyElement> = vec![
            // Three archive buttons: stacked below the label so they wrap inside the card
            // instead of overlapping the row title or the next row.
            self.setting_row(
                None,
                t,
                Some("\u{EDE1}"),
                loc::t(loc::Key::FullBackupArchive),
                Some(loc::t(loc::Key::SettingDescFullBackupArchive).into()),
                action_bar,
                SettingRowLayout::Stack,
            )
            .into_any_element(),
        ];
        if let Some(preview) = &self.backup_preview
            && preview.valid
        {
            rows.push(
                div()
                    .w_full()
                    .px(px(16.0))
                    .pb(px(8.0))
                    .text_size(px(fonts::scaled_role_size(TypeRole::Metadata)))
                    .text_color(rgba(t.text_primary))
                    .child(loc::t(
                        loc::Key::BackupSummary.args(&[
                            &preview.pinned_apps.to_string(),
                            &preview.theme_files.to_string(),
                            preview
                                .settings
                                .as_ref()
                                .map(|s| s.weather_city.as_str())
                                .unwrap_or("–"),
                        ]),
                    ))
                    .into_any_element(),
            );
        }
        rows
    }
}
