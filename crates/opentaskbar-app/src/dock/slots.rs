#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use crate::dock::sync::FrameGeometry;
use crate::dock::*;
use opentaskbar_core::wide;
use std::borrow::Cow;
use windows_sys::Win32::Graphics::Gdi::ValidateRect;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, EVENT_OBJECT_FOCUS, GetDlgItem, GetParent, HTTRANSPARENT, OBJID_CLIENT, PostMessageW,
    SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, SetWindowTextW, ShowWindow,
    WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT, WS_CHILD,
};

pub fn exe_display_name(exe_path: &str, fallback_title: &str) -> String {
    Path::new(exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut chars = s.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => fallback_title.to_owned(),
            }
        })
        .unwrap_or_else(|| fallback_title.to_owned())
}

/// Parses leading unread notification counts from window titles such as
/// `(3) Discord`, `(12) WhatsApp`, `(1) Slack`, `(99+) Telegram`, `[2] Teams`,
/// or a leading unread dot (`• Discord` -> `UNREAD_DOT_BADGE`).
pub fn parse_unread_badge_from_title(title: &str) -> u32 {
    let trimmed = title.trim_start();
    if trimmed.is_empty() {
        return 0;
    }
    if let Some((open, close)) = trimmed
        .starts_with('(')
        .then_some(('(', ')'))
        .or_else(|| trimmed.starts_with('[').then_some(('[', ']')))
    {
        let after_open = &trimmed[open.len_utf8()..];
        if let Some(close_idx) = after_open.find(close)
            && close_idx > 0
            && close_idx <= 6
            && after_open[close_idx + close.len_utf8()..].starts_with(' ')
        {
            let inner = after_open[..close_idx].trim();
            let has_plus = inner.ends_with('+');
            let digits = inner.strip_suffix('+').unwrap_or(inner);
            if !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
                && let Ok(count) = digits.parse::<u32>()
                && count > 0
                && (count <= 99 || has_plus)
            {
                return count.min(999);
            }
        }
    }
    if trimmed.starts_with("\u{2022} ") {
        return UNREAD_DOT_BADGE;
    }
    0
}

pub fn title_badge_for_windows(windows: &[&RunningWindow]) -> u32 {
    let mut max_numeric = 0u32;
    let mut has_dot = false;
    for win in windows {
        let badge = parse_unread_badge_from_title(&win.title);
        if badge == UNREAD_DOT_BADGE {
            has_dot = true;
        } else if badge > max_numeric {
            max_numeric = badge;
        }
    }
    if max_numeric > 0 {
        max_numeric
    } else if has_dot {
        UNREAD_DOT_BADGE
    } else {
        0
    }
}

pub fn title_badge_for_previews(windows: &[PreviewItem]) -> u32 {
    let mut max_numeric = 0u32;
    let mut has_dot = false;
    for win in windows {
        let badge = parse_unread_badge_from_title(&win.title);
        if badge == UNREAD_DOT_BADGE {
            has_dot = true;
        } else if badge > max_numeric {
            max_numeric = badge;
        }
    }
    if max_numeric > 0 {
        max_numeric
    } else if has_dot {
        UNREAD_DOT_BADGE
    } else {
        0
    }
}

pub fn merge_slot_badge(title_badge: u32, alert_badge: u32) -> u32 {
    if title_badge > 0 && title_badge != UNREAD_DOT_BADGE {
        title_badge
    } else if alert_badge > 0 {
        alert_badge
    } else {
        title_badge
    }
}

pub fn open_progress(started: Option<Instant>, duration: Duration, now: Instant) -> f32 {
    started.map_or(1.0, |started| {
        (now.saturating_duration_since(started).as_secs_f32() / duration.as_secs_f32().max(0.001))
            .clamp(0.0, 1.0)
    })
}

/// Pose of the launch or restore effect on a slot, `None` when it is over.
pub fn slot_click_pose(
    animations: &IconAnimationSettings,
    started: Option<Instant>,
    kind: BounceKind,
    now: Instant,
) -> Option<IconPose> {
    let (anim, jump) = match kind {
        BounceKind::Launch => (&animations.launch, LAUNCH_JUMP_DIPS),
        BounceKind::Restore => (&animations.restore, RESTORE_JUMP_DIPS),
    };
    event_pose(anim, jump, Duration::ZERO, started, now)
}

/// Pose of the attention effect on a slot, `None` when it is over.
pub fn slot_attention_pose(
    animations: &IconAnimationSettings,
    started: Option<Instant>,
    now: Instant,
) -> Option<IconPose> {
    event_pose(
        &animations.attention,
        ATTENTION_JUMP_DIPS,
        ATTENTION_PAUSE,
        started,
        now,
    )
}

/// Returns `Some(target_idx)` when a dragged icon's center sits inside the
/// center 40% (`0.30..=0.70`) merge zone of another app slot; returns `None`
/// in the outer 30%/30% reorder zones. A span entry with non-positive width
/// marks a non-app slot, which can neither be dragged into a merge nor be a
/// merge target; pinning is irrelevant because a formed group slot is
/// already born pinned.
pub fn drag_merge_zone_target(
    spans: &[(f32, f32)],
    drag_idx: usize,
    center_x: f32,
) -> Option<usize> {
    if spans.get(drag_idx).is_none_or(|&(_, width)| width <= 0.0) {
        return None;
    }
    for (idx, &(left, width)) in spans.iter().enumerate() {
        if idx == drag_idx || width <= 0.0 {
            continue;
        }
        let rel = (center_x - left) / width;
        if (0.30..=0.70).contains(&rel) {
            return Some(idx);
        }
    }
    None
}

/// Whether two stored pin specs name the same app across the forms pin
/// toggling can produce: a native taskbar `.lnk` launch path, its resolved
/// executable, and a packaged `shell:AppsFolder\<AUMID>` target. Plain string
/// equality is not enough, pinning a running app stores the exe while a
/// stale unpinned entry keeps the `.lnk`, and the two must still cancel.
pub fn pin_specs_match(a: &str, b: &str) -> bool {
    if a.trim().is_empty() || b.trim().is_empty() {
        return false;
    }
    if pins::eq_ignore_unicode_case(a, b) {
        return true;
    }
    let pin_a = pins::pin_from_path(a);
    if let Some(pin) = &pin_a
        && pins::spec_matches_pin(b, pin)
    {
        return true;
    }
    let pin_b = pins::pin_from_path(b);
    if let Some(pin) = &pin_b
        && pins::spec_matches_pin(a, pin)
    {
        return true;
    }
    match (pin_a, pin_b) {
        (Some(left), Some(right)) => pins::pins_share_identity(&left, &right),
        _ => false,
    }
}

pub fn merge_user_pins(
    items: &mut Vec<PinnedApp>,
    settings: &DockSettings,
    mut resolve_pin: impl FnMut(&str) -> Option<PinnedApp>,
) {
    // Apply unpinned removals before adding user pins: a user pin stored in
    // one form (exe path) must win over a stale unpinned entry for the same
    // app in another form (native `.lnk` launch path). Adding first would
    // deduplicate against the about-to-be-removed native pin and then lose
    // the pin entirely.
    if !settings.user_unpinned_apps.is_empty() {
        items.retain(|p| {
            !settings
                .user_unpinned_apps
                .iter()
                .any(|u| pins::spec_matches_pin(u, p))
        });
    }
    for extra_path in &settings.user_pinned_apps {
        let exists = items.iter().any(|p| pins::spec_matches_pin(extra_path, p));
        if !exists
            && let Some(pin) = resolve_pin(extra_path)
            && !items
                .iter()
                .any(|existing| pins::pins_share_identity(existing, &pin))
        {
            items.push(pin);
        }
    }
}

pub(super) fn monitor_pin_snapshot(settings: &DockSettings) -> settings::MonitorDockPins {
    settings::MonitorDockPins {
        user_pinned_apps: settings.user_pinned_apps.clone(),
        user_unpinned_apps: settings.user_unpinned_apps.clone(),
        pin_order: settings.pin_order.clone(),
        dock_item_order: settings.dock_item_order.clone(),
        stack_folders: settings.stack_folders.clone(),
    }
}

pub(super) fn apply_monitor_pin_snapshot(
    settings: &mut DockSettings,
    pins: &settings::MonitorDockPins,
) {
    settings.user_pinned_apps.clone_from(&pins.user_pinned_apps);
    settings
        .user_unpinned_apps
        .clone_from(&pins.user_unpinned_apps);
    settings.pin_order.clone_from(&pins.pin_order);
    settings.dock_item_order.clone_from(&pins.dock_item_order);
    settings.stack_folders.clone_from(&pins.stack_folders);
}

pub(super) fn scoped_dock_settings(
    mut settings: DockSettings,
    monitor: &MonitorInfo,
    secondary: bool,
) -> DockSettings {
    let id = monitor.settings_id();
    if secondary && let Some(stable_id) = monitor.stable_id.as_deref() {
        settings.apply_monitor_dock_profile(stable_id);
    }
    if !settings.mirror_main_dock
        && let Some(pins) = settings.monitor_dock_pins.get(id).cloned()
    {
        apply_monitor_pin_snapshot(&mut settings, &pins);
    }
    if monitor_widgets_only(&settings, monitor.stable_id.as_deref(), secondary) {
        settings.stack_folders.clear();
    }
    settings
}

/// Loads the pin directory and packaged pins once for a startup or a
/// settings/pin change. Identities (shortcut targets, packaged apps) may have
/// changed with it, so the memoized identity resolutions are dropped first.
pub fn load_base_pins() -> Vec<PinnedApp> {
    pins::invalidate_identity_memos();
    pins::load_pins()
}

/// Derives one dock's effective pin list from an already loaded base set.
/// Only settings-specific merging and ordering run: extra monitors never
/// re-read the pin directory and never drop the identity memos warmed by the
/// first load.
pub fn effective_pins(base: &[PinnedApp], settings: &DockSettings) -> Vec<PinnedApp> {
    let mut items = base.to_vec();
    merge_user_pins(&mut items, settings, pins::pin_from_path);
    if let Some(ref order) = settings.pin_order {
        items.sort_by_key(|p| {
            order
                .iter()
                .position(|saved| pins::eq_ignore_unicode_case(saved, &p.launch_path))
                .unwrap_or(usize::MAX)
        });
    }
    // live placement: resolve the saved item order through the same
    // pinned-group policy the settings UI previews. `End` / `InWidgets` move the
    // Start token into the trailing group instead of leaving the setting inert.
    let mut tokens: Vec<String> = Vec::with_capacity(settings.dock_item_order.len() + items.len());
    tokens.extend(settings.dock_item_order.iter().cloned());
    tokens.extend(items.iter().map(|pin| pin.launch_path.clone()));
    let grouped = layout::apply_pinned_groups(&tokens, settings);
    // Compute each rank once instead of re-scanning `grouped` during every sort comparison.
    let mut ranked: Vec<(usize, PinnedApp)> = items
        .into_iter()
        .map(|pin| {
            let rank = grouped
                .iter()
                .position(|token| layout::content_token_matches(token, &pin.launch_path))
                .unwrap_or(usize::MAX);
            (rank, pin)
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, pin)| pin).collect()
}

/// Loads the pin set and derives the effective pins for one dock. Change
/// paths (settings edit, pin update) use this; startup loads the base once
/// with [`load_base_pins`] and derives every monitor with [`effective_pins`].
pub fn load_effective_pins(settings: &DockSettings) -> Vec<PinnedApp> {
    effective_pins(&load_base_pins(), settings)
}

/// Retain individual notification icon identities in the settings.
pub fn canonical_background_pin_spec(path: &str) -> String {
    path.trim().to_owned()
}

pub fn update_background_pin(settings: &mut DockSettings, path: &str, pinned: bool) {
    let canonical = canonical_background_pin_spec(path);
    if canonical.is_empty() {
        return;
    }
    let matches = |entry: &String| {
        entry.eq_ignore_ascii_case(&canonical)
            || crate::platform::tray_host::pin_key_matches_path(entry, &canonical)
            || crate::platform::tray_host::pin_keys_equal(entry, &canonical)
    };
    if pinned {
        if !settings.user_pinned_background_apps.iter().any(matches) {
            settings.user_pinned_background_apps.push(canonical.clone());
        }
    } else {
        settings
            .user_pinned_background_apps
            .retain(|entry| !matches(entry));
    }
}

pub fn is_frame_host_exe(path: &str) -> bool {
    let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
    let file = file.split_once(',').map_or(file, |(name, _)| name.trim());
    file.eq_ignore_ascii_case("ApplicationFrameHost.exe")
}

