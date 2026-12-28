#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::case_sensitive_file_extension_comparisons,
    clippy::implicit_clone,
    clippy::map_unwrap_or
)]
use crate::dock::*;

/// Longest gap between an app's `HSHELL_FLASH` and the redraw that ends that flash's
/// lit phase. Windows flashes at the caret blink rate (530 ms by default).
const ATTENTION_FLASH_PHASE_MAX: Duration = Duration::from_millis(1500);

/// Whether a dropped path is an executable/shortcut launcher that can be pinned.
/// Launchers are pinned instead of being passed to the hovered app for execution.
pub(in crate::dock) fn is_pinnable_launcher(path: &str) -> bool {
    let is_launcher = Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("exe")
                || ext.eq_ignore_ascii_case("lnk")
                || ext.eq_ignore_ascii_case("url")
        });
    is_launcher && pins::pin_from_path(path).is_some()
}

/// Records a flash for `hwnd` (replacing any earlier entry) and bounds the list
/// so several apps flashing at once cannot misattribute each other's redraws.
fn record_attention_flash(flashes: &mut Vec<(usize, Instant)>, hwnd: usize, now: Instant) {
    flashes.retain(|(seen, _)| *seen != hwnd);
    flashes.push((hwnd, now));
    if flashes.len() > 8 {
        flashes.remove(0);
    }
}

/// Whether an `HSHELL_REDRAW` of `hwnd` at `now` is the unlit phase of that
/// window's last flash rather than a title or icon change.
fn redraw_ends_flash_phase(flashes: &mut Vec<(usize, Instant)>, hwnd: usize, now: Instant) -> bool {
    let Some(pos) = flashes.iter().position(|(seen, _)| *seen == hwnd) else {
        return false;
    };
    let at = flashes.remove(pos).1;
    now.saturating_duration_since(at) <= ATTENTION_FLASH_PHASE_MAX
}

/// Only the dock that owns the shell hook forwards attention events.
/// Redraws between flashes only affect the static highlight.
fn relays_attention_event(owns_shell_hook: bool, event: usize, animations: bool) -> bool {
    owns_shell_hook
        && match event {
            HSHELL_FLASH_CODE => true,
            HSHELL_REDRAW_CODE => !animations,
            _ => false,
        }
}

fn window_attention_slot_index(slots: &[DockSlot], hwnd: usize, root: usize) -> Option<usize> {
    slots.iter().position(|slot| {
        slot.windows
            .iter()
            .any(|window| window.hwnd == hwnd || (root != 0 && window.hwnd == root))
    })
}

#[cfg(test)]
#[test]
fn attention_is_bound_to_tracked_windows() {
    let pin = PinnedApp {
        name: "Tray".into(),
        launch_path: "C:/Apps/Tray.exe".into(),
        target_exe: Some("C:/Apps/Tray.exe".into()),
        aumid: None,
        icon_source: "C:/Apps/Tray.exe".into(),
    };
    let settings = DockSettings::default();
    let empty = build_slots_for(std::slice::from_ref(&pin), &[], &[], &settings);
    assert_eq!(empty.len(), 1);
    assert_eq!(window_attention_slot_index(&empty, 123, 123), None);
    let running = RunningWindow {
        hwnd: 456,
        pid: 100,
        title: "Tray".into(),
        exe_path: pin.launch_path.clone().into(),
        aumid: "".into(),
        is_foreground: false,
    };
    let slots = build_slots_for(&[pin], &[running], &[], &settings);
    assert_eq!(window_attention_slot_index(&slots, 123, 123), None);
    assert_eq!(window_attention_slot_index(&slots, 456, 456), Some(0));
    assert_eq!(window_attention_slot_index(&slots, 789, 456), Some(0));
}

/// Foreground transitions are one of the points where Explorer can move a
/// topmost dock behind another topmost window. Reassert the dock's normal band
/// after ordinary app activation, while preserving launcher yield, hidden and
/// fullscreen policies.
fn should_reassert_dock_topmost(
    launcher_active: bool,
    restore_pending: bool,
    dock_can_reassert: bool,
) -> bool {
    (!launcher_active || restore_pending) && dock_can_reassert
}

/// True while the one-shot Escape click latch (swallowing the release after a
/// cancelled dock drag) is armed.
pub(crate) fn escape_click_latch_pending() -> bool {
    ESCAPE_CLICK_LATCH.with(std::cell::Cell::get)
}

