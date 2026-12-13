use super::*;

use opentaskbar_core::settings::DockCornerStyle;

#[test]
fn corner_radius_resolution_follows_the_corner_style() {
    let mut settings = DockSettings {
        dock_corner_radius: Some(30),
        ..DockSettings::default()
    };
    // Theme: the explicit override wins (pre-gallery behavior).
    assert_eq!(resolve_dock_corner_radius(&settings, 58.0), 30.0);
    settings.dock_corner_radius = None;
    // Theme without override: the size-profile token.
    assert_eq!(
        resolve_dock_corner_radius(&settings, 58.0),
        settings.corner_radius_dips()
    );
    settings.dock_corner_style = DockCornerStyle::Capsule;
    assert_eq!(resolve_dock_corner_radius(&settings, 58.0), 29.0);
    settings.dock_corner_style = DockCornerStyle::Squircle;
    let squircle = resolve_dock_corner_radius(&settings, 58.0);
    assert!((squircle - 58.0 * 0.36).abs() < 0.01, "{squircle}");
    assert_eq!(resolve_dock_corner_radius(&settings, 100.0), 24.0);
    assert_eq!(resolve_dock_corner_radius(&settings, 20.0), 12.0);
    settings.dock_corner_style = DockCornerStyle::Subtle;
    assert_eq!(resolve_dock_corner_radius(&settings, 58.0), 8.0);
}

#[test]
fn forget_user_look_drops_the_saved_pre_preset_look() {
    let mut settings = DockSettings::default();
    settings
        .extra
        .insert("ShellPresetRestore".to_owned(), serde_json::json!({}));
    forget_user_look(&mut settings);
    assert!(!settings.extra.contains_key("ShellPresetRestore"));
}
