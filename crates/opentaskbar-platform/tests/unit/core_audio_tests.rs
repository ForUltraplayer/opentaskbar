use super::*;

#[test]
fn matcher_scores_aumid_and_executable() {
    assert_eq!(match_score("chrome", None, "chrome", None), 1);
    assert_eq!(match_score("chrome", Some("chrome"), "CHROME", None), 2);
    assert_eq!(match_score("chrome", None, "chrome.extra.1", None), 1);
    assert_eq!(match_score("app", None, "", None), 0);
    assert_eq!(match_score("app", None, "a!App", None), 0);
}

#[test]
fn matcher_scores_packaged_aumid_source_ids() {
    const AUMID: &str = "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify";
    let session = AppAudioSession {
        process_id: 24,
        name: "Spotify.exe".into(),
        app_user_model_id: Some(AUMID.to_owned()),
        window_app_user_model_id: None,
        state: AppAudioSessionState::Active,
        volume: 0.4,
        muted: false,
    };
    assert_eq!(match_score(&session.name, Some(AUMID), AUMID, None), 2);
    assert_eq!(
        find_app_session(std::slice::from_ref(&session), AUMID).map(|found| found.process_id),
        Some(24)
    );
}

#[test]
fn matcher_select_rejects_ties() {
    let a = AppAudioSession {
        process_id: 10,
        name: "chrome".into(),
        app_user_model_id: None,
        window_app_user_model_id: None,
        state: AppAudioSessionState::Active,
        volume: 0.5,
        muted: false,
    };
    let b = AppAudioSession {
        process_id: 11,
        name: "chrome".into(),
        app_user_model_id: None,
        window_app_user_model_id: None,
        state: AppAudioSessionState::Active,
        volume: 0.8,
        muted: false,
    };
    assert!(find_app_session(&[a.clone(), b], "chrome").is_none());
    let c = AppAudioSession {
        process_id: 12,
        name: "spotify".into(),
        app_user_model_id: Some("spotify".into()),
        window_app_user_model_id: None,
        state: AppAudioSessionState::Inactive,
        volume: 1.0,
        muted: false,
    };
    let picked = find_app_session(&[a, c], "spotify").unwrap();
    assert_eq!(picked.process_id, 12);
}

#[test]
fn executable_name_strips_path_and_extension() {
    assert_eq!(executable_name(r"C:\Program Files\App.exe"), "App");
    assert_eq!(executable_name("msedge.EXE"), "msedge");
}

#[test]
fn set_default_device_rejects_empty_id() {
    assert!(!set_default_device(""));
}

#[test]
fn session_ids_round_trip_and_sanitize() {
    assert_eq!(session_id(42, "chrome"), "42:chrome");
    assert_eq!(parse_session_id("42:chrome"), Some((42, "chrome")));
    assert_eq!(session_id(7, "a:b\nc"), "7:a_b_c");
    assert_eq!(parse_session_id("bad"), None);
    assert_eq!(parse_session_id("x:y"), None);
    assert_eq!(parse_session_id("1:a:b"), None);
}

#[test]
fn aumid_is_recovered_from_session_instance_identifier() {
    let id = "Microsoft.Windows.ShellExperienceHost_cw5n1h2txyewy!App";
    let instance = format!(r"\\?\audioendpoint|1|1234|{id}|0");
    assert_eq!(aumid_from_instance(&instance).as_deref(), Some(id));
    assert_eq!(aumid_from_instance("no-aumid-here"), None);
}

#[test]
fn app_session_setters_reject_invalid_ids_without_com() {
    assert!(!set_app_volume("", 0.5));
    assert!(!set_app_mute("not-a-session", true));
    assert!(!set_app_volume("1:app", f32::NAN));
    assert_eq!(clamp_unit(2.0), 1.0);
}
