use super::*;

#[test]
fn install_channel_prefers_package_identity_then_location() {
    let exe = Path::new(r"C:\Program Files\OpenTaskbar\OpenTaskBar.exe");
    let program_files = Path::new(r"C:\Program Files");
    assert_eq!(
        detect_install_channel(true, exe, Some(program_files)),
        InstallChannel::Store
    );
    assert_eq!(
        detect_install_channel(false, exe, Some(program_files)),
        InstallChannel::Msi
    );
    assert_eq!(
        detect_install_channel(
            false,
            Path::new(r"D:\apps\OpenTaskbar.exe"),
            Some(program_files)
        ),
        InstallChannel::Portable
    );
    assert_eq!(
        detect_install_channel(false, exe, None),
        InstallChannel::Portable
    );
}

#[test]
fn constants_match_the_manifest_contract() {
    assert_eq!(startup_task_id(), "OpenTaskbarStartup");
    assert_eq!(store_update_uri(), STORE_UPDATES_URI);
    assert_eq!(supports_in_app_updates(), !is_packaged());
}

#[test]
fn startup_task_enabled_states_match_winrt_enum() {
    assert!(!is_enabled_startup_state(StartupTaskState::Disabled.0));
    assert!(!is_enabled_startup_state(
        StartupTaskState::DisabledByUser.0
    ));
    assert!(is_enabled_startup_state(StartupTaskState::Enabled.0));
    assert!(!is_enabled_startup_state(
        StartupTaskState::DisabledByPolicy.0
    ));
    assert!(is_enabled_startup_state(
        StartupTaskState::EnabledByPolicy.0
    ));
}

#[test]
fn portable_build_reports_startup_task_error_without_writing() {
    if !is_packaged() {
        assert_eq!(read_startup_task(), Err("StartupReadError"));
        assert_eq!(set_startup_task_enabled(true), Err("StartupWriteError"));
        assert_eq!(startup_policy(), StartupPolicy::RunKey);
    }
}