pub fn normalized_exe_path(path: &str) -> Cow<'_, str> {
    let trimmed = path.trim();
    // Fast path: already lowercase, separator-normalized and unprefixed, so
    // every step below would be the identity.
    if !trimmed.chars().any(char::is_uppercase)
        && !trimmed.contains('/')
        && !trimmed.ends_with('\\')
        && !trimmed.starts_with(r"\\?\")
        && !trimmed.starts_with(r"\??\")
    {
        return Cow::Borrowed(trimmed);
    }
    let lowered: Cow<'_, str> = if !trimmed.chars().any(char::is_uppercase) {
        Cow::Borrowed(trimmed)
    } else if trimmed.is_ascii() {
        Cow::Owned(trimmed.to_ascii_lowercase())
    } else {
        Cow::Owned(trimmed.to_lowercase())
    };
    let path = lowered.as_ref();
    let extended_unc = path
        .strip_prefix(r"\\?\unc\")
        .or_else(|| path.strip_prefix(r"\??\unc\"));
    if let Some(rest) = extended_unc {
        return if extended_path_segments_are_normalizable(rest) {
            Cow::Owned(format!(r"\\{rest}"))
        } else {
            lowered
        };
    }
    if let Some(rest) = path
        .strip_prefix(r"\\?\")
        .or_else(|| path.strip_prefix(r"\??\"))
    {
        let is_drive_path =
            rest.as_bytes().get(1) == Some(&b':') && rest.as_bytes().get(2) == Some(&b'\\');
        return if is_drive_path && extended_path_segments_are_normalizable(rest) {
            Cow::Owned(rest.trim_end_matches('\\').to_owned())
        } else {
            lowered
        };
    }
    match lowered {
        Cow::Borrowed(path) if !path.contains('/') && !path.ends_with('\\') => Cow::Borrowed(path),
        lowered => {
            let mut normalized = lowered.into_owned();
            if normalized.contains('/') {
                normalized = normalized.replace('/', "\\");
            }
            let len = normalized.trim_end_matches('\\').len();
            normalized.truncate(len);
            Cow::Owned(normalized)
        }
    }
}

pub fn extended_path_segments_are_normalizable(path: &str) -> bool {
    path.split('\\').all(|segment| {
        segment != "." && segment != ".." && !segment.ends_with('.') && !segment.ends_with(' ')
    })
}

pub fn apps_folder_aumid_from_spec(spec: &str) -> Option<&str> {
    const PREFIXES: [&str; 2] = [
        "shell:AppsFolder\\",
        "::{4234d49b-0245-4df3-b780-3893943456e1}\\",
    ];
    let trimmed = spec.trim();
    for prefix in PREFIXES {
        if let Some(head) = trimmed.get(..prefix.len())
            && head.eq_ignore_ascii_case(prefix)
        {
            let rest = trimmed[prefix.len()..].trim();
            if !rest.is_empty() {
                return Some(rest);
            }
        }
    }
    None
}

pub fn is_apps_folder_aumid(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.eq_ignore_ascii_case("Microsoft.Windows.Explorer") {
        return true;
    }
    let Some((family, app)) = trimmed.split_once('!') else {
        return false;
    };
    let Some((name, publisher)) = family.rsplit_once('_') else {
        return false;
    };
    !name.is_empty()
        && publisher.len() == 13
        && publisher.bytes().all(|c| c.is_ascii_alphanumeric())
        && !app.is_empty()
}

pub fn pin_effective_aumid(pin: &PinnedApp) -> Option<String> {
    pin.aumid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| apps_folder_aumid_from_spec(&pin.launch_path).map(str::to_owned))
        .or_else(|| apps_folder_aumid_from_spec(&pin.icon_source).map(str::to_owned))
        .or_else(|| pins::resolve_windowsapps_aumid(&pin.launch_path))
        .or_else(|| {
            pin.target_exe
                .as_deref()
                .and_then(pins::resolve_windowsapps_aumid)
        })
}

pub fn best_window_aumid(windows: &[&RunningWindow]) -> Option<String> {
    // Pick by lowest HWND (earliest-created main window) so the slot identity
    // does not flip when enumeration/foreground order changes.
    windows
        .iter()
        .filter(|w| !w.aumid.trim().is_empty())
        .min_by_key(|w| w.hwnd)
        .map(|w| w.aumid.trim().to_owned())
        .or_else(|| {
            windows
                .iter()
                .find_map(|w| pins::resolve_windowsapps_aumid(&w.exe_path))
        })
}

pub fn best_window_exe<'a>(windows: &[&'a RunningWindow]) -> Option<&'a str> {
    // Stable across foreground/enumeration-order changes: the earliest-created
    // (lowest-HWND) window's exe represents the app icon, so a secondary
    // window with a different icon/exe never restyles the dock slot.
    windows
        .iter()
        .filter(|w| {
            let exe = w.exe_path.trim();
            !exe.is_empty() && !is_frame_host_exe(exe)
        })
        .min_by_key(|w| w.hwnd)
        .map(|w| w.exe_path.trim())
        .or_else(|| {
            windows
                .iter()
                .filter(|w| !w.exe_path.trim().is_empty())
                .min_by_key(|w| w.hwnd)
                .map(|w| w.exe_path.trim())
        })
}

pub fn representative_hwnd(windows: &[&RunningWindow]) -> Option<isize> {
    // Lowest HWND (earliest-created main window), never the foreground
    // window: per-window icons must not restyle the dock slot icon.
    windows
        .iter()
        .min_by_key(|w| w.hwnd)
        .map(|w| w.hwnd as isize)
}

pub fn pinned_slot_identity(
    pin: &PinnedApp,
    matched_windows: &[&RunningWindow],
) -> (Option<String>, String, Vec<String>, Option<isize>) {
    let aumid = pin_effective_aumid(pin).or_else(|| best_window_aumid(matched_windows));
    let exe_for_icons = pin
        .target_exe
        .as_deref()
        .map(str::trim)
        .filter(|exe| !exe.is_empty() && !is_frame_host_exe(exe))
        .or_else(|| best_window_exe(matched_windows))
        .unwrap_or("");
    let mut candidates =
        pins::icon_candidates_for_app(aumid.as_deref(), exe_for_icons, Some(&pin.launch_path));
    let pin_icon = pin.icon_source.trim();
    if !pin_icon.is_empty()
        && !is_frame_host_exe(pin_icon)
        && !candidates
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(pin_icon))
    {
        // A shortcut icon source must not jump ahead of the executable
        // candidate: shell extraction for a `.lnk` can return a plated
        // tile where the executable itself has a plain glyph.
        let pin_icon_is_shortcut = Path::new(pin_icon)
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
        if pin_icon_is_shortcut && !candidates.is_empty() {
            candidates.push(pin_icon.to_owned());
        } else if candidates
            .first()
            .is_some_and(|first| apps_folder_aumid_from_spec(first).is_some())
        {
            candidates.insert(1, pin_icon.to_owned());
        } else {
            candidates.insert(0, pin_icon.to_owned());
        }
    }
    let icon_source = candidates
        .first()
        .cloned()
        .unwrap_or_else(|| pin.icon_source.clone());
    (
        aumid,
        icon_source,
        candidates,
        representative_hwnd(matched_windows),
    )
}

pub fn running_slot_identity(
    windows: &[&RunningWindow],
) -> (
    Option<String>,
    String,
    String,
    String,
    Vec<String>,
    Option<isize>,
) {
    // Representative window for label/icon fallback: earliest-created
    // (lowest HWND) within each preference tier, never merely foreground.
    let rep = windows
        .iter()
        .filter(|w| !w.aumid.trim().is_empty() && !is_frame_host_exe(&w.exe_path))
        .min_by_key(|w| w.hwnd)
        .or_else(|| {
            windows
                .iter()
                .filter(|w| !w.aumid.trim().is_empty())
                .min_by_key(|w| w.hwnd)
        })
        .or_else(|| windows.iter().find(|w| w.is_foreground))
        .or_else(|| windows.first())
        .copied();
    let aumid = best_window_aumid(windows);
    let exe_for_icons = best_window_exe(windows).unwrap_or("");
    let mut candidates = pins::icon_candidates_for_app(aumid.as_deref(), exe_for_icons, None);
    // A classic window with its own registered AUMID (e.g. an Edge `--app` window
    // tagged by its app) is shown as that app, not as its host executable.
    let registered = aumid
        .as_deref()
        .filter(|_| !exe_for_icons.is_empty() && !is_frame_host_exe(exe_for_icons))
        .and_then(|id| pins::registered_app_name(id).map(|name| (id, name)));
    if let Some((id, _)) = &registered {
        candidates.insert(0, format!(r"shell:AppsFolder\{id}"));
    }
    let apps_folder_target = candidates
        .first()
        .filter(|first| apps_folder_aumid_from_spec(first).is_some())
        .cloned()
        .or_else(|| {
            aumid
                .as_deref()
                .filter(|id| is_apps_folder_aumid(id) || is_frame_host_exe(exe_for_icons))
                .map(|id| format!(r"shell:AppsFolder\{id}"))
        });
    let fallback_exe = rep.map_or("", |w| w.exe_path.as_ref());
    let icon_source = candidates
        .first()
        .cloned()
        .or_else(|| apps_folder_target.clone())
        .unwrap_or_else(|| fallback_exe.to_owned());
    let launch_path = apps_folder_target.unwrap_or_else(|| {
        if !exe_for_icons.is_empty() {
            exe_for_icons.to_owned()
        } else {
            fallback_exe.to_owned()
        }
    });
    let rep_title = rep.map_or("", |w| w.title.trim());
    let label = if exe_for_icons.is_empty() || is_frame_host_exe(exe_for_icons) {
        if !rep_title.is_empty() {
            rep_title.to_owned()
        } else if let Some(name) = aumid
            .as_deref()
            .and_then(pins::resolve_packaged_app)
            .map(|p| p.name)
        {
            name
        } else {
            exe_display_name(fallback_exe, rep_title)
        }
    } else if let Some((_, name)) = registered {
        name
    } else {
        exe_display_name(exe_for_icons, rep_title)
    };
    (
        aumid,
        label,
        launch_path,
        icon_source,
        candidates,
        representative_hwnd(windows),
    )
}

pub fn slot_pin_target(
    slot: &DockSlot,
    resolve_chrome_pin: impl Fn(&str, &str, usize, u32) -> Option<String>,
) -> Option<String> {
    if slot.pinned {
        return Some(slot.launch_path.clone());
    }
    if apps_folder_aumid_from_spec(&slot.launch_path).is_some() {
        return Some(slot.launch_path.clone());
    }
    if is_chrome_exe(&slot.launch_path)
        && let Some(id) = slot
            .aumid
            .as_deref()
            .filter(|id| !id.eq_ignore_ascii_case("chrome"))
    {
        // The executable alone cannot recreate a non-default profile or web app.
        return slot
            .windows
            .iter()
            .find_map(|window| resolve_chrome_pin(&slot.launch_path, id, window.hwnd, window.pid));
    }
    if let Some(aumid) = slot
        .aumid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && (is_apps_folder_aumid(aumid)
            || is_frame_host_exe(&slot.launch_path)
            || slot
                .launch_path
                .to_ascii_lowercase()
                .contains(r"\windowsapps\"))
    {
        return Some(format!(r"shell:AppsFolder\{aumid}"));
    }
    Some(slot.launch_path.clone())
}

fn is_chrome_exe(exe: &str) -> bool {
    Path::new(exe.trim())
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("chrome.exe"))
}

/// Chromium-based browsers that share one executable across the main browser,
/// separate profiles, and installed Progressive Web Apps (PWAs) differentiated
/// by per-window `AppUserModelID`.
fn is_chromium_browser_exe(exe: &str) -> bool {
    Path::new(exe.trim())
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("chrome.exe")
                || name.eq_ignore_ascii_case("vivaldi.exe")
                || name.eq_ignore_ascii_case("msedge.exe")
                || name.eq_ignore_ascii_case("brave.exe")
                || name.eq_ignore_ascii_case("opera.exe")
                || name.eq_ignore_ascii_case("chromium.exe")
                || name.eq_ignore_ascii_case("arc.exe")
                || name.eq_ignore_ascii_case("thorium.exe")
        })
}

/// Returns `true` when `aumid` identifies a Chromium-installed PWA
/// (e.g. `Vivaldi._crx_<id>`, `Chrome._crx_<id>`, `MSEdge._crx_<id>`).
fn is_chromium_pwa_aumid(aumid: &str) -> bool {
    let bytes = aumid.trim().as_bytes();
    (bytes.len() >= 4 && bytes[..4].eq_ignore_ascii_case(b"crx_"))
        || bytes.windows(6).any(|w| w.eq_ignore_ascii_case(b"._crx_"))
}

/// Whether a browser executable pin (`own_aumid`) is allowed to absorb a window
/// group carrying `group_aumid` solely via executable path matching.
fn browser_pin_matches_aumid(exe: &str, own_aumid: Option<&str>, group_aumid: &str) -> bool {
    if let Some(own) = own_aumid {
        return own.eq_ignore_ascii_case(group_aumid);
    }
    if is_chromium_pwa_aumid(group_aumid) {
        return false;
    }
    if is_chrome_exe(exe) {
        return group_aumid.eq_ignore_ascii_case("chrome");
    }
    true
}

/// Groups running windows AUMID-first whenever an AppUserModelID is present,
/// falling back to the normalized executable path for classic Win32 windows.
/// Never collapses distinct hosted UWP apps onto `ApplicationFrameHost.exe`,
/// and never collapses windows with empty `exe_path` + empty `aumid` into `"exe:"`.
/// `AggregateByExecutablePath` forces executable grouping for non-frame-host windows
/// that have a known executable path, except Chromium browser profiles and web apps
/// (Chrome, Vivaldi, Edge, Brave, Opera, etc.), which explicitly use different
/// AUMIDs to represent distinct applications.
pub fn running_group_key(win: &RunningWindow, aggregate_by_exe: bool) -> String {
    let exe = normalized_exe_path(&win.exe_path);
    let frame_host = is_frame_host_exe(&win.exe_path);
    let aumid = win.aumid.trim();
    if !aumid.is_empty()
        && (!aggregate_by_exe
            || frame_host
            || exe.is_empty()
            || is_chromium_browser_exe(&exe)
            || is_chromium_pwa_aumid(aumid))
    {
        // Build the key directly instead of lowercasing into a temporary.
        let mut key = String::with_capacity(6 + aumid.len());
        key.push_str("aumid:");
        key.extend(aumid.chars().map(|c| c.to_ascii_lowercase()));
        key
    } else if frame_host || exe.is_empty() {
        // Unattached ApplicationFrameHost window or elevated/restricted window
        // without an AUMID or readable image path: isolate by HWND so distinct
        // apps never merge into a bogus `exe:` bucket.
        format!("hwnd:{}", win.hwnd)
    } else {
        format!("exe:{exe}")
    }
}

pub fn pin_real_exe_lower(pin: &PinnedApp) -> Option<String> {
    pin.target_exe
        .as_deref()
        .map(str::trim)
        .filter(|exe| !exe.is_empty() && !is_frame_host_exe(exe))
        .or_else(|| {
            let launch = pin.launch_path.trim();
            (apps_folder_aumid_from_spec(launch).is_none()
                && Path::new(launch)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                && !is_frame_host_exe(launch))
            .then_some(launch)
        })
        .map(str::to_lowercase)
        .or_else(|| {
            // The File Explorer pin carries only the shell AUMID while Explorer
            // windows report just `explorer.exe`; match them through the exe the
            // pin launches so they share one slot instead of an "Explorer" duplicate.
            let id = pin_effective_aumid(pin)?;
            pins::explorer_launch_target(&format!(r"shell:AppsFolder\{id}"))
                .map(|exe| exe.to_lowercase())
        })
}

/// Stable cache key for a dock slot's icon surface/retry state, as stored on
/// the slot by [`build_slot_list`]. See [`compute_slot_icon_key`] for the rules.
pub fn slot_icon_key(slot: &DockSlot) -> Option<Cow<'_, str>> {
    slot.icon_key.as_deref().map(Cow::Borrowed)
}

fn chromium_hwnd_icon_key(
    pinned_pwa: bool,
    aumid: Option<&str>,
    icon_candidates: &[String],
    rep_hwnd: Option<isize>,
    rep_title: Option<&str>,
) -> Option<String> {
    if pinned_pwa {
        return None;
    }
    let id = aumid?;
    let hwnd = rep_hwnd.filter(|&hwnd| hwnd != 0)?;
    let is_pwa = is_chromium_pwa_aumid(id);
    if !(is_pwa
        || icon_candidates
            .iter()
            .any(|source| is_chromium_browser_exe(source)))
    {
        return None;
    }
    let id_lower = id.to_ascii_lowercase();
    // Include the representative window title only for unpinned Chromium
    // web-app windows: a PWA window first appears with the browser icon and
    // only later gets its own favicon/title, and a settled hwnd-keyed icon
    // is never reloaded. Ordinary browser windows keep a title-independent
    // key so tab switches do not churn extraction, cache, and DComp surfaces.
    if is_pwa && let Some(title) = rep_title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(format!("hwnd:{hwnd}:{id_lower}:{title}"))
    } else {
        Some(format!("hwnd:{hwnd}:{id_lower}"))
    }
}