/// Disarms the Escape click latch without consuming anything (fresh press edge).
pub(crate) fn clear_escape_click_latch() {
    ESCAPE_DRAG_CANCELLED.with(|flag| flag.set(false));
    ESCAPE_CLICK_LATCH.with(|latch| latch.set(false));
}

/// Swallows the release that follows an Escape-cancelled drag. The latch only
/// re-arms while the cancelling Escape key *and* the pressed left button are
/// still physically down (an auto-repeat inside the same gesture), so a
/// released button can never leave a latch that eats a later real click.
pub(crate) fn swallow_escaped_left_release(cancelled_at: Option<Instant>) -> (bool, bool) {
    if !ESCAPE_CLICK_LATCH.with(|latch| latch.replace(false)) {
        return (false, false);
    }
    let was_cancelled = ESCAPE_DRAG_CANCELLED.with(|flag| flag.replace(false));
    let now = Instant::now();
    let cancel_age = cancelled_at.map_or(Duration::MAX, |at| now.saturating_duration_since(at));
    let escape_held = unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE)) } < 0;
    let button_down = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
    let rearmed = escape_click_latch_rearmed(cancel_age, escape_held, button_down);
    if rearmed {
        let _ = ESCAPE_CLICK_LATCH.try_with(|latch| latch.set(true));
    }
    (was_cancelled, rearmed)
}

/// Pure latch rule: the latch re-arms only for a cancel still inside the same
/// Escape burst whose left button is still physically pressed. A held Escape
/// with a released button (or a stale cancel) disarms for good.
pub(crate) fn escape_click_latch_rearmed(
    cancel_age: Duration,
    escape_still_held: bool,
    button_still_down: bool,
) -> bool {
    escape_still_held
        && button_still_down
        && cancel_age < Duration::from_millis(ESCAPE_BURST_GUARD_MS)
}

fn dispatch_shell_file_op(name: &str, op: impl FnOnce() + Send + 'static) -> bool {
    match std::thread::Builder::new().name(name.to_owned()).spawn(op) {
        Ok(_) => true,
        Err(error) => {
            opentaskbar_core::log::warn(format!("Could not start {name} worker: {error}"));
            false
        }
    }
}

