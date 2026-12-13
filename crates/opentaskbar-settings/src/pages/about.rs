use crate::components::badge_primary;
use crate::*;

impl SettingsView {
    pub(crate) fn render_about(&self, t: &UiTheme) -> Vec<AnyElement> {
        let data_dir = settings::app_data_dir().to_string_lossy().into_owned();
        let log_file = paths::rust_log_path().to_string_lossy().into_owned();
        vec![
            section_card(
                t,
                loc::t("Application"),
                vec![
                    self.setting_row(
                        Some("Version"),
                        t,
                        Some("\u{E946}"),
                        loc::t("Version"),
                        None,
                        badge_primary(t, update::DISPLAY_VERSION),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        Some("GitHubRepository"),
                        t,
                        Some("\u{E1D2}"),
                        loc::t("GitHubRepository"),
                        Some(loc::t("SettingDescGitHubRepository").into()),
                        button(
                            "btn-github",
                            t,
                            loc::t("OpenRepository"),
                            ButtonVariant::Secondary,
                            |_, _, _| {
                                pins::launch("https://github.com/alztrk/opentaskbar".to_owned());
                            },
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("PrivacyPolicy"),
                        t,
                        Some("\u{E72E}"),
                        loc::t("PrivacyPolicy"),
                        None,
                        button(
                            "btn-privacy-policy",
                            t,
                            loc::t("Open"),
                            ButtonVariant::Secondary,
                            |_, _, _| {
                                pins::launch(
                                    "https://github.com/alztrk/opentaskbar/blob/master/PRIVACY.md"
                                        .to_owned(),
                                );
                            },
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                ],
            )
            .into_any_element(),
            section_card(
                t,
                loc::t("Diagnostics"),
                vec![
                    self.setting_row(
                        Some("DataFolder"),
                        t,
                        Some("\u{E8B7}"),
                        loc::t("DataFolder"),
                        None,
                        button(
                            "btn-open-data",
                            t,
                            loc::t("Open"),
                            ButtonVariant::Secondary,
                            move |_, _, _| pins::launch(data_dir.clone()),
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        Some("OpenLogFile"),
                        t,
                        Some("\u{E9F5}"),
                        loc::t("OpenLogFile"),
                        None,
                        button(
                            "btn-open-log",
                            t,
                            loc::t("Open"),
                            ButtonVariant::Secondary,
                            move |_, _, _| pins::launch(log_file.clone()),
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        Some("WindowsTaskbar"),
                        t,
                        Some("\u{E777}"),
                        loc::t("WindowsTaskbar"),
                        None,
                        button(
                            "btn-restore-tb",
                            t,
                            loc::t("RestoreWindowsTaskbar"),
                            ButtonVariant::Warning,
                            |_, _, _| opentaskbar_shell::taskbar::restore_from_journal(),
                        ),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                ],
            )
            .into_any_element(),
        ]
    }
}
