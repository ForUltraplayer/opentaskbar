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
pub const PREVIEW_ARG: &str = "--preview";
pub const PREVIEW_SURFACE_ARG: &str = "--preview-surface";
pub const PREVIEW_THEME_ARG: &str = "--preview-theme";
pub const PREVIEW_LOCALE_ARG: &str = "--preview-locale";
pub const PREVIEW_SCALE_ARG: &str = "--preview-scale";
pub const PREVIEW_FILTER_ARG: &str = "--preview-filter";

/// A standalone Preview Studio launch request. Opens only the preview UI
/// without acquiring the dock mutex, hiding the taskbar, or saving settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewRequest {
    pub surface: Option<String>,
    pub theme: Option<String>,
    pub locale: Option<String>,
    pub scale: Option<f32>,
    pub filter: Option<String>,
}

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
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchOptions {
    pub safe_mode: bool,
    pub disable_hooks: bool,
    pub disable_widgets: bool,
    pub no_hide_taskbar: bool,
    pub export_diagnostics: Option<DiagnosticExportRequest>,
    pub preview: Option<PreviewRequest>,
}

impl LaunchOptions {
    #[must_use]
    pub fn parse(args: &[String]) -> Self {
        let mut options = Self::default();
        let mut index = 0;
        let take_value = |args: &[String], index: &mut usize| -> Option<String> {
            let next = args
                .get(*index + 1)
                .filter(|next| !next.starts_with("--"))?;
            *index += 1;
            Some(next.clone())
        };
        while index < args.len() {
            let arg = args[index].as_str();
            match arg {
                SAFE_MODE_ARG => options.safe_mode = true,
                DISABLE_HOOKS_ARG => options.disable_hooks = true,
                DISABLE_WIDGETS_ARG => options.disable_widgets = true,
                NO_HIDE_TASKBAR_ARG => options.no_hide_taskbar = true,
                EXPORT_DIAGNOSTICS_ARG => {
                    let output = take_value(args, &mut index).map(PathBuf::from);
                    options.export_diagnostics = Some(DiagnosticExportRequest { output });
                }
                PREVIEW_ARG => {
                    options.preview.get_or_insert_with(PreviewRequest::default);
                }
                PREVIEW_SURFACE_ARG => {
                    let value = take_value(args, &mut index);
                    options
                        .preview
                        .get_or_insert_with(PreviewRequest::default)
                        .surface = value;
                }
                PREVIEW_THEME_ARG => {
                    let value = take_value(args, &mut index);
                    options
                        .preview
                        .get_or_insert_with(PreviewRequest::default)
                        .theme = value;
                }
                PREVIEW_LOCALE_ARG => {
                    let value = take_value(args, &mut index);
                    options
                        .preview
                        .get_or_insert_with(PreviewRequest::default)
                        .locale = value;
                }
                PREVIEW_SCALE_ARG => {
                    let value = take_value(args, &mut index)
                        .and_then(|raw| raw.parse::<f32>().ok())
                        .filter(|scale| scale.is_finite() && (0.5..=4.0).contains(scale));
                    options
                        .preview
                        .get_or_insert_with(PreviewRequest::default)
                        .scale = value;
                }
                PREVIEW_FILTER_ARG => {
                    let value = take_value(args, &mut index);
                    options
                        .preview
                        .get_or_insert_with(PreviewRequest::default)
                        .filter = value;
                }
                _ => {
                    if let Some(value) = arg.strip_prefix("--export-diagnostics=") {
                        options.export_diagnostics = Some(DiagnosticExportRequest {
                            output: (!value.is_empty()).then(|| PathBuf::from(value)),
                        });
                    } else if let Some(value) = arg.strip_prefix("--preview-surface=") {
                        options
                            .preview
                            .get_or_insert_with(PreviewRequest::default)
                            .surface = (!value.is_empty()).then(|| value.to_owned());
                    } else if let Some(value) = arg.strip_prefix("--preview-theme=") {
                        options
                            .preview
                            .get_or_insert_with(PreviewRequest::default)
                            .theme = (!value.is_empty()).then(|| value.to_owned());
                    } else if let Some(value) = arg.strip_prefix("--preview-locale=") {
                        options
                            .preview
                            .get_or_insert_with(PreviewRequest::default)
                            .locale = (!value.is_empty()).then(|| value.to_owned());
                    } else if let Some(value) = arg.strip_prefix("--preview-scale=") {
                        options
                            .preview
                            .get_or_insert_with(PreviewRequest::default)
                            .scale = value
                            .parse::<f32>()
                            .ok()
                            .filter(|scale| scale.is_finite() && (0.5..=4.0).contains(scale));
                    } else if let Some(value) = arg.strip_prefix("--preview-filter=") {
                        options
                            .preview
                            .get_or_insert_with(PreviewRequest::default)
                            .filter = (!value.is_empty()).then(|| value.to_owned());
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

/// Creates the parent directory of the default CLI diagnostic export path so a
/// fresh profile succeeds without requiring the user to pre-create it.
pub fn ensure_default_export_dir(path: &Path, is_default: bool) -> std::io::Result<()> {
    if is_default && let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(())
}

/// Whether a requested export path can be created without surprising the
/// user: the file must not be an existing directory and its parent must exist
/// (the Settings picker guarantees this; bare relative filenames use the
/// current directory).
#[must_use]
pub fn export_path_is_usable(path: &Path) -> bool {
    !path.is_dir()
        && path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .is_none_or(Path::exists)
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

    /// Whether the dock installs the shell event-hook observers: the live tray
    /// spy and the Explorer overlay icon tap. Safe Mode isolates the session
    /// from those Explorer hooks; `--disable-hooks` only disables the
    /// low-level input hooks and keeps them.
    #[must_use]
    pub const fn shell_event_hooks_enabled(&self) -> bool {
        !self.safe_mode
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
    fn preview_flags_parse_separate_and_inline_values() {
        let options = parse(&[
            PREVIEW_ARG,
            PREVIEW_SURFACE_ARG,
            "flyouts",
            "--preview-theme=light",
            PREVIEW_LOCALE_ARG,
            "tr-TR",
            "--preview-scale=1.5",
            PREVIEW_FILTER_ARG,
            "clock",
        ]);
        assert_eq!(
            options.preview,
            Some(PreviewRequest {
                surface: Some("flyouts".to_owned()),
                theme: Some("light".to_owned()),
                locale: Some("tr-TR".to_owned()),
                scale: Some(1.5),
                filter: Some("clock".to_owned()),
            })
        );
    }

    #[test]
    fn preview_scale_rejects_out_of_range_and_non_finite_values() {
        let invalid = parse(&[PREVIEW_SCALE_ARG, "9.0"]);
        assert_eq!(invalid.preview.and_then(|p| p.scale), None);
        let nan = parse(&["--preview-scale=NaN"]);
        assert_eq!(nan.preview.and_then(|p| p.scale), None);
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
        assert!(export_path_is_usable(Path::new("out.zip")));
        assert!(!export_path_is_usable(Path::new(
            r"Z:\definitely-missing\out.zip"
        )));

        let temp_root = dir.join(format!("opentaskbar-diag-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_root);
        let default_file = temp_root.join("diagnostics").join("out.zip");
        assert!(!export_path_is_usable(&default_file));
        ensure_default_export_dir(&default_file, false).unwrap();
        assert!(!export_path_is_usable(&default_file));
        ensure_default_export_dir(&default_file, true).unwrap();
        assert!(export_path_is_usable(&default_file));
        let _ = std::fs::remove_dir_all(&temp_root);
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
    #[test]
    fn safe_mode_skips_shell_event_hooks_while_disable_hooks_keeps_them() {
        let safe = DockRuntimeOptions::from_launch(&parse(&[SAFE_MODE_ARG]));
        assert!(!safe.hooks);
        assert!(!safe.shell_event_hooks_enabled());
        let user_disabled = DockRuntimeOptions::from_launch(&parse(&[DISABLE_HOOKS_ARG]));
        assert!(!user_disabled.hooks);
        assert!(user_disabled.shell_event_hooks_enabled());
        let normal = DockRuntimeOptions::from_launch(&parse(&[]));
        assert!(normal.hooks);
        assert!(normal.shell_event_hooks_enabled());

        let mut settings = DockSettings {
            enable_3d_alt_tab: true,
            animations_enabled: true,
            ..DockSettings::default()
        };
        parse(&[SAFE_MODE_ARG]).apply_to_settings(&mut settings);
        assert!(!settings.enable_3d_alt_tab);
        assert!(!settings.animations_enabled);
        assert!(!settings.replace_windows_taskbar);
    }
}
