//! Startup flags, Safe Mode policy and diagnostic export requests.
//!
//! Parsing is pure and lives here so every flag combination is unit tested
//! without creating a dock. Safe Mode overrides are applied to an in-memory
//! `DockSettings` copy only; the persisted file is never written by these
//! helpers.

use std::path::{Path, PathBuf};

use opentaskbar_core::settings::{AppTheme, AutoHideMode, DockSettings};

pub const SAFE_MODE_ARG: &str = "--safe-mode";
pub const DISABLE_HOOKS_ARG: &str = "--disable-hooks";
pub const DISABLE_WIDGETS_ARG: &str = "--disable-widgets";
pub const NO_HIDE_TASKBAR_ARG: &str = "--no-hide-taskbar";
pub const EXPORT_DIAGNOSTICS_ARG: &str = "--export-diagnostics";

/// A one-shot diagnostic export. `output` is `None` when the user let the
/// default location apply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiagnosticExportRequest {
    pub output: Option<PathBuf>,
}

/// Parsed startup flags. Unknown arguments stay with the other startup
/// parsers (`external_command`, render mode, worker modes).
//
// The fields mirror independent command-line flags; collapsing them into a
// state machine would make the one-to-one flag mapping harder to read.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub safe_mode: bool,
    pub disable_hooks: bool,
    pub disable_widgets: bool,
    pub no_hide_taskbar: bool,
    pub export_diagnostics: Option<DiagnosticExportRequest>,
}

impl LaunchOptions {
    #[must_use]
    pub fn parse(args: &[String]) -> Self {
        let mut options = Self::default();
        let mut index = 0;
        while index < args.len() {
            let arg = args[index].as_str();
            match arg {
                SAFE_MODE_ARG => options.safe_mode = true,
                DISABLE_HOOKS_ARG => options.disable_hooks = true,
                DISABLE_WIDGETS_ARG => options.disable_widgets = true,
                NO_HIDE_TASKBAR_ARG => options.no_hide_taskbar = true,
                EXPORT_DIAGNOSTICS_ARG => {
                    let output = args
                        .get(index + 1)
                        .filter(|next| !next.starts_with("--"))
                        .map(PathBuf::from);
                    if output.is_some() {
                        index += 1;
                    }
                    options.export_diagnostics = Some(DiagnosticExportRequest { output });
                }
                _ => {
                    if let Some(value) = arg.strip_prefix("--export-diagnostics=") {
                        options.export_diagnostics = Some(DiagnosticExportRequest {
                            output: (!value.is_empty()).then(|| PathBuf::from(value)),
                        });
                    }
                }
            }
            index += 1;
        }
        options
    }

    /// Global input hooks (low-level mouse/keyboard, hotkeys, Alt+Tab) are off
    /// in Safe Mode or with `--disable-hooks`.
    #[must_use]
    pub const fn hooks_enabled(&self) -> bool {
        !(self.safe_mode || self.disable_hooks)
    }

    /// Widgets (built-in and custom sidecars) are off in Safe Mode or with
    /// `--disable-widgets`.
    #[must_use]
    pub const fn widgets_enabled(&self) -> bool {
        !(self.safe_mode || self.disable_widgets)
    }

    /// Whether this session may hide the Windows taskbar.
    #[must_use]
    pub const fn taskbar_replacement_allowed(&self) -> bool {
        !(self.safe_mode || self.no_hide_taskbar)
    }

    /// Safe Mode applies a built-in theme instead of the user's theme pack.
    #[must_use]
    pub const fn safe_theme(&self) -> bool {
        self.safe_mode
    }

    /// True when this session runs with in-memory overrides that must not be
    /// written back to `settings.json`.
    #[must_use]
    pub const fn applies_session_overrides(&self) -> bool {
        self.safe_mode || self.disable_hooks || self.disable_widgets || self.no_hide_taskbar
    }

