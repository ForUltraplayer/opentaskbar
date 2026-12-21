use super::*;

#[test]
fn all_shared_paths_live_under_the_reference_folder_name() {
    let base = Path::new(r"C:\Users\Test\AppData\Local");
    let root = from_base(base);
    assert_eq!(root, base.join("OpenTaskbar"));
    assert_eq!(
        root.join("settings.json"),
        from_base(base).join(SETTINGS_FILE_NAME)
    );
    assert_eq!(
        root.join("log.txt"),
        from_base(base).join(RUST_LOG_FILE_NAME)
    );
    assert_eq!(
        root.join("Themes"),
        from_base(base).join(THEMES_FOLDER_NAME)
    );
    assert_eq!(
        root.join("secrets"),
        from_base(base).join(SECRETS_FOLDER_NAME)
    );
    assert_eq!(
        root.join("rust-cache/icon-cache"),
        from_base(base).join(RUST_CACHE_DIR)
    );
    assert_eq!(
        root.join("taskbar-state.txt"),
        from_base(base).join("taskbar-state.txt")
    );
    assert_eq!(
        root.join("OpenTaskbarWatchdog.exe"),
        from_base(base).join(WATCHDOG_FILE_NAME)
    );
    assert_eq!(
        root.join("render-mode.json"),
        from_base(base).join(RENDER_MODE_FILE_NAME)
    );
    assert_eq!(
        root.join("wireless-battery-history.json"),
        from_base(base).join(WIRELESS_BATTERY_HISTORY_FILE_NAME)
    );
    assert_eq!(
        shared_app_data_dir().file_name().unwrap(),
        APP_DATA_FOLDER_NAME
    );
}