/// Computes [`slot_icon_key`] for `slot`. Chrome exposes profile-badged window
/// icons, so each live profile needs its own window key even when all profiles
/// share the same executable icon source. When a slot has no `exe_path` or
/// `aumid` (empty `icon_source`) but does have a live HWND (e.g., elevated Task
/// Manager), falls back to `"hwnd:<handle>"` so `extract_hwnd_icon_bgra` still
/// runs and caches cleanly.
pub fn compute_slot_icon_key(slot: &DockSlot) -> Option<Cow<'_, str>> {
    let source = slot.icon_source.trim();
    // A pinned Chromium PWA keeps its pin artwork while running: the
    // window's class icon is the browser's, so the hwnd route below would
    // swap the PWA icon (e.g. X) for the Chrome icon on launch. Unpinned
    // PWA windows and browser profile slots keep the hwnd route.
    let pinned_pwa = slot.pinned
        && slot.aumid.as_deref().is_some_and(is_chromium_pwa_aumid)
        && !source.is_empty();
    let rep_title = slot.rep_hwnd.filter(|&hwnd| hwnd != 0).and_then(|hwnd| {
        slot.windows
            .iter()
            .find(|w| w.hwnd as isize == hwnd)
            .map(|w| w.title.as_str())
    });
    if let Some(key) = chromium_hwnd_icon_key(
        pinned_pwa,
        slot.aumid.as_deref(),
        &slot.icon_candidates,
        slot.rep_hwnd,
        rep_title,
    ) {
        return Some(Cow::Owned(key));
    }
    // Ordinary running Win32 windows can supply artwork that differs from
    // their executable (for example an Electron window's class HICON).
    if !slot.pinned
        && slot.group_index.is_none()
        && !source.is_empty()
        && slot
            .aumid
            .as_deref()
            .is_none_or(|id| !is_apps_folder_aumid(id))
        && let Some(hwnd) = slot.rep_hwnd.filter(|&hwnd| hwnd != 0)
    {
        return Some(Cow::Owned(format!("hwnd:{hwnd}:{}", slot.key)));
    }
    if !source.is_empty() {
        Some(Cow::Borrowed(source))
    } else {
        slot.rep_hwnd
            .filter(|&hwnd| hwnd != 0)
            .map(|hwnd| Cow::Owned(format!("hwnd:{hwnd}")))
    }
}

/// Cache key for one group member's icon surface, mirroring
/// [`slot_icon_key`]'s Chromium-profile rule for a member that has no slot
/// of its own in the collapsed strip.
pub fn group_member_icon_key(member: &GroupMemberIcon) -> Option<Cow<'_, str>> {
    let source = member.icon_source.trim();
    // Group members do not carry a `pinned` flag or window titles. Treat a
    // Chromium PWA member with non-browser artwork as pinned so it keeps its
    // pin icon, matching `compute_slot_icon_key`.
    let pinned_pwa = member.aumid.as_deref().is_some_and(is_chromium_pwa_aumid)
        && !source.is_empty()
        && !is_chromium_browser_exe(source);
    if let Some(key) = chromium_hwnd_icon_key(
        pinned_pwa,
        member.aumid.as_deref(),
        &member.icon_candidates,
        member.rep_hwnd,
        None,
    ) {
        return Some(Cow::Owned(key));
    }
    if !source.is_empty() {
        Some(Cow::Borrowed(source))
    } else {
        member
            .rep_hwnd
            .filter(|&hwnd| hwnd != 0)
            .map(|hwnd| Cow::Owned(format!("hwnd:{hwnd}")))
    }
}

/// One cell of a group slot's adaptive mosaic, as fractions of the slot's
/// icon rect: center + square size. The gap between cells (and therefore
/// the breathing room inside the fixed slot rect) scales with the rect,
/// so member count never changes dock layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MosaicCell {
    pub center_x: f32,
    pub center_y: f32,
    pub size: f32,
}

/// Adaptive mosaic layout for `count` group members: 1 = full icon,
/// 2 = side-by-side pair, 3 = one over two, 4+ = 2x2 grid of the first
/// four members. Never returns more than four cells.
#[must_use]
pub fn group_mosaic_cells(count: usize) -> &'static [MosaicCell] {
    const CELL: f32 = 0.44;
    const LO: f32 = 0.26;
    const HI: f32 = 0.74;
    match count {
        0 => &[],
        1 => &[MosaicCell {
            center_x: 0.5,
            center_y: 0.5,
            size: 1.0,
        }],
        2 => &[
            MosaicCell {
                center_x: LO,
                center_y: 0.5,
                size: CELL,
            },
            MosaicCell {
                center_x: HI,
                center_y: 0.5,
                size: CELL,
            },
        ],
        3 => &[
            MosaicCell {
                center_x: 0.5,
                center_y: LO,
                size: CELL,
            },
            MosaicCell {
                center_x: LO,
                center_y: HI,
                size: CELL,
            },
            MosaicCell {
                center_x: HI,
                center_y: HI,
                size: CELL,
            },
        ],
        _ => &[
            MosaicCell {
                center_x: LO,
                center_y: LO,
                size: CELL,
            },
            MosaicCell {
                center_x: HI,
                center_y: LO,
                size: CELL,
            },
            MosaicCell {
                center_x: LO,
                center_y: HI,
                size: CELL,
            },
            MosaicCell {
                center_x: HI,
                center_y: HI,
                size: CELL,
            },
        ],
    }
}

/// Chooses a compact, balanced grid for a group's app tiles.
pub(crate) fn group_flyout_columns(member_count: usize) -> usize {
    match member_count {
        0 | 1 => 1,
        3 => 3,
        count => {
            let mut columns = 2;
            while columns * columns < count {
                columns += 1;
            }
            columns.clamp(2, 5)
        }
    }
}
/// Chrome's live window icon already contains a profile avatar in the right
/// half of its artwork (top on Windows 11, bottom on Windows 10). Place a
/// native taskbar overlay over that same area, including for Chrome web apps
/// that can replace the avatar with a notification badge.
pub(crate) fn chrome_profile_overlay_rect(
    slot: &DockSlot,
    (x, y, width, height): (f32, f32, f32, f32),
    windows_11: bool,
) -> Option<(f32, f32, f32, f32)> {
    if slot.group_index.is_some()
        || slot.aumid.is_none()
        || slot.rep_hwnd.is_none_or(|hwnd| hwnd == 0)
        || !slot
            .icon_candidates
            .iter()
            .any(|source| is_chrome_exe(source))
    {
        return None;
    }
    let half_width = width * 0.5;
    let half_height = height * 0.5;
    let top = if windows_11 { y } else { y + half_height };
    Some((x + half_width, top, half_width, half_height))
}

/// Resolves the real non-host executable path to verify before terminating a window
/// process ("End task"). Uses the target running window's actual `exe_path` rather
/// than `slot.launch_path` (which may be `shell:AppsFolder\...` or a `.lnk`), and
/// always refuses to terminate `ApplicationFrameHost.exe` and the system processes the
/// tray menu protects. File Explorer windows normally live in the shell process: ending
/// it takes down the desktop and the native taskbar for the whole session.
pub fn resolve_terminate_exe<'a>(
    slot: &'a DockSlot,
    target: &PreviewItem,
    running_windows: &'a [RunningWindow],
) -> Option<&'a str> {
    let exe = running_windows
        .iter()
        .find(|w| w.hwnd == target.hwnd && w.pid == target.pid)
        .map(|w| w.exe_path.trim())
        .filter(|exe| !exe.is_empty())
        .or_else(|| {
            let launch = slot.launch_path.trim();
            (apps_folder_aumid_from_spec(launch).is_none() && !launch.is_empty()).then_some(launch)
        })?;
    (!is_frame_host_exe(exe) && !tray::is_protected_process_name(exe)).then_some(exe)
}

pub fn slot_real_exe_path<'a>(
    slot: &'a DockSlot,
    pins: &'a [PinnedApp],
    running_windows: &'a [RunningWindow],
) -> Option<&'a str> {
    for item in &slot.windows {
        if let Some(exe) = running_windows
            .iter()
            .find(|w| w.hwnd == item.hwnd && w.pid == item.pid)
            .or_else(|| running_windows.iter().find(|w| w.hwnd == item.hwnd))
            .map(|w| w.exe_path.trim())
            .filter(|exe| !exe.is_empty() && !is_frame_host_exe(exe))
        {
            return Some(exe);
        }
    }
    if let Some(pin) = pins.iter().find(|p| {
        p.launch_path.eq_ignore_ascii_case(&slot.launch_path)
            || slot.aumid.as_deref().is_some_and(|slot_id| {
                pins::pin_normalized_aumid(p)
                    .is_some_and(|pin_id| pin_id.eq_ignore_ascii_case(slot_id.trim()))
            })
    }) && let Some(exe) = pin
        .target_exe
        .as_deref()
        .map(str::trim)
        .filter(|exe| !exe.is_empty() && !is_frame_host_exe(exe))
    {
        return Some(exe);
    }
    for cand in &slot.icon_candidates {
        let trimmed = cand.trim();
        if apps_folder_aumid_from_spec(trimmed).is_none()
            && !is_frame_host_exe(trimmed)
            && Path::new(trimmed)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Some(trimmed);
        }
    }
    let launch = slot.launch_path.trim();
    (apps_folder_aumid_from_spec(launch).is_none()
        && !is_frame_host_exe(launch)
        && Path::new(launch)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe")))
    .then_some(launch)
}

/// Launch target when files are dropped onto a dock icon: for packaged apps
/// (`shell:AppsFolder\...`) that expose a known real non-host `exe_path`, prefer
/// passing dropped file arguments to that executable, falling back to `launch_path`.
pub fn drop_launch_target(
    slot: &DockSlot,
    pins: &[PinnedApp],
    running_windows: &[RunningWindow],
) -> String {
    if apps_folder_aumid_from_spec(&slot.launch_path).is_some()
        && let Some(exe) = slot_real_exe_path(slot, pins, running_windows)
    {
        return exe.to_owned();
    }
    slot.launch_path.clone()
}

