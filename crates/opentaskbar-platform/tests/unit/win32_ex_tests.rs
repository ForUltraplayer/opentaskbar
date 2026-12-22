use super::*;

#[test]
fn shell_overlay_classes_merge_layout_and_start_lists() {
    for class in [
        "XamlExplorerHostIslandWindow",
        "MultitaskingViewFrame",
        "TaskSwitcherWnd",
        "windows.ui.core.corewindow",
        "Windows.UI.Core.CoreWindow",
        "StartMenuSizingFrame",
        "shell_lightdismissoverlay",
        "StartMenuExperienceHost",
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
    ] {
        assert!(is_shell_overlay_class(class), "expected overlay: {class}");
    }
    assert!(!is_shell_overlay_class("Notepad"));
    assert!(!is_shell_overlay_class(""));
    assert!(!is_shell_overlay(0));
    assert!(!is_shell_overlay_for(0, "notepad.exe"));
}

#[test]
fn core_window_is_overlay_only_for_start_shell_hosts() {
    // A random UWP app shares the CoreWindow class but is a real app window.
    assert!(is_shell_overlay_for_class(
        "Windows.UI.Core.CoreWindow",
        true
    ));
    assert!(!is_shell_overlay_for_class(
        "Windows.UI.Core.CoreWindow",
        false
    ));
    assert!(!is_shell_overlay_for_class(
        "windows.ui.core.corewindow",
        false
    ));
    assert!(is_shell_overlay_for_class("Shell_TrayWnd", false));
    assert!(is_shell_overlay_for_class(
        "XamlExplorerHostIslandWindow",
        false
    ));
    assert!(!is_shell_overlay_for_class("Notepad", true));
}

#[test]
fn utf16_class_comparison_matches_the_string_path() {
    for class in [
        "XamlExplorerHostIslandWindow",
        "MultitaskingViewFrame",
        "TaskSwitcherWnd",
        "windows.ui.core.corewindow",
        "Windows.UI.Core.CoreWindow",
        "StartMenuSizingFrame",
        "shell_lightdismissoverlay",
        "StartMenuExperienceHost",
        "Progman",
        "WorkerW",
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
    ] {
        let units: Vec<u16> = class.encode_utf16().collect();
        assert_eq!(
            class_is_shell_overlay_utf16(&units),
            is_shell_overlay_class(class)
        );
        assert_eq!(
            class_is_core_window_utf16(&units),
            class_is_core_window(class)
        );
    }
    // Whitespace and case are handled exactly like the String path.
    for class in ["  Shell_TrayWnd\t", " windows.ui.core.corewindow "] {
        let units: Vec<u16> = class.encode_utf16().collect();
        assert_eq!(
            class_is_shell_overlay_utf16(&units),
            is_shell_overlay_class(class)
        );
        assert_eq!(
            class_is_core_window_utf16(&units),
            class_is_core_window(class)
        );
    }
    // Non-ASCII units can never match an ASCII constant, like the String path.
    for class in ["Shell_TrayWn\u{FF44}", "Shell_TrayWn\u{00E7}"] {
        let units: Vec<u16> = class.encode_utf16().collect();
        assert_eq!(
            class_is_shell_overlay_utf16(&units),
            is_shell_overlay_class(class)
        );
        assert_eq!(
            class_is_core_window_utf16(&units),
            class_is_core_window(class)
        );
    }
    assert!(!class_is_shell_overlay_utf16(&[]));
    assert!(!class_is_core_window_utf16(&[]));
}

#[test]
fn display_for_falls_back_to_primary_when_unknown() {
    let all = displays();
    if let Some(primary) = all.iter().find(|display| display.is_primary) {
        let resolved = display_for("__unknown_display__").expect("primary display");
        assert_eq!(resolved.handle, primary.handle);
    }
}
