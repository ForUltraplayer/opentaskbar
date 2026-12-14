use plainui::components::{
    Badge, BadgeSize, BadgeVariant, Button, ButtonSize, ButtonVariant as PlainButtonVariant,
};
use plainui::semantic::SemanticColor;
use plainui::style::{Style, StyleColor};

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
                    )
                    .into_any_element(),
                    self.setting_row(
                        Some("GitHubRepository"),
                        t,
                        Some("\u{E1D2}"),
                        loc::t("GitHubRepository"),
                        Some(loc::t("SettingDescGitHubRepository").into()),
                        Button::with_id("btn-github", loc::t("OpenRepository"))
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
                        loc::t("PrivacyPolicy"),
                        None,
                        Button::with_id("btn-privacy-policy", loc::t("Open"))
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
                        Button::with_id("btn-open-data", loc::t("Open"))
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(move |_, _, _| pins::launch(data_dir.clone())),
                        SettingRowLayout::Inline,
                    )
                    .into_any_element(),
                    self.setting_row(
                        Some("OpenLogFile"),
                        t,
                        Some("\u{E9F5}"),
                        loc::t("OpenLogFile"),
                        None,
                        Button::with_id("btn-open-log", loc::t("Open"))
                            .variant(PlainButtonVariant::Secondary)
                            .size(ButtonSize::Md)
                            .style_override(crate::plainui_theme::secondary_button_override(t))
                            .on_click(move |_, _, _| pins::launch(log_file.clone())),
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