pub fn group_member_matches_window(member_path: &str, window: &RunningWindow) -> bool {
    let member = member_path.trim();
    if member.is_empty() {
        return false;
    }
    let w_exe = window.exe_path.trim();
    if !w_exe.is_empty() && !is_frame_host_exe(w_exe) && w_exe.eq_ignore_ascii_case(member) {
        return true;
    }
    let w_aumid = window.aumid.trim();
    if let Some(member_aumid) = apps_folder_aumid_from_spec(member) {
        if !w_aumid.is_empty() && w_aumid.eq_ignore_ascii_case(member_aumid) {
            return true;
        }
        if !w_exe.is_empty()
            && w_exe.to_ascii_lowercase().contains(r"\windowsapps\")
            && pins::resolve_windowsapps_aumid(w_exe)
                .is_some_and(|resolved| resolved.eq_ignore_ascii_case(member_aumid))
        {
            return true;
        }
    }
    (!w_aumid.is_empty()
        && member.to_ascii_lowercase().contains(r"\windowsapps\")
        && pins::resolve_windowsapps_aumid(member)
            .is_some_and(|resolved| resolved.eq_ignore_ascii_case(w_aumid)))
        // Last resort, only after every fast path missed: the member spec may be
        // another persisted form of the window's exe (e.g. a `.lnk` whose target
        // is the exe). `pin_specs_match` resolves such cross-form specs.
        || pin_specs_match(member, w_exe)
}

/// Matches an app identity spec against `slot` using only in-memory slot, pin
/// and running-window state (never touches the filesystem).
pub fn app_spec_matches_slot(
    spec: &str,
    slot: &DockSlot,
    pins: &[PinnedApp],
    running_windows: &[RunningWindow],
) -> bool {
    let member = spec.trim();
    if member.is_empty() {
        return false;
    }
    if slot.launch_path.trim().eq_ignore_ascii_case(member) {
        return true;
    }
    if let Some(slot_aumid) = slot
        .aumid
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .or_else(|| apps_folder_aumid_from_spec(&slot.launch_path))
    {
        if let Some(member_aumid) = apps_folder_aumid_from_spec(member)
            && member_aumid.eq_ignore_ascii_case(slot_aumid)
        {
            return true;
        }
        if member.to_ascii_lowercase().contains(r"\windowsapps\")
            && pins::resolve_windowsapps_aumid(member)
                .is_some_and(|resolved| resolved.eq_ignore_ascii_case(slot_aumid))
        {
            return true;
        }
    }
    if let Some(slot_exe) = slot_real_exe_path(slot, pins, running_windows)
        && slot_exe.eq_ignore_ascii_case(member)
    {
        return true;
    }
    specs_share_pin(member, slot.launch_path.trim(), pins)
}

/// Whether one pin answers to both specs. A pin model already carrying the
/// shortcut's resolved target covers cross-form matches (`.lnk` vs exe, packaged
/// targets) without touching the filesystem.
pub(crate) fn specs_share_pin(first: &str, second: &str, pins: &[PinnedApp]) -> bool {
    pins.iter().any(|pin| {
        // The target is also compared directly because `spec_matches_pin` only
        // consults it for packaged pins, while a classic shortcut pin has no AUMID.
        let target_matches = |spec: &str| {
            pin.target_exe.as_deref().is_some_and(|target| {
                let target = target.trim();
                !target.is_empty()
                    && !is_frame_host_exe(target)
                    && target.eq_ignore_ascii_case(spec)
            })
        };
        [first, second]
            .iter()
            .all(|spec| pins::spec_matches_pin(spec, pin) || target_matches(spec))
    })
}

pub fn group_member_matches_slot(
    member_path: &str,
    slot: &DockSlot,
    pins: &[PinnedApp],
    running_windows: &[RunningWindow],
) -> bool {
    let member = member_path.trim();
    if member.is_empty() {
        return false;
    }
    // Last resort after the in-memory checks miss: `pin_specs_match` resolves
    // cross-form specs (e.g. a `.lnk` shortcut vs its resolved exe) on disk.
    app_spec_matches_slot(member, slot, pins, running_windows)
        || pin_specs_match(member, &slot.launch_path)
}

/// Windows of a combined group list that belong to the primary (first)
/// member: the running entry matches the primary member spec, or the
/// window is the slot's representative (primary by construction in
/// `collapse_app_groups`). Other members' windows are never included.
pub fn primary_group_close_windows(
    windows: &[(usize, u32)],
    primary_path: Option<&str>,
    rep_hwnd: Option<isize>,
    running: &[RunningWindow],
) -> Vec<(usize, u32)> {
    let primary_path = primary_path.filter(|path| !path.trim().is_empty());
    windows
        .iter()
        .copied()
        .filter(|&(hwnd, _)| {
            primary_path.is_some_and(|path| {
                running
                    .iter()
                    .find(|window| window.hwnd == hwnd)
                    .is_some_and(|window| group_member_matches_window(path, window))
            }) || rep_hwnd.is_some_and(|rep| rep == hwnd as isize)
        })
        .collect()
}

/// Windows a middle-click Close closes for `slot`: every window for an
/// ordinary slot, but only the primary member's for a group slot (a group
/// combines different apps, so "close all" must never span members).
pub fn middle_click_close_windows(
    slot: &DockSlot,
    settings: &DockSettings,
    running: &[RunningWindow],
) -> Vec<(usize, u32)> {
    let windows: Vec<(usize, u32)> = slot.windows.iter().map(|w| (w.hwnd, w.pid)).collect();
    let Some(group_index) = slot.group_index else {
        return windows;
    };
    let primary_path = settings
        .app_groups
        .get(group_index)
        .and_then(|group| group.executable_paths.first())
        .map(String::as_str)
        .filter(|path| !path.trim().is_empty())
        .or_else(|| {
            slot.group_members
                .first()
                .map(|member| member.launch_path.as_str())
                .filter(|path| !path.trim().is_empty())
        });
    primary_group_close_windows(&windows, primary_path, slot.rep_hwnd, running)
}

pub fn group_member_title(member_path: &str, slots: &[DockSlot]) -> String {
    // A collapsed group slot borrows its first member's launch path and AUMID
    // but is labelled with the group name; app names live in `group_members`.
    let apps = || {
        slots.iter().flat_map(|slot| {
            let own = slot.group_index.is_none().then_some((
                slot.launch_path.as_str(),
                slot.aumid.as_deref(),
                slot.label.as_str(),
            ));
            let members = slot.group_members.iter().map(|member| {
                (
                    member.launch_path.as_str(),
                    member.aumid.as_deref(),
                    member.label.as_str(),
                )
            });
            own.into_iter().chain(members)
        })
    };
    if let Some((_, _, label)) =
        apps().find(|(path, _, _)| path.trim().eq_ignore_ascii_case(member_path.trim()))
        && !label.trim().is_empty()
    {
        return label.to_owned();
    }
    if let Some(aumid) = apps_folder_aumid_from_spec(member_path) {
        if let Some((_, _, label)) =
            apps().find(|(_, id, _)| id.is_some_and(|id| id.trim().eq_ignore_ascii_case(aumid)))
            && !label.trim().is_empty()
        {
            return label.to_owned();
        }
        if let Some(packaged) = pins::resolve_packaged_app(aumid) {
            return packaged.name;
        }
    }
    Path::new(member_path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(member_path)
        .to_owned()
}

pub fn group_aumid_lower(group_key: &str, list: &[&RunningWindow]) -> Option<String> {
    if let Some(id) = group_key.strip_prefix("aumid:")
        && !id.is_empty()
    {
        return Some(id.to_owned());
    }
    best_window_aumid(list).map(|id| id.to_ascii_lowercase())
}

pub fn group_matches_real_exe(list: &[&RunningWindow], exe_lower: &str) -> bool {
    !exe_lower.is_empty()
        && !is_frame_host_exe(exe_lower)
        && list.iter().any(|w| {
            let w_exe = w.exe_path.trim();
            !w_exe.is_empty()
                && !is_frame_host_exe(w_exe)
                && normalized_exe_path(w_exe) == normalized_exe_path(exe_lower)
        })
}

pub fn build_slots_for(
    pins: &[PinnedApp],
    running: &[RunningWindow],
    prev: &[DockSlot],
    settings: &DockSettings,
) -> Vec<DockSlot> {
    build_slot_list(pins, running, Some(prev), settings)
}

/// A light strip shows running applications while keeping inactive pins on the
/// main or mirrored Dock. Matching against the pins preserves app identity.
pub(super) fn build_dock_slots(
    pins: &[PinnedApp],
    running: &[RunningWindow],
    previous: Option<&[DockSlot]>,
    settings: &DockSettings,
    running_only: bool,
    widgets_only: bool,
) -> Vec<DockSlot> {
    if widgets_only {
        return Vec::new();
    }
    let mut slots = build_slot_list(pins, running, previous, settings);
    if running_only {
        slots.retain(|slot| !slot.windows.is_empty());
    }
    slots
}

/// Digest of every input [`build_slot_list`] reads for one dock.
///
/// `sync_slots` rebuilds the whole slot vector on every poll. When this digest
/// still matches the one recorded for the current `slots` and no slot animation
/// is pending, the rebuild would reproduce the existing list exactly, so it is
/// skipped and the retained allocations (and in-place badge/attention state)
/// are kept instead.
///
/// Keep this in sync with `build_slot_list` and `collapse_app_groups`: every
/// settings field they read must be folded in here, or a settings edit could
/// leave the cached list stale. `slot_build_signature_tracks_every_build_input`
/// covers the current set.
pub(super) fn slot_build_signature(
    pins: &[PinnedApp],
    running: &[RunningWindow],
    settings: &DockSettings,
    running_only: bool,
    widgets_only: bool,
    animate_closes: bool,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    pins.len().hash(&mut hash);
    for pin in pins {
        pin.name.hash(&mut hash);
        pin.launch_path.hash(&mut hash);
        pin.target_exe.hash(&mut hash);
        pin.aumid.hash(&mut hash);
        pin.icon_source.hash(&mut hash);
    }
    // Enumeration order matters: the group order follows it.
    running.len().hash(&mut hash);
    for window in running {
        window.hwnd.hash(&mut hash);
        window.pid.hash(&mut hash);
        window.title.hash(&mut hash);
        window.exe_path.hash(&mut hash);
        window.aumid.hash(&mut hash);
        window.is_foreground.hash(&mut hash);
    }
    layout::aggregate_by_executable_path(settings).hash(&mut hash);
    effective_animations_enabled(settings.animations_enabled, settings.focus_mode).hash(&mut hash);
    appear_duration(&settings.icon_animations.appear).hash(&mut hash);
    vanish_duration(&settings.icon_animations.vanish).hash(&mut hash);
    settings.app_groups.len().hash(&mut hash);
    for group in &settings.app_groups {
        group.id.hash(&mut hash);
        group.name.hash(&mut hash);
        group.executable_paths.hash(&mut hash);
    }
    running_only.hash(&mut hash);
    widgets_only.hash(&mut hash);
    animate_closes.hash(&mut hash);
    hash.finish()
}

pub(super) fn monitor_widgets_only(
    settings: &DockSettings,
    monitor: Option<&str>,
    is_secondary: bool,
) -> bool {
    is_secondary
        && monitor
            .and_then(|id| settings.monitor_dock_profile(id))
            .is_some_and(|profile| profile.mode == settings::MonitorDockMode::WidgetsOnly)
}

pub(super) fn light_strip_running_only(
    settings: &DockSettings,
    monitor: Option<&str>,
    light_strip: bool,
) -> bool {
    light_strip
        && (settings.mirror_main_dock
            || monitor
                .and_then(|id| settings.monitor_dock_profile(id))
                .is_some_and(|profile| profile.mode == settings::MonitorDockMode::LightStrip))
}

/// Preview-card order must not reshuffle when a window is activated: native
/// taskbar previews keep their positions, while EnumWindows z-order (our
/// enumeration source) promotes the foreground window to the front. Windows
/// already present in the previous slot snapshot keep that relative order;
/// genuinely new windows append at the end in enumeration order.
fn stable_preview_order<'a, 'w>(
    list: &'a [&'w RunningWindow],
    old: &DockSlot,
) -> Cow<'a, [&'w RunningWindow]> {
    if list.len() < 2 || old.windows.len() < 2 {
        return Cow::Borrowed(list);
    }
    let mut ordered: Vec<&RunningWindow> = list.to_vec();
    // Stable sort: equal keys (new windows) keep enumeration order. Window
    // groups are small, so a linear position lookup avoids a per-poll map.
    ordered.sort_by_key(|win| {
        old.windows
            .iter()
            .position(|item| item.hwnd == win.hwnd)
            .unwrap_or(usize::MAX)
    });
    Cow::Owned(ordered)
}

pub(super) fn build_slot_list(
    pins: &[PinnedApp],
    running: &[RunningWindow],
    previous: Option<&[DockSlot]>,
    settings: &DockSettings,
) -> Vec<DockSlot> {
    let prev = previous.unwrap_or_default();
    let aggregate = layout::aggregate_by_executable_path(settings);
    // Deterministic ordering preserving exact window enumeration order (never HashMap iteration).
    let mut groups: Vec<(String, Vec<&RunningWindow>)> = Vec::new();
    let mut group_index: HashMap<String, usize> = HashMap::new();
    for win in running {
        let key = running_group_key(win, aggregate);
        if let Some(&idx) = group_index.get(&key) {
            groups[idx].1.push(win);
        } else {
            let idx = groups.len();
            group_index.insert(key.clone(), idx);
            groups.push((key, vec![win]));
        }
    }

    let group_aumids: Vec<Option<String>> = groups
        .iter()
        .map(|(key, list)| group_aumid_lower(key, list))
        .collect();

    let pin_aumids: Vec<Option<String>> = pins
        .iter()
        .map(|pin| pin_effective_aumid(pin).map(|id| id.to_ascii_lowercase()))
        .collect();
    let pin_exes: Vec<Option<String>> = pins.iter().map(pin_real_exe_lower).collect();

    // Explicitly pinned AUMIDs across ALL pins so non-host exe fallback never steals
    // a running group that belongs to another pin's explicit AUMID (e.g. Chrome PWA).
    let claimed_aumids: HashSet<&str> = pin_aumids.iter().filter_map(Option::as_deref).collect();
    let mut pin_exe_counts: HashMap<&str, usize> = HashMap::new();
    for exe in pin_exes.iter().flatten() {
        *pin_exe_counts.entry(exe.as_str()).or_insert(0) += 1;
    }

    let mut pin_matches: Vec<Vec<&RunningWindow>> = vec![Vec::new(); pins.len()];
    let mut claimed_group: Vec<bool> = vec![false; groups.len()];

    // Priority 1: Exact normalized AUMID match across ALL pins first.
    for (pin_idx, pin_aumid_lower) in pin_aumids.iter().enumerate() {
        let Some(id) = pin_aumid_lower.as_deref() else {
            continue;
        };
        let exact = format!("aumid:{id}");
        let matched_idx = group_index
            .get(&exact)
            .copied()
            .filter(|&idx| !claimed_group[idx])
            .or_else(|| {
                groups.iter().enumerate().find_map(|(idx, (_, list))| {
                    (!claimed_group[idx]
                        && list.iter().any(|w| w.aumid.trim().eq_ignore_ascii_case(id)))
                    .then_some(idx)
                })
            });
        if let Some(idx) = matched_idx {
            claimed_group[idx] = true;
            pin_matches[pin_idx].extend(groups[idx].1.iter().copied());
        }
    }

    // Priority 2: Non-host real executable match for unmatched pins.
    // Process pins without an explicit AUMID first (e.g. bare Chrome pin before a PWA pin
    // sharing chrome.exe), merging all unclaimed groups for that non-host exe whose AUMID
    // is not explicitly claimed by another pin.
    let mut exe_pass_order: Vec<usize> = (0..pins.len())
        .filter(|&i| pin_matches[i].is_empty() && pin_exes[i].is_some())
        .collect();
    exe_pass_order.sort_by_key(|&i| pin_aumids[i].is_some());
    for pin_idx in exe_pass_order {
        let Some(exe) = pin_exes[pin_idx].as_deref() else {
            continue;
        };
        let own_aumid = pin_aumids[pin_idx].as_deref();
        for (idx, (_, list)) in groups.iter().enumerate() {
            if claimed_group[idx] || !group_matches_real_exe(list, exe) {
                continue;
            }
            let aumid_claimed_elsewhere = group_aumids[idx]
                .as_deref()
                .is_some_and(|gid| claimed_aumids.contains(gid) && own_aumid != Some(gid));
            if aumid_claimed_elsewhere {
                continue;
            }
            // A Chromium browser pin (Chrome, Vivaldi, Edge, Brave, Opera, ...) must not
            // absorb a distinct profile or installed PWA solely through its shared exe.
            // Legacy executable-only browser pins may still match the browser's own
            // non-PWA windows, while PWAs keep their own dock slot and icon.
            let is_browser_or_pwa = is_chromium_browser_exe(exe)
                || group_aumids[idx]
                    .as_deref()
                    .is_some_and(is_chromium_pwa_aumid);
            if is_browser_or_pwa
                && group_aumids[idx]
                    .as_deref()
                    .is_some_and(|id| !browser_pin_matches_aumid(exe, own_aumid, id))
            {
                continue;
            }
            claimed_group[idx] = true;
            pin_matches[pin_idx].extend(list.iter().copied());
        }
    }

    // Priority 2b: If a pin matched in Priority 1 and is the sole pin for its non-host exe,
    // also coalesce any remaining unclaimed no-AUMID groups for that same non-host exe
    // (e.g. Chrome windows without AUMID alongside Chrome windows with AUMID),
    // except when the pin itself is a Chromium PWA (never absorb the parent browser).
    for pin_idx in 0..pins.len() {
        if pin_matches[pin_idx].is_empty()
            || pin_aumids[pin_idx]
                .as_deref()
                .is_some_and(is_chromium_pwa_aumid)
        {
            continue;
        }
        let Some(exe) = pin_exes[pin_idx].as_deref() else {
            continue;
        };
        if pin_exe_counts.get(exe).copied().unwrap_or(0) != 1 {
            continue;
        }
        for (idx, (_, list)) in groups.iter().enumerate() {
            if claimed_group[idx]
                || group_aumids[idx].is_some()
                || !group_matches_real_exe(list, exe)
            {
                continue;
            }
            claimed_group[idx] = true;
            pin_matches[pin_idx].extend(list.iter().copied());
        }
    }

    // Priority 3: Fallback filename stem match only for classic non-AUMID pins & non-frame-host exes.
    for (pin_idx, pin) in pins.iter().enumerate() {
        if !pin_matches[pin_idx].is_empty() || pin_aumids[pin_idx].is_some() {
            continue;
        }
        // Identity comes from the launch path, never from the (localized) display name.
        let Some(stem) = Path::new(pin.launch_path.trim())
            .file_stem()
            .and_then(|s| s.to_str())
        else {
            continue;
        };
        let matched_idx = groups.iter().enumerate().find_map(|(idx, (key, _))| {
            if claimed_group[idx] {
                return None;
            }
            let path = key.strip_prefix("exe:")?;
            (!path.is_empty()
                && !is_frame_host_exe(path)
                && Path::new(path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| pins::eq_ignore_unicode_case(s, stem)))
            .then_some(idx)
        });
        if let Some(idx) = matched_idx {
            claimed_group[idx] = true;
            pin_matches[pin_idx].extend(groups[idx].1.iter().copied());
        }
    }

    let pin_keys: Vec<String> = pins.iter().map(|p| p.launch_path.to_lowercase()).collect();
    let mut next: Vec<DockSlot> = Vec::with_capacity(pins.len() + groups.len());
    let mut emitted_keys: HashSet<&str> = HashSet::new();
    let now = Instant::now();
    let animate_new = previous.is_some()
        && effective_animations_enabled(settings.animations_enabled, settings.focus_mode);

    for old in prev {
        if old.pinned {
            if let Some((pin_idx, pin)) = pins
                .iter()
                .enumerate()
                .find(|(idx, _)| pin_keys[*idx].eq_ignore_ascii_case(&old.key))
            {
                let key = &pin_keys[pin_idx];
                let list = pin_matches[pin_idx].as_slice();
                let (aumid, icon_source, icon_candidates, rep_hwnd) =
                    pinned_slot_identity(pin, list);
                // Stickiness: keep the established representative window while
                // it still exists so the slot icon never flips to a secondary
                // window's icon.
                // Stickiness must not keep a parent-browser window as the
                // representative of a PWA slot (its icon is Chrome's, not
                // the web app's): only keep the old rep when its AUMID
                // still matches the slot identity.
                let rep_hwnd = if list.iter().any(|w| {
                    Some(w.hwnd as isize) == old.rep_hwnd
                        && match (&aumid, w.aumid.trim()) {
                            (Some(id), win_id) if is_chromium_pwa_aumid(id) => {
                                win_id.eq_ignore_ascii_case(id)
                            }
                            _ => true,
                        }
                }) {
                    old.rep_hwnd
                } else {
                    rep_hwnd
                };
                let is_foreground = list.iter().any(|w| w.is_foreground);
                let no_windows = list.is_empty();
                let clear_alerts = no_windows || is_foreground;
                let alert_badge = if clear_alerts { 0 } else { old.alert_badge };
                let title_badge = if no_windows {
                    0
                } else {
                    title_badge_for_windows(list)
                };
                let badge = if no_windows {
                    0
                } else {
                    merge_slot_badge(title_badge, alert_badge)
                };
                emitted_keys.insert(key.as_str());
                let ordered = stable_preview_order(list, old);
                next.push(DockSlot {
                    key: key.clone(),
                    pinned: true,
                    label: pin.name.clone(),
                    launch_path: pin.launch_path.clone(),
                    aumid,
                    icon_source,
                    icon_candidates,
                    rep_hwnd,
                    windows: ordered
                        .iter()
                        .map(|w| PreviewItem {
                            hwnd: w.hwnd,
                            pid: w.pid,
                            title: w.title.to_string(),
                        })
                        .collect(),
                    is_foreground,
                    scale: old.scale,
                    scale_velocity: old.scale_velocity,
                    slide_x: old.slide_x,
                    slide_vel_x: old.slide_vel_x,
                    press_scale: old.press_scale,
                    press_vel: old.press_vel,
                    bounce_started: old.bounce_started,
                    bounce_kind: old.bounce_kind,
                    open_started: old.open_started,
                    close_started: None,
                    open_duration: appear_duration(&settings.icon_animations.appear),
                    close_duration: vanish_duration(&settings.icon_animations.vanish),
                    indicator_presence: old.indicator_presence,
                    indicator_presence_vel: old.indicator_presence_vel,
                    indicator_active: old.indicator_active,
                    indicator_active_vel: old.indicator_active_vel,
                    attention_started: if clear_alerts {
                        None
                    } else {
                        old.attention_started
                    },
                    attention_active: if clear_alerts {
                        false
                    } else {
                        old.attention_active
                    },
                    attention_dimmed: !clear_alerts && old.attention_dimmed,
                    alert_badge,
                    badge,
                    group_index: None,
                    group_id: String::new(),
                    secondary_icon_source: None,
                    icon_key: None,
                    group_members: Vec::new(),
                });
            }
        } else {
            // Match an existing unpinned slot by its group key first; if its identity upgraded
            // (e.g. an unattached ApplicationFrameHost window gained a real AUMID), match by
            // shared live HWND so the slot keeps its dock position and upgrades its icon in place.
            let matched_group_idx = group_index
                .get(&old.key)
                .copied()
                .filter(|&idx| {
                    !claimed_group[idx] && !emitted_keys.contains(groups[idx].0.as_str())
                })
                .or_else(|| {
                    groups.iter().enumerate().find_map(|(idx, (key, list))| {
                        (!claimed_group[idx]
                            && !emitted_keys.contains(key.as_str())
                            && list
                                .iter()
                                .any(|w| old.windows.iter().any(|prev_w| prev_w.hwnd == w.hwnd)))
                        .then_some(idx)
                    })
                });
            if let Some(group_idx) = matched_group_idx {
                let (group_key, list) = &groups[group_idx];
                emitted_keys.insert(group_key.as_str());
                let (new_aumid, new_label, new_launch, new_icon_source, new_candidates, rep_hwnd) =
                    running_slot_identity(list);
                let identity_upgraded = group_key != &old.key
                    || (old.aumid.is_none() && new_aumid.is_some())
                    || (is_frame_host_exe(&old.icon_source)
                        && !is_frame_host_exe(&new_icon_source))
                    || (old.icon_candidates != new_candidates && !new_candidates.is_empty());
                let label = if identity_upgraded
                    || old.label.is_empty()
                    || old.label.eq_ignore_ascii_case("applicationframehost")
                {
                    new_label
                } else {
                    old.label.clone()
                };
                let launch_path = if identity_upgraded
                    || old.launch_path.is_empty()
                    || is_frame_host_exe(&old.launch_path)
                    || apps_folder_aumid_from_spec(&new_launch).is_some()
                {
                    new_launch
                } else {
                    old.launch_path.clone()
                };
                let (icon_source, icon_candidates) = if !new_candidates.is_empty()
                    || is_frame_host_exe(&old.icon_source)
                    || old.icon_source.is_empty()
                {
                    (new_icon_source, new_candidates)
                } else {
                    (old.icon_source.clone(), old.icon_candidates.clone())
                };
                // Stickiness: keep the established representative window while
                // it still exists in this group, unless it is a parent-browser
                // window standing in for a PWA slot (Chrome icon bug).
                let rep_hwnd = if list.iter().any(|w| {
                    Some(w.hwnd as isize) == old.rep_hwnd
                        && match (&new_aumid, w.aumid.trim()) {
                            (Some(id), win_id) if is_chromium_pwa_aumid(id) => {
                                win_id.eq_ignore_ascii_case(id)
                            }
                            _ => true,
                        }
                }) {
                    old.rep_hwnd
                } else {
                    rep_hwnd
                };
                let is_foreground = list.iter().any(|w| w.is_foreground);
                let no_windows = list.is_empty();
                let clear_alerts = no_windows || is_foreground;
                let alert_badge = if clear_alerts { 0 } else { old.alert_badge };
                let title_badge = if no_windows {
                    0
                } else {
                    title_badge_for_windows(list)
                };
                let badge = if no_windows {
                    0
                } else {
                    merge_slot_badge(title_badge, alert_badge)
                };
                let ordered = stable_preview_order(list, old);
                next.push(DockSlot {
                    key: group_key.clone(),
                    pinned: false,
                    label,
                    launch_path,
                    aumid: new_aumid.or_else(|| old.aumid.clone()),
                    icon_source,
                    icon_candidates,
                    rep_hwnd,
                    windows: ordered
                        .iter()
                        .map(|w| PreviewItem {
                            hwnd: w.hwnd,
                            pid: w.pid,
                            title: w.title.to_string(),
                        })
                        .collect(),
                    is_foreground,
                    scale: old.scale,
                    scale_velocity: old.scale_velocity,
                    slide_x: old.slide_x,
                    slide_vel_x: old.slide_vel_x,
                    press_scale: old.press_scale,
                    press_vel: old.press_vel,
                    bounce_started: old.bounce_started,
                    bounce_kind: old.bounce_kind,
                    open_started: old.open_started,
                    close_started: None,
                    open_duration: appear_duration(&settings.icon_animations.appear),
                    close_duration: vanish_duration(&settings.icon_animations.vanish),
                    indicator_presence: old.indicator_presence,
                    indicator_presence_vel: old.indicator_presence_vel,
                    indicator_active: old.indicator_active,
                    indicator_active_vel: old.indicator_active_vel,
                    attention_started: if clear_alerts {
                        None
                    } else {
                        old.attention_started
                    },
                    attention_active: if clear_alerts {
                        false
                    } else {
                        old.attention_active
                    },
                    attention_dimmed: !clear_alerts && old.attention_dimmed,
                    alert_badge,
                    badge,
                    group_index: None,
                    group_id: String::new(),
                    secondary_icon_source: None,
                    icon_key: None,
                    group_members: Vec::new(),
                });
            }
        }
    }

    for (pin_idx, pin) in pins.iter().enumerate() {
        let key = &pin_keys[pin_idx];
        if emitted_keys.contains(key.as_str()) {
            continue;
        }
        let list = pin_matches[pin_idx].as_slice();
        let (aumid, icon_source, icon_candidates, rep_hwnd) = pinned_slot_identity(pin, list);
        let is_foreground = list.iter().any(|w| w.is_foreground);
        let running = !list.is_empty();
        let badge = if running {
            title_badge_for_windows(list)
        } else {
            0
        };
        emitted_keys.insert(key.as_str());
        next.push(DockSlot {
            key: key.clone(),
            pinned: true,
            label: pin.name.clone(),
            launch_path: pin.launch_path.clone(),
            aumid,
            icon_source,
            icon_candidates,
            rep_hwnd,
            windows: list
                .iter()
                .map(|w| PreviewItem {
                    hwnd: w.hwnd,
                    pid: w.pid,
                    title: w.title.to_string(),
                })
                .collect(),
            is_foreground,
            scale: 1.0,
            scale_velocity: 0.0,
            slide_x: 0.0,
            slide_vel_x: 0.0,
            press_scale: 1.0,
            press_vel: 0.0,
            bounce_started: None,
            bounce_kind: BounceKind::Launch,
            open_started: animate_new.then_some(now),
            close_started: None,
            open_duration: appear_duration(&settings.icon_animations.appear),
            close_duration: vanish_duration(&settings.icon_animations.vanish),
            indicator_presence: if running { 1.0 } else { 0.0 },
            indicator_presence_vel: 0.0,
            indicator_active: if running && is_foreground { 1.0 } else { 0.0 },
            indicator_active_vel: 0.0,
            attention_started: None,
            attention_active: false,
            attention_dimmed: false,
            alert_badge: 0,
            badge,
            group_index: None,
            group_id: String::new(),
            secondary_icon_source: None,
            icon_key: None,
            group_members: Vec::new(),
        });
    }

    for (idx, (key, list)) in groups.iter().enumerate() {
        if claimed_group[idx] || emitted_keys.contains(key.as_str()) {
            continue;
        }
        emitted_keys.insert(key.as_str());
        let (aumid, label, launch_path, icon_source, icon_candidates, rep_hwnd) =
            running_slot_identity(list);
        let is_foreground = list.iter().any(|w| w.is_foreground);
        let running = !list.is_empty();
        let badge = if running {
            title_badge_for_windows(list)
        } else {
            0
        };
        next.push(DockSlot {
            key: key.clone(),
            pinned: false,
            label,
            launch_path,
            aumid,
            icon_source,
            icon_candidates,
            rep_hwnd,
            windows: list
                .iter()
                .map(|w| PreviewItem {
                    hwnd: w.hwnd,
                    pid: w.pid,
                    title: w.title.to_string(),
                })
                .collect(),
            is_foreground,
            scale: 1.0,
            scale_velocity: 0.0,
            slide_x: 0.0,
            slide_vel_x: 0.0,
            press_scale: 1.0,
            press_vel: 0.0,
            bounce_started: None,
            bounce_kind: BounceKind::Launch,
            open_started: animate_new.then_some(now),
            close_started: None,
            open_duration: appear_duration(&settings.icon_animations.appear),
            close_duration: vanish_duration(&settings.icon_animations.vanish),
            indicator_presence: if animate_new {
                0.0
            } else if running {
                1.0
            } else {
                0.0
            },
            indicator_presence_vel: 0.0,
            indicator_active: if running && is_foreground && !animate_new {
                1.0
            } else {
                0.0
            },
            indicator_active_vel: 0.0,
            attention_started: None,
            attention_active: false,
            attention_dimmed: false,
            alert_badge: 0,
            badge,
            group_index: None,
            group_id: String::new(),
            secondary_icon_source: None,
            icon_key: None,
            group_members: Vec::new(),
        });
    }

    collapse_app_groups(&mut next, settings, pins, running, prev);
    // One key computation per slot per poll instead of per slot per frame.
    // Every field the key reads is fixed once the list is built.
    for slot in &mut next {
        slot.icon_key = compute_slot_icon_key(slot).map(Cow::into_owned);
    }
    next
}

/// Collapses app groups (`settings.app_groups` with >= 1 member) into
/// single slots in the app strip: an adaptive mosaic of the first four
/// members in group order (see `group_mosaic_cells`), combined running
/// windows/badges.
pub fn collapse_app_groups(
    slots: &mut Vec<DockSlot>,
    settings: &DockSettings,
    pins: &[PinnedApp],
    running: &[RunningWindow],
    prev: &[DockSlot],
) {
    for (gidx, group) in settings.app_groups.iter().enumerate() {
        if group.executable_paths.is_empty() {
            continue;
        }
        let mut member_indices: Vec<usize> = Vec::new();
        for (idx, slot) in slots.iter().enumerate() {
            if slot.group_index.is_some() {
                continue;
            }
            if group
                .executable_paths
                .iter()
                .any(|p| group_member_matches_slot(p, slot, pins, running))
            {
                member_indices.push(idx);
            }
        }

        let resolve_member = |path: &str| -> (
            String,
            Option<String>,
            String,
            Vec<String>,
            Option<isize>,
            String,
        ) {
            if let Some(&sidx) = member_indices
                .iter()
                .find(|&&i| group_member_matches_slot(path, &slots[i], pins, running))
            {
                let s = &slots[sidx];
                return (
                    s.launch_path.clone(),
                    s.aumid.clone(),
                    s.icon_source.clone(),
                    s.icon_candidates.clone(),
                    s.rep_hwnd,
                    s.label.clone(),
                );
            }
            // Lowest HWND (earliest-created window) among the member's running
            // windows, never the first one in enumeration (Z) order: an
            // activation must not flip which window represents the member, or
            // every tick would report a structural group-slot change.
            if let Some(win) = running
                .iter()
                .filter(|w| group_member_matches_window(path, w))
                .min_by_key(|w| w.hwnd)
            {
                let exe = if !win.exe_path.trim().is_empty() {
                    win.exe_path.to_string()
                } else {
                    path.to_owned()
                };
                let candidates = if is_frame_host_exe(&exe) {
                    Vec::new()
                } else {
                    vec![exe.clone()]
                };
                return (
                    exe.clone(),
                    apps_folder_aumid_from_spec(path).map(str::to_owned),
                    exe,
                    candidates,
                    Some(win.hwnd as isize),
                    group_member_title(path, slots),
                );
            }
            let candidates = if is_frame_host_exe(path) {
                Vec::new()
            } else {
                vec![path.to_owned()]
            };
            (
                path.to_owned(),
                apps_folder_aumid_from_spec(path).map(str::to_owned),
                path.to_owned(),
                candidates,
                None,
                group_member_title(path, slots),
            )
        };

        let resolved: Vec<_> = group
            .executable_paths
            .iter()
            .map(|path| resolve_member(path))
            .collect();
        let group_members: Vec<GroupMemberIcon> = resolved
            .iter()
            .zip(&group.executable_paths)
            .map(
                |((launch, aumid, source, candidates, rep_hwnd, label), path)| GroupMemberIcon {
                    launch_path: if launch.trim().is_empty() {
                        path.clone()
                    } else {
                        launch.clone()
                    },
                    aumid: aumid.clone(),
                    icon_source: source.clone(),
                    icon_candidates: candidates.clone(),
                    rep_hwnd: *rep_hwnd,
                    label: label.clone(),
                },
            )
            .collect();
        let (
            primary_launch,
            primary_aumid,
            primary_icon_source,
            primary_candidates,
            primary_hwnd,
            _,
        ) = resolved[0].clone();
        let (_, _, sec_icon_source, _, _, _sec_label) =
            resolved.get(1).cloned().unwrap_or_default();

        let mut combined_windows = Vec::new();
        let mut is_foreground = false;
        let mut badge = 0u32;
        for &idx in &member_indices {
            let s = &slots[idx];
            is_foreground |= s.is_foreground;
            badge = badge.saturating_add(s.badge);
            combined_windows.extend(s.windows.iter().cloned());
        }

        let group_key = format!("group:{}", group.id.to_lowercase());
        let old = prev
            .iter()
            .find(|s| s.key == group_key)
            .or_else(|| member_indices.first().map(|&i| &slots[i]));

        let running = !combined_windows.is_empty();
        let alert_badge = old
            .filter(|_| running && !is_foreground)
            .map_or(0, |o| o.alert_badge);
        let grouped_slot = DockSlot {
            key: group_key,
            pinned: true,
            label: if group.name.trim().is_empty() {
                loc::t(loc::Key::AppGroups).to_owned()
            } else {
                group.name.clone()
            },
            launch_path: primary_launch,
            aumid: primary_aumid,
            icon_source: primary_icon_source,
            icon_candidates: primary_candidates,
            rep_hwnd: primary_hwnd,
            windows: combined_windows,
            is_foreground,
            scale: old.map_or(1.0, |o| o.scale),
            scale_velocity: old.map_or(0.0, |o| o.scale_velocity),
            slide_x: old.map_or(0.0, |o| o.slide_x),
            bounce_started: old.and_then(|o| o.bounce_started),
            close_started: None,
            open_duration: appear_duration(&settings.icon_animations.appear),
            close_duration: vanish_duration(&settings.icon_animations.vanish),
            badge: merge_slot_badge(badge, alert_badge),
            slide_vel_x: old.map_or(0.0, |o| o.slide_vel_x),
            press_scale: old.map_or(1.0, |o| o.press_scale),
            press_vel: old.map_or(0.0, |o| o.press_vel),
            bounce_kind: old.map_or(BounceKind::Launch, |o| o.bounce_kind),
            open_started: old.and_then(|o| o.open_started),
            indicator_presence: old
                .map_or(if running { 1.0 } else { 0.0 }, |o| o.indicator_presence),
            indicator_presence_vel: old.map_or(0.0, |o| o.indicator_presence_vel),
            indicator_active: old.map_or(if is_foreground { 1.0 } else { 0.0 }, |o| {
                o.indicator_active
            }),
            indicator_active_vel: old.map_or(0.0, |o| o.indicator_active_vel),
            attention_active: running && !is_foreground && old.is_some_and(|o| o.attention_active),
            attention_dimmed: running && !is_foreground && old.is_some_and(|o| o.attention_dimmed),
            attention_started: old
                .filter(|_| running && !is_foreground)
                .and_then(|o| o.attention_started),
            alert_badge,
            group_index: Some(gidx),
            group_id: group.id.clone(),
            secondary_icon_source: (!sec_icon_source.trim().is_empty()).then_some(sec_icon_source),
            icon_key: None,
            group_members,
        };

        if let Some(&first_idx) = member_indices.first() {
            slots[first_idx] = grouped_slot;
            for &rem_idx in member_indices.iter().skip(1).rev() {
                slots.remove(rem_idx);
            }
        } else {
            slots.push(grouped_slot);
        }
    }
}

/// Normalized time `0..=1` of a close animation.
fn close_time(started: Instant, duration: Duration, now: Instant) -> f32 {
    (now.saturating_duration_since(started).as_secs_f32() / duration.as_secs_f32().max(0.001))
        .min(1.0)
}

/// Shrink and fade of a closing icon: the shared `Gentle` spring played over
/// the configured close duration, exactly `1.0` at its end.
pub fn close_progress(started: Option<Instant>, duration: Duration, now: Instant) -> f32 {
    started.map_or(0.0, |started| {
        close_shrink_progress(close_time(started, duration, now))
    })
}

/// Collapse of a closing icon's cell: the shared `Fluid` spring, starting on
/// the same frame as [`close_progress`] so the neighbours flow into the gap.
pub fn close_layout_progress(started: Option<Instant>, duration: Duration, now: Instant) -> f32 {
    started.map_or(0.0, |started| {
        close_reflow_progress(close_time(started, duration, now))
    })
}

pub fn last_window_closed(slot: &DockSlot, is_visible: impl Fn(usize) -> bool) -> bool {
    !slot.windows.is_empty() && slot.windows.iter().all(|window| !is_visible(window.hwnd))
}

pub fn tracked_window_is_visible(hwnd: usize) -> bool {
    // SAFETY: Windows checks the handle. Minimizing leaves WS_VISIBLE set.
    unsafe { IsWindowVisible(hwnd as HWND) != 0 }
}

/// PID half of the liveness check: false once the HWND is destroyed or recycled.
pub fn tracked_window_is_alive(hwnd: usize, pid: u32) -> bool {
    let mut owner = 0;
    // SAFETY: a stale handle only makes the query fail and leaves `owner` zero.
    unsafe { GetWindowThreadProcessId(hwnd as HWND, &raw mut owner) };
    owner == pid
}

/// Prune policy of a tracked window: destroyed or recycled handles leave at once,
/// a hidden but living one only after it stayed hidden for the whole grace
/// window, so visibility flicker cannot oscillate the dock.
pub fn hidden_window_should_leave(
    alive: bool,
    visible: bool,
    hidden_since: Option<Instant>,
    now: Instant,
) -> bool {
    if !alive {
        return true;
    }
    !visible
        && hidden_since
            .is_some_and(|since| now.saturating_duration_since(since) >= WINDOW_HIDDEN_GRACE)
}

/// Applies [`hidden_window_should_leave`] to the tracked windows, keeping
/// `hidden_since` current. Returns whether any window left.
pub fn prune_hidden_windows(
    windows: &mut Vec<RunningWindow>,
    hidden_since: &mut HashMap<usize, Instant>,
    now: Instant,
    is_alive: impl Fn(&RunningWindow) -> bool,
    is_visible: impl Fn(usize) -> bool,
) -> bool {
    let before = windows.len();
    windows.retain(|window| {
        let alive = is_alive(window);
        let visible = is_visible(window.hwnd);
        let leave = hidden_window_should_leave(
            alive,
            visible,
            hidden_since.get(&window.hwnd).copied(),
            now,
        );
        if alive && !visible && !leave {
            hidden_since.entry(window.hwnd).or_insert(now);
        } else {
            hidden_since.remove(&window.hwnd);
        }
        !leave
    });
    windows.len() != before
}

/// Enumeration omits hidden windows, so a snapshot taken during a flicker must
/// not drop one that is still inside its grace window.
pub fn keep_graced_windows(
    previous: &[RunningWindow],
    mut stable: Vec<RunningWindow>,
    hidden_since: &HashMap<usize, Instant>,
    now: Instant,
    is_alive: impl Fn(&RunningWindow) -> bool,
    is_visible: impl Fn(usize) -> bool,
) -> Vec<RunningWindow> {
    for (index, old) in previous.iter().enumerate() {
        if stable
            .iter()
            .any(|window| window.hwnd == old.hwnd && window.pid == old.pid)
            || !is_alive(old)
        {
            continue;
        }
        let graced = match hidden_since.get(&old.hwnd) {
            Some(since) => now.saturating_duration_since(*since) < WINDOW_HIDDEN_GRACE,
            None => !is_visible(old.hwnd),
        };
        if graced {
            stable.insert(index.min(stable.len()), old.clone());
        }
    }
    stable
}

/// Remembers the group keys of windows that were pruned while still alive.
pub fn record_recently_closed(
    recent: &mut Vec<(String, Instant)>,
    pruned_keys: impl IntoIterator<Item = String>,
    now: Instant,
) {
    recent.retain(|(_, expires)| *expires > now);
    for key in pruned_keys {
        recent.retain(|(cached, _)| *cached != key);
        recent.push((key, now + RECENTLY_CLOSED_TTL));
    }
    let excess = recent.len().saturating_sub(RECENTLY_CLOSED_CAPACITY);
    recent.drain(..excess);
}

/// A window that returns shortly after its prune takes its place back instead of
/// replaying the launch motion.
pub fn restore_recently_closed(
    previous: &[DockSlot],
    next: &mut [DockSlot],
    recent: &[(String, Instant)],
    now: Instant,
) {
    for slot in next {
        if slot.open_started.is_none()
            || previous.iter().any(|old| old.key == slot.key)
            || !recent
                .iter()
                .any(|(key, expires)| *key == slot.key && *expires > now)
        {
            continue;
        }
        slot.open_started = None;
        slot.indicator_presence = 1.0;
        slot.indicator_active = if slot.is_foreground { 1.0 } else { 0.0 };
    }
}

/// Where an exiting slot goes: before the first slot that followed it and still
/// exists, so it keeps the cell it occupied when the strip shrinks.
pub fn exiting_insert_index(previous: &[DockSlot], next: &[DockSlot], old_index: usize) -> usize {
    previous
        .iter()
        .skip(old_index + 1)
        .find_map(|follower| next.iter().position(|slot| slot.key == follower.key))
        .unwrap_or(next.len())
}

pub fn keep_closing_slots(
    previous: &[DockSlot],
    next: &mut Vec<DockSlot>,
    now: Instant,
    is_visible: impl Fn(usize) -> bool,
) {
    for (index, old) in previous.iter().enumerate() {
        let started = match old.close_started {
            Some(started) if now.saturating_duration_since(started) < old.close_duration => started,
            Some(_) => continue,
            None if last_window_closed(old, &is_visible) => now,
            None => continue,
        };
        if let Some(slot) = next.iter_mut().find(|slot| slot.key == old.key) {
            if slot.windows.is_empty() {
                slot.close_started = Some(started);
                slot.bounce_started = None;
                slot.open_started = None;
                slot.attention_started = None;
                slot.attention_active = false;
                slot.attention_dimmed = false;
            }
        } else if !old.pinned {
            let mut exiting = old.clone();
            exiting.windows.clear();
            exiting.is_foreground = false;
            exiting.bounce_started = None;
            exiting.open_started = None;
            exiting.attention_started = None;
            exiting.attention_active = false;
            exiting.attention_dimmed = false;
            exiting.alert_badge = 0;
            exiting.badge = 0;
            exiting.close_started = Some(started);
            next.insert(exiting_insert_index(previous, next, index), exiting);
        }
    }
}

/// Visible pill thickness. `DockMetrics.For(...).Shelf` = 48/58/66 DIP.
pub fn pill_height_dips(settings: &DockSettings) -> f32 {
    layout::size_profile(settings).shelf
}

#[cfg(test)]
pub fn content_min_pill_width(settings: &DockSettings, slot_count: usize, mon_w_dips: f32) -> f32 {
    content_min_with_widgets(
        settings,
        slot_count,
        mon_w_dips,
        &widgets::active_widgets(settings),
    )
}

#[cfg(test)]
pub(crate) fn content_min_with_widgets(
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
    active: &[widgets::WidgetDescriptorHandle],
) -> f32 {
    content_min_with_widgets_with_profile(
        settings,
        slot_count,
        mon_w_dips,
        active,
        layout::size_profile(settings),
    )
}

pub(crate) fn content_min_with_widgets_with_profile(
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
    active: &[widgets::WidgetDescriptorHandle],
    profile: layout::SizeProfile,
) -> f32 {
    let icons_w = app_strip_width_with(settings, slot_count, profile);
    pill_width_for_content(layout::content_strip_width_with_edge_pad(
        shell_section_width_with(settings, profile),
        icons_w,
        widgets_section_width_with(settings, slot_count, mon_w_dips, active, profile),
        0.0,
        layout::content_edge_pad(settings),
    ))
}

#[cfg(test)]
pub fn resting_pill_width(settings: &DockSettings, slot_count: usize, mon_w_dips: f32) -> f32 {
    resting_width_with_widgets(
        settings,
        slot_count,
        mon_w_dips,
        &widgets::active_widgets(settings),
        layout::size_profile(settings),
    )
}

fn resting_width_with_widgets(
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
    active: &[widgets::WidgetDescriptorHandle],
    profile: layout::SizeProfile,
) -> f32 {
    let max_w = (mon_w_dips - 16.0).max(200.0);
    if full_width_active(settings) {
        return max_w;
    }
    let natural_w =
        content_min_with_widgets_with_profile(settings, slot_count, mon_w_dips, active, profile);
    let floor_w = scroll_min_pill_width_with(profile).min(natural_w);
    let target = settings
        .dock_custom_width_dips
        .map_or(natural_w, |custom| custom.max(floor_w));
    target.min(max_w)
}

pub fn compute_window_dips_with(
    settings: &DockSettings,
    slot_count: usize,
    mon_w_dips: f32,
    effective: &EffectiveMetrics,
) -> (f32, f32) {
    compute_window_dips_with_animations(
        settings,
        &settings.icon_animations.sanitized(),
        slot_count,
        mon_w_dips,
        effective,
    )
}

pub(crate) fn compute_window_dips_with_animations(
    settings: &DockSettings,
    animations: &opentaskbar_core::settings::IconAnimationSettings,
    slot_count: usize,
    mon_w_dips: f32,
    effective: &EffectiveMetrics,
) -> (f32, f32) {
    let profile = effective.size_profile(settings);
    let base = profile.cell;
    // Startup probes may use default metrics before the monitor is resolved.
    let fallback;
    let active = if let Some(active) = effective.active_widgets.as_deref() {
        active
    } else {
        fallback = widgets::active_widgets(settings);
        &fallback
    };
    let mut resting_w =
        resting_width_with_widgets(settings, slot_count, mon_w_dips, active, profile);
    // `effective_width` overrides Auto/Pixels/Percent width modes.
    if let Some(width) = effective.width_dips {
        resting_w = width.min((mon_w_dips - 16.0).max(200.0));
    } else if !full_width_active(settings)
        && settings.dock_custom_width_dips.is_none()
        && let Some(live) = effective.live_rest_content_dips
    {
        // Live widget widths can exceed the static descriptors: never size the
        // window below the real resting content.
        resting_w = resting_w.max(live).min((mon_w_dips - 16.0).max(200.0));
    }
    if !full_width_active(settings) {
        // Edit mode appends Done to the pill in every width mode.
        resting_w = (resting_w + effective.edit_reserve_dips).min((mon_w_dips - 16.0).max(200.0));
    }
    let peak = profile_peak_with_animations(settings, animations);
    let expands = magnification_expands_dock(settings);
    // Fixed-width magnification happens in place (zero slot extras), so it
    // needs no horizontal room. Only an expanding dock reserves a full arch so
    // a hover can never pop scroll chevrons or clip the Tray/Recycle Bin.
    let mag_extra =
        if fisheye_enabled(settings) && !full_width_active(settings) && expands && slot_count > 0 {
            layout::fisheye_expansion_reserve_dips(
                base + layout::slot_gap_with(settings, profile),
                peak,
            ) + 8.0
        } else {
            0.0
        };
    let mag_headroom = if expands {
        // `MagnificationExpandsDock` grows the surface itself: no headroom strip,
        // beyond what a large custom magnification outgrows.
        (profile.icon * peak - TOOLTIP_HEADROOM).max(0.0)
    } else if settings.magnification_enabled {
        (profile.icon * peak + 14.0).max(MAG_HEADROOM)
    } else {
        MAG_HEADROOM
    };
    let width_dips = (resting_w + mag_extra + 24.0)
        .clamp(160.0_f32.min(mon_w_dips), mon_w_dips)
        .ceil();
    let pill_h = effective
        .height_dips
        .unwrap_or_else(|| pill_height_dips(settings));
    let bottom_inset = effective.bottom_inset_dips();
    let height_dips = (pill_h + TOOLTIP_HEADROOM + mag_headroom + bottom_inset).ceil();
    (width_dips, height_dips)
}

pub(crate) fn profile_peak_with_animations(
    settings: &DockSettings,
    animations: &opentaskbar_core::settings::IconAnimationSettings,
) -> f32 {
    match animations.magnify_size {
        // Saturating: a hand-edited i32::MIN must not overflow the subtraction
        // (a debug panic) before the clamp bounds the result (#653 MAG-003).
        Some(percent) => {
            (percent.saturating_sub(100) as f32 / 100.0).clamp(0.0, MAX_FISHEYE_SCALE - 1.0)
        }
        // The Low / Normal / Strong presets keep their original 1.5x ceiling.
        None => settings
            .fisheye_intensity
            .peak()
            .clamp(0.0, layout::HOVER_SCALE - 1.0),
    }
}

pub(crate) fn profile_max_scale_with_animations(
    settings: &DockSettings,
    animations: &opentaskbar_core::settings::IconAnimationSettings,
) -> f32 {
    (1.0 + profile_peak_with_animations(settings, animations)).clamp(1.0, MAX_FISHEYE_SCALE)
}

/// Same as `compute_window_rect` with the runtime-resolved width/height/gaps.
pub fn compute_window_rect_with(
    settings: &DockSettings,
    slot_count: usize,
    monitor: &MonitorInfo,
    effective: &EffectiveMetrics,
) -> (i32, i32, i32, i32) {
    let area = effective.dock_area(settings, monitor);
    let monitor = area.as_ref();
    let dpi = monitor.dpi_scale;
    let mon_w_dips = monitor.width() as f32 / dpi;
    let (width_dips, height_dips) =
        compute_window_dips_with(settings, slot_count, mon_w_dips, effective);
    let monitor_top = monitor.top;
    let monitor_bottom = monitor.bottom;
    let monitor_left = monitor.left;
    let monitor_width = monitor.width();
    // `DockMetrics.SideInset` for side docks; bottom gap is baked into the window's
    // internal `bottom_inset_dips()` so the HWND stays flush with the dock area (never
    // doubling `VERTICAL_EDGE_GAP` and never clipping the bottom Clear Crystal shadow).
    let margin_px = (SIDE_DOCK_MARGIN_DIPS * dpi).round() as i32;
    let edge = effective_edge(settings);
    if layout::is_vertical(edge) {
        // Side docks: the strip length runs along Y, thickness along X. Height is content
        // driven (`ResizeSideDockToContent`); width keeps the magnification headroom.
        let side_profile = effective.size_profile(settings);
        let natural_side_h = effective.live_rest_content_dips.unwrap_or_else(|| {
            layout::side_dock_height_dips(
                slot_count + 3,
                side_profile.cell + layout::slot_gap_with(settings, side_profile),
                22.0,
                settings.show_desktop_button,
                monitor.height() as f32 / dpi - 24.0,
            )
        });
        let available_side_h = (monitor.height() as f32 / dpi - 24.0).max(1.0);
        let side_h = (settings.dock_custom_width_dips.unwrap_or(natural_side_h)
            + effective.edit_reserve_dips)
            .clamp(
                (layout::MIN_CELL_SIZE_DIPS * 2.0).min(available_side_h),
                available_side_h,
            );
        let cross = if magnification_expands_dock(settings) {
            side_profile.shelf
        } else {
            side_profile.shelf + layout::HEADROOM_DIPS
        };
        let (x, _, w, h) = layout::window_rect_for_edge(
            edge,
            monitor,
            settings.position,
            side_h,
            cross,
            margin_px,
            full_width_active(settings),
        );
        let outer_margin = if full_width_active(settings) {
            margin_px
        } else {
            0
        };
        // Side bars use top/bottom gaps as outer insets; center their content
        // in the remaining span and shrink full-height bars to stay in bounds.
        let top = monitor_top + outer_margin;
        let bottom = (monitor_bottom - outer_margin).max(top + 1);
        let top_gap = ((effective.top_gap_dips.unwrap_or(0).max(0) as f32) * dpi)
            .round()
            .clamp(0.0, (bottom - top - 1).max(0) as f32) as i32;
        let bottom_gap = ((effective.bottom_gap_dips.unwrap_or(0).max(0) as f32) * dpi)
            .round()
            .clamp(0.0, (bottom - top - top_gap - 1).max(0) as f32) as i32;
        let available_top = top + top_gap;
        let available_height = (bottom - bottom_gap - available_top).max(1);
        let height = h.max(1).min(available_height);
        let y = available_top + (available_height - height) / 2;
        return (x, y, w, height);
    }
    let horizontal_ratio = settings.display_dock_horizontal_ratio(monitor.settings_id());
    let rect = layout::window_rect_for_edge_with_ratio(
        edge,
        monitor,
        settings.position,
        horizontal_ratio,
        width_dips,
        height_dips,
        margin_px,
        false,
    );
    if full_width_active(settings) {
        (monitor_left, rect.1, monitor_width, rect.3)
    } else {
        rect
    }
}

/// Posted to the dock when assistive technology invokes an element; `wparam`
/// is the element's stable token.
pub(crate) const WM_APP_DOCK_ACCESSIBLE_INVOKE: u32 = WM_APP + 0x0C;

/// Client-pixel rectangle `(left, top, width, height)`.
type ClientRect = (i32, i32, i32, i32);

/// What an accessible dock element activates. The pool key stored next to it
/// is re-verified against live dock state when an invocation is handled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DockAccessibleKind {
    Slot,
    Shell(ShellButton),
    Stack,
    Widget,
    TrayPin,
    TrayButton,
    RecycleBin,
}

#[derive(Debug)]
struct AccessibleItem {
    token: usize,
    key: String,
    kind: DockAccessibleKind,
    name: String,
    rect: ClientRect,
    hwnd: usize,
    wanted: bool,
    visible: bool,
}

impl AccessibleItem {
    fn create(
        owner: HWND,
        token: usize,
        key: &str,
        kind: DockAccessibleKind,
        name: &str,
        rect: ClientRect,
    ) -> Option<Self> {
        let class = wide("BUTTON");
        let text = wide(name);
        // Child creation notifies the dock synchronously; the guard keeps the
        // dock's window procedure from re-entering while its state is borrowed.
        let guard = DockWndProcGuard::try_enter(owner as usize);
        // SAFETY: standard child-window creation under this thread's dock
        // window; both strings are NUL-terminated and outlive the call.
        let child = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                WS_CHILD,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                owner,
                token as _,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        drop(guard);
        if child.is_null() {
            return None;
        }
        // SAFETY: `child` is a live child of this thread's dock window.
        if unsafe { SetWindowSubclass(child, Some(element_proc), 1, token) } == 0 {
            destroy_child(owner, child);
            return None;
        }
        Some(Self {
            token,
            key: key.to_owned(),
            kind,
            name: name.to_owned(),
            rect,
            hwnd: child as usize,
            wanted: true,
            visible: false,
        })
    }

    fn update(&mut self, kind: DockAccessibleKind, name: &str, rect: ClientRect) {
        self.kind = kind;
        if self.name != name {
            self.name.clear();
            self.name.push_str(name);
            let text = wide(name);
            // SAFETY: `self.hwnd` is a live child of this thread's dock window
            // and `text` is NUL-terminated for the duration of the call.
            unsafe {
                SetWindowTextW(self.hwnd as HWND, text.as_ptr());
            }
        }
        if self.rect != rect {
            self.rect = rect;
            // SAFETY: `self.hwnd` is a live child of this thread's dock window.
            unsafe {
                SetWindowPos(
                    self.hwnd as HWND,
                    std::ptr::null_mut(),
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn apply_visible(&mut self, shown: bool) {
        let visible = shown && self.wanted;
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        // SAFETY: `self.hwnd` is a live child of this thread's dock window;
        // `SW_SHOWNA` never activates the no-activate dock.
        unsafe {
            ShowWindow(self.hwnd as HWND, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }
}

fn destroy_child(owner: HWND, child: HWND) {
    // Child destruction notifies the dock synchronously; see `AccessibleItem::create`.
    let guard = DockWndProcGuard::try_enter(owner as usize);
    // SAFETY: `child` belongs to this thread and is no longer referenced.
    unsafe {
        DestroyWindow(child);
    }
    drop(guard);
}

/// Stable cache key of a localized dock control name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum LocaleNameKey {
    Widget(String),
    TrayButton,
    RecycleBin,
}

/// Bounded pool of child BUTTON windows mirroring the dock's visible content
/// surfaces: app slots, folder stacks, widget chips, shell buttons, the
/// background-apps group (pinned icons and overflow button) and the Recycle
/// Bin. Elements are reused by stable identity key, never by position, and
/// only touched when a value changed. Items that leave the visible set are
/// destroyed, so the pool never exceeds the number of elements the dock can
/// show at once.
#[derive(Debug, Default)]
pub(crate) struct DockAccessibleElements {
    pool: ElementPool,
    /// Localized names of the fixed controls and built-in widget chips, each
    /// with the language it was resolved for. Keys come from the dock's visual
    /// set, so the map stays bounded; a language switch replaces entries, and
    /// an unchanged element costs one hash lookup per painted frame but no
    /// registry call and no allocation.
    locale_names: HashMap<LocaleNameKey, (&'static str, String)>,
    /// Widget ids the locale cache was last synced with. A rebuilt widget
    /// strip drops cached widget names so removed chips cannot keep entries.
    widget_ids: Vec<String>,
}

/// The pooled child windows plus the identity index that finds them. The index
/// is the pool's only derived state: it gains one entry when an element is
/// created and is rebuilt when elements are destroyed, so every entry always
/// names a live item.
#[derive(Debug, Default)]
struct ElementPool {
    items: Vec<AccessibleItem>,
    /// `items` position per `(kind, key)` identity. A steady frame is one hash
    /// lookup per element instead of a scan across the whole pool.
    by_kind: HashMap<DockAccessibleKind, HashMap<String, usize>>,
    last_token: usize,
}

impl ElementPool {
    fn begin(&mut self) {
        for item in &mut self.items {
            item.wanted = false;
        }
    }

    fn want(
        &mut self,
        owner: HWND,
        key: &str,
        kind: DockAccessibleKind,
        name: &str,
        rect: ClientRect,
    ) {
        let indexed = self
            .by_kind
            .get(&kind)
            .and_then(|keys| keys.get(key))
            .copied()
            .filter(|&index| {
                self.items
                    .get(index)
                    .is_some_and(|item| item.kind == kind && item.key == key)
            });
        let index = if let Some(index) = indexed {
            index
        } else {
            // A miss is either a new element or (defensively) a stale
            // index; the scan settles both and repairs the index.
            let Some(index) = self
                .items
                .iter()
                .position(|item| item.kind == kind && item.key == key)
            else {
                self.last_token += 1;
                if let Some(item) =
                    AccessibleItem::create(owner, self.last_token, key, kind, name, rect)
                {
                    self.by_kind
                        .entry(kind)
                        .or_default()
                        .insert(key.to_owned(), self.items.len());
                    self.items.push(item);
                }
                return;
            };
            self.by_kind
                .entry(kind)
                .or_default()
                .insert(key.to_owned(), index);
            index
        };
        let item = &mut self.items[index];
        item.wanted = true;
        item.update(kind, name, rect);
    }

    fn finish(&mut self, owner: HWND, shown: bool) {
        let before = self.items.len();
        self.items.retain_mut(|item| {
            if !item.wanted {
                destroy_child(owner, item.hwnd as HWND);
                return false;
            }
            item.apply_visible(shown);
            true
        });
        if self.items.len() != before {
            self.reindex();
        }
    }

    /// Rebuilds the identity index after removals shifted item positions.
    fn reindex(&mut self) {
        self.by_kind.clear();
        for (index, item) in self.items.iter().enumerate() {
            self.by_kind
                .entry(item.kind)
                .or_default()
                .entry(item.key.clone())
                .or_insert(index);
        }
    }

    /// Destroys every child window (pool teardown).
    fn clear(&mut self, owner: HWND) {
        for item in self.items.drain(..) {
            destroy_child(owner, item.hwnd as HWND);
        }
        self.by_kind.clear();
    }
}

impl DockAccessibleElements {
    fn begin(&mut self) {
        self.pool.begin();
    }

    fn want(
        &mut self,
        owner: HWND,
        key: &str,
        kind: DockAccessibleKind,
        name: &str,
        rect: ClientRect,
    ) {
        self.pool.want(owner, key, kind, name, rect);
    }

    /// Localized element name resolved through the per-language cache. Custom
    /// widget names are not cached: a manifest can rename one in place and
    /// there is no registry revision to key the cache on, so only names that
    /// are fixed per language are reused.
    fn want_localized(
        &mut self,
        owner: HWND,
        key: &str,
        kind: DockAccessibleKind,
        name_key: LocaleNameKey,
        language: &'static str,
        rect: ClientRect,
    ) {
        if let LocaleNameKey::Widget(id) = &name_key
            && crate::widgets::custom_widgets::is_custom(id)
        {
            let name = crate::widgets::widget_name(id);
            self.pool.want(owner, key, kind, &name, rect);
            return;
        }
        let entry = self
            .locale_names
            .entry(name_key.clone())
            .or_insert_with(|| (language, String::new()));
        if entry.0 != language || entry.1.is_empty() {
            entry.0 = language;
            entry.1 = match name_key {
                LocaleNameKey::Widget(id) => crate::widgets::widget_name(id.as_str()),
                LocaleNameKey::TrayButton => loc::t(loc::Key::TrayApps).to_owned(),
                LocaleNameKey::RecycleBin => loc::t(loc::Key::RecycleBin).to_owned(),
            };
        }
        self.pool.want(owner, key, kind, &entry.1, rect);
    }

    /// Drops cached widget names when the widget strip was rebuilt.
    fn sync_widget_ids<'a>(&mut self, current: impl Iterator<Item = &'a str> + Clone) {
        if self
            .widget_ids
            .iter()
            .map(String::as_str)
            .eq(current.clone())
        {
            return;
        }
        self.widget_ids.clear();
        self.widget_ids.extend(current.map(str::to_owned));
        self.locale_names
            .retain(|key, _| !matches!(key, LocaleNameKey::Widget(_)));
    }

    fn finish(&mut self, owner: HWND, shown: bool) {
        self.pool.finish(owner, shown);
    }

    /// Whether `hwnd` is one of the pooled child windows.
    pub(crate) fn owns_window(&self, hwnd: usize) -> bool {
        self.pool.items.iter().any(|item| item.hwnd == hwnd)
    }

    /// Kind and stable key of a pending invocation, only while its element is
    /// on screen. Tokens are never reused, so a queued click cannot cross to a
    /// recycled element.
    pub(crate) fn target(&self, token: usize) -> Option<(DockAccessibleKind, String)> {
        self.pool
            .items
            .iter()
            .find(|item| item.token == token && item.visible)
            .map(|item| (item.kind, item.key.clone()))
    }

    /// Element a keyboard focus token names. Tray tokens distinguish the
    /// overflow button and each pinned icon from the content strip's single
    /// background-apps group token, while the pool stores one element per
    /// painted surface.
    fn item_for_focus_token(&self, key: &str) -> Option<&AccessibleItem> {
        if let Some(item) = self
            .pool
            .items
            .iter()
            .find(|item| item.key == key && item.visible)
        {
            return Some(item);
        }
        if key == layout::TRAY_GROUP_TOKEN {
            return self
                .pool
                .items
                .iter()
                .find(|item| item.kind == DockAccessibleKind::TrayButton && item.visible);
        }
        let pin = key.strip_prefix("tray-pin:")?;
        self.pool.items.iter().find(|item| {
            item.kind == DockAccessibleKind::TrayPin && item.key == pin && item.visible
        })
    }

    /// Raises `EVENT_OBJECT_FOCUS` for the element keyed by `key` when it is on
    /// screen. The dock keeps the real keyboard focus.
    pub(crate) fn announce_focus(&self, owner: HWND, key: &str) {
        if owner.is_null() {
            return;
        }
        let Some(item) = self.item_for_focus_token(key) else {
            return;
        };
        // SAFETY: looks up a child of this thread's dock window by control id
        // and raises a notification for it; neither call retains pointers.
        unsafe {
            let child = GetDlgItem(owner, item.token as i32);
            if !child.is_null() {
                NotifyWinEvent(EVENT_OBJECT_FOCUS, child, OBJID_CLIENT, 0);
            }
        }
    }

    /// Destroys every child window (dock teardown).
    pub(crate) fn clear(&mut self, owner: HWND) {
        self.pool.clear(owner);
    }
}

fn shell_accessible_key(kind: ShellButton) -> &'static str {
    match kind {
        ShellButton::Start => "shell:start",
        ShellButton::Search => "shell:search",
        ShellButton::TaskView => "shell:task-view",
        ShellButton::NotificationCenter => "shell:notification-center",
    }
}

/// Dock-local DIPs to client pixels, rounded exactly like the painted geometry.
fn client_px_rect(rect: DipRect, dpi: f32) -> ClientRect {
    let left = (rect.0 * dpi).round() as i32;
    let top = (rect.1 * dpi).round() as i32;
    let right = (rect.2 * dpi).round() as i32;
    let bottom = (rect.3 * dpi).round() as i32;
    (left, top, (right - left).max(1), (bottom - top).max(1))
}

impl DockState {
    /// The dock's visible geometry is settled: no auto-hide slide, drag,
    /// reflow or edit-mode transform moves the painted cells away from the
    /// accessible bounds. Shared by the pool sync and invocation handling.
    pub(crate) fn accessible_shown(&self) -> bool {
        !self.target_hidden
            && self.hide_motion.value <= 0.001
            && !self.hide_native
            && !self.any_drag_active()
            && self.landing.is_none()
            && self.scroll_pan.is_none()
            && !self.reflow_in_motion()
            && !self.edit.active()
    }

    /// Mirrors the visible app slots, folder stacks, widget chips, the
    /// background-apps group and the Recycle Bin into child BUTTON windows.
    /// Called once per painted frame after the final placed cells, so
    /// accessible bounds come from the same cells that painting uses and hit
    /// testing resolves its own spans from.
    pub(crate) fn sync_accessible(&self, frame: &FrameGeometry, cells: &[layout::PlacedCell]) {
        let hwnd = self.hwnd as HWND;
        if hwnd.is_null() {
            return;
        }
        let shown = self.accessible_shown();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let sm = frame.scroll;
        let pill = frame.rect();
        let (cross_start, cross_end) = axis.cross_span(pill);
        let base = self.size_profile().cell;
        let dpi = self.dpi;
        let language = loc::language();
        // Shell centers run layout methods on the whole dock, so resolve them
        // before the pool borrow.
        let mut shells = [None; ShellButton::ALL.len()];
        for kind in ShellButton::ALL {
            if is_shell_button_visible(&self.settings, kind) {
                shells[kind.index()] = Some(self.shell_center_in_cells(kind, &sm, cells));
            }
        }
        // The background-apps group is one laid-out cell holding the pinned
        // icons and the overflow button; each is a separate accessible target.
        let tray = self
            .settings
            .show_tray_button
            .then(|| self.tray_button_rect_in(cells, pill))
            .flatten();
        let pill_span = axis.main_span(pill);
        let mut pool = self.accessible.borrow_mut();
        pool.sync_widget_ids(self.widget_visuals.iter().map(|widget| widget.id.as_str()));
        pool.begin();
        for cell in cells {
            let (start, end) = axis.main_span(cell.rect);
            match cell.item {
                layout::ContentItem::App(index) => {
                    let Some(slot) = self.slots.get(index) else {
                        continue;
                    };
                    if slot.is_exiting() {
                        continue;
                    }
                    let start = (start + slot.slide_x).max(sm.vp_left);
                    let end = (end + slot.slide_x).min(sm.vp_right);
                    if end - start <= 0.5 {
                        continue;
                    }
                    // The level replaces the name while its tooltip shows, so a screen reader
                    // announces the change on the focused icon.
                    let name = if let Some(level) = self.app_volume.tip_for(&slot.key) {
                        Cow::Borrowed(level)
                    } else if slot.label.trim().is_empty() {
                        Cow::Owned(exe_display_name(&slot.launch_path, &slot.key))
                    } else {
                        Cow::Borrowed(slot.label.as_str())
                    };
                    // Same artwork band the pointer must hit.
                    let (band_start, band_end) = self.app_icon_hit_band(slot, pill);
                    let rect =
                        axis.phys_rect(pill_span, axis.rect(start, band_start, end, band_end));
                    pool.want(
                        hwnd,
                        &slot.key,
                        DockAccessibleKind::Slot,
                        &name,
                        client_px_rect(rect, dpi),
                    );
                }
                layout::ContentItem::Stack(index) => {
                    let Some(stack) = self.stack_visuals.get(index) else {
                        continue;
                    };
                    let start = (start + stack.slide_x).max(sm.vp_left);
                    let end = (end + stack.slide_x).min(sm.vp_right);
                    if end - start <= 0.5 {
                        continue;
                    }
                    let name = if stack.label.trim().is_empty() {
                        Path::new(&stack.path)
                            .file_name()
                            .and_then(|name| name.to_str())
                            .filter(|name| !name.is_empty())
                            .unwrap_or(&stack.path)
                    } else {
                        stack.label.as_str()
                    };
                    let (stack_cross_start, stack_cross_end) = axis.cross_span(cell.rect);
                    let rect = axis.phys_rect(
                        pill_span,
                        axis.rect(start, stack_cross_start, end, stack_cross_end),
                    );
                    pool.want(
                        hwnd,
                        &stack.order_token,
                        DockAccessibleKind::Stack,
                        name,
                        client_px_rect(rect, dpi),
                    );
                }
                layout::ContentItem::Widget(index) => {
                    let Some(widget) = self.widget_visuals.get(index) else {
                        continue;
                    };
                    let start = (start + widget.slide_x).max(sm.vp_left);
                    let end = (end + widget.slide_x).min(sm.vp_right);
                    if end - start <= 0.5 {
                        continue;
                    }
                    let (widget_cross_start, widget_cross_end) = axis.cross_span(cell.rect);
                    let rect = axis.phys_rect(
                        pill_span,
                        axis.rect(start, widget_cross_start, end, widget_cross_end),
                    );
                    let rect = client_px_rect(rect, dpi);
                    // While the keyboard is on a button of the chip, the chip is named
                    // after what Enter does now. Icons-only Screen Time has no visible
                    // duration text, so its accessible name keeps the total from the tooltip.
                    if let Some(button) = self.focused_button(&widget.id) {
                        let name = self.widget_runtime.build_hover_tooltip(
                            &widget.id,
                            Some(button),
                            &self.settings,
                        );
                        pool.want(
                            hwnd,
                            &widget.order_token,
                            DockAccessibleKind::Widget,
                            &name,
                            rect,
                        );
                        continue;
                    }
                    if widget.id == "screentime"
                        && self.settings.screen_time_chip_style()
                            == opentaskbar_core::settings::ScreenTimeChipStyle::IconsOnly
                    {
                        let name = self.widget_runtime.build_hover_tooltip(
                            &widget.id,
                            None,
                            &self.settings,
                        );
                        pool.want(
                            hwnd,
                            &widget.order_token,
                            DockAccessibleKind::Widget,
                            &name,
                            rect,
                        );
                        continue;
                    }
                    pool.want_localized(
                        hwnd,
                        &widget.order_token,
                        DockAccessibleKind::Widget,
                        LocaleNameKey::Widget(widget.id.clone()),
                        language,
                        rect,
                    );
                }
                layout::ContentItem::Start | layout::ContentItem::Tray => {}
            }
        }
        for kind in ShellButton::ALL {
            let Some(center) = shells[kind.index()] else {
                continue;
            };
            let start = (center - base * 0.5).max(sm.vp_left);
            let end = (center + base * 0.5).min(sm.vp_right);
            if end - start <= 0.5 {
                continue;
            }
            // Full pill cross span, exactly like `hit_shell_button`.
            let rect = axis.phys_rect(pill_span, axis.rect(start, cross_start, end, cross_end));
            pool.want(
                hwnd,
                shell_accessible_key(kind),
                DockAccessibleKind::Shell(kind),
                &kind.label(),
                client_px_rect(rect, dpi),
            );
        }
        if let Some(tray) = tray {
            let (start, end) = axis.main_span(tray);
            let start = start.max(sm.vp_left);
            let end = end.min(sm.vp_right);
            if end - start > 0.5 {
                let (button_cross_start, button_cross_end) = axis.cross_span(tray);
                pool.want_localized(
                    hwnd,
                    "tray-overflow",
                    DockAccessibleKind::TrayButton,
                    LocaleNameKey::TrayButton,
                    language,
                    client_px_rect(
                        axis.phys_rect(
                            pill_span,
                            axis.rect(start, button_cross_start, end, button_cross_end),
                        ),
                        dpi,
                    ),
                );
            }
            let pin_cell = tray_pin_cell(base);
            let gap = self.widget_gap();
            let count = self.tray_pin_visuals.len();
            for index in 0..count {
                let Some(pin_key) = self.active_tray_pins.get(index) else {
                    break;
                };
                let pin_rect = tray_pin_rect_for_axis(axis, tray, pin_cell, gap, count, index);
                let (start, end) = axis.main_span(pin_rect);
                let start = start.max(sm.vp_left);
                let end = end.min(sm.vp_right);
                if end - start <= 0.5 {
                    continue;
                }
                let (pin_cross_start, pin_cross_end) = axis.cross_span(pin_rect);
                let label = self
                    .tray_pin_visuals
                    .get(index)
                    .map(|pin| pin.label.as_str())
                    .filter(|label| !label.trim().is_empty())
                    .map_or_else(|| Cow::Owned(tray::friendly_name(pin_key)), Cow::Borrowed);
                pool.want(
                    hwnd,
                    pin_key,
                    DockAccessibleKind::TrayPin,
                    &label,
                    client_px_rect(
                        axis.phys_rect(
                            pill_span,
                            axis.rect(start, pin_cross_start, end, pin_cross_end),
                        ),
                        dpi,
                    ),
                );
            }
        }
        if self.settings.show_recycle_bin {
            let inset = layout::cell_inset_dips(cross_end - cross_start);
            let right = sm.right_anchor_x;
            let rect = axis.rect(right - base, cross_start + inset, right, cross_end - inset);
            let (start, end) = axis.main_span(rect);
            let start = start.max(sm.vp_left);
            let end = end.min(sm.vp_right);
            if end - start > 0.5 {
                let (bin_cross_start, bin_cross_end) = axis.cross_span(rect);
                pool.want_localized(
                    hwnd,
                    "bin",
                    DockAccessibleKind::RecycleBin,
                    LocaleNameKey::RecycleBin,
                    language,
                    client_px_rect(
                        axis.phys_rect(
                            pill_span,
                            axis.rect(start, bin_cross_start, end, bin_cross_end),
                        ),
                        dpi,
                    ),
                );
            }
        }
        pool.finish(hwnd, shown);
    }
}

/// Child BUTTON procedure: paints nothing, is transparent to the pointer and
/// forwards its default action to the dock as a token-based invocation.
unsafe extern "system" fn element_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    token: usize,
) -> LRESULT {
    // SAFETY: called by the system for a live child window of the dock.
    unsafe {
        match msg {
            WM_PAINT => {
                ValidateRect(hwnd, std::ptr::null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            BM_CLICK => {
                PostMessageW(GetParent(hwnd), WM_APP_DOCK_ACCESSIBLE_INVOKE, token, 0);
                0
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests;