    /// Applies session-only overrides. The caller must never persist the
    /// result: Safe Mode is a read-only view of the user's configuration.
    pub fn apply_to_settings(&self, settings: &mut DockSettings) {
        if !self.taskbar_replacement_allowed() {
            settings.replace_windows_taskbar = false;
            // A visible native taskbar plus an auto-hidden dock is confusing
            // and can leave the pointer trapped between two reveal zones.
            settings.auto_hide = AutoHideMode::Disabled;
        }
        if self.safe_theme() {
            settings.theme_pack.clear();
            settings.theme = AppTheme::System;
            settings.animations_enabled = false;
            settings.magnification_enabled = false;
            settings.enable_3d_alt_tab = false;
        }
        if !self.hooks_enabled() {
            settings.enable_3d_alt_tab = false;
        }
        if !self.widgets_enabled() {
            settings.enabled_widgets.clear();
            settings.installed_widgets.clear();
            settings.show_clock_widget = false;
            settings.show_system_stats_widget = false;
            settings.dynamic_island_enable = false;
        }
    }

    /// Default export location when the CLI request has no explicit path:
    /// the app-owned data directory, which always exists for a running install.
    #[must_use]
    pub fn default_export_path(&self) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        opentaskbar_core::paths::shared_app_data_dir()
            .join("diagnostics")
            .join(format!("opentaskbar-diagnostics-{stamp}.zip"))
    }

    /// Resolved output path for a requested export.
    #[must_use]
    pub fn export_path(&self, request: &DiagnosticExportRequest) -> PathBuf {
        request
            .output
            .clone()
            .unwrap_or_else(|| self.default_export_path())
    }
}

/// Whether a requested export path can be created without surprising the
/// user: the file must not be an existing directory and its parent must exist
/// (the Settings picker guarantees this; the CLI does not create directories
/// silently).
#[must_use]
pub fn export_path_is_usable(path: &Path) -> bool {
    !path.is_dir() && path.parent().is_none_or(Path::exists)
}

/// Subset of the launch flags the dock runtime needs after settings have been
/// sanitized and hooks have been decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockRuntimeOptions {
    pub hooks: bool,
    pub safe_mode: bool,
}