impl DockState {
    /// Handles Win32 `"SHELLHOOK"` messages (`HSHELL_WINDOWDESTROYED` / `HSHELL_FLASH` /
    /// `HSHELL_WINDOWACTIVATED` / `HSHELL_RUDEAPPACTIVATED`) for instant close detection,
    /// app attention blink, and auto-clear on focus.
    pub(crate) fn handle_shell_hook(&mut self, event: usize, target_hwnd: usize) {
        if !self.is_secondary
            && matches!(
                event,
                HSHELL_WINDOWCREATED_CODE
                    | HSHELL_WINDOWDESTROYED_CODE
                    | HSHELL_WINDOWACTIVATED_CODE
                    | HSHELL_RUDEAPPACTIVATED_CODE
            )
        {
            crate::dock::run::relay_shell_window_event(self.hwnd, event, target_hwnd);
        }
        if target_hwnd == 0
            && !matches!(
                event,
                HSHELL_WINDOWACTIVATED_CODE | HSHELL_RUDEAPPACTIVATED_CODE
            )
        {
            return;
        }
        if !self.is_secondary
            && matches!(
                event,
                HSHELL_WINDOWCREATED_CODE | HSHELL_WINDOWDESTROYED_CODE
            )
        {
            // A fullscreen window can disappear without a foreground change.
            crate::dock::run::post_fullscreen_recheck();
        }
        match event {
            HSHELL_WINDOWCREATED_CODE => {
                self.request_window_snapshot_for_creation();
            }
            HSHELL_WINDOWDESTROYED_CODE => {
                self.forget_genie_window(target_hwnd);
                crate::platform::taskbar_overlay::forget_window(target_hwnd);
                // The worker snapshot that still lists this window is older than
                // the destroy notice; drop it so the reconcile below verifies the
                // handle instead of trusting the stale enumeration.
                Arc::make_mut(&mut self.window_snapshot_previous)
                    .retain(|window| window.hwnd != target_hwnd);
                if self.is_suspended() || self.drag.is_some() {
                    return;
                }
                let tracked = self.running_windows.iter().any(|w| w.hwnd == target_hwnd)
                    || self
                        .slots
                        .iter()
                        .any(|slot| slot.windows.iter().any(|w| w.hwnd == target_hwnd));
                if !tracked {
                    return;
                }
                self.window_close_fast_until = Some(Instant::now() + WINDOW_CLOSE_FAST_HOLD);
                if self.sync_slots(true) {
                    self.update_visuals();
                } else {
                    self.sync_window_close_timer();
                }
            }
            HSHELL_FLASH_CODE => {
                // Ignore if the flashing window is already the foreground window.
                if unsafe { GetForegroundWindow() } as usize == target_hwnd {
                    return;
                }
                if alt_tab_3d::trace::relevant() {
                    let mut fields = alt_tab_3d::trace::foreground_fields();
                    fields.push(("dock", alt_tab_3d::trace::hex(self.hwnd)));
                    fields.push(("target", alt_tab_3d::trace::hex(target_hwnd)));
                    fields.push(("target_class", alt_tab_3d::trace::class_name(target_hwnd)));
                    fields.extend(alt_tab_3d::trace::window_fields(target_hwnd));
                    alt_tab_3d::trace::event(
                        alt_tab_3d::trace::correlation(),
                        "attention-flash",
                        &fields,
                    );
                }
                // Another dock may track a window this dock does not show.
                self.relay_attention_event(event, target_hwnd);
                let Some(idx) = self.find_window_attention_slot(target_hwnd) else {
                    return;
                };
                if let Some(slot) = self.slots.get_mut(idx) {
                    if slot.is_foreground {
                        return;
                    }
                    slot.attention_active = true;
                    slot.attention_dimmed = false;
                    slot.attention_started = Some(Instant::now());
                }
                record_attention_flash(&mut self.attention_flashes, target_hwnd, Instant::now());
                if !self.is_suspended() {
                    self.ensure_animation();
                    self.update_visuals();
                    if self.settings.reveal_dock_on_attention {
                        self.evaluate_auto_hide();
                    }
                }
            }
            HSHELL_WINDOWACTIVATED_CODE | HSHELL_RUDEAPPACTIVATED_CODE => {
                if alt_tab_3d::trace::relevant() {
                    let mut fields = alt_tab_3d::trace::foreground_fields();
                    fields.push(("dock", alt_tab_3d::trace::hex(self.hwnd)));
                    fields.push(("target", alt_tab_3d::trace::hex(target_hwnd)));
                    fields.push(("target_class", alt_tab_3d::trace::class_name(target_hwnd)));
                    alt_tab_3d::trace::event(
                        alt_tab_3d::trace::correlation(),
                        "shell-activate",
                        &fields,
                    );
                }
                crate::dock::input_trace::activation(target_hwnd);
                self.log_monitor_geometry("activation");
                let launcher_active =
                    crate::platform::launcher_compat::is_launcher_hwnd(target_hwnd as HWND)
                        || crate::platform::launcher_compat::is_launcher_foreground();
                let restore_topmost =
                    crate::platform::launcher_compat::take_pending_topmost_restore(launcher_active);
                if crate::platform::launcher_compat::should_dismiss_popups_now(
                    self.settings.command_palette_compat_enabled,
                    launcher_active,
                ) {
                    crate::platform::launcher_compat::note_launcher_yielded();
                    crate::ui::flyout::dismiss_active_flyout();
                    crate::ui::menu::dismiss_active_menu();
                    self.hide_preview_now();
                    self.disarm_hover_intent();
                    self.hover_flyout_pending = None;
                } else {
                    // Every foreground change is the earliest fullscreen
                    // notice: refresh without the 1 s throttle before deciding
                    // whether to re-promote, avoiding a Z-order fight with a
                    // launching fullscreen game.
                    self.refresh_fullscreen_state_now(Instant::now());
                    if should_reassert_dock_topmost(
                        launcher_active,
                        restore_topmost,
                        !self.is_suspended()
                            && !self.target_hidden
                            && !self.fullscreen_on_own_monitor,
                    ) {
                        self.raise_dock_topmost();
                    }
                }
                crate::dock::run::post_fullscreen_recheck();
                // Activation must update both the old and new active slots, even
                // when the new foreground window is not represented in the dock.
                if self.is_suspended() {
                    return;
                }
                // Keep `keyboard_target_hwnd` in sync immediately on Alt+Tab or
                // external focus changes instead of waiting for `TIMER_POLL`.
                self.note_external_foreground();
                let mut changed = self.sync_slots(true);
                if target_hwnd != 0
                    && target_hwnd != self.hwnd
                    && self.clear_keyboard_navigation(false)
                {
                    changed = true;
                }
                // A queued activation can be stale by the time it is handled.
                // SAFETY: GetForegroundWindow only reads the live foreground HWND.
                if target_hwnd != unsafe { GetForegroundWindow() } as usize {
                    if changed {
                        self.ensure_animation();
                        self.update_visuals();
                    }
                    return;
                }
                let Some(idx) = self.find_slot_index_for_hwnd(target_hwnd) else {
                    if changed {
                        self.ensure_animation();
                        self.update_visuals();
                    }
                    return;
                };
                let (launch_path, real_exe, candidates) = {
                    let slot = &self.slots[idx];
                    (
                        slot.launch_path.clone(),
                        slot_real_exe_path(slot, &self.pins, &self.running_windows)
                            .map(str::to_owned),
                        slot.icon_candidates.clone(),
                    )
                };
                if let Some(slot) = self.slots.get_mut(idx)
                    && (slot.attention_started.is_some()
                        || slot.attention_active
                        || slot.alert_badge > 0)
                {
                    slot.attention_started = None;
                    slot.attention_active = false;
                    slot.attention_dimmed = false;
                    slot.alert_badge = 0;
                    let title_badge = title_badge_for_previews(&slot.windows);
                    let next_badge = merge_slot_badge(title_badge, 0);
                    if slot.badge != next_badge {
                        slot.badge = next_badge;
                    }
                    changed = true;
                }
                if let Ok(mut counts) = NOTIFICATION_COUNTS.lock() {
                    counts.retain(|(exe, _)| {
                        !exe.eq_ignore_ascii_case(&launch_path)
                            && real_exe
                                .as_deref()
                                .is_none_or(|re| !exe.eq_ignore_ascii_case(re))
                            && !candidates.iter().any(|c| c.eq_ignore_ascii_case(exe))
                    });
                }
                if changed && !self.is_suspended() {
                    self.ensure_animation();
                    self.update_visuals();
                }
            }
            HSHELL_REDRAW_CODE => {
                self.relay_attention_event(event, target_hwnd);
                self.dim_attention_between_flashes(target_hwnd);
                // The shell redraws a taskbar button when its caption changes,
                // so this is the title-change notification. Mark the inventory
                // dirty; the next poll consumes it. Without this, titles would
                // only refresh on the 2 s reconciliation pass.
                if !self.is_suspended() {
                    self.window_snapshot_dirty = true;
                }
            }
            _ => {}
        }
    }

