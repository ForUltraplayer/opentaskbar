#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::cast_lossless)]
use crate::dock::*;

pub fn set_win_key_reveal_gate(settings: &DockSettings) {
    WIN_KEY_REVEAL_GATE.store(
        win_key_reveal_enabled(settings.reveal_dock_on_win_key, settings.auto_hide),
        Ordering::Relaxed,
    );
}

/// Restores focus to the app that owned the foreground before Start was opened.
/// `AllowSetForegroundWindow` + `AttachThreadInput` cover the usual foreground
/// lock when the shell currently owns the foreground. Both fallback results are
/// checked so a failed attach is never reported as a successful focus return.
pub fn restore_app_foreground(hwnd: usize, start_hwnd: usize) {
    // Never hand focus back to the Start flyout itself.
    if hwnd == 0 || hwnd == start_hwnd {
        return;
    }
    unsafe {
        let target = hwnd as HWND;
        if IsWindow(target) == 0 {
            return;
        }
        // Never steal focus from an active Windows screen-snipping overlay
        // (the overlay host or any third-party topmost fullscreen capture
        // surface). The Snipping Tool editor is an ordinary window after the
        // capture, so it does not block a deliberate dock click.
        let foreground = GetForegroundWindow();
        if crate::platform::privacy_dots::is_screen_capture_window(foreground)
            || crate::platform::win32::is_screen_capture_overlay_active_foreground()
        {
            return;
        }
        AllowSetForegroundWindow(ASFW_ANY);
        let mut granted = SetForegroundWindow(target) != 0;
        if !granted {
            let foreground = GetForegroundWindow();
            if foreground != target {
                let target_thread = GetWindowThreadProcessId(target, std::ptr::null_mut());
                let foreground_thread = GetWindowThreadProcessId(foreground, std::ptr::null_mut());
                if target_thread != 0
                    && foreground_thread != 0
                    && target_thread != foreground_thread
                    && AttachThreadInput(foreground_thread, target_thread, 1) != 0
                {
                    granted = SetForegroundWindow(target) != 0;
                    let _ = AttachThreadInput(foreground_thread, target_thread, 0);
                }
            }
        }
        if GetForegroundWindow() != target {
            opentaskbar_core::log::warn(format!(
                "Focus return failed for {hwnd:#x} (SetForegroundWindow={granted})."
            ));
        }
    }
}

/// A Start window that was already foreground when the button went down is not
/// a valid restore target; keep the real app saved before the menu opened.
pub fn restore_target_for_press(foreground: usize, start_hwnd: usize, dock_hwnd: usize) -> usize {
    if foreground == 0 || foreground == start_hwnd || foreground == dock_hwnd {
        0
    } else {
        foreground
    }
}

pub fn start_toggle_allowed(last_toggle: Option<Instant>, now: Instant) -> bool {
    last_toggle.is_none_or(|last| now.saturating_duration_since(last) >= START_TOGGLE_DEBOUNCE)
}

pub fn loword_i16(v: isize) -> f32 {
    (v as u32 & 0xffff) as i16 as f32
}

pub fn hiword_i16(v: isize) -> f32 {
    ((v as u32 >> 16) & 0xffff) as i16 as f32
}

pub fn is_shell_button_visible(settings: &DockSettings, kind: ShellButton) -> bool {
    match kind {
        ShellButton::Start => {
            settings.show_start_button && settings.start_placement != StartButtonPlacement::Hidden
        }
        ShellButton::Search => show_search_button(settings),
        ShellButton::TaskView => show_task_view_button(settings),
    }
}

pub use opentaskbar_ui::chip_spec::shell_button_color;

pub fn is_lead_shell_button(settings: &DockSettings, kind: ShellButton) -> bool {
    is_shell_button_visible(settings, kind)
        && (kind != ShellButton::Start
            || layout::start_strip_group(settings) == layout::StartStripGroup::Head)
}

pub fn lead_shell_count(settings: &DockSettings) -> usize {
    ShellButton::ALL
        .iter()
        .filter(|&&kind| is_lead_shell_button(settings, kind))
        .count()
}

/// Width of the lead shell group. When Start is `End` / `InWidgets` it leaves
/// this group and is laid out with the trailing / widget group instead.
#[cfg(test)]
pub fn shell_lead_width(settings: &DockSettings) -> f32 {
    shell_lead_width_with(settings, layout::size_profile(settings))
}

