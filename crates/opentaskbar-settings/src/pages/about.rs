use plainui::components::{
    Badge, BadgeSize, BadgeVariant, Button, ButtonSize, ButtonVariant as PlainButtonVariant,
};
use plainui::semantic::SemanticColor;
use plainui::style::{Style, StyleColor};

use crate::components::setting_section;
use crate::*;

opentaskbar_core::translation_bundle! {
    struct AboutStrings {
        application: loc::Key::Application,
        version: loc::Key::Version,
        github_repository: loc::Key::GitHubRepository,
        github_repository_desc: loc::Key::SettingDescGitHubRepository,
        open_repository: loc::Key::OpenRepository,
        privacy_policy: loc::Key::PrivacyPolicy,
        open: loc::Key::Open,
        diagnostics: loc::Key::Diagnostics,
        data_folder: loc::Key::DataFolder,
        open_log_file: loc::Key::OpenLogFile,
        windows_taskbar: loc::Key::WindowsTaskbar,
        restore_windows_taskbar: loc::Key::RestoreWindowsTaskbar,
    }
}

impl SettingsView {
    pub(crate) fn render_about(&self, t: &UiTheme) -> Vec<AnyElement> {
        let s = loc::t(AboutStrings::BUNDLE);
        let data_dir = settings::app_data_dir().to_string_lossy().into_owned();
        let log_file = paths::rust_log_path().to_string_lossy().into_owned();
        vec![
            setting_section(
                s.application,
                vec![
                    self.setting_row(
                        Some("Version"),
                        t,
                        Some("\u{E946}"),
                        s.version,
                        None,
                        Badge::new(update::DISPLAY_VERSION)
                            .variant(BadgeVariant::Soft)
                            .size(BadgeSize::Sm)
                            .style(
                                Style::new()
                                    .bg(StyleColor::Custom(crate::plainui_theme::rgba_u32_to_hsla(
                                        t.accent_soft,
                                    )))
                                    .text_color(StyleColor::Semantic(SemanticColor::Foreground)),
                            ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("GitHubRepository"),
                        t,
                        Some("\u{E1D2}"),
                        s.github_repository,
                        Some(s.github_repository_desc.into()),
                        Button::with_id("btn-github", s.open_repository)
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(|_, _, _| {
                                pins::launch("https://github.com/alztrk/opentaskbar".to_owned());
                            }),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("PrivacyPolicy"),
                        t,
                        Some("\u{E72E}"),
                        s.privacy_policy,
                        None,
                        Button::with_id("btn-privacy-policy", s.open)
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(|_, _, _| {
                                pins::launch(
                                    "https://github.com/alztrk/opentaskbar/blob/master/PRIVACY.md"
                                        .to_owned(),
                                );
                            }),
                        SettingRowLayout::Inline,
                    ),
                ],
            ),
            setting_section(
                s.diagnostics,
                vec![
                    self.setting_row(
                        Some("DataFolder"),
                        t,
                        Some("\u{E8B7}"),
                        s.data_folder,
                        None,
                        Button::with_id("btn-open-data", s.open)
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(move |_, _, _| pins::launch(data_dir.clone())),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("OpenLogFile"),
                        t,
                        Some("\u{E9F5}"),
                        s.open_log_file,
                        None,
                        Button::with_id("btn-open-log", s.open)
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(move |_, _, _| pins::launch(log_file.clone())),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("WindowsTaskbar"),
                        t,
                        Some("\u{E777}"),
                        s.windows_taskbar,
                        None,
                        button(
                            "btn-restore-tb",
                            t,
                            s.restore_windows_taskbar,
                            ButtonVariant::Warning,
                            |_, _, _| opentaskbar_shell::taskbar::restore_from_journal(),
                        ),
                        SettingRowLayout::Inline,
                    ),
                ],
            ),
        ]
    }
}
