use super::*;

#[test]
fn only_pcs_without_classic_sleep_states_use_modern_standby() {
    let caps = |modern, s3| SYSTEM_POWER_CAPABILITIES {
        AoAc: modern,
        SystemS3: s3,
        ..Default::default()
    };
    assert!(sleeps_only_in_modern_standby(&caps(true, false)));
    assert!(!sleeps_only_in_modern_standby(&caps(true, true)));
    assert!(!sleeps_only_in_modern_standby(&caps(false, true)));
    assert!(!sleeps_only_in_modern_standby(&caps(false, false)));
}

#[test]
fn bitmask_encodes_mic_and_camera() {
    let mut state = PrivacyState::default();
    assert_eq!(state.bitmask(), 0);
    state.mic_active = true;
    assert_eq!(state.bitmask(), 0b01);
    state.camera_active = true;
    assert_eq!(state.bitmask(), 0b11);
    state.mic_active = false;
    assert_eq!(state.bitmask(), 0b10);
}

#[test]
fn friendly_names_are_normalized() {
    assert_eq!(
        friendly_app_name("C:#Program Files#Zoom#bin#Zoom.exe"),
        "Zoom"
    );
    assert_eq!(friendly_app_name(r"C:\Tools\OBS64.EXE"), "OBS64");
    assert_eq!(
        friendly_app_name("Microsoft.WindowsCamera_8wekyb3d8bbwe"),
        "WindowsCamera"
    );
    assert_eq!(
        friendly_app_name("5319275A.WhatsAppDesktop_cv1g1gvanyjgm"),
        "WhatsAppDesktop"
    );
    assert_eq!(friendly_app_name("Discord"), "Discord");
    let long = format!("C:#{}.exe", "a".repeat(300));
    assert!(friendly_app_name(&long).chars().count() <= MAX_APP_NAME_CHARS);
}

#[test]
fn activity_rule() {
    assert!(is_active(133_000_000_000_000_000, 0));
    assert!(!is_active(0, 0));
    assert!(!is_active(5, 6));
}

#[test]
fn disabled_fast_path_never_scans() {
    let mut probe = PrivacyProbe::new();
    let state = probe.poll_with(false, Instant::now(), |_| panic!("must not scan"));
    assert_eq!(state, PrivacyState::default());
    assert!(probe.last_scan.is_none());
    assert_eq!(probe.poll(false), PrivacyState::default());
}

#[test]
fn scans_are_throttled_and_disable_clears_cache() {
    let mut probe = PrivacyProbe::new();
    let start = Instant::now();
    let active = PrivacyState {
        camera_active: true,
        mic_active: false,
        camera_app: Some("Zoom".to_owned()),
        mic_app: None,
    };
    let scans = std::cell::Cell::new(0u32);
    let scan = || {
        scans.set(scans.get() + 1);
        active.clone()
    };
    assert_eq!(probe.poll_with(true, start, |job| job.run(scan)), active);
    assert_eq!(
        probe.poll_with(true, start + Duration::from_millis(500), |job| job
            .run(scan)),
        active
    );
    assert_eq!(scans.get(), 1);
    probe.poll_with(true, start + SCAN_INTERVAL, |job| job.run(scan));
    assert_eq!(scans.get(), 2);

    assert_eq!(
        probe.poll_with(false, start + SCAN_INTERVAL * 2, |_| unreachable!()),
        PrivacyState::default()
    );
    assert!(probe.last_scan.is_none());
    assert_eq!(probe.state, PrivacyState::default());
}

#[test]
fn single_flight_and_epoch_guard() {
    let shared = Arc::new(Shared::default());
    let job = shared.claim().expect("first claim");
    assert!(shared.claim().is_none());
    // Disabling while the scan is in flight discards its late result.
    shared.invalidate();
    job.run(|| PrivacyState {
        mic_active: true,
        ..PrivacyState::default()
    });
    assert!(shared.latest().is_none());
    // The slot is released after the job, even when the scan panics.
    let job = shared.claim().expect("claim after release");
    job.run(|| panic!("scan failed"));
    assert!(shared.latest().is_none());
    assert!(shared.claim().is_some());
}

#[test]
fn busy_scanner_keeps_cached_state() {
    let mut probe = PrivacyProbe::new();
    let start = Instant::now();
    let _held = probe.shared.claim().expect("claim");
    let state = probe.poll_with(true, start, |_| panic!("scan already in flight"));
    assert_eq!(state, PrivacyState::default());
}