/// [`shell_lead_width`] against a caller-resolved profile (the live dock's
/// `EffectiveMetrics` profile, which may differ from the nominal one).
pub fn shell_lead_width_with(settings: &DockSettings, profile: layout::SizeProfile) -> f32 {
    let base = profile.cell;
    let count = lead_shell_count(settings);
    if count == 0 {
        0.0
    } else {
        section_width(base, layout::shell_gap_with(settings, profile), count) + 17.0
    }
}

#[cfg(test)]
pub fn shell_section_width(settings: &DockSettings) -> f32 {
    shell_section_width_with(settings, layout::size_profile(settings))
}

pub fn shell_section_width_with(settings: &DockSettings, profile: layout::SizeProfile) -> f32 {
    let base = profile.cell;
    let count = ShellButton::ALL
        .iter()
        .filter(|&&k| is_shell_button_visible(settings, k))
        .count();
    if count == 0 {
        0.0
    } else {
        section_width(base, layout::shell_gap_with(settings, profile), count) + 17.0
    }
}

#[cfg(test)]
pub fn widgets_strip_width(settings: &DockSettings, has_apps: bool) -> f32 {
    strip_width(settings, has_apps, &widgets::active_widgets(settings))
}

#[cfg(test)]
fn strip_width(
    settings: &DockSettings,
    has_apps: bool,
    active: &[&widgets::WidgetDescriptor],
) -> f32 {
    strip_width_with(settings, has_apps, active, layout::size_profile(settings))
}

fn strip_width_with(
    settings: &DockSettings,
    has_apps: bool,
    active: &[&widgets::WidgetDescriptor],
    profile: layout::SizeProfile,
) -> f32 {
    // `active_widgets` already honours the Settings toggle for every widget
    // (Media included); a second `show_media` gate hid a freshly enabled Media chip.
    let start_in_widgets = layout::start_strip_group(settings)
        == layout::StartStripGroup::InWidgets
        && is_shell_button_visible(settings, ShellButton::Start);
    if active.is_empty() && !start_in_widgets {
        return 0.0;
    }
    let gap_before = if has_apps { 8.0 } else { 0.0 };
    let fit = design::widget_fit_scale(profile.shelf);
    let cards_w: f32 = active
        .iter()
        .map(|wd| wd.width_dips * fit + layout::widget_gap_with(settings, profile))
        .sum();
    gap_before
        + cards_w
        + if start_in_widgets {
            profile.cell + layout::widget_gap_with(settings, profile)
        } else {
            0.0
        }
}

#[cfg(test)]
pub fn base_trail_width(settings: &DockSettings) -> f32 {
    base_trail_width_for(settings)
}

/// Folder stacks rendered as individual dock icons (one per non-empty path).
pub fn stack_folder_count(settings: &DockSettings) -> usize {
    settings
        .stack_folders
        .iter()
        .filter(|path| !path.trim().is_empty())
        .count()
}

#[cfg(test)]
pub fn app_strip_width(settings: &DockSettings, slot_count: usize) -> f32 {
    app_strip_width_with(settings, slot_count, layout::size_profile(settings))
}

pub fn app_strip_width_with(
    settings: &DockSettings,
    slot_count: usize,
    profile: layout::SizeProfile,
) -> f32 {
    let base = profile.cell;
    let apps = section_width(base, layout::slot_gap_with(settings, profile), slot_count);
    let folders = stack_folder_count(settings);
    if folders == 0 {
        return apps;
    }
    apps + folders as f32 * (base + layout::widget_gap_with(settings, profile))
        - if slot_count == 0 {
            layout::widget_gap_with(settings, profile)
        } else {
            0.0
        }
}

/// Room for the trailing group's leading divider plus breathing space.
pub const TRAIL_DIVIDER_ROOM_DIPS: f32 = 7.0;

#[cfg(test)]
pub fn base_trail_width_for(settings: &DockSettings) -> f32 {
    base_trail_width_with(settings, layout::size_profile(settings))
}

