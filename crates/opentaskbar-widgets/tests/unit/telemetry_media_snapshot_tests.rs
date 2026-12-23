#![allow(clippy::redundant_closure_for_method_calls)]
use super::*;

#[test]
fn artwork_revision_bumps_only_on_real_change() {
    let mut snap = MediaSessionSnapshot::default();
    let art = Arc::new((2u32, 2u32, vec![0u8; 16]));
    snap.apply_artwork(Some(art.clone()), ArtworkState::default());
    assert_eq!(snap.artwork_revision, 1);
    snap.apply_artwork(Some(art), ArtworkState::default());
    assert_eq!(snap.artwork_revision, 1);
    snap.apply_artwork(None, ArtworkState::default());
    assert_eq!(snap.artwork_revision, 2);
    assert!(snap.cover_pixels.is_none());
    snap.apply_artwork(None, ArtworkState::default());
    assert_eq!(snap.artwork_revision, 2);
}

#[test]
fn clearing_media_invalidates_in_flight_publication() {
    let _guard = source_cover_test_guard();
    let cache = Mutex::new(MediaSessionSnapshot {
        in_flight: true,
        cover_pixels: Some(Arc::new((1, 1, vec![0; 4]))),
        ..Default::default()
    });
    clear_media_session(&cache);
    let snapshot = cache.into_inner().unwrap();
    assert!(snapshot.in_flight);
    assert_ne!(snapshot.refresh_generation, 0);
    assert_eq!(snapshot.artwork_revision, 1);
    assert!(snapshot.cover_pixels.is_none());
}

#[test]
fn in_flight_guard_resets_on_drop_even_after_poison() {
    let cache = Arc::new(Mutex::new(MediaSessionSnapshot {
        in_flight: true,
        ..Default::default()
    }));
    let c2 = cache.clone();
    let _ = std::thread::spawn(move || {
        let _guard = MediaInFlightGuard(c2.clone());
        let _held = c2.lock().unwrap();
        panic!("worker panic");
    })
    .join();
    assert!(!cache.lock().unwrap_or_else(|e| e.into_inner()).in_flight);
}

#[test]
fn previewing_a_listed_source_shows_its_track_at_once_and_drops_the_old_artwork() {
    let session = |id: &str, title: &str, playing: bool| SmtcSessionSummary {
        source_app_id: id.to_owned(),
        app_name: id.to_owned(),
        title: title.to_owned(),
        artist: format!("{title} artist"),
        playing,
    };
    let mut snapshot = MediaSessionSnapshot {
        title: "Stream".to_owned(),
        source_app_id: "brave.exe".to_owned(),
        playing: false,
        position_secs: 90,
        duration_secs: 180,
        can_seek: true,
        timeline_status: TimelineStatus::Ready,
        cover_pixels: Some(Arc::new((1, 1, vec![0; 4]))),
        artwork_revision: 3,
        active_sessions: vec![
            session("brave.exe", "Stream", false),
            session("Meiro.exe", "Song", true),
        ],
        ..MediaSessionSnapshot::default()
    };

    assert!(preview_media_source_in(&mut snapshot, "meiro.EXE"));
    assert_eq!(snapshot.title, "Song");
    assert_eq!(snapshot.artist, "Song artist");
    assert_eq!(snapshot.source_app_id, "Meiro.exe");
    assert!(snapshot.playing);
    assert_eq!((snapshot.position_secs, snapshot.duration_secs), (0, 0));
    assert!(!snapshot.can_seek);
    assert_eq!(snapshot.timeline_status, TimelineStatus::Pending);
    assert!(snapshot.cover_pixels.is_none());
    assert_eq!(snapshot.artwork_revision, 4);

    // Already shown or not listed: nothing changes.
    assert!(!preview_media_source_in(&mut snapshot, "Meiro.exe"));
    assert!(!preview_media_source_in(&mut snapshot, "spotify.exe"));
    assert_eq!(snapshot.title, "Song");
}

#[test]
fn previewing_a_source_restores_its_cached_cover() {
    let _guard = source_cover_test_guard();
    let cover: SmtcCoverPixels = Arc::new((2, 2, vec![7; 16]));
    remember_source_cover(
        SourceCoverKey::new("PreviewCover.exe", "Cached song", "Band"),
        Some(Arc::clone(&cover)),
        ArtworkState::default(),
    );
    let mut snapshot = MediaSessionSnapshot {
        title: "Other".to_owned(),
        source_app_id: "previewother.exe".to_owned(),
        active_sessions: vec![SmtcSessionSummary {
            source_app_id: "previewcover.exe".to_owned(),
            app_name: "Preview".to_owned(),
            title: "Cached song".to_owned(),
            artist: "Band".to_owned(),
            playing: true,
        }],
        ..MediaSessionSnapshot::default()
    };

    assert!(preview_media_source_in(&mut snapshot, "previewcover.exe"));
    let shown = snapshot
        .cover_pixels
        .as_ref()
        .expect("cached cover restored");
    assert!(Arc::ptr_eq(shown, &cover));
    assert_eq!(snapshot.artwork_revision, 1);
}
