use super::*;
use opentaskbar_platform::core_audio::AppAudioSessionState;

fn session(pid: u32, name: &str, volume: f32) -> CoreAppAudioSession {
    CoreAppAudioSession {
        process_id: pid,
        name: name.to_owned(),
        app_user_model_id: None,
        window_app_user_model_id: None,
        state: AppAudioSessionState::Active,
        volume,
        muted: false,
    }
}

#[test]
fn volume_rollback_on_failure() {
    let mut r = VolumeRollback::begin("app", 0.3, false, 0.8);
    assert_eq!(r.commit(false), 0.3);
    assert_eq!(r.rollback(), Some((0.3, false)));
    let mut ok = VolumeRollback::begin("app", 0.3, false, 0.8);
    assert_eq!(ok.commit(true), 0.8);
    assert!(ok.rollback().is_none());
}

#[test]
fn registry_releases_sessions_idempotently() {
    let mut reg = SessionRegistry::default();
    reg.attach(1, session(10, "chrome", 0.5));
    assert_eq!(reg.active_count(), 1);
    assert!(reg.release(1));
    assert!(!reg.release(1));
    assert_eq!(reg.active_count(), 0);
}

#[test]
fn rollback_is_dropped_when_a_session_is_released() {
    let mut reg = SessionRegistry::default();
    reg.attach(3, session(10, "spotify", 0.4));
    assert!(reg.begin_volume_change(3, 0.9).is_some());
    assert!(reg.release(3));
    assert!(reg.rollbacks.is_empty());
    // Reattaching a new session must not inherit the stale rollback.
    reg.attach(3, session(11, "chrome", 0.2));
    assert!(reg.rollbacks.is_empty());
    assert_eq!(reg.finish_volume_change(3, true), None);
}

#[test]
fn non_finite_requested_volume_becomes_zero() {
    let rollback = VolumeRollback::begin("app", 0.5, false, f32::NAN);
    assert_eq!(rollback.requested_volume, 0.0);
    let mut rollback = rollback;
    assert_eq!(rollback.commit(true), 0.0);
}

#[test]
fn registry_failed_write_restores_snapshot() {
    let mut reg = SessionRegistry::default();
    reg.attach(7, session(10, "spotify", 0.4));
    let rollback = reg.begin_volume_change(7, 0.9).unwrap();
    assert_eq!(rollback.previous_volume, 0.4);
    assert_eq!(reg.finish_volume_change(7, false), Some(0.4));
    assert_eq!(reg.get(7).unwrap().volume, 0.4);
}

#[test]
fn media_source_selection_drops_rejected_sessions() {
    let picked = select_and_release(
        vec![session(1, "chrome", 0.5), session(2, "spotify", 0.7)],
        "spotify",
    );
    assert_eq!(picked.unwrap().process_id, 2);
}

#[test]
fn deduplicate_audio_sessions_collapses_system_sounds_and_prefers_active_app() {
    let sessions = vec![
        AppAudioSession {
            id: "0:SystemSounds".to_owned(),
            label: "System Sounds".to_owned(),
            exe_path: None,
            active: false,
            volume: 1.0,
            muted: false,
        },
        AppAudioSession {
            id: "100:SystemSounds".to_owned(),
            label: "System Sounds".to_owned(),
            exe_path: None,
            active: true,
            volume: 0.8,
            muted: false,
        },
        AppAudioSession {
            id: "201:chrome".to_owned(),
            label: "chrome".to_owned(),
            exe_path: Some("C:\\Program Files\\Google\\Chrome\\chrome.exe".to_owned()),
            active: false,
            volume: 0.5,
            muted: false,
        },
        AppAudioSession {
            id: "202:chrome".to_owned(),
            label: "chrome".to_owned(),
            exe_path: None,
            active: true,
            volume: 0.9,
            muted: false,
        },
        AppAudioSession {
            id: "300:Spotify".to_owned(),
            label: "Spotify".to_owned(),
            exe_path: Some("C:\\Spotify\\Spotify.exe".to_owned()),
            active: true,
            volume: 0.7,
            muted: false,
        },
    ];
    let deduped = deduplicate_audio_sessions(sessions);
    assert_eq!(deduped.len(), 3);
    // Active apps first alphabetically, System Sounds last.
    assert_eq!(deduped[0].label, "chrome");
    assert!(deduped[0].active);
    assert_eq!(deduped[0].volume, 0.9);
    assert_eq!(
        deduped[0].exe_path.as_deref(),
        Some("C:\\Program Files\\Google\\Chrome\\chrome.exe")
    );
    assert_eq!(deduped[1].label, "Spotify");
    assert_eq!(deduped[2].label, "System Sounds");
}