pub fn base_trail_width_with(settings: &DockSettings, profile: layout::SizeProfile) -> f32 {
    let mut w = 0.0;
    let base = profile.cell;
    if settings.show_tray_button {
        w += base + layout::widget_gap_with(settings, profile);
    }
    if settings.show_recycle_bin {
        w += base + layout::widget_gap_with(settings, profile);
    }
    if w > 0.0 {
        w + TRAIL_DIVIDER_ROOM_DIPS
    } else {
        0.0
    }
}

pub fn tray_pin_cell(base: f32) -> f32 {
    (base * 0.78).max(14.0)
}

#[cfg(test)]
pub fn visible_tray_pin_count(
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
) -> usize {
    visible_tray_pin_count_with(
        settings,
        slot_count,
        mon_w_dips,
        layout::size_profile(settings),
    )
}

pub fn visible_tray_pin_count_with(
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
    profile: layout::SizeProfile,
) -> usize {
    pin_count_with_strip_profile(
        settings,
        slot_count,
        mon_w_dips,
        || {
            strip_width_with(
                settings,
                slot_count > 0 || stack_folder_count(settings) > 0,
                &widgets::active_widgets(settings),
                profile,
            )
        },
        profile,
    )
}

fn pin_count_with_strip_profile(
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
    strip: impl FnOnce() -> f32,
    profile: layout::SizeProfile,
) -> usize {
    if !settings.show_tray_button || tray::tray_pins_in_flyout_only(settings) {
        return 0;
    }
    let base = profile.cell;
    let apps = app_strip_width_with(settings, slot_count, profile);
    let magnification = if slot_count > 0 && fisheye_enabled(settings) {
        base * (1.0 + settings.fisheye_intensity.peak())
    } else {
        0.0
    };
    let pin_budget = mon_w_dips
        - 16.0
        - shell_section_width_with(settings, profile)
        - base_trail_width_with(settings, profile)
        - 30.0;
    let available = if mon_w_dips >= 900.0 {
        // The dock scrolls the app and widget strip with its trailing pins.
        pin_budget
    } else {
        pin_budget - strip() - apps - magnification
    };
    ((available.max(0.0) / tray_pin_cell(base)).floor() as usize)
        .min(settings.user_pinned_background_apps.len())
}

/// `true` when the live tray-pin visuals no longer match the count the
/// current settings would show (a pin was added/removed, the tray button was
/// hidden, or the width budget changed). `tray_pin_visuals` is only resized
/// inside `rebuild_visual_tree`, so a settings reload must check this and
/// rebuild before anything indexes the pinned-apps list through the visuals.
#[cfg(test)]
pub fn tray_pin_visual_count_stale(
    visual_count: usize,
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
) -> bool {
    tray_pin_visual_count_stale_with(
        visual_count,
        settings,
        slot_count,
        mon_w_dips,
        layout::size_profile(settings),
    )
}

pub fn tray_pin_visual_count_stale_with(
    visual_count: usize,
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
    profile: layout::SizeProfile,
) -> bool {
    visual_count != visible_tray_pin_count_with(settings, slot_count, mon_w_dips, profile)
}

pub fn widgets_section_width_with(
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
    active: &[&widgets::WidgetDescriptor],
    profile: layout::SizeProfile,
) -> f32 {
    let strip = strip_width_with(
        settings,
        slot_count > 0 || stack_folder_count(settings) > 0,
        active,
        profile,
    );
    strip
        + base_trail_width_with(settings, profile)
        + pin_count_with_strip_profile(settings, slot_count, mon_w_dips, || strip, profile) as f32
            * tray_pin_cell(profile.cell)
}

pub fn tray_pin_rect(tray: DipRect, cell: f32, gap: f32, count: usize, index: usize) -> DipRect {
    let right = tray.0 - gap - (count - 1 - index) as f32 * cell;
    (right - cell, tray.1, right, tray.3)
}

pub(crate) fn tray_pin_rect_for_axis(
    axis: layout::DockAxis,
    tray: DipRect,
    cell: f32,
    gap: f32,
    count: usize,
    index: usize,
) -> DipRect {
    if axis == layout::DockAxis::Horizontal {
        return tray_pin_rect(tray, cell, gap, count, index);
    }
    let (main_start, _) = axis.main_span(tray);
    let (cross_start, cross_end) = axis.cross_span(tray);
    let main_end = main_start - gap - (count - 1 - index) as f32 * cell;
    axis.rect(main_end - cell, cross_start, main_end, cross_end)
}
