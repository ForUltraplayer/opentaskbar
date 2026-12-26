#[cfg(not(feature = "store"))]
mod non_store {
    use std::sync::Arc;

    use super::super::{OverlayStore, RawIcon, is_taskbar_list_message, overlay_change};

    #[test]
    fn stopping_the_tap_before_shutdown_never_targets_a_retired_window() {
        use super::super::imp::TapLifecycle;

        let starting = TapLifecycle::default();
        assert_eq!(starting.stop_target(), 0);
        assert!(!starting.publish(41), "exit instead of entering the loop");
        assert_eq!(starting.stop_target(), 0, "drop after early cancellation");

        let running = TapLifecycle::default();
        assert!(running.publish(42));
        assert_eq!(running.stop_target(), 42);
        assert_eq!(running.stop_target(), 0, "only send one close request");
    }

    fn icon(tint: u8) -> Option<RawIcon> {
        Some(RawIcon {
            width: 1,
            height: 1,
            pixels: Arc::from([tint, tint, tint, 255]),
        })
    }

    fn tint(store: &OverlayStore, hwnds: &[usize]) -> Option<u8> {
        store
            .latest_for(hwnds.iter().copied())
            .map(|overlay| overlay.icon.pixels[0])
    }

    #[test]
    fn overlay_messages_name_the_window_and_icon() {
        let msg = super::super::MSG_SET_OVERLAY_ICON;
        assert_eq!(overlay_change(msg, 0x10, 0x20), Some((0x10, 0x20)));
        assert_eq!(
            overlay_change(msg, 0x10, 0),
            Some((0x10, 0)),
            "zero icon clears"
        );
        assert_eq!(overlay_change(msg, 0, 0x20), None, "no target window");
        assert_eq!(
            overlay_change(msg - 1, 0x10, 0x20),
            None,
            "other ITaskbarList call"
        );
    }

    #[test]
    fn only_the_private_wm_user_range_is_forwarded() {
        assert!(is_taskbar_list_message(super::super::MSG_SET_OVERLAY_ICON));
        assert!(is_taskbar_list_message(super::super::WM_USER));
        assert!(!is_taskbar_list_message(super::super::WM_USER - 1));
        assert!(!is_taskbar_list_message(super::super::WM_APP));
        // Registered messages such as `TaskbarCreated` live at 0xC000 and above.
        assert!(!is_taskbar_list_message(0xC0F0));
    }

    #[test]
    fn setting_replacing_and_clearing_an_overlay() {
        let mut store = OverlayStore::default();
        assert_eq!(tint(&store, &[1]), None);

        assert!(store.set(1, icon(10)));
        assert_eq!(tint(&store, &[1]), Some(10));
        let first_id = store.latest_for([1]).map(|overlay| overlay.id);

        assert!(store.set(1, icon(20)), "a new count replaces the old badge");
        assert_eq!(tint(&store, &[1]), Some(20));
        assert_ne!(store.latest_for([1]).map(|overlay| overlay.id), first_id);

        assert!(store.set(1, None));
        assert_eq!(tint(&store, &[1]), None);
        assert!(!store.set(1, None), "clearing twice changes nothing");
    }

    #[test]
    fn grouped_windows_show_the_most_recent_overlay() {
        let mut store = OverlayStore::default();
        store.set(1, icon(10));
        store.set(2, icon(20));
        assert_eq!(tint(&store, &[1, 2]), Some(20));
        store.set(1, icon(30));
        assert_eq!(tint(&store, &[2, 1]), Some(30));
        assert_eq!(tint(&store, &[3]), None, "other windows keep no badge");
    }

    #[test]
    fn destroyed_windows_lose_their_overlay() {
        let mut store = OverlayStore::default();
        store.set(1, icon(10));
        store.set(2, icon(20));
        assert!(store.retain_live(|hwnd| hwnd == 2));
        assert_eq!(tint(&store, &[1]), None);
        assert_eq!(tint(&store, &[2]), Some(20));
        assert!(!store.retain_live(|_| true));
    }
}

#[cfg(feature = "store")]
#[test]
fn store_overlay_tap_is_clean_noop() {
    let _tap = super::OverlayIconTap::start(|| {}).expect("Store overlay tap must return Ok no-op");
    super::request_stop();
    assert!(super::overlay_for_windows([1, 2]).is_none());
    super::forget_window(1);
}
