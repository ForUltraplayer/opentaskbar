use std::path::{Path, PathBuf};

use gpui::{TestAppContext, px};
use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{self, AppTheme, DockSettings, UnreadableSettings};

use crate::{SettingsPage, SettingsView};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "otb-gpui-iso-{label}-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn read_bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).expect("read sentinel file")
}

struct LanguageGuard(&'static str);

impl Drop for LanguageGuard {
    fn drop(&mut self) {
        let _ = loc::set_language(self.0);
    }
}

#[gpui::test]
fn preview_settings_view_blocks_persistence_and_isolates_state(cx: &mut TestAppContext) {
    let _window_guard = crate::window_chrome::settings_view_test_guard();
    let _lang_guard = LanguageGuard(loc::language());
    let _ = loc::set_language("en-US");
    let dir = temp_dir("preview");
    let sentinel_path = dir.join("settings.json");
    let mut disk_settings = DockSettings::default();
    "SentinelCity".clone_into(&mut disk_settings.weather_city);
    settings::save_to(&sentinel_path, &disk_settings).expect("write sentinel settings");
    let before_bytes = read_bytes(&sentinel_path);
    let mut before_entries: Vec<String> = std::fs::read_dir(&dir)
        .expect("read temp dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    before_entries.sort();

    let preview_input = DockSettings {
        theme: AppTheme::Light,
        language: "en-US".to_owned(),
        weather_city: "InMemoryEdit".to_owned(),
        ..DockSettings::default()
    };

    let (view, cx) = cx.add_window_view(|window, cx| {
        SettingsView::new_isolated_preview(
            preview_input.clone(),
            SettingsPage::Themes,
            gpui::size(px(1180.0), px(860.0)),
            window,
            cx,
        )
    });
    cx.run_until_parked();

    let expected_notice = loc::t(loc::Key::WidgetPreviewSampleData).to_owned();
    view.update(cx, |this, cx| {
        this.test_settings_path = Some(sentinel_path.clone());
        assert!(this.isolated_preview, "preview view must stay isolated");
        assert!(
            this.installed_fonts.is_empty(),
            "isolated preview must not enumerate host fonts"
        );
        assert!(
            this.display_monitors.is_empty(),
            "isolated preview must not enumerate host monitors"
        );
        assert!(
            this.email_accounts.is_empty(),
            "isolated preview must not load email accounts"
        );
        assert!(
            this.ai_refresh_records.is_empty(),
            "isolated preview must not probe AI refresh records"
        );

        // Safe in-memory edits remain usable without mutating disk.
        "SafeSessionEdit".clone_into(&mut this.settings.weather_city);
        let exported = this.settings_for_export();
        assert_eq!(exported.weather_city, "SafeSessionEdit");
        assert_ne!(
            exported.weather_city, "SentinelCity",
            "settings_for_export must never merge disk sentinel settings in preview"
        );

        // All persistent settings mutations fail closed.
        this.save_error = None;
        this.save_settings(cx);
        assert_eq!(this.save_error.as_deref(), Some(expected_notice.as_str()));

        this.save_error = None;
        let mut replacement = DockSettings::default();
        "ShouldNotPersist".clone_into(&mut replacement.weather_city);
        assert!(!this.replace_settings(replacement, cx));
        assert_eq!(this.save_error.as_deref(), Some(expected_notice.as_str()));

        this.save_error = None;
        assert!(!this.reset_settings(cx));
        assert_eq!(this.save_error.as_deref(), Some(expected_notice.as_str()));

        this.save_error = None;
        this.overwrite_rejected_settings(cx);
        assert_eq!(this.save_error.as_deref(), Some(expected_notice.as_str()));

        // Theme and appearance share actions fail closed without opening modals or writing disk.
        this.theme_status.clear();
        this.import_theme(cx);
        assert_eq!(this.theme_status, expected_notice);

        this.theme_status.clear();
        this.export_theme("sentinel-pack", cx);
        assert_eq!(this.theme_status, expected_notice);

        this.theme_status.clear();
        this.delete_theme("sentinel-pack", None, cx);
        assert_eq!(this.theme_status, expected_notice);

        this.appearance_share.status = None;
        this.export_appearance(cx);
        assert_eq!(
            this.appearance_share.status,
            Some(loc::t(loc::Key::WidgetPreviewSampleData))
        );

        this.appearance_share.status = None;
        this.import_appearance(cx);
        assert_eq!(
            this.appearance_share.status,
            Some(loc::t(loc::Key::WidgetPreviewSampleData))
        );

        // Theme pack cache in preview never populates non-builtin packs from disk.
        this.theme_packs_cache = None;
        this.ensure_theme_packs_cache(false);
        assert!(
            this.theme_packs_cache.is_some(),
            "isolated preview theme pack cache should initialize cleanly"
        );
    });

    // Save custom theme via window context.
    cx.update(|window, app| {
        view.update(app, |this, cx| {
            this.theme_status.clear();
            this.save_studio_custom_theme(false, window, cx);
            assert_eq!(this.theme_status, expected_notice);
        });
    });

    // Verify rendering Preferences page (which mounts backup UI) in isolated preview
    // does not panic or touch sentinel files.
    view.update(cx, |this, cx| {
        this.page = SettingsPage::Preferences;
        cx.notify();
    });
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();

    let after_bytes = read_bytes(&sentinel_path);
    assert_eq!(before_bytes, after_bytes, "sentinel settings.json changed");
    let mut after_entries: Vec<String> = std::fs::read_dir(&dir)
        .expect("read temp dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    after_entries.sort();
    assert_eq!(
        before_entries, after_entries,
        "unexpected files created/removed in temp dir"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn production_settings_view_persists_replace_reset_and_overwrite(cx: &mut TestAppContext) {
    let _window_guard = crate::window_chrome::settings_view_test_guard();
    let _lang_guard = LanguageGuard(loc::language());
    let _ = loc::set_language("en-US");
    let dir = temp_dir("production");
    let settings_path = dir.join("settings.json");
    let mut initial = DockSettings::default();
    "InitialCity".clone_into(&mut initial.weather_city);
    settings::save_to(&settings_path, &initial).expect("write initial settings");

    let (view, cx) = cx.add_window_view(|window, cx| {
        SettingsView::new_with_recovery(
            initial.clone(),
            None,
            gpui::size(px(1180.0), px(860.0)),
            window,
            cx,
        )
    });
    cx.run_until_parked();

    view.update(cx, |this, cx| {
        this.test_settings_path = Some(settings_path.clone());
        assert!(!this.isolated_preview);

        // replace_settings persists to target path.
        let mut replaced = DockSettings::default();
        "ReplacedCity".clone_into(&mut replaced.weather_city);
        assert!(this.replace_settings(replaced, cx));
        let on_disk = settings::try_load_from(&settings_path).expect("reload replaced");
        assert_eq!(on_disk.weather_city, "ReplacedCity");

        // settings_for_export reads merged production state.
        let exported = this.settings_for_export();
        assert_eq!(exported.weather_city, "ReplacedCity");

        // reset_settings persists defaults and leaves a timestamped reset backup.
        assert!(this.reset_settings(cx));
        let after_reset = settings::try_load_from(&settings_path).expect("reload reset");
        assert_eq!(
            after_reset.weather_city,
            DockSettings::default().weather_city
        );
        let has_backup = std::fs::read_dir(&dir)
            .expect("read temp dir")
            .filter_map(Result::ok)
            .any(|entry| entry.file_name().to_string_lossy().contains(".reset-"));
        assert!(has_backup, "reset_settings should create a backup file");
    });

    // overwrite_rejected_settings recovers a corrupt settings.json in production mode.
    let corrupt_dir = temp_dir("corrupt");
    let corrupt_path = corrupt_dir.join("settings.json");
    std::fs::write(&corrupt_path, b"{ not valid json").expect("write corrupt settings");
    let unreadable = Some(UnreadableSettings::Corrupt);
    let (corrupt_view, corrupt_cx) = cx.add_window_view(|window, cx| {
        SettingsView::new_with_recovery(
            DockSettings::default(),
            unreadable,
            gpui::size(px(1180.0), px(860.0)),
            window,
            cx,
        )
    });
    corrupt_cx.run_until_parked();
    corrupt_view.update(corrupt_cx, |this, cx| {
        this.test_settings_path = Some(corrupt_path.clone());
        "RecoveredCity".clone_into(&mut this.settings.weather_city);
        this.overwrite_rejected_settings(cx);
        assert!(this.settings_unreadable.is_none());
        let recovered = settings::try_load_from(&corrupt_path).expect("reload recovered");
        assert_eq!(recovered.weather_city, "RecoveredCity");
    });

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&corrupt_dir);
}
