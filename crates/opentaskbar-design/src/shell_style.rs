//! Dock corner-radius resolution and the saved pre-preset look cleanup.
//!
//! The curated shell-preset gallery was unreachable from the settings UI, so its
//! preset definitions were removed. Existing settings files may still carry an
//! `active_shell_preset` label; that string remains a plain persisted field and
//! is cleared here only through [`forget_user_look`] when a legacy preset applies.

use opentaskbar_core::settings::{DockCornerStyle, DockSettings};

/// `extra` key holding the user's own look from before a shell preset was applied.
const USER_LOOK_KEY: &str = "ShellPresetRestore";

/// Drops the recorded pre-preset look (the user moved on to a hand-tuned or legacy look).
pub fn forget_user_look(settings: &mut DockSettings) {
    settings.extra.remove(USER_LOOK_KEY);
}

/// Resolves the dock surface corner radius in DIPs for the active corner style.
///
/// - `Capsule`: perfectly round ends (`pill_height_dips * 0.5`).
/// - `Squircle`: soft superellipse feel (`pill_height_dips * 0.36`, clamped to `12..=24`).
/// - `Subtle`: the fixed 8 DIP micro-radius.
/// - `Theme`: the pre-gallery behavior — the explicit `dock_corner_radius` override
///   or the size-profile/theme token (`DockSettings::corner_radius_dips`).
pub fn resolve_dock_corner_radius(settings: &DockSettings, pill_height_dips: f32) -> f32 {
    match settings.dock_corner_style {
        DockCornerStyle::Capsule => pill_height_dips * 0.5,
        DockCornerStyle::Squircle => (pill_height_dips * 0.36).clamp(12.0, 24.0),
        DockCornerStyle::Subtle => 8.0,
        DockCornerStyle::Theme | DockCornerStyle::Unknown => settings.corner_radius_dips(),
    }
}

#[cfg(test)]
mod tests;
