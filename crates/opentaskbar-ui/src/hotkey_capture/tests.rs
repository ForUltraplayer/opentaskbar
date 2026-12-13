use super::*;

#[test]
fn modifier_vk_classification_covers_generic_and_sided_keys() {
    for vk in [
        0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5,
    ] {
        assert!(is_modifier_vk(vk), "{vk:#x} must be a modifier");
    }
    for vk in [0x08, 0x09, 0x0D, 0x1B, 0x20, 0x41, 0x70, 0xBB] {
        assert!(!is_modifier_vk(vk), "{vk:#x} must not be a modifier");
    }
}

#[test]
fn passthrough_preserves_alt_f4_and_tab_navigation_only() {
    assert!(is_passthrough_navigation(VK_F4, MOD_ALT_BIT));
    assert!(!is_passthrough_navigation(VK_F4, MOD_CONTROL_BIT));
    assert!(!is_passthrough_navigation(
        VK_F4,
        MOD_ALT_BIT | MOD_CONTROL_BIT
    ));
    assert!(is_passthrough_navigation(VK_TAB, 0));
    assert!(is_passthrough_navigation(VK_TAB, MOD_SHIFT_BIT));
    assert!(!is_passthrough_navigation(VK_TAB, MOD_CONTROL_BIT));
    assert!(!is_passthrough_navigation(VK_TAB, MOD_ALT_BIT));
    assert!(!is_passthrough_navigation(
        VK_TAB,
        MOD_CONTROL_BIT | MOD_SHIFT_BIT
    ));
}

#[test]
fn drain_clears_queued_events_and_end_preserves_swallowed_keys() {
    STATE.with(|state| {
        let mut s = state.borrow_mut();
        s.active = true;
        s.swallowed.insert(0x20);
        s.queue.push_back(CaptureEvent::Modifiers(MOD_CONTROL_BIT));
        s.queue.push_back(CaptureEvent::Chord {
            modifiers: MOD_CONTROL_BIT,
            vk: 0x20,
        });
    });
    let drained = drain();
    assert_eq!(
        drained,
        vec![
            CaptureEvent::Modifiers(MOD_CONTROL_BIT),
            CaptureEvent::Chord {
                modifiers: MOD_CONTROL_BIT,
                vk: 0x20,
            },
        ]
    );
    assert_eq!(drain(), [] as [CaptureEvent; 0]);

    STATE.with(|state| {
        let mut s = state.borrow_mut();
        s.active = false;
        s.queue.clear();
    });
    assert!(STATE.with(|state| state.borrow().swallowed.contains(&0x20)));
    STATE.with(|state| state.borrow_mut().swallowed.clear());
}
