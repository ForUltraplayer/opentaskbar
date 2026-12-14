use super::*;

#[test]
fn xml_escaping_and_templates() {
    assert_eq!(
        escape_xml("A & B <c> \"d\" 'e'"),
        "A &amp; B &lt;c&gt; &quot;d&quot; &apos;e&apos;"
    );
    let update = toast_xml(
        "Update",
        "v1.2",
        Some("Download"),
        "https://example.com/app",
    );
    assert!(update.contains("activationType=\"protocol\""));
    assert!(update.contains("https://example.com/app"));
    let info = toast_xml("OpenTaskbar", "Hello", None, "");
    assert!(!info.contains("<actions>"));
}

#[test]
fn activation_argument_matches_update_forms() {
    assert!(handle_activation_argument("--update"));
    assert!(handle_activation_argument("action=update"));
    assert!(!handle_activation_argument("--settings"));
}

#[test]
fn lifecycle_bounds_active_toasts() {
    for _ in 0..MAX_ACTIVE_TOASTS + 3 {
        track(ToastKind::Info, "t", true);
    }
    assert_eq!(active_toasts().len(), MAX_ACTIVE_TOASTS);
    let id = active_toasts().first().map(|toast| toast.id).unwrap();
    dismiss(id);
    assert!(
        active_toasts()
            .iter()
            .any(|toast| toast.state == ToastState::Dismissed)
    );
}
