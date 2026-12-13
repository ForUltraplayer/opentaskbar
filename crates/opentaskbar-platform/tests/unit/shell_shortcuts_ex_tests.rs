#![allow(clippy::semicolon_if_nothing_returned)]
use super::*;

#[test]
fn system_tool_command_splits_filename_and_arguments() {
    let file = r"C:\Windows\System32\control.exe";
    let command = format!("{file} netconnections");
    let (name, args) = match command.find(' ') {
        Some(split) => (&command[..split], command[split + 1..].trim()),
        None => (command.as_str(), ""),
    };
    assert_eq!(name, file);
    assert_eq!(args, "netconnections");
}

static HELD_MODIFIERS_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn modifier_bookkeeping_ignores_regular_keys() {
    let _guard = HELD_MODIFIERS_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    HELD_MODIFIERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    note_modifier_pressed(VK_A_U16);
    assert!(HELD_MODIFIERS.lock().is_ok_and(|keys| keys.is_empty()));
}

#[test]
fn generic_modifiers_are_canonicalized_to_physical_keys() {
    let _guard = HELD_MODIFIERS_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(physical_modifier(VK_SHIFT), Some(VK_LSHIFT));
    assert_eq!(physical_modifier(VK_CONTROL), Some(VK_LCONTROL));
    assert_eq!(physical_modifier(VK_MENU), Some(VK_LMENU));
    assert_eq!(physical_modifier(VK_RWIN), Some(VK_RWIN));
    assert_eq!(physical_modifier(VK_A_U16), None);
    assert_eq!(PHYSICAL_MODIFIERS.len(), 8);

    HELD_MODIFIERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clear();
    note_modifier_pressed(VK_SHIFT);
    assert!(
        HELD_MODIFIERS
            .lock()
            .is_ok_and(|keys| keys.as_slice() == [VK_LSHIFT])
    );
    note_modifier_released(VK_SHIFT);
    assert!(HELD_MODIFIERS.lock().is_ok_and(|keys| keys.is_empty()));
}

#[test]
fn release_order_reverses_and_deduplicates_physical_modifiers() {
    assert_eq!(
        release_order(vec![VK_LSHIFT, VK_LWIN, VK_LSHIFT, VK_RCONTROL]),
        vec![VK_RCONTROL, VK_LSHIFT, VK_LWIN]
    );
    assert_eq!(release_order(Vec::new()), [] as [u16; 0]);

    // Release through test sinks instead of asserting on source text: the
    // physical key-ups (and the fallback) are what actually matter.
    use std::cell::RefCell;
    let held = Mutex::new(vec![VK_LSHIFT, VK_LWIN, VK_LSHIFT]);
    let sent: RefCell<Vec<(u16, u32)>> = RefCell::new(Vec::new());
    release_stuck_modifiers_with(
        &|| Vec::new(),
        &held,
        &|inputs| {
            for input in inputs {
                // SAFETY: INPUT produced by `modifier_keyup` above.
                let ki = unsafe { input.Anonymous.ki };
                sent.borrow_mut().push((ki.wVk, ki.dwFlags));
            }
            inputs.len()
        },
        &|_, _, _, _| {},
    );
    assert_eq!(sent.borrow().len(), 2, "duplicates must be dropped");
    assert!(held.lock().is_ok_and(|keys| keys.is_empty()));
    assert!(
        sent.borrow()
            .iter()
            .all(|(_, flags)| flags & KEYEVENTF_KEYUP != 0)
    );

    // When SendInput is blocked, the legacy fallback sends the same key-ups.
    let held = Mutex::new(vec![VK_RCONTROL]);
    let fallback: RefCell<Vec<u16>> = RefCell::new(Vec::new());
    release_stuck_modifiers_with(&|| Vec::new(), &held, &|_| 0, &|vk, _, _, _| {
        fallback.borrow_mut().push(vk)
    });
    assert_eq!(*fallback.borrow(), vec![VK_RCONTROL]);
}
