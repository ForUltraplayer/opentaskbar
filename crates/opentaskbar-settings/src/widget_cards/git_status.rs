use crate::*;

opentaskbar_core::translation_bundle! {
    struct GitStatusDrawerStrings {
        pick_repository: loc::Key::GitStatusPickRepository,
        choose_repository: loc::Key::GitStatusChooseRepository,
        repository: loc::Key::GitStatusRepository,
        repository_desc: loc::Key::GitStatusRepositoryDescription,
        refresh: loc::Key::GitStatusRefresh,
        refresh_desc: loc::Key::GitStatusRefreshDescription,
        show_branch: loc::Key::GitStatusShowBranch,
        show_branch_desc: loc::Key::GitStatusShowBranchDescription,
        show_changes: loc::Key::GitStatusShowChanges,
        show_changes_desc: loc::Key::GitStatusShowChangesDescription,
    }
}

impl SettingsView {
    pub(crate) fn render_git_status_drawer(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = loc::t(GitStatusDrawerStrings::BUNDLE);
        let choose_repository = s.choose_repository;
        let repository_path = self.settings.git_status_repo_path();
        let repository_description = if repository_path.is_empty() {
            s.repository_desc.to_owned()
        } else {
            loc::t(loc::Key::GitStatusRepositorySelected.arg(&repository_path))
        };
        let repository_button = button(
            "gitstatus-repository-picker",
            t,
            s.pick_repository,
            ButtonVariant::Secondary,
            cx.listener(move |_, _, _, cx| {
                run_modal_then(
                    cx,
                    move || prompt::open_folder(choose_repository),
                    |this, selected, cx| {
                        let Some(path) = selected else {
                            return;
                        };
                        let Some(path) = path.to_str() else {
                            return;
                        };
                        this.settings.set_git_status_repo_path(path.to_owned());
                        this.auto_save(cx);
                    },
                );
            }),
        );

        let refresh_seconds = self.settings.git_status_refresh_seconds();
        let refresh_options = [15_u32, 30, 60, 300]
            .into_iter()
            .map(|seconds| {
                (
                    loc::t(loc::Key::GitStatusRefreshSecondsOption.arg(&seconds.to_string())),
                    seconds,
                )
            })
            .collect();

        let mut rows = vec![
            self.setting_row(
                None,
                t,
                Some("\u{E8B7}"),
                s.repository,
                Some(repository_description.into()),
                repository_button,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                None,
                t,
                Some("\u{E895}"),
                s.refresh,
                Some(s.refresh_desc.into()),
                self.enum_dropdown(
                    "gitstatus-refresh",
                    t,
                    refresh_options,
                    refresh_seconds,
                    |this, seconds, cx| {
                        this.settings.set_git_status_refresh_seconds(seconds);
                        this.auto_save(cx);
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            )
            .into_any_element(),
            self.setting_row(
                Some("GitStatusShowBranch"),
                t,
                Some("\u{E8A5}"),
                s.show_branch,
                Some(s.show_branch_desc.into()),
                self.bool_switch(
                    "gitstatus-show-branch",
                    t,
                    BoolSwitchBinding::Custom {
                        checked: self.settings.git_status_show_branch(),
                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                            let show = !this.settings.git_status_show_branch();
                            this.settings.set_git_status_show_branch(show);
                            this.auto_save(cx);
                        }),
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("GitStatusShowChanges"),
                t,
                Some("\u{E8A5}"),
                s.show_changes,
                Some(s.show_changes_desc.into()),
                self.bool_switch(
                    "gitstatus-show-changes",
                    t,
                    BoolSwitchBinding::Custom {
                        checked: self.settings.git_status_show_changes(),
                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                            let show = !this.settings.git_status_show_changes();
                            this.settings.set_git_status_show_changes(show);
                            this.auto_save(cx);
                        }),
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
        ];

        // Additional repositories, each with its own dock chip (`gitstatus:<n>`).
        // The setter dedupes, excludes the primary path and caps the total at 4.
        let add_button = button(
            "gitstatus-add-repository",
            t,
            s.pick_repository,
            ButtonVariant::Secondary,
            cx.listener(move |_, _, _, cx| {
                run_modal_then(
                    cx,
                    move || prompt::open_folder(choose_repository),
                    |this, selected, cx| {
                        let Some(path) = selected else {
                            return;
                        };
                        let Some(path) = path.to_str() else {
                            return;
                        };
                        let mut extras = this.settings.git_status_extra_repo_paths();
                        extras.push(path.to_owned());
                        this.settings.set_git_status_extra_repo_paths(extras);
                        this.auto_save(cx);
                    },
                );
            }),
        );
        rows.push(
            self.setting_row(
                None,
                t,
                Some("\u{E8B7}"),
                s.repository,
                Some(s.repository_desc.into()),
                add_button,
                SettingRowLayout::Inline,
            )
            .into_any_element(),
        );
        for extra_path in self.settings.git_status_extra_repo_paths() {
            let remove_path = extra_path.clone();
            let remove_button = button(
                SharedString::from(format!("gitstatus-remove-extra-{extra_path}")),
                t,
                loc::t(loc::Key::AiUsageApiKeyClear),
                ButtonVariant::DangerSubtle,
                cx.listener(move |this, _, _, cx| {
                    let mut extras = this.settings.git_status_extra_repo_paths();
                    extras.retain(|value| !value.eq_ignore_ascii_case(&remove_path));
                    this.settings.set_git_status_extra_repo_paths(extras);
                    this.auto_save(cx);
                }),
            );
            rows.push(
                self.setting_row(
                    None,
                    t,
                    None,
                    s.repository,
                    Some(loc::t(loc::Key::GitStatusRepositorySelected.arg(&extra_path)).into()),
                    remove_button,
                    SettingRowLayout::Inline,
                )
                .into_any_element(),
            );
        }
        rows
    }
}
