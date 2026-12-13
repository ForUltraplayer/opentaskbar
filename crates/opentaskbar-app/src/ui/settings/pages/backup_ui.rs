#![allow(clippy::implicit_clone, clippy::map_unwrap_or)]
use crate::ui::settings::*;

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
                loc::t("ThemePackExport"),
                ButtonVariant::Secondary,
                cx.listener(|this, _, _, cx| {
                    let data = build_backup(&this.settings_for_export());
                    let filter = loc::t("BackupArchiveName");
                    run_modal_then(
                        cx,
                        move || {
                            prompt::save_file(
                                &loc::t("FullBackupExport"),
                                "opentaskbar-backup.otbackup",
                                &filter,
                                "*.otbackup",
                            )
                        },
                        move |this, path, cx| {
                            let Some(path) = path else {
                                return;
                            };
                            this.backup_status = match std::fs::write(&path, data) {
                                Ok(()) => {
                                    loc::t_fmt("BackupExported", &[path.to_string_lossy().as_ref()])
                                }
                                Err(err) => loc::t_fmt("BackupExportFailed", &[&err.to_string()]),
                            };
                            cx.notify();
                        },
                    );
                }),
            ))
            .child(button(
                "btn-backup-inspect",
                t,
                loc::t("FullBackupInspect"),
                ButtonVariant::Secondary,
                cx.listener(|_this, _, _, cx| {
                    let filter = loc::t("BackupArchiveName");
                    run_modal_then(
                        cx,
                        move || {
                            prompt::open_file(&loc::t("FullBackupInspect"), &filter, "*.otbackup")
                        },
                        move |this, path, cx| {
                            let Some(path) = path else {
                                return;
                            };
                            match std::fs::read(&path) {
                                Ok(data) => {
                                    let preview = inspect_backup(&data);
                                    this.backup_status = if preview.valid {
                                        loc::t_fmt(
                                            "BackupValid",
                                            &[path.to_string_lossy().as_ref()],
                                        )
                                    } else {
                                        loc::t_fmt(
                                            "BackupErrorWithPath",
                                            &[
                                                path.to_string_lossy().as_ref(),
                                                preview.error.as_deref().unwrap_or_default(),
                                            ],
                                        )
                                    };
                                    this.backup_preview = Some(preview);
                                }
                                Err(err) => {
                                    this.backup_status =
                                        loc::t_fmt("BackupReadFailed", &[&err.to_string()]);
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
                loc::t("ThemePackImport"),
                ButtonVariant::Secondary,
                cx.listener(|_this, _, _, cx| {
                    let filter = loc::t("BackupArchiveName");
                    run_modal_then(
                        cx,
                        move || {
                            prompt::open_file(&loc::t("FullBackupImport"), &filter, "*.otbackup")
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
                            let title = loc::t("SettingImportConfirmTitle");
                            let message = loc::t(if has_pending {
                                "SettingImportConfirmPendingMessage"
                            } else {
                                "SettingImportConfirmMessage"
                            });
                            run_modal_then(
                                cx,
                                move || prompt::confirm_replace(&title, &message),
                                move |this, confirmed, cx| {
                                    if !confirmed {
                                        return;
                                    }
                                    match std::fs::read(&path).map_err(|e| e.to_string()).and_then(
                                        |data| {
                                            PreparedBackupImport::prepare(&data, &theme_folder())
                                        },
                                    ) {
                                        Ok(prepared) => {
                                            // Settings first: `replace_settings`
                                            // may refuse (unreadable file) — the
                                            // staged themes must not be committed
                                            // in that case; dropping `prepared`
                                            // removes the staging directory.
                                            if this
                                                .replace_settings(prepared.settings().clone(), cx)
                                            {
                                                match prepared.commit_themes() {
                                                    Ok(_) => {
                                                        this.backup_status = loc::t_fmt(
                                                            "BackupImported",
                                                            &[path.to_string_lossy().as_ref()],
                                                        );
                                                    }
                                                    Err(err) => {
                                                        this.backup_status = loc::t_fmt(
                                                            "BackupImportFailed",
                                                            &[&err],
                                                        );
                                                    }
                                                }
                                            } else if let Some(err) = &this.save_error {
                                                this.backup_status =
                                                    loc::t_fmt("BackupImportFailed", &[err]);
                                            }
                                        }
                                        Err(err) => {
                                            this.backup_status = loc::t_fmt(
                                                "BackupImportFailed",
                                                &[&err.to_string()],
                                            );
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
                loc::t("FullBackupArchive"),
                Some(loc::t("SettingDescFullBackupArchive").into()),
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
                    .text_size(px(11.0))
                    .text_color(rgba(t.text_primary))
                    .child(loc::t_fmt(
                        "BackupSummary",
                        &[
                            &preview.pinned_apps.to_string(),
                            &preview.theme_files.to_string(),
                            preview
                                .settings
                                .as_ref()
                                .map(|s| s.weather_city.as_str())
                                .unwrap_or("—"),
                        ],
                    ))
                    .into_any_element(),
            );
        }
        rows
    }
}