impl DockRuntimeOptions {
    #[must_use]
    pub const fn from_launch(options: &LaunchOptions) -> Self {
        Self {
            hooks: options.hooks_enabled(),
            safe_mode: options.safe_mode,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> LaunchOptions {
        LaunchOptions::parse(&args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn no_flags_keep_every_feature_enabled() {
        let options = parse(&[]);
        assert_eq!(options, LaunchOptions::default());
        assert!(options.hooks_enabled());
        assert!(options.widgets_enabled());
        assert!(options.taskbar_replacement_allowed());
        assert!(options.export_diagnostics.is_none());
    }

    #[test]
    fn safe_mode_disables_hooks_widgets_and_taskbar_replacement() {
        let options = parse(&[SAFE_MODE_ARG]);
        assert!(options.safe_mode);
        assert!(!options.hooks_enabled());
        assert!(!options.widgets_enabled());
        assert!(!options.taskbar_replacement_allowed());
        assert!(options.safe_theme());
    }

    #[test]
    fn individual_disables_do_not_imply_safe_mode() {
        let options = parse(&[DISABLE_HOOKS_ARG, DISABLE_WIDGETS_ARG, NO_HIDE_TASKBAR_ARG]);
        assert!(!options.safe_mode);
        assert!(!options.safe_theme());
        assert!(!options.hooks_enabled());
        assert!(!options.widgets_enabled());
        assert!(!options.taskbar_replacement_allowed());
        assert!(options.applies_session_overrides());
        assert!(!parse(&[]).applies_session_overrides());
    }

    #[test]
    fn export_accepts_separate_and_inline_paths() {
        let separate = parse(&[EXPORT_DIAGNOSTICS_ARG, r"D:\out\one.zip", SAFE_MODE_ARG]);
        assert!(separate.safe_mode);
        assert_eq!(
            separate.export_diagnostics,
            Some(DiagnosticExportRequest {
                output: Some(PathBuf::from(r"D:\out\one.zip"))
            })
        );
        let inline = parse(&["--export-diagnostics=D:\\out\\two.zip"]);
        assert_eq!(
            inline.export_diagnostics,
            Some(DiagnosticExportRequest {
                output: Some(PathBuf::from(r"D:\out\two.zip"))
            })
        );
        let default = parse(&[EXPORT_DIAGNOSTICS_ARG, SAFE_MODE_ARG]);
        assert_eq!(
            default.export_diagnostics,
            Some(DiagnosticExportRequest { output: None })
        );
    }

    #[test]
    fn export_does_not_swallow_the_next_flag() {
        let options = parse(&[EXPORT_DIAGNOSTICS_ARG, NO_HIDE_TASKBAR_ARG]);
        assert!(options.no_hide_taskbar);
        assert_eq!(
            options.export_diagnostics,
            Some(DiagnosticExportRequest { output: None })
        );
    }

    #[test]
    fn safe_mode_overrides_are_in_memory_only() {
        let mut settings = DockSettings {
            replace_windows_taskbar: true,
            auto_hide: AutoHideMode::Smart,
            theme_pack: "my-custom-pack".to_owned(),
            enable_3d_alt_tab: true,
            enabled_widgets: vec!["clock".to_owned()],
            show_clock_widget: true,
            ..DockSettings::default()
        };
        parse(&[SAFE_MODE_ARG]).apply_to_settings(&mut settings);
        assert!(!settings.replace_windows_taskbar);
        assert_eq!(settings.auto_hide, AutoHideMode::Disabled);
        assert_eq!(settings.theme_pack, "");
        assert!(!settings.enable_3d_alt_tab);
        assert_eq!(settings.enabled_widgets, Vec::<String>::new());
        assert!(!settings.show_clock_widget);
        // The helper has no filesystem access: the overrides exist only in
        // this in-memory copy and nothing was written.
    }

    #[test]
    fn no_hide_taskbar_alone_keeps_theme_and_widgets() {
        let mut settings = DockSettings {
            theme_pack: "pack".to_owned(),
            enabled_widgets: vec!["clock".to_owned()],
            ..DockSettings::default()
        };
        parse(&[NO_HIDE_TASKBAR_ARG]).apply_to_settings(&mut settings);
        assert!(!settings.replace_windows_taskbar);
        assert_eq!(settings.theme_pack, "pack");
        assert_eq!(settings.enabled_widgets, vec!["clock".to_owned()]);
    }

    #[test]
    fn export_path_defaults_to_app_data_and_honours_an_explicit_path() {
        let options = parse(&[EXPORT_DIAGNOSTICS_ARG]);
        let request = options.export_diagnostics.clone().expect("request");
        let default = options.export_path(&request);
        assert!(default.starts_with(opentaskbar_core::paths::shared_app_data_dir()));
        assert_eq!(
            default.extension().and_then(|ext| ext.to_str()),
            Some("zip")
        );
        let explicit = parse(&[EXPORT_DIAGNOSTICS_ARG, "out.zip"]);
        let request = explicit.export_diagnostics.clone().expect("request");
        assert_eq!(explicit.export_path(&request), PathBuf::from("out.zip"));
    }

    #[test]
    fn export_path_rejects_directories_and_missing_parents() {
        let dir = std::env::temp_dir();
        assert!(!export_path_is_usable(&dir));
        assert!(export_path_is_usable(
            &dir.join("opentaskbar-test-export.zip")
        ));
        assert!(!export_path_is_usable(Path::new(
            r"Z:\definitely-missing\out.zip"
        )));
    }

    #[test]
    fn dock_runtime_options_follow_launch_flags() {
        assert_eq!(
            DockRuntimeOptions::from_launch(&parse(&[SAFE_MODE_ARG])),
            DockRuntimeOptions {
                hooks: false,
                safe_mode: true
            }
        );
        assert_eq!(
            DockRuntimeOptions::from_launch(&parse(&[])),
            DockRuntimeOptions {
                hooks: true,
                safe_mode: false
            }
        );
    }
}