    fn relay_attention_event(&self, event: usize, target_hwnd: usize) {
        if relays_attention_event(
            self.shell_hook_registered,
            event,
            self.animations_effective(),
        ) {
            crate::dock::run::post_attention_relay(self.hwnd, event, target_hwnd);
        }
    }

    /// A pinned shortcut can outlive all of its windows. Window attention
    /// belongs to a tracked window (or an owned popup of one), not to that
    /// shortcut's executable.
    fn find_window_attention_slot(&self, hwnd: usize) -> Option<usize> {
        // SAFETY: IsWindowVisible validates the candidate HWND.
        if hwnd == 0 || unsafe { IsWindowVisible(hwnd as HWND) } == 0 {
            return None;
        }
        // SAFETY: the candidate window was checked above.
        let root = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetAncestor(
                hwnd as HWND,
                windows_sys::Win32::UI::WindowsAndMessaging::GA_ROOTOWNER,
            )
        } as usize;
        window_attention_slot_index(&self.slots, hwnd, root)
    }

    /// Windows flashes a button by alternating `HSHELL_FLASH` (lit) and `HSHELL_REDRAW`
    /// (unlit) and ends on a lit flash. Without animations there is no hop, so the amber
    /// highlight follows those phases and blinks in step with the app; a redraw that does
    /// not closely follow a flash of the same window is a title or icon change and is
    /// ignored.
    fn dim_attention_between_flashes(&mut self, hwnd: usize) {
        if self.animations_effective()
            || !redraw_ends_flash_phase(&mut self.attention_flashes, hwnd, Instant::now())
        {
            return;
        }
        let Some(slot) = self
            .find_window_attention_slot(hwnd)
            .and_then(|idx| self.slots.get_mut(idx))
        else {
            return;
        };
        if !slot.attention_lit() {
            return;
        }
        slot.attention_dimmed = true;
        if !self.is_suspended() {
            self.ensure_animation();
            self.update_visuals();
        }
    }

    /// Entry point for notification aggregation (`RunningAppProjection.HasNotification`).
    /// Matches by HWND first, then executable/launch/candidate path.
    pub(crate) fn set_notification_badge_for(
        &mut self,
        launch_path: &str,
        hwnd: usize,
        count: u32,
    ) {
        let idx = if hwnd != 0 {
            self.find_window_attention_slot(hwnd)
        } else {
            self.find_slot_index_for_path(launch_path)
                .filter(|&idx| !self.slots[idx].windows.is_empty())
        };
        let mut updated = false;
        if let Some(idx) = idx
            && let Some(slot) = self.slots.get_mut(idx)
        {
            if slot.is_foreground {
                return;
            }
            slot.alert_badge = count;
            let title_badge = title_badge_for_previews(&slot.windows);
            slot.badge = merge_slot_badge(title_badge, count);
            updated = true;
        }
        if updated && !self.is_suspended() {
            self.update_visuals();
        }
    }

    /// O5 portable fallback: forwards flashing / alerting background windows to the
    /// Dynamic Island as notification pills (only the primary dock owns the island).
    pub(crate) fn forward_island_alerts(&mut self) {
        let alerts: Vec<(String, isize)> = ISLAND_ALERTS
            .lock()
            .map(|mut queue| std::mem::take(&mut *queue))
            .unwrap_or_default();
        if alerts.is_empty() || !self.settings.island_notifications_enabled() {
            return;
        }
        let Some(island) = self.dynamic_island.as_mut() else {
            return;
        };
        let mut seen: HashSet<isize> = HashSet::new();
        for (path, hwnd) in alerts {
            if hwnd == 0 || !seen.insert(hwnd) {
                continue;
            }
            let app_name = Path::new(&path)
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            island.push_shell_alert(app_name, window_title_text(hwnd), hwnd);
        }
    }

    /// Global `IslandToggleHotkey`.
    pub(crate) fn toggle_island_from_hotkey(&mut self) {
        match self.dynamic_island.as_mut() {
            Some(island) if island.has_islands() => island.toggle_open(),
            _ => opentaskbar_core::log::info(
                "Island toggle hotkey ignored: the Dynamic Island is disabled",
            ),
        }
    }

    /// Drains EVENT_SYSTEM_ALERT posts on the UI thread. Even when badges are
    /// disabled the queue is cleared so it cannot grow across a long session.
    pub(crate) fn drain_notification_badges(&mut self) {
        if self.dynamic_island.is_some() {
            self.forward_island_alerts();
        }
        let alerts: Vec<(String, usize)> = NOTIFICATION_ALERTS
            .lock()
            .map(|mut queue| std::mem::take(&mut *queue))
            .unwrap_or_default();
        if alerts.is_empty() {
            return;
        }
        if !self.settings.notification_badges_enabled
            || !layout::notification_badges_enabled(&self.settings)
        {
            return;
        }
        let counts_snapshot: Vec<(String, u32)> = NOTIFICATION_COUNTS
            .lock()
            .map(|entries| entries.clone())
            .unwrap_or_default();
        let mut seen: HashSet<(String, usize)> = HashSet::new();
        for (path, alert_hwnd) in alerts {
            if !seen.insert((path.clone(), alert_hwnd)) {
                continue;
            }
            let count = counts_snapshot
                .iter()
                .find(|(exe, _)| exe.eq_ignore_ascii_case(&path))
                .map(|(_, count)| *count)
                .unwrap_or(1);
            self.set_notification_badge_for(&path, alert_hwnd, count);
        }
    }

    pub(crate) fn set_dock_pin(&mut self, slot_index: usize, path: &str, pinned: bool) {
        if pinned && pins::pin_from_path(path).is_none() {
            tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorPinAppUnavailable));
            return;
        }
        let settings_path = settings::settings_path();
        // Pinning edits the on-disk file; a rejected file must not be rebuilt from
        // defaults, so the pin is refused instead of saving over it.
        let mut next = match settings::try_load_from(&settings_path) {
            Ok(next) => scoped_dock_settings(next, &self.monitor, self.is_secondary),
            Err(err) => {
                opentaskbar_core::log::error(format!("Could not read settings for pin: {err}"));
                tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorSaveDockPin));
                return;
            }
        };
        // Pinning changes persistence, not visual placement. Capture the current
        // mixed order before changing the backing slot's identity.
        let cells = self.movable_content_cells();
        let visible: Vec<String> = cells.iter().map(|cell| cell.token.clone()).collect();
        if let Some((position, cell)) = cells
            .iter()
            .enumerate()
            .find(|(_, cell)| cell.item == layout::ContentItem::App(slot_index))
            && let Some(slot) = self.slots.get(slot_index)
            && slot.group_index.is_none()
            && slot.pinned != pinned
        {
            let replacement = if pinned {
                Some(path.to_owned())
            } else {
                slot.windows.iter().find_map(|window| {
                    self.running_windows
                        .iter()
                        .find(|tracked| tracked.hwnd == window.hwnd && tracked.pid == window.pid)
                        .map(|tracked| {
                            running_group_key(tracked, layout::aggregate_by_executable_path(&next))
                        })
                })
            };
            if let Some(replacement) = replacement {
                let mut order = layout::move_content_token(
                    &next.dock_item_order,
                    &visible,
                    &cell.token,
                    position,
                );
                if !layout::content_token_matches(&cell.token, &replacement) {
                    order.retain(|token| !layout::content_token_matches(token, &replacement));
                    if let Some(token) = order
                        .iter_mut()
                        .find(|token| layout::content_token_matches(token, &cell.token))
                    {
                        *token = replacement;
                    }
                }
                next.dock_item_order = order;
            }
        }
        let (add, remove) = if pinned {
            (&mut next.user_pinned_apps, &mut next.user_unpinned_apps)
        } else {
            (&mut next.user_unpinned_apps, &mut next.user_pinned_apps)
        };
        // Identity, not string, matching: the opposite list may hold the same
        // app in another form (`.lnk` vs resolved exe vs AppsFolder target),
        // and a stale entry there must not silently undo this toggle.
        remove.retain(|entry| !pin_specs_match(entry, path));
        if !add.iter().any(|entry| pin_specs_match(entry, path)) {
            add.push(path.to_owned());
        }
        self.save_pin_change(&next);
    }

    pub(crate) fn set_background_pin(&mut self, path: &str, pinned: bool) {
        // Pin keys can be `guid:` / `path:` / AppsFolder specs, not just existing files.
        if path.trim().is_empty() {
            tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorPinBackgroundTargetEmpty));
            return;
        }
        let mut next = match settings::try_load_from(&settings::settings_path()) {
            Ok(next) => scoped_dock_settings(next, &self.monitor, self.is_secondary),
            Err(err) => {
                opentaskbar_core::log::error(format!(
                    "Could not read settings for background pin: {err}"
                ));
                tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorSaveDockPin));
                return;
            }
        };
        update_background_pin(&mut next, path, pinned);
        self.save_pin_change(&next);
    }

    pub(crate) fn reorder_background_pin(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        let mut next = match settings::try_load_from(&settings::settings_path()) {
            Ok(next) => scoped_dock_settings(next, &self.monitor, self.is_secondary),
            Err(error) => {
                opentaskbar_core::log::error(format!(
                    "Could not read settings for tray reorder: {error}"
                ));
                tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorSaveDockPin));
                return;
            }
        };
        let pins = &mut next.user_pinned_background_apps;
        let (Some(from), Some(to)) = (
            pins.iter().position(|pin| pin == from),
            pins.iter().position(|pin| pin == to),
        ) else {
            return;
        };
        let moved = pins.remove(from);
        pins.insert(to, moved);
        self.save_pin_change(&next);
    }

    pub(crate) fn save_pin_change(&mut self, next: &DockSettings) {
        // `next` already carries only the pin/list edits made here (callers start
        // from a fresh disk read), so it is a direct snapshot, not a partial diff.
        let previous = self.settings.clone();
        self.settings.clone_from(next);
        if let Err(error) = self.save_settings_change(&settings::settings_path()) {
            self.settings = previous;
            opentaskbar_core::log::error(format!("Could not save dock pin change: {error}"));
            tray::show_action_error(self.hwnd, loc::t(loc::Key::ErrorSaveDockPin));
            return;
        }

        self.reload_settings_live();
        if self.settings.show_on_all_monitors && self.reload_msg != 0 {
            unsafe { PostMessageW(HWND_BROADCAST, self.reload_msg, self.hwnd, 0) };
        }
    }

    pub(crate) fn handle_drop_files(&mut self, hdrop: usize) {
        // WM_DROPFILES owns the HDROP handle; extraction releases it exactly once.
        // OLE drops use the same policy after the COM layer copies the paths.
        let files = win32::extract_dropped_files_bounded(hdrop, 64);
        let mut screen_pt = POINT { x: 0, y: 0 };
        unsafe { GetCursorPos(&mut screen_pt) };
        self.handle_external_file_drop(files, screen_pt);
    }

    pub(crate) fn handle_external_file_drop(&mut self, files: Vec<String>, screen_pt: POINT) {
        if files.is_empty() {
            return;
        }
        let mut pt = screen_pt;
        unsafe { ScreenToClient(self.hwnd as HWND, &mut pt) };
        let mx = pt.x as f32 / self.dpi;
        let my = pt.y as f32 / self.dpi;
        let sm = self.live_scroll_metrics();
        let (_, _, widget_rects) = self.right_widget_rects_dips();
        if let Some((_, rect)) = widget_rects.iter().find(|(index, _)| {
            self.widget_visuals
                .get(*index)
                .is_some_and(|widget| widget.id == "filedrop")
        }) && self.hit_rect_in_dock_viewport(&sm, Some(*rect), mx, my)
        {
            let files = &files[..files
                .len()
                .min(opentaskbar_core::local_widget_data::MAX_FILE_DROP_ITEMS)];
            let result = self
                .widget_runtime
                .local_widget_store
                .lock()
                .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                .and_then(|mut store| {
                    crate::widgets::local_widgets::add_file_drop_references(
                        &mut store,
                        files,
                        self.settings.shelf_max_items(),
                    )
                });
            match result {
                Ok(summary) if summary.limit_reached => {
                    tray::show_action_error(self.hwnd, loc::t(loc::Key::FileDropLimitReached));
                }
                Ok(_) => {}
                Err(error) => {
                    let message = loc::t(crate::widgets::local_widgets::file_drop_data_error_key(
                        &error,
                    ));
                    tray::show_action_error(self.hwnd, message);
                }
            }
            self.widget_runtime.tooltip_text = None;
            self.update_visuals();
            return;
        }

        // Dropping files on the Win11 Show Desktop corner moves (or Ctrl+copies) them
        // to the Desktop through a real SHFileOperation with Explorer undo support.
        let area = self.dock_area();
        let over_desktop_corner = self.settings.show_desktop_button
            && (area.right - screen_pt.x).unsigned_abs() <= 24
            && (area.bottom - screen_pt.y).unsigned_abs() <= 48;
        if over_desktop_corner {
            let copy = win32::is_ctrl_down();
            let paths: Vec<String> = files.to_vec();
            let _ = dispatch_shell_file_op("otb-desktop-drop", move || {
                // `SHFileOperationW` is synchronous and can block on large or
                // network transfers, so keep it off the dock UI thread.
                if let Err(error) = shell_files::transfer_to_desktop(&paths, copy) {
                    opentaskbar_core::log::warn(format!("Desktop drop failed: {error}"));
                }
            });
            return;
        }

        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        self.hover_mouse_x = Some(self.logical_main_coordinate(axis, mx, my));
        self.update_hovered_index_from_mouse();

        // Dropping files onto the Recycle Bin deletes them (move to bin, not permanent).
        let (_, bin_rc, _) = self.right_widget_rects_dips();
        // A declined or failed delete also ends here, so the files are not then opened or
        // pinned by the branches below.
        if drop_targets_recycle_bin(self.hit_rect_in_dock_viewport(&sm, bin_rc, mx, my), &files) {
            if !delete_files_to_recycle_bin(self.hwnd, &files) {
                opentaskbar_core::log::info("Recycle Bin drop was cancelled or failed.");
            }
            self.sync_recycle_bin_state();
            self.refresh_widgets_throttled();
            self.update_visuals();
            return;
        }

        // Dropping files onto a folder stack moves them into that folder
        // (Ctrl = copy) through a real shell operation with undo support.
        if let Some(index) = self.hit_stack(mx, my)
            && let Some(folder) = self.stack_visuals.get(index).map(|sv| sv.path.clone())
        {
            let sources: Vec<String> = files
                .iter()
                .filter(|file| {
                    !file.eq_ignore_ascii_case(&folder)
                        && Path::new(file.as_str()).parent().is_none_or(|parent| {
                            !parent
                                .to_string_lossy()
                                .trim_end_matches(['\\', '/'])
                                .eq_ignore_ascii_case(folder.trim_end_matches(['\\', '/']))
                        })
                })
                .cloned()
                .collect();
            if !sources.is_empty() {
                let copy = win32::is_ctrl_down();
                let target_folder = folder.clone();
                let pending = self.pending_folder_snapshots.clone();
                let hwnd_val = self.hwnd;
                self.folder_snapshots.invalidate(&folder);
                let scan_gen = self.folder_snapshots.mark_in_flight(&folder);
                let started = dispatch_shell_file_op("otb-stack-drop", move || {
                    let destination = [target_folder.clone()];
                    let outcome = if copy {
                        shell_files::copy_files(
                            &sources,
                            &destination,
                            shell_files::UIOption::AllDialogs,
                        )
                    } else {
                        shell_files::move_files(
                            &sources,
                            &destination,
                            shell_files::UIOption::AllDialogs,
                        )
                    };
                    if let shell_files::FileOperationOutcome::Failed(code) = outcome {
                        opentaskbar_core::log::warn(format!(
                            "Folder stack drop failed (0x{code:08X})."
                        ));
                    }
                    if let Some(generation) = scan_gen {
                        let key = canonical_folder_key(&target_folder);
                        let result = match read_stack_entries_bounded(
                            &target_folder,
                            layout::STACK_FLYOUT_MAX_ITEMS,
                        ) {
                            Some((entries, total_count)) => FolderSnapshotResult {
                                key,
                                generation,
                                entries: Some(entries),
                                total_count,
                                refreshed_at: Instant::now(),
                            },
                            None => FolderSnapshotResult {
                                key,
                                generation,
                                entries: None,
                                total_count: 0,
                                refreshed_at: Instant::now(),
                            },
                        };
                        if let Ok(mut queue) = pending.lock() {
                            queue.push(result);
                        }
                        unsafe {
                            let _ = PostMessageW(hwnd_val as HWND, WM_APP_FOLDER_SNAPSHOT, 0, 0);
                        }
                    }
                });
                if !started && let Some(generation) = scan_gen {
                    self.folder_snapshots.clear_in_flight(&folder, generation);
                }
            }
            self.tooltip_cache = None;
            self.update_visuals();
            return;
        }

        // External executables/shortcuts are meant to be pinned even when the
        // pointer is over an existing dock app. Only document/file drops open
        // in the hovered app; a mixed drop still pins its launchers instead of
        // passing them to the app as arguments.
        let launcher_files: Vec<&String> = files
            .iter()
            .filter(|path| is_pinnable_launcher(path))
            .collect();
        let document_files: Vec<String> = files
            .iter()
            .filter(|path| !is_pinnable_launcher(path))
            .cloned()
            .collect();
        let launched_documents = if let Some(idx) = self.hovered_idx
            && !document_files.is_empty()
            && let Some(slot) = self.slots.get(idx)
            && slot.windows.is_empty()
        {
            let target = drop_launch_target(slot, &self.pins, &self.running_windows);
            let args = layout::build_quoted_arguments(&document_files);
            pins::launch_with_args(target, args);
            true
        } else {
            false
        };
        if launched_documents && launcher_files.is_empty() {
            return;
        }

        // Otherwise pin dropped executables and shortcuts to the dock, and pin
        // dropped folders as individual folder stacks. When documents were
        // already launched above, only the remaining launchers are pinned.
        let mut added = false;
        let mut stacks_added = false;
        let previous = self.settings.clone();
        for path in &files {
            if launched_documents && !is_pinnable_launcher(path) {
                continue;
            }
            if Path::new(path).is_dir() {
                stacks_added |= layout::add_stack_folder(&mut self.settings.stack_folders, path);
                continue;
            }
            if is_pinnable_launcher(path)
                && !self
                    .settings
                    .user_pinned_apps
                    .iter()
                    .any(|p| pin_specs_match(p, path))
            {
                // Same identity rule as the context-menu toggle: a dropped
                // exe must cancel a stale `.lnk` unpinned entry for the app.
                self.settings
                    .user_unpinned_apps
                    .retain(|p| !pin_specs_match(p, path));
                self.settings.user_pinned_apps.push(path.clone());
                added = true;
            }
        }
        if stacks_added {
            // New stack icons need a visual-tree rebuild; the full reload also
            // picks up any app pins added in the same drop.
            self.save_and_reload_settings();
        } else if added {
            if let Err(error) = self.save_settings_change(&settings::settings_path()) {
                self.settings = previous;
                opentaskbar_core::log::error(format!("Could not save dock pins: {error}"));
                return;
            }
            self.pins = load_effective_pins(&self.settings);
            self.sync_slots(false);
            self.update_visuals();
        }
    }
}

#[cfg(test)]
mod tests;
