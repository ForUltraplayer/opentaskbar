#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::map_unwrap_or)]
use super::frame::{FrameGeometry, FrameLayout, strip_widths};
use crate::dock::*;
use std::sync::Arc;

/// Reusable slot-width buffer borrowed from [`DockState::width_scratch`].
/// Drop returns it to the cell (keeping the larger of the two buffers).
pub(crate) struct WidthScratch<'a> {
    cell: &'a std::cell::RefCell<Vec<f32>>,
    widths: Vec<f32>,
}

impl Drop for WidthScratch<'_> {
    fn drop(&mut self) {
        let mut cell = self.cell.borrow_mut();
        if cell.capacity() <= self.widths.capacity() {
            *cell = std::mem::take(&mut self.widths);
        }
    }
}

/// Project the shared inventory onto a Dock without changing the inventory itself.
pub(crate) fn dock_windows_for_monitor(
    windows: &[RunningWindow],
    settings: &DockSettings,
    monitor: usize,
    monitor_count: usize,
) -> Vec<RunningWindow> {
    let local = layout::monitor_local_apps(settings, monitor_count);
    windows
        .iter()
        .filter(|window| !local || win32::is_window_on_monitor(window.hwnd, monitor))
        .cloned()
        .collect()
}

/// Applies a one-snapshot hysteresis to live app windows. Newly observed
/// windows must survive two consecutive enumerations before becoming slots;
/// an existing window must be absent from two consecutive enumerations before
/// it is removed. A destroyed or hidden HWND still leaves immediately.
pub(crate) fn stabilize_window_snapshot(
    previous: &[RunningWindow],
    previous_snapshot: &[RunningWindow],
    current: &[RunningWindow],
    is_live: impl Fn(&RunningWindow) -> bool,
) -> Vec<RunningWindow> {
    let same_window = |a: &RunningWindow, b: &RunningWindow| a.hwnd == b.hwnd && a.pid == b.pid;
    let mut stable: Vec<_> = current
        .iter()
        .filter(|window| {
            previous.iter().any(|old| same_window(old, window))
                || previous_snapshot.iter().any(|old| same_window(old, window))
        })
        .cloned()
        .collect();

    for (index, old) in previous.iter().enumerate() {
        if current.iter().any(|window| same_window(old, window))
            || !is_live(old)
            || !previous_snapshot
                .iter()
                .any(|window| same_window(old, window))
        {
            continue;
        }
        stable.insert(index.min(stable.len()), old.clone());
    }

    stable
}

fn tracked_window_is_live(window: &RunningWindow) -> bool {
    tracked_window_is_alive(window.hwnd, window.pid) && tracked_window_is_visible(window.hwnd)
}

/// Liveness knowledge carried by the latest worker snapshot.
///
/// The worker only emits windows it just enumerated as visible top-level
/// windows owned by a live process, so a tracked window present in the
/// snapshot needs no second `IsWindowVisible` / `GetWindowThreadProcessId`
/// query on the UI thread. Windows missing from it (hidden, destroyed or
/// filtered out) still get the real Win32 check.
pub(crate) struct SnapshotLiveness<'a> {
    snapshot: &'a [RunningWindow],
    fresh: bool,
}

/// How old a worker snapshot may be and still vouch for liveness. Beyond it
/// (a stalled enumeration) the UI thread verifies with Win32 again instead of
/// trusting stale data.
const SNAPSHOT_LIVENESS_MAX_AGE: Duration = Duration::from_secs(2);

impl<'a> SnapshotLiveness<'a> {
    pub(crate) fn new(
        snapshot: &'a [RunningWindow],
        captured_at: Option<Instant>,
        now: Instant,
    ) -> Self {
        Self {
            snapshot,
            fresh: captured_at
                .is_some_and(|at| now.saturating_duration_since(at) <= SNAPSHOT_LIVENESS_MAX_AGE),
        }
    }

    fn confirms(&self, hwnd: usize, pid: u32) -> bool {
        self.fresh
            && self
                .snapshot
                .iter()
                .any(|window| window.hwnd == hwnd && window.pid == pid)
    }

    fn confirms_hwnd(&self, hwnd: usize) -> bool {
        self.fresh && self.snapshot.iter().any(|window| window.hwnd == hwnd)
    }

    pub(crate) fn is_alive(&self, window: &RunningWindow) -> bool {
        self.confirms(window.hwnd, window.pid) || tracked_window_is_alive(window.hwnd, window.pid)
    }

    pub(crate) fn is_visible(&self, hwnd: usize) -> bool {
        self.confirms_hwnd(hwnd) || tracked_window_is_visible(hwnd)
    }
}

/// Structural identity comparison between two reconciliations of the same dock
/// position: keys, window counts, animation state, badges, icon identity and
/// the first four group-member icons. Unchanged groups must never report a
/// change here, or every poll tick triggers a full visual rebuild and icon
/// re-request.
pub(crate) fn slot_identity_changed(a: &DockSlot, b: &DockSlot) -> bool {
    a.key != b.key
        || a.windows.len() != b.windows.len()
        || a.open_started != b.open_started
        || a.close_started != b.close_started
        || a.badge != b.badge
        || a.icon_source != b.icon_source
        || a.icon_candidates != b.icon_candidates
        || a.aumid != b.aumid
        || a.rep_hwnd != b.rep_hwnd
        || a.group_index != b.group_index
        || a.secondary_icon_source != b.secondary_icon_source
        || a.group_members.len() != b.group_members.len()
        || a.group_members
            .iter()
            .zip(&b.group_members)
            .take(4)
            .any(|(x, y)| {
                x.icon_source != y.icon_source
                    || x.rep_hwnd != y.rep_hwnd
                    || x.icon_candidates != y.icon_candidates
            })
}

/// Whether reconciling slots changed the dock's strip layout. Foreground and
/// attention state animate independently and must not start a content reflow.
pub(crate) fn slot_layout_changed(next: &[DockSlot], current: &[DockSlot]) -> bool {
    next.len() != current.len()
        || next
            .iter()
            .zip(current)
            .any(|(a, b)| slot_identity_changed(a, b))
}

/// Physical screen rect of a shell button from its resting DIP cell. An empty
/// result (hidden button) never overwrites a real anchor.
pub(crate) fn shell_button_screen_anchor_in(
    window: (i32, i32, i32, i32),
    cell: Option<(f32, f32, f32, f32)>,
    dpi: f32,
) -> (i32, i32, i32, i32) {
    cell.map(|button| anchor_from_window_rect(window, button, dpi))
        .unwrap_or((0, 0, 0, 0))
}

/// Main-axis length of a vertical dock in DIPs. Fill/FullWidthBar spans the
/// full available length (the HWND already does, via `window_rect_for_edge`);
/// otherwise the custom width or the natural content height wins, clamped.
pub(crate) fn side_dock_main_dips(
    fill_active: bool,
    custom: Option<f32>,
    natural: f32,
    max_main: f32,
) -> f32 {
    if fill_active {
        max_main.max(1.0)
    } else {
        let min_main = (layout::MIN_CELL_SIZE_DIPS * 2.0).min(max_main);
        custom.unwrap_or(natural).clamp(min_main, max_main.max(1.0))
    }
}

/// Pill height of a vertical dock: the full window height under Fill (the
/// horizontal analog spans the full width), otherwise custom/natural clamped.
pub(crate) fn side_pill_height_dips(
    fill_active: bool,
    custom: Option<f32>,
    natural: f32,
    win_h: f32,
) -> f32 {
    if fill_active {
        win_h.max(1.0)
    } else {
        let min_h = (layout::MIN_CELL_SIZE_DIPS * 2.0).min(win_h.max(1.0));
        custom.unwrap_or(natural).clamp(min_h, win_h.max(1.0))
    }
}

/// Foreground is live state, not a property of a cached enumeration.
fn refresh_foreground_flags(windows: &mut [RunningWindow], foreground: usize) {
    for window in windows {
        window.is_foreground = foreground != 0 && window.hwnd == foreground;
    }
}

impl DockState {
    /// Starts one worker snapshot. `urgent` scans (creation/activation follow-ups,
    /// a pruned closed window) force a fresh enumeration pass; periodic scans may
    /// share a pass another monitor's dock triggered moments earlier.
    pub(crate) fn request_window_snapshot(&mut self, urgent: bool) -> bool {
        let (tx, rx) = mpsc::channel();
        self.window_snapshot_rx = Some(rx);
        self.window_snapshot_in_flight = true;
        self.window_snapshot_dirty = false;
        let queued = tracker::enumerate_windows_async_and_notify(
            tx,
            self.hwnd,
            WM_APP_WINDOW_SNAPSHOT,
            layout::window_snapshot_max_age(urgent),
        );
        if !queued {
            self.window_snapshot_rx = None;
            self.window_snapshot_in_flight = false;
            self.window_snapshot_dirty = true;
        }
        queued
    }

    pub(crate) fn size_profile(&self) -> layout::SizeProfile {
        self.effective.size_profile(&self.settings)
    }

    /// Live gaps resolved from the same effective profile as the frame layout,
    /// so shell cells, app strides, widget chips and fisheye radii agree.
    pub(crate) fn slot_gap(&self) -> f32 {
        layout::slot_gap_with(&self.settings, self.size_profile())
    }

    pub(crate) fn shell_gap(&self) -> f32 {
        layout::shell_gap_with(&self.settings, self.size_profile())
    }

    pub(crate) fn widget_gap(&self) -> f32 {
        layout::widget_gap_with(&self.settings, self.size_profile())
    }

    pub(crate) fn request_window_snapshot_for_creation(&mut self) {
        if self.is_suspended() {
            return;
        }
        self.window_creation_signaled_at = Some(Instant::now());
        // The shell reports creation before the new HWND is enumerable (and
        // before UWP hosts get a title/AUMID), so the immediate scan normally
        // misses it. Arm a bounded chain of short follow-up scans instead of
        // waiting up to 800 ms for the poll. Overlapping events only restart
        // the chain, so bursts coalesce into one bounded set of scans.
        self.window_creation_follow_up.arm(false);
        self.sync_window_creation_timer();
        // Requests coalesce through `window_snapshot_in_flight`; a follow-up
        // that could not start yet is replayed via the dirty flag. A drag freezes
        // snapshots and replays the dirty scan once it ends.
        self.window_snapshot_dirty = true;
        self.request_window_snapshot(true);
    }

    /// Arms the single `TIMER_WINDOW_CREATION` one-shot for the pending
    /// follow-up delay, or kills it when the chain is finished/suspended.
    pub(crate) fn sync_window_creation_timer(&mut self) {
        let delay = if self.is_suspended() {
            None
        } else {
            layout::creation_follow_up_delay(self.window_creation_follow_up.attempt())
        };
        let Some(delay) = delay else {
            self.stop_window_creation_follow_up();
            return;
        };
        // SAFETY: `hwnd` is this dock's window; SetTimer replaces any pending
        // one-shot of this id, so the chain never stacks timers.
        unsafe {
            SetTimer(
                self.hwnd as HWND,
                TIMER_WINDOW_CREATION,
                u32::try_from(delay.as_millis()).unwrap_or(1).max(1),
                None,
            );
        }
    }

    /// Ends the creation follow-up chain and disarms its timer. The creation
    /// timestamp is dropped so the chain cannot later log a bogus latency.
    pub(crate) fn stop_window_creation_follow_up(&mut self) {
        self.window_creation_follow_up.reset();
        self.window_creation_signaled_at = None;
        // SAFETY: `hwnd` is this dock's window; killing an unarmed timer is a no-op.
        unsafe {
            let _ = KillTimer(self.hwnd as HWND, TIMER_WINDOW_CREATION);
        }
    }

    /// Called when a `TIMER_WINDOW_CREATION` follow-up scan ran: re-arms the
    /// next step of the chain, or disarms it after the last step.
    pub(crate) fn advance_window_creation_follow_up(&mut self) {
        self.window_creation_follow_up.on_snapshot();
        self.sync_window_creation_timer();
    }

    /// Called when a follow-up timer fired during a drag: re-arms the same step
    /// a bounded number of times so the drag cannot consume the chain.
    pub(crate) fn defer_window_creation_follow_up(&mut self) {
        if self.window_creation_follow_up.on_drag_deferred().is_none() {
            self.advance_window_creation_follow_up();
        } else {
            self.sync_window_creation_timer();
        }
    }

    /// Purges cached `EVENT_SYSTEM_ALERT` counts for slots that became foreground or
    /// closed, and resets icon retry backoff when a slot's identity improved.
    fn sync_slot_alerts_and_icon_retries(&mut self) {
        if let Ok(mut counts) = NOTIFICATION_COUNTS.lock() {
            for slot in &self.slots {
                if slot.is_foreground || slot.windows.is_empty() {
                    let real_exe = slot_real_exe_path(slot, &self.pins, &self.running_windows);
                    counts.retain(|(exe, _)| {
                        !exe.eq_ignore_ascii_case(&slot.launch_path)
                            && real_exe.is_none_or(|re| !exe.eq_ignore_ascii_case(re))
                            && !slot
                                .icon_candidates
                                .iter()
                                .any(|c| c.eq_ignore_ascii_case(exe))
                    });
                }
            }
        }
        for slot in &self.slots {
            if let Some(icon_key) = slot_icon_key(slot) {
                let should_clear = self
                    .icon_retries
                    .get(icon_key.as_ref())
                    .is_some_and(|retry| {
                        !retry.applies_to(&slot.icon_candidates, &slot.icon_source)
                    });
                if should_clear && self.icon_retries.remove(icon_key.as_ref()).is_some() {
                    self.icon_cache_epoch = self.icon_cache_epoch.wrapping_add(1);
                }
            }
        }
    }

    pub(crate) fn sync_slots(&mut self, animate_closes: bool) -> bool {
        if self.drag.is_some() || self.stack_drag.is_some() || self.widget_drag.is_some() {
            return false;
        }
        let now = Instant::now();
        // The UI thread never runs EnumWindows/OpenProcess. It only drains a
        // worker reply and starts one throttled request when none is in flight.
        let mut snapshot_received = false;
        if let Some(rx) = &self.window_snapshot_rx {
            match rx.try_recv() {
                Ok(windows) => {
                    snapshot_received = true;
                    let stable = stabilize_window_snapshot(
                        &self.window_inventory,
                        &self.window_snapshot_previous,
                        &windows,
                        tracked_window_is_live,
                    );
                    let inventory = if animate_closes {
                        let liveness = SnapshotLiveness::new(&windows, Some(now), now);
                        keep_graced_windows(
                            &self.window_inventory,
                            stable,
                            &self.window_hidden_since,
                            now,
                            |window| liveness.is_alive(window),
                            |hwnd| liveness.is_visible(hwnd),
                        )
                    } else {
                        stable
                    };
                    self.window_inventory = Arc::new(inventory);
                    self.window_snapshot_previous = windows;
                    self.last_window_snapshot = Some(now);
                    self.window_snapshot_in_flight = false;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.window_snapshot_in_flight = false;
                    self.window_snapshot_rx = None;
                    self.cancel_pending_show_desktop_snapshot();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut pruned_closed = false;
        if animate_closes {
            let liveness = SnapshotLiveness::new(
                &self.window_snapshot_previous,
                self.last_window_snapshot,
                now,
            );
            pruned_closed = prune_hidden_windows(
                Arc::make_mut(&mut self.window_inventory),
                &mut self.window_hidden_since,
                now,
                |window| liveness.is_alive(window),
                |hwnd| liveness.is_visible(hwnd),
            );
        } else {
            // A frozen reconcile neither prunes nor ages the grace windows.
            self.window_hidden_since.clear();
        }
        // Never feed a monitor-filtered projection back into snapshot stabilization.
        // A moved window must remain available to every dock's scope calculation.
        let tracked = std::mem::replace(
            &mut self.running_windows,
            dock_windows_for_monitor(
                &self.window_inventory,
                &self.settings,
                self.monitor.handle,
                self.all_monitors.len(),
            ),
        );
        if self.settings.current_desktop_only {
            let snapshot = &self.window_snapshot_previous;
            self.running_windows.retain(|window| {
                let in_snapshot = snapshot
                    .iter()
                    .any(|seen| seen.hwnd == window.hwnd && seen.pid == window.pid);
                tracker::is_on_current_desktop_cached(window.hwnd, window.pid, in_snapshot)
            });
        }
        if animate_closes {
            let aggregate = layout::aggregate_by_executable_path(&self.settings);
            let pruned_alive = tracked.iter().filter(|old| {
                !self
                    .window_inventory
                    .iter()
                    .any(|window| window.hwnd == old.hwnd)
                    && tracked_window_is_alive(old.hwnd, old.pid)
            });
            record_recently_closed(
                &mut self.recently_closed_keys,
                pruned_alive.map(|old| running_group_key(old, aggregate)),
                now,
            );
        }
        let urgent_snapshot = self.window_snapshot_dirty || pruned_closed;
        if !self.window_snapshot_in_flight
            && (urgent_snapshot
                || layout::window_snapshot_reconcile_due(self.last_window_snapshot, now))
        {
            let show_desktop_refresh = self.show_desktop_snapshot_pending.is_some()
                && self.show_desktop_snapshot_force_refresh;
            let queued = self.request_window_snapshot(urgent_snapshot);
            if show_desktop_refresh {
                if queued {
                    self.show_desktop_snapshot_force_refresh = false;
                } else {
                    self.cancel_pending_show_desktop_snapshot();
                }
            }
        }
        if snapshot_received {
            self.start_pending_show_desktop_after_snapshot();
        }
        // A worker snapshot may have been captured before the latest activation.
        // Read the live HWND on every reconciliation, even when reusing the cache.
        // SAFETY: GetForegroundWindow only reads the current foreground HWND.
        let foreground = unsafe { GetForegroundWindow() } as usize;
        refresh_foreground_flags(&mut self.running_windows, foreground);
        let running_only = light_strip_running_only(
            &self.settings,
            self.monitor.stable_id.as_deref(),
            self.light_strip,
        );
        let widgets_only = monitor_widgets_only(
            &self.settings,
            self.monitor.stable_id.as_deref(),
            self.is_secondary,
        );
        // The slot list is a fixpoint of the inputs digested below: with every
        // input unchanged and no animation pending, rebuilding would reproduce
        // `self.slots` exactly. Keep the existing list (its allocations and its
        // in-place badge/attention updates) instead of re-deriving it.
        let signature = slot_build_signature(
            &self.pins,
            &self.running_windows,
            &self.settings,
            running_only,
            widgets_only,
            animate_closes,
        );
        let reusable = self.slot_build_signature == Some(signature)
            && self.slots.iter().all(|slot| {
                slot.open_started.is_none()
                    && slot.close_started.is_none()
                    && slot.bounce_started.is_none()
                    && slot.attention_started.is_none()
            });
        let mut changed = false;
        if !reusable {
            let mut next = build_dock_slots(
                &self.pins,
                &self.running_windows,
                Some(&self.slots),
                &self.settings,
                running_only,
                widgets_only,
            );
            restore_recently_closed(&self.slots, &mut next, &self.recently_closed_keys, now);
            // DComp close motion does not use the reference UI's client-area animation APIs, so the
            // OS `SPI_GETCLIENTAREAANIMATION` flag must not veto it (it is frequently
            // off in VMs / battery-saver even when the in-app toggle is on).
            if animate_closes && self.animations_effective() {
                keep_closing_slots(
                    &self.slots,
                    &mut next,
                    Instant::now(),
                    tracked_window_is_visible,
                );
            }
            let len_changed = next.len() != self.slots.len();
            let layout_changed = slot_layout_changed(&next, &self.slots);
            // Detect indicator changes independently of structural changes: an earlier
            // changed slot (or a changed length) must not short-circuit the animation wake.
            let indicator_or_state_changed = next.iter().zip(&self.slots).any(|(a, b)| {
                a.is_foreground != b.is_foreground
                    || a.windows.is_empty() != b.windows.is_empty()
                    || a.attention_lit() != b.attention_lit()
            });
            changed = layout_changed || indicator_or_state_changed;
            // The new layout is computed once; the displayed strip reflows into it
            // (pinned slots leave at once, so their neighbours glide instead).
            let reflow = if layout_changed {
                self.reflow_snapshot()
            } else {
                None
            };
            self.slots = next;
            self.slot_build_signature = Some(signature);
            if len_changed
                && let Some(signaled) = self.window_creation_signaled_at.take()
                && self
                    .slots
                    .iter()
                    .any(|slot| !slot.windows.is_empty() && slot.close_started.is_none())
            {
                // Creation to dock-state latency. DEBUG only (`OT_VERBOSE_LOG=1`) so
                // the 100 ms target is measurable in a live session; one call per new
                // window.
                let elapsed_ms = opentaskbar_core::log::elapsed_ms(signaled);
                opentaskbar_core::log::debug(format!(
                    "dock.window_created elapsed_ms={elapsed_ms} slots={} windows={}",
                    self.slots.len(),
                    self.running_windows.len()
                ));
            }
            if len_changed {
                self.rebuild_visual_tree();
                self.sync_window_bounds();
            }
            self.finish_reflow(reflow);
            if changed {
                // The slot set was replaced above: geometry consumed by hit
                // testing may have moved. A length change already invalidated
                // through `rebuild_visual_tree`.
                self.invalidate_layout();
                // A window set / foreground change is a genuine shell change: request
                // one overlap rescan (still gated by the 1 s minimum interval).
                self.overlap_dirty = true;
                self.update_hovered_index_from_mouse();
                self.sync_preview_hover();
            }
            if len_changed
                || indicator_or_state_changed
                || self.slots.iter().any(|slot| {
                    slot.close_started.is_some()
                        || slot.open_started.is_some()
                        || slot.attention_started.is_some()
                })
            {
                self.ensure_animation();
            }
            if animate_closes && (pruned_closed || len_changed) {
                self.window_close_fast_until = Some(now + WINDOW_CLOSE_FAST_HOLD);
            }
        }
        self.sync_slot_alerts_and_icon_retries();
        self.sync_window_close_timer();
        changed |= self.sync_icon_styles();
        self.request_missing_icons();
        self.prune_icon_surfaces();
        changed
    }

    /// Identity of every input [`Self::prune_icon_surfaces`] keeps cache entries
    /// for, plus the cache epoch. An equal revision means the same keep set over
    /// the same cache contents, so pruning again could remove nothing. Keep the
    /// hashed fields in sync with the keep sources below and with
    /// `slot_icon_key`/`group_member_icon_key`.
    fn icon_prune_revision(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.icon_cache_epoch.hash(&mut hasher);
        for slot in &self.slots {
            slot.key.hash(&mut hasher);
            slot.pinned.hash(&mut hasher);
            slot.aumid.hash(&mut hasher);
            slot.icon_source.hash(&mut hasher);
            slot.icon_candidates.hash(&mut hasher);
            slot.rep_hwnd.hash(&mut hasher);
            slot.group_index.hash(&mut hasher);
            slot.secondary_icon_source.hash(&mut hasher);
            for member in slot.group_members.iter().skip(1).take(3) {
                member.aumid.hash(&mut hasher);
                member.icon_source.hash(&mut hasher);
                member.icon_candidates.hash(&mut hasher);
                member.rep_hwnd.hash(&mut hasher);
            }
        }
        self.settings.user_pinned_background_apps.hash(&mut hasher);
        for stack in &self.stack_visuals {
            stack.path.hash(&mut hasher);
        }
        // Order-independent fingerprint of the in-flight set.
        let mut in_flight = 0u64;
        for key in &self.in_flight_icons {
            let mut item = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut item);
            in_flight ^= item.finish();
        }
        in_flight.hash(&mut hasher);
        hasher.finish()
    }

    /// Drops DComp surfaces and retry records for icons that are no longer active.
    /// Without this, the cache grows with every icon source ever seen (each surface is
    /// 64×64 BGRA ≈ 16 KiB of VRAM).
    pub(crate) fn prune_icon_surfaces(&mut self) {
        let revision = self.icon_prune_revision();
        if self.last_icon_prune == Some(revision) {
            return;
        }
        self.last_icon_prune = Some(revision);
        let slot_icon_keys: Vec<String> = self
            .slots
            .iter()
            .filter_map(|slot| slot_icon_key(slot).map(Cow::into_owned))
            .collect();
        let member_keys: Vec<String> = self
            .slots
            .iter()
            .flat_map(|slot| slot.group_members.iter().skip(1).take(3))
            .filter_map(|member| group_member_icon_key(member).map(Cow::into_owned))
            .collect();
        let live_tray_keys: Vec<String> = self
            .settings
            .user_pinned_background_apps
            .iter()
            .map(|pin| tray::live_pin_surface_key(pin))
            .collect();
        let keep: HashSet<&str> = slot_icon_keys
            .iter()
            .map(String::as_str)
            .chain(
                self.slots
                    .iter()
                    .filter_map(|slot| slot.secondary_icon_source.as_deref()),
            )
            .chain(member_keys.iter().map(String::as_str))
            .chain(live_tray_keys.iter().map(String::as_str))
            .chain(
                self.settings
                    .user_pinned_background_apps
                    .iter()
                    .map(String::as_str),
            )
            .chain(self.stack_visuals.iter().map(|sv| sv.path.as_str()))
            .chain(self.in_flight_icons.iter().map(String::as_str))
            .collect();
        let before = self.icon_surfaces.len() + self.icon_retries.len();
        self.icon_surfaces
            .retain(|source, _| keep.contains(source.as_str()));
        self.icon_retries
            .retain(|source, _| keep.contains(source.as_str()));
        if self.icon_surfaces.len() + self.icon_retries.len() != before {
            // The maps changed outside the hashed inputs; re-run once more
            // before the gate can close again.
            self.icon_cache_epoch = self.icon_cache_epoch.wrapping_add(1);
        }
    }

    pub(crate) fn sync_window_bounds(&mut self) {
        self.invalidate_layout();
        // Feed the live resting content width (dynamic widget widths, stacks,
        // plus any growing widget width transition reserve) into the window
        // sizing so the HWND always holds the whole resting strip without
        // per-frame SetWindowPos churn mid-animation.
        let live = self.rest_content_width_at(Instant::now()) + self.widget_width_anim_reserve();
        self.effective.live_rest_content_dips = Some(live);
        if self.edit.active() {
            self.choose_done_layout();
        }
        self.effective.edit_reserve_dips = self.edit_window_reserve();
        self.hover_rest_sm = None;
        let rect = self.window_rect_for_layout();
        if self.last_window_rect != Some(rect) {
            self.last_window_rect = Some(rect);
            win32::reposition_dock_window(self.hwnd, rect.0, rect.1, rect.2, rect.3);
        }
        if layout::split_island_capsule(&self.settings) {
            let max = self.compute_rest_scroll_metrics(Instant::now()).max_scroll;
            if self.split_capsule_scroll_limit != Some(max) {
                let target = layout::split_capsule_scroll_target(
                    self.split_capsule_scroll_limit,
                    max,
                    self.scroll_target,
                );
                self.split_capsule_scroll_limit = Some(max);
                self.scroll_offset = target;
                self.scroll_target = target;
            }
        } else {
            self.split_capsule_scroll_limit = None;
        }
        self.refresh_shell_button_anchors();
    }

    pub(crate) fn window_rect_for_layout(&self) -> (i32, i32, i32, i32) {
        let (x, y, w, h) = compute_window_rect_with(
            &self.settings,
            self.slots.len(),
            &self.monitor,
            &self.effective,
        );
        (x, y, w, h)
    }

    pub(crate) fn window_dips_for_layout(&self) -> (f32, f32) {
        if layout::is_vertical(effective_edge(&self.settings)) {
            let profile = self.size_profile();
            let cross = if magnification_expands_dock(&self.settings) {
                profile.shelf
            } else {
                profile.shelf + layout::HEADROOM_DIPS
            };
            let max_main = (self.mon_h_dips() - 24.0).max(1.0);
            let natural_main = self.effective.live_rest_content_dips.unwrap_or_else(|| {
                layout::side_dock_height_dips(
                    self.slots.len() + 3,
                    profile.cell + self.slot_gap(),
                    22.0,
                    self.settings.show_desktop_button,
                    max_main,
                )
            });
            let main = side_dock_main_dips(
                layout::themed_full_width_active(&self.settings),
                self.settings.dock_custom_width_dips,
                natural_main,
                max_main,
            );
            // Done grows the dock past a custom length, up to the monitor.
            let main = (main + self.effective.edit_reserve_dips).min(max_main.max(main));
            return (cross, main);
        }
        let mon_w = self.mon_w_dips();
        let (w, h) = self.effective.window_dips(
            &self.settings,
            &self.icon_animations,
            self.slots.len(),
            mon_w,
            self.dpi,
        );
        if layout::themed_full_width_active(&self.settings) {
            (mon_w, h)
        } else {
            (w, h)
        }
    }

    pub(crate) fn mon_w_dips(&self) -> f32 {
        self.effective
            .dock_area_size(&self.settings, &self.monitor)
            .0 as f32
            / self.dpi
    }

    pub(crate) fn mon_h_dips(&self) -> f32 {
        self.effective
            .dock_area_size(&self.settings, &self.monitor)
            .1 as f32
            / self.dpi
    }

    /// Part of this dock's display it is placed in, clear of a native taskbar.
    pub(crate) fn dock_area(&self) -> std::borrow::Cow<'_, MonitorInfo> {
        self.effective.dock_area(&self.settings, &self.monitor)
    }

    pub(crate) fn island_separation(&self, apps_w: f32) -> Option<(f32, f32)> {
        let trailing_start = layout::start_strip_group(&self.settings)
            != layout::StartStripGroup::Head
            && is_shell_button_visible(&self.settings, ShellButton::Start);
        layout::island_separation(
            &self.settings,
            apps_w > 0.0 || shell_lead_width_with(&self.settings, self.size_profile()) > 0.0,
            !self.widget_visuals.is_empty()
                || self.live_trail_section_width() > 0.0
                || trailing_start,
        )
    }

    pub(crate) fn widget_start_x(&self, sm: &ScrollMetrics, apps_w: f32) -> f32 {
        layout::widget_strip_start(
            sm.apps_start_x + apps_w,
            apps_w > 0.0,
            self.island_separation(apps_w),
        ) + sm.widgets_shift
    }

    pub(crate) fn shell_island_spans(
        &self,
        sm: &ScrollMetrics,
        pill: DipRect,
        apps_w: f32,
        cells: &[layout::PlacedCell],
    ) -> ((f32, f32), Option<(f32, f32)>) {
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let separation = self.island_separation(apps_w);
        let apps_end = if separation.is_some() {
            let count = self.slots.len() + self.stack_visuals.len();
            cells
                .get(count.wrapping_sub(1))
                .map_or(sm.apps_start_x + apps_w, |cell| axis.main_span(cell.rect).1)
        } else {
            sm.apps_start_x + apps_w
        };
        let (main_start, main_end) = axis.main_span(pill);
        layout::split_island_spans(
            (main_start, main_end),
            (sm.shell_start_x, apps_end, sm.right_anchor_x),
            separation,
        )
    }

    pub(crate) fn live_widgets_strip_width(&self, has_apps: bool) -> f32 {
        if self.widget_visuals.is_empty() {
            return 0.0;
        }
        let gap_before = if has_apps && self.island_separation(1.0).is_none() {
            8.0
        } else {
            0.0
        };
        let gap = self.widget_gap();
        let cards_w: f32 = self
            .widget_visuals
            .iter()
            .map(|wv| self.widget_main_size(wv) + gap)
            .sum();
        gap_before + cards_w - self.removal_gap(gap_before, gap)
    }

    pub(crate) fn live_trail_section_width(&self) -> f32 {
        let base_w = base_trail_width_with(&self.settings, self.size_profile());
        if base_w > 0.0 {
            let pins = if self.settings.show_tray_button {
                self.tray_pin_visuals.len()
            } else {
                0
            };
            let pins_w = pins as f32 * tray_pin_cell(self.size_profile().cell);
            base_w + pins_w
        } else {
            0.0
        }
    }

    fn live_widgets_section_width(&self, apps_w: f32) -> f32 {
        let group = layout::start_strip_group(&self.settings);
        let start_w = if is_shell_button_visible(&self.settings, ShellButton::Start) {
            self.size_profile().cell + self.widget_gap()
        } else {
            0.0
        };
        let reserve = layout::split_island_clearance(self.island_separation(apps_w)).unwrap_or(0.0);
        reserve + self.live_widgets_strip_width(apps_w > 0.0) + self.live_trail_section_width()
            - self.inline_tray_slack()
            + match group {
                layout::StartStripGroup::Head => 0.0,
                layout::StartStripGroup::AfterApps | layout::StartStripGroup::InWidgets => start_w,
            }
    }

    pub(crate) fn live_pill_geometry(&self) -> (f32, f32, f32, f32) {
        self.live_pill_geometry_at(Instant::now())
    }

    pub(crate) fn live_pill_geometry_at(&self, now: Instant) -> (f32, f32, f32, f32) {
        self.pill_geometry_impl(now, false)
    }

    /// Pill geometry with every slot at rest (scale 1, no fixed-point shift).
    pub(crate) fn rest_pill_geometry_at(&self, now: Instant) -> (f32, f32, f32, f32) {
        self.pill_geometry_impl(now, true)
    }

    /// Resting content strip width including both viewport insets. This is the
    /// exact width the pill needs so `compute_scroll_metrics` reports no
    /// overflow at rest (P0-4: the old pill was 2 DIP short of its viewport).
    pub(crate) fn rest_content_width_at(&self, now: Instant) -> f32 {
        let apps_w = self.app_strip_width_at(now, true);
        self.frame_layout(apps_w).content(apps_w)
    }

    fn frame_layout(&self, apps_w: f32) -> FrameLayout<'_> {
        FrameLayout {
            settings: &self.settings,
            effective: &self.effective,
            window: self.window_dips_for_layout(),
            known_growth: None,
            mon_w: self.mon_w_dips(),
            reserve: self.edit.reserve_dips(),
            scroll_offset: self.scroll_offset,
            shell_w: shell_lead_width_with(&self.settings, self.size_profile()),
            widgets_w: self.live_widgets_section_width(apps_w),
            edge_pad: layout::content_edge_pad(&self.settings),
        }
    }

    pub(crate) fn frame_geometry(&self, now: Instant, scratch: &mut FrameScratch) -> FrameGeometry {
        let frame = self.measure_frame(now, &mut scratch.widths, None);
        self.place_frame_cells(&frame, &scratch.widths, &mut scratch.placed_cells);
        frame
    }

    // Measure without placing cells until a frame is actually submitted.
    pub(super) fn prepare_frame(&mut self, now: Instant, growth: Option<f32>) -> FrameGeometry {
        crate::dock::dcomp::counters::record(
            crate::dock::dcomp::counters::Counter::LayoutCalculated,
        );
        let mut widths = std::mem::take(&mut self.frame_scratch.widths);
        let frame = self.measure_frame(now, &mut widths, growth);
        self.frame_scratch.widths = widths;
        self.frame_scratch.placed_cells.clear();
        frame
    }

    fn measure_frame(
        &self,
        now: Instant,
        widths: &mut Vec<f32>,
        growth: Option<f32>,
    ) -> FrameGeometry {
        // The widget lead gap depends only on whether the app strip is nonempty.
        let has_apps = !self.stack_visuals.is_empty()
            || self
                .slots
                .iter()
                .any(|slot| slot.layout_fraction(now) > 0.0);
        let mut layout = self.frame_layout(if has_apps { 1.0 } else { 0.0 });
        layout.known_growth = growth;
        layout.measure(
            now,
            self.slots.iter().map(|slot| slot.layout_fraction(now)),
            self.icon_scales(),
            self.stack_visuals.len(),
            widths,
            |pill| self.reflow_pill_geometry(pill),
        )
    }

    fn icon_scales(&self) -> impl Iterator<Item = f32> + Clone {
        self.slots
            .iter()
            .map(|slot| slot.scale)
            .chain(self.stack_visuals.iter().map(|stack| stack.scale))
    }

    /// Live (or resting) pill geometry. While a shrink reflows, the live pill
    /// keeps its displayed extent about the same center; cells, clips, glass
    /// and hit tests all read this one geometry, so they move together.
    pub(crate) fn pill_geometry_impl(&self, now: Instant, resting: bool) -> (f32, f32, f32, f32) {
        let natural = self.natural_pill_geometry(now, resting);
        if resting {
            natural
        } else {
            self.reflow_pill_geometry(natural)
        }
    }

    /// Pill geometry of the computed layout, without any reflow.
    pub(crate) fn natural_pill_geometry(
        &self,
        now: Instant,
        resting: bool,
    ) -> (f32, f32, f32, f32) {
        let apps_w = self.app_strip_width_at(now, resting);
        let layout = self.frame_layout(apps_w);
        layout.pill(layout.content(apps_w))
    }

    fn strip_widths_at(&self, now: Instant, widths: &[f32]) -> (f32, f32) {
        strip_widths(
            self.slots.iter().map(|slot| slot.layout_fraction(now)),
            self.stack_visuals.len(),
            widths,
            self.size_profile().cell,
            self.slot_gap(),
            self.widget_gap(),
        )
    }

    /// Borrow the reusable slot-width buffer. The buffer is taken out of the
    /// cell for the guard's lifetime, so a nested live measurement gets its own
    /// fresh buffer instead of a double borrow; drop returns the larger one.
    /// The taken buffer is always empty, so stale widths can never leak in.
    fn width_scratch(&self) -> WidthScratch<'_> {
        let mut widths = std::mem::take(&mut *self.width_scratch.borrow_mut());
        widths.clear();
        WidthScratch {
            cell: &self.width_scratch,
            widths,
        }
    }

    /// [`Self::width_scratch`] filled with per-slot live widths (empty at rest
    /// or when nothing is magnified).
    fn live_widths_scratch(&self, now: Instant, resting: bool) -> WidthScratch<'_> {
        let mut scratch = self.width_scratch();
        if !resting {
            self.live_widths(now, &mut scratch.widths);
        }
        scratch
    }

    fn app_strip_width_at(&self, now: Instant, resting: bool) -> f32 {
        let widths = self.live_widths_scratch(now, resting);
        (self.strip_widths_at(now, &widths.widths).1 - self.app_or_stack_removal_gap()).max(0.0)
    }

    fn fisheye_growth_available(&self, now: Instant) -> f32 {
        if !fisheye_enabled(&self.settings)
            || !magnification_expands_dock(&self.settings)
            || layout::is_vertical(effective_edge(&self.settings))
            || (self.slots.is_empty() && self.stack_visuals.is_empty())
        {
            return 0.0;
        }
        let apps_w = self.app_strip_width_at(now, true);
        let layout = self.frame_layout(apps_w);
        layout.growth(layout.content(apps_w))
    }

    /// The hover session's expansion budget, computed once per frame.
    fn fisheye_budget(&self, growth: f32) -> layout::ExpansionBudget {
        let profile = self.size_profile();
        let cell = profile.cell + self.slot_gap();
        capture_expansion_budget(
            cell,
            profile.icon,
            profile_max_scale_with_animations(&self.settings, &self.icon_animations),
            growth,
            0.0,
            0.0,
            self.session_max_scale,
        )
    }

    fn live_widths(&self, now: Instant, widths: &mut Vec<f32>) {
        layout::expanded_widths(widths, self.icon_scales(), self.size_profile().cell, || {
            self.fisheye_growth_available(now)
        });
    }

    pub(crate) fn slot_lift(&self, scale: f32, pill_top: f32, pill_h: f32) -> f32 {
        if scale <= 1.001 {
            return 0.0;
        }
        let max_scale = profile_max_scale_with_animations(&self.settings, &self.icon_animations)
            .min(self.session_max_scale);
        self.icon_lift(scale, max_scale, pill_top, pill_h)
    }

    pub(crate) fn icon_lift(&self, scale: f32, max_scale: f32, pill_top: f32, pill_h: f32) -> f32 {
        if scale <= 1.001 || layout::is_vertical(effective_edge(&self.settings)) {
            return 0.0;
        }
        let profile = self.size_profile();
        super::frame::icon_lift(
            &self.settings,
            &self.icon_animations,
            profile.icon,
            scale,
            max_scale,
            (pill_top, pill_h),
        )
    }

    /// Same as `live_scroll_metrics`, but reuses pill geometry the caller has already computed.
    pub(crate) fn scroll_metrics_for_pill_at(
        &self,
        pill: DipRect,
        now: Instant,
        resting: bool,
    ) -> ScrollMetrics {
        let apps_w = self.app_strip_width_at(now, resting);
        self.frame_layout(apps_w).scroll(pill, apps_w)
    }

    pub(crate) fn live_scroll_metrics(&self) -> ScrollMetrics {
        let mut widths = self.width_scratch();
        self.measure_frame(Instant::now(), &mut widths.widths, None)
            .scroll
    }

    /// Unmagnified layout (P0-3/P1-5): fisheye targets, hover index, keyboard
    /// focus and Start/preview anchors all read slot centers from here. The
    /// value frozen at the start of a hover session is reused while it still
    /// matches the current scroll offset, so rest centers cannot drift mid-hover.
    pub(crate) fn rest_scroll_metrics(&self) -> ScrollMetrics {
        if let Some(sm) = self.hover_rest_sm
            && (sm.offset - self.scroll_offset.clamp(0.0, sm.max_scroll)).abs() < 0.01
        {
            return sm;
        }
        self.compute_rest_scroll_metrics(Instant::now())
    }

    pub(crate) fn compute_rest_scroll_metrics(&self, now: Instant) -> ScrollMetrics {
        let (left, top, width, height) = self.rest_pill_geometry_at(now);
        self.scroll_metrics_for_pill_at((left, top, left + width, top + height), now, true)
    }

    /// Freezes the resting layout for the hover session that is starting.
    pub(crate) fn begin_hover_session(&mut self) {
        if self.hover_rest_sm.is_none() {
            self.hover_rest_sm = Some(self.compute_rest_scroll_metrics(Instant::now()));
        }
    }

    /// A single ordered content geometry is shared by render, hit-test and
    /// drag targeting. The existing settings order also preserves hidden items.
    pub(crate) fn content_cells(
        &self,
        sm: &ScrollMetrics,
        pill_top: f32,
        pill_h: f32,
        now: Instant,
        resting: bool,
    ) -> Vec<layout::ContentCell> {
        use layout::{ContentCell, ContentItem};

        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (pill_left, _, pill_w, _) = self.pill_geometry_impl(now, resting);
        let pill = (pill_left, pill_top, pill_left + pill_w, pill_top + pill_h);
        let (cross_start, cross_end) = axis.cross_span(pill);
        let base = self.size_profile().cell;
        let gap = self.slot_gap();
        let widget_gap = self.widget_gap();
        let widths = self.live_widths_scratch(now, resting);
        let (apps_only, apps_w) = self.strip_widths_at(now, &widths.widths);
        let mut cells = Vec::with_capacity(
            self.slots.len() + self.stack_visuals.len() + self.widget_visuals.len() + 2,
        );
        let mut cursor = sm.apps_start_x;
        for (index, slot) in self.slots.iter().enumerate() {
            let width = widths.widths.get(index).copied().unwrap_or(base);
            let fraction = slot.layout_fraction(now);
            cells.push(ContentCell {
                item: ContentItem::App(index),
                token: slot.key.clone(),
                rect: axis.rect(cursor, cross_start, cursor + width * fraction, cross_end),
                axis,
            });
            cursor += (width + gap) * fraction;
        }
        cursor = sm.apps_start_x + apps_only;
        if !self.slots.is_empty() {
            cursor += widget_gap;
        }
        let inset = layout::cell_inset_dips(cross_end - cross_start);
        for (index, stack) in self.stack_visuals.iter().enumerate() {
            let width = widths
                .widths
                .get(self.slots.len() + index)
                .copied()
                .unwrap_or(base);
            cells.push(ContentCell {
                item: ContentItem::Stack(index),
                token: stack.order_token.clone(),
                rect: axis.rect(
                    cursor,
                    cross_start + inset,
                    cursor + width,
                    cross_end - inset,
                ),
                axis,
            });
            cursor += width + widget_gap;
        }
        let widgets = self.widget_rects_in(
            sm,
            (apps_w, pill),
            self.widget_visuals.iter().map(|wv| wv.width_dips),
        );
        let widget_start = cells.len();
        for (index, (widget, rect)) in self.widget_visuals.iter().zip(widgets).enumerate() {
            cells.push(ContentCell {
                item: ContentItem::Widget(index),
                token: widget.order_token.clone(),
                rect,
                axis,
            });
        }
        if layout::start_strip_group(&self.settings) == layout::StartStripGroup::InWidgets
            && is_shell_button_visible(&self.settings, ShellButton::Start)
        {
            let index =
                layout::resolved_start_widget_index(&self.settings, self.widget_visuals.len());
            let left = self.widget_start_x(sm, apps_w)
                + self
                    .widget_visuals
                    .iter()
                    .take(index)
                    .map(|wv| self.widget_main_size(wv) + widget_gap)
                    .sum::<f32>();
            cells.insert(
                widget_start + index,
                ContentCell {
                    item: ContentItem::Start,
                    token: "start".to_owned(),
                    rect: axis.rect(left, cross_start, left + base, cross_end),
                    axis,
                },
            );
        }
        if self.settings.show_tray_button {
            let left = cells[widget_start..]
                .last()
                .map_or(self.widget_start_x(sm, apps_w), |cell| {
                    cell.axis.main_span(cell.rect).1 + widget_gap
                });
            cells.push(ContentCell {
                item: ContentItem::Tray,
                token: layout::TRAY_GROUP_TOKEN.to_owned(),
                rect: axis.rect(left, cross_start, left + self.tray_group_width(), cross_end),
                axis,
            });
        }
        let order = self
            .content_order_drag
            .as_ref()
            .and_then(|drag| drag.preview.as_deref())
            .unwrap_or(&self.settings.dock_item_order);
        self.content_order_cache
            .borrow_mut()
            .place(&mut cells, order);
        self.close_widget_gap(&mut cells);
        // Left last, the group keeps its classic trailing place behind the
        // divider; moved among the widgets, it packs like a widget chip.
        if let Some(last) = cells.last_mut()
            && last.item == ContentItem::Tray
        {
            let right = self.trailing_tray_right(sm);
            let (main_start, main_end) = axis.main_span(last.rect);
            let (cross_start, cross_end) = axis.cross_span(last.rect);
            let main_size = main_end - main_start;
            last.rect = axis.rect(right - main_size, cross_start, right, cross_end);
        }
        cells
    }

    /// Geometry-only variant of `content_cells` for per-frame rendering,
    /// fisheye target computation and pointer hit-testing. Reuses `out` and
    /// avoids cloning any token strings on cache hit.
    pub(crate) fn placed_content_cells_into(
        &self,
        out: &mut Vec<layout::PlacedCell>,
        sm: &ScrollMetrics,
        pill_top: f32,
        pill_h: f32,
        now: Instant,
        resting: bool,
    ) {
        let widths = self.live_widths_scratch(now, resting);
        let (apps_only, apps_w) = self.strip_widths_at(now, &widths.widths);
        let layout = self.frame_layout(apps_w);
        let natural = layout.pill(layout.content(apps_w));
        let (left, _, w, _) = if resting {
            natural
        } else {
            self.reflow_pill_geometry(natural)
        };
        let frame = FrameGeometry {
            now,
            growth: None,
            window: layout.window,
            pill: (left, pill_top, w, pill_h),
            scroll: *sm,
            apps_only,
            apps_w,
        };
        self.place_frame_cells(&frame, &widths.widths, out);
    }

    pub(crate) fn place_frame_cells(
        &self,
        frame: &FrameGeometry,
        widths: &[f32],
        out: &mut Vec<layout::PlacedCell>,
    ) {
        use layout::{ContentItem, PlacedCell};
        let sm = &frame.scroll;
        let pill = frame.rect();
        let apps_w = frame.apps_w;
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (cross_start, cross_end) = axis.cross_span(pill);
        let base = self.size_profile().cell;
        let widget_gap = self.widget_gap();
        let cap = self.slots.len() + self.stack_visuals.len() + self.widget_visuals.len() + 2;
        out.clear();
        out.reserve(cap);
        frame.place_icons_with_profile(
            out,
            widths,
            self.slots
                .iter()
                .map(|slot| slot.layout_fraction(frame.now)),
            self.stack_visuals.len(),
            &self.settings,
            self.size_profile(),
            base,
        );
        let widgets = self.widget_rects_in(
            sm,
            (apps_w, pill),
            self.widget_visuals.iter().map(|wv| wv.width_dips),
        );
        let widget_start = out.len();
        for (index, rect) in widgets.enumerate() {
            out.push(PlacedCell {
                item: ContentItem::Widget(index),
                rect,
                axis,
            });
        }
        if layout::start_strip_group(&self.settings) == layout::StartStripGroup::InWidgets
            && is_shell_button_visible(&self.settings, ShellButton::Start)
        {
            let index =
                layout::resolved_start_widget_index(&self.settings, self.widget_visuals.len());
            let left = self.widget_start_x(sm, apps_w)
                + self
                    .widget_visuals
                    .iter()
                    .take(index)
                    .map(|wv| self.widget_main_size(wv) + widget_gap)
                    .sum::<f32>();
            out.insert(
                widget_start + index,
                PlacedCell {
                    item: ContentItem::Start,
                    rect: axis.rect(left, cross_start, left + base, cross_end),
                    axis,
                },
            );
        }
        if self.settings.show_tray_button {
            let left = out[widget_start..]
                .last()
                .map_or(self.widget_start_x(sm, apps_w), |cell| {
                    cell.axis.main_span(cell.rect).1 + widget_gap
                });
            out.push(PlacedCell {
                item: ContentItem::Tray,
                rect: axis.rect(left, cross_start, left + self.tray_group_width(), cross_end),
                axis,
            });
        }
        let order = self
            .content_order_drag
            .as_ref()
            .and_then(|drag| drag.preview.as_deref())
            .unwrap_or(&self.settings.dock_item_order);
        self.content_order_cache
            .borrow_mut()
            .place_by_token(out, order, |_, item| match item {
                ContentItem::App(i) => &self.slots[i].key,
                ContentItem::Stack(i) => &self.stack_visuals[i].order_token,
                ContentItem::Widget(i) => &self.widget_visuals[i].order_token,
                ContentItem::Start => "start",
                ContentItem::Tray => layout::TRAY_GROUP_TOKEN,
            });
        self.close_widget_gap_placed(out);
        if let Some(last) = out.last_mut()
            && last.item == ContentItem::Tray
        {
            let right = self.trailing_tray_right(sm);
            let (main_start, main_end) = axis.main_span(last.rect);
            let (cross_start, cross_end) = axis.cross_span(last.rect);
            let main_size = main_end - main_start;
            last.rect = axis.rect(right - main_size, cross_start, right, cross_end);
        }
    }

    pub(crate) fn widget_main_size(&self, widget: &WidgetVisual) -> f32 {
        if layout::is_vertical(effective_edge(&self.settings)) {
            60.0
        } else {
            widget.width_dips
        }
    }

    /// Width of the background-apps group: the pinned tray icons and the gap
    /// before the tray button, then the button itself.
    pub(crate) fn tray_group_width(&self) -> f32 {
        let base = self.size_profile().cell;
        let pins = self.tray_pin_visuals.len();
        if pins == 0 {
            base
        } else {
            base + self.widget_gap() + pins as f32 * tray_pin_cell(base)
        }
    }

    /// Right edge of the tray button in its trailing place, left of the bin.
    fn trailing_tray_right(&self, sm: &ScrollMetrics) -> f32 {
        if self.settings.show_recycle_bin {
            sm.right_anchor_x - self.size_profile().cell - self.widget_gap()
        } else {
            sm.right_anchor_x
        }
    }

    /// Tray button rect for drawing, hits and the Control Center anchor. The
    /// pinned tray icons sit to its left; an active drag follows the pointer.
    pub(crate) fn tray_button_rect_in(
        &self,
        cells: &[layout::PlacedCell],
        pill: DipRect,
    ) -> Option<DipRect> {
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (cross_start, cross_end) = axis.cross_span(pill);
        let drag_pose = self.tray_drag.filter(|drag| drag.active).map(|drag| {
            self.drag_pose(
                layout::ContentItem::Tray,
                drag.current_x,
                drag.grab_offset_x,
            )
        });
        let right = if let Some(pose) = drag_pose {
            pose.center + self.tray_group_width() * 0.5
        } else {
            let rect = cells
                .iter()
                .find(|cell| cell.item == layout::ContentItem::Tray)?
                .rect;
            axis.main_span(rect).1 + self.edit.tray_slide
        };
        let inset = layout::cell_inset_dips(cross_end - cross_start);
        // The lift spring raises the group on grab and lowers it as it lands.
        let lift = drag_pose
            .or_else(|| self.landing_pose(layout::ContentItem::Tray))
            .map_or(0.0, |pose| {
                edit_mode::EDIT_LIFT_DIPS
                    * pose.lift
                    * layout::bounce_direction(effective_edge(&self.settings))
            });
        Some(axis.rect(
            right - self.size_profile().cell,
            cross_start + inset + lift,
            right,
            cross_end - inset + lift,
        ))
    }

    /// X of the trailing divider: before the background-apps group while it
    /// sits in its trailing place, otherwise before the Recycle Bin.
    pub(crate) fn trail_divider_x(
        &self,
        cells: &[layout::PlacedCell],
        sm: &ScrollMetrics,
    ) -> Option<f32> {
        let gap = self.widget_gap();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let left = match cells.last() {
            Some(cell) if cell.item == layout::ContentItem::Tray => {
                let (start, end) = axis.main_span(cell.rect);
                let tray_left = end - self.size_profile().cell;
                if self.tray_pin_visuals.is_empty() {
                    tray_left - gap
                } else {
                    // The group already starts at its first pinned icon.
                    start
                }
            }
            _ if self.settings.show_recycle_bin => {
                sm.right_anchor_x - self.size_profile().cell - gap
            }
            _ => return None,
        };
        Some(left - 5.0)
    }

    /// True while the background-apps group sits in its trailing place.
    /// Trailing-section width a background-apps group moved among the widgets
    /// no longer uses (its divider room and gap), so the widgets can reach the
    /// end edge instead of stopping short of it.
    fn inline_tray_slack(&self) -> f32 {
        if !self.settings.show_tray_button {
            return 0.0;
        }
        // Widget tokens are immutable until sync_widget_visuals rebuilds the strip.
        let saved = &self.settings.dock_item_order;
        let mut cache = self.tray_order_cache.borrow_mut();
        if cache.as_ref().is_none_or(|(order, _)| order != saved) {
            let trails = layout::tray_group_trails(
                saved,
                self.widget_visuals.iter().map(|w| &w.order_token),
            );
            *cache = Some((saved.clone(), trails));
        }
        if matches!(&*cache, Some((_, true))) {
            return 0.0;
        }
        drop(cache);
        let bin_trail = if self.settings.show_recycle_bin {
            self.size_profile().cell + self.widget_gap() + TRAIL_DIVIDER_ROOM_DIPS
        } else {
            0.0
        };
        (self.live_trail_section_width() - self.tray_group_width() - bin_trail).max(0.0)
    }

    pub(crate) fn slot_centers(&self, sm: &ScrollMetrics, resting: bool) -> Vec<f32> {
        let mut centers = vec![sm.apps_start_x; self.slots.len()];
        let now = Instant::now();
        let (_, top, _, height) = self.pill_geometry_impl(now, resting);
        let mut cells = Vec::new();
        self.placed_content_cells_into(&mut cells, sm, top, height, now, resting);
        for cell in cells {
            if let layout::ContentItem::App(index) = cell.item {
                centers[index] = cell.center();
            }
        }
        centers
    }

    pub(crate) fn scroll_content_item_into_view(&mut self, item: layout::ContentItem) {
        let now = Instant::now();
        let (pill_left, pill_top, pill_w, pill_h) = self.rest_pill_geometry_at(now);
        let sm = self.scroll_metrics_for_pill_at(
            (pill_left, pill_top, pill_left + pill_w, pill_top + pill_h),
            now,
            true,
        );
        let Some(cell) = self
            .content_cells(&sm, pill_top, pill_h, now, true)
            .into_iter()
            .find(|cell| cell.item == item)
        else {
            return;
        };
        let slide_x = self.content_item_slide_x(item);
        let (main_start, main_end) = cell.axis.main_span(cell.rect);
        let next = layout::scroll_offset_for_visible_rect(
            self.scroll_offset,
            sm.max_scroll,
            main_start + slide_x - layout::KEYBOARD_FOCUS_MARGIN_DIPS,
            main_end + slide_x + layout::KEYBOARD_FOCUS_MARGIN_DIPS,
            sm.vp_left,
            sm.vp_right,
        );
        if (next - self.scroll_offset).abs() <= 0.5 {
            return;
        }
        self.scroll_offset = next;
        self.scroll_target = next;
        self.scroll_pan = None;
        self.hover_rest_sm = None;
    }

    /// Current horizontal/vertical main-axis span `(start, end)` of the live pill.
    #[inline]
    pub(crate) fn live_pill_main_span(&self) -> (f32, f32) {
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        axis.main_span((pill_left, pill_top, pill_left + pill_w, pill_top + pill_h))
    }

    /// Converts a physical client pointer `(mx, my)` to its logical main-axis
    /// coordinate (involution across the live pill span for horizontal RTL docks).
    #[inline]
    pub(crate) fn logical_main_coordinate(&self, axis: layout::DockAxis, mx: f32, my: f32) -> f32 {
        let raw = axis.main_coordinate(mx, my);
        if layout::rtl_horizontal(axis) {
            let (pill_left, _, pill_w, _) = self.live_pill_geometry();
            axis.phys_main_x((pill_left, pill_left + pill_w), raw)
        } else {
            raw
        }
    }

    pub(crate) fn hit_scroll_button(&self, mx: f32, my: f32) -> Option<bool> {
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (cross_start, cross_end) =
            axis.cross_span((pill_left, pill_top, pill_left + pill_w, pill_top + pill_h));
        let main = axis.phys_main_x(
            (pill_left, pill_left + pill_w),
            axis.main_coordinate(mx, my),
        );
        let cross = if axis == layout::DockAxis::Vertical {
            mx
        } else {
            my
        };
        if cross < cross_start || cross > cross_end {
            return None;
        }
        let sm = self.live_scroll_metrics();
        if sm.can_scroll_left && main >= sm.vp_left && main <= sm.vp_left + SCROLL_EDGE_W_DIPS {
            return Some(false);
        }
        if sm.can_scroll_right && main >= sm.vp_right - SCROLL_EDGE_W_DIPS && main <= sm.vp_right {
            return Some(true);
        }
        None
    }

    pub(crate) fn scroll_by_step(&mut self, forward: bool) {
        let sm = self.live_scroll_metrics();
        if sm.max_scroll <= 0.5 {
            return;
        }
        let step = wheel_scroll_step(self.size_profile().cell, self.slot_gap());
        let base = if (self.scroll_offset - self.scroll_target).abs() > 1.0 {
            self.scroll_target
        } else {
            self.scroll_offset
        };
        let next = if forward { base + step } else { base - step };
        self.scroll_target = next.clamp(0.0, sm.max_scroll);
        self.ensure_animation();
    }

    pub(crate) fn hit_resize_edge(&self, mx: f32, my: f32) -> Option<ResizeEdge> {
        if layout::themed_full_width_active(&self.settings) {
            return None;
        }
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        if layout::is_vertical(effective_edge(&self.settings)) {
            if mx < pill_left || mx > pill_left + pill_w {
                return None;
            }
            if my >= pill_top - 2.0 && my <= pill_top + RESIZE_EDGE_DIPS {
                return Some(ResizeEdge::Top);
            }
            if my >= pill_top + pill_h - RESIZE_EDGE_DIPS && my <= pill_top + pill_h + 2.0 {
                return Some(ResizeEdge::Bottom);
            }
            return None;
        }
        if my < pill_top || my > pill_top + pill_h {
            return None;
        }
        if mx >= pill_left - 2.0 && mx <= pill_left + RESIZE_EDGE_DIPS {
            return Some(ResizeEdge::Left);
        }
        if mx >= pill_left + pill_w - RESIZE_EDGE_DIPS && mx <= pill_left + pill_w + 2.0 {
            return Some(ResizeEdge::Right);
        }
        None
    }

    pub(crate) fn live_slot_center_x(&self, idx: usize) -> f32 {
        let sm = self.live_scroll_metrics();
        self.slot_centers(&sm, false)
            .get(idx)
            .copied()
            .unwrap_or(sm.apps_start_x)
            + self.slots.get(idx).map_or(0.0, |slot| slot.slide_x)
    }

    /// Draw, hit-test and the Start anchor all resolve the same center. `End`
    /// places Start immediately before the trailing tray/bin group; `InWidgets`
    /// inserts it at `StartWidgetIndex` inside the widget strip.
    pub(crate) fn shell_center_x_in(&self, kind: ShellButton, sm: &ScrollMetrics) -> f32 {
        self.shell_center_x_with(kind, sm, false)
    }

    /// Same as `shell_center_x_in` for either resting or live content geometry.
    pub(crate) fn shell_center_x_with(
        &self,
        kind: ShellButton,
        sm: &ScrollMetrics,
        resting: bool,
    ) -> f32 {
        let mut cells = Vec::new();
        if kind == ShellButton::Start
            && layout::start_strip_group(&self.settings) != layout::StartStripGroup::Head
        {
            let now = Instant::now();
            let (_, top, _, height) = self.pill_geometry_impl(now, resting);
            self.placed_content_cells_into(&mut cells, sm, top, height, now, resting);
        }
        self.shell_center_in_cells(kind, sm, &cells)
    }

    pub(crate) fn shell_center_in_cells(
        &self,
        kind: ShellButton,
        sm: &ScrollMetrics,
        cells: &[layout::PlacedCell],
    ) -> f32 {
        let base = self.size_profile().cell;
        if !is_shell_button_visible(&self.settings, kind) {
            return sm.shell_start_x + base * 0.5;
        }
        let group = layout::start_strip_group(&self.settings);
        if kind == ShellButton::Start && group != layout::StartStripGroup::Head {
            match group {
                layout::StartStripGroup::AfterApps => {
                    // A background-apps group moved among the widgets takes
                    // its share of the trailing section with it.
                    let moved_tray = if self.settings.show_tray_button
                        && cells
                            .last()
                            .is_none_or(|cell| cell.item != layout::ContentItem::Tray)
                    {
                        self.tray_group_width() + self.widget_gap()
                    } else {
                        0.0
                    };
                    sm.right_anchor_x - self.live_trail_section_width() + moved_tray
                        - base * 0.5
                        - 2.0
                }
                layout::StartStripGroup::InWidgets => cells
                    .iter()
                    .find(|cell| cell.item == layout::ContentItem::Start)
                    .map_or(sm.apps_start_x + base * 0.5, layout::PlacedCell::center),
                layout::StartStripGroup::Head => sm.shell_start_x + base * 0.5,
            }
        } else {
            let slot = ShellButton::ALL
                .iter()
                .take_while(|&&k| k != kind)
                .filter(|&&k| is_lead_shell_button(&self.settings, k))
                .count();
            sm.shell_start_x + (slot as f32) * (base + self.shell_gap()) + base * 0.5
        }
    }

    pub(crate) fn widget_rects_in<I>(
        &self,
        sm: &ScrollMetrics,
        (apps_w, pill): (f32, DipRect),
        widths: I,
    ) -> impl Iterator<Item = DipRect> + use<I>
    where
        I: Iterator<Item = f32>,
    {
        let gap = self.widget_gap();
        let start_in_widgets = layout::start_strip_group(&self.settings)
            == layout::StartStripGroup::InWidgets
            && is_shell_button_visible(&self.settings, ShellButton::Start);
        let inserted_start = start_in_widgets.then(|| {
            (
                layout::resolved_start_widget_index(&self.settings, self.widget_visuals.len()),
                self.size_profile().cell + gap,
            )
        });
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (cross_start, cross_end) = axis.cross_span(pill);
        let vertical = axis == layout::DockAxis::Vertical;
        layout::widget_chip_rects_for_axis(
            axis,
            (
                self.widget_start_x(sm, apps_w),
                cross_start,
                cross_end - cross_start,
            ),
            if vertical {
                38.0
            } else {
                self.size_profile().cell
            },
            gap,
            inserted_start,
            self.dpi,
            widths.map(move |width| if vertical { 60.0 } else { width }),
        )
    }

    pub(crate) fn right_widget_rects_dips(
        &self,
    ) -> (Option<DipRect>, Option<DipRect>, Vec<(usize, DipRect)>) {
        let now = Instant::now();
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry_at(now);
        let pill = (pill_left, pill_top, pill_left + pill_w, pill_top + pill_h);
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let sm = self.scroll_metrics_for_pill_at(pill, now, false);
        let (cross_start, cross_end) = axis.cross_span(pill);
        let inset = layout::cell_inset_dips(cross_end - cross_start);
        let mut widget_rects = Vec::with_capacity(self.widget_visuals.len());
        let mut cells = Vec::new();
        self.placed_content_cells_into(&mut cells, &sm, pill_top, pill_h, now, false);
        for cell in &cells {
            if let layout::ContentItem::Widget(index) = cell.item {
                let widget = &self.widget_visuals[index];
                let (main_start, main_end) = axis.main_span(cell.rect);
                let (cross_start, cross_end) = axis.cross_span(cell.rect);
                widget_rects.push((
                    index,
                    axis.rect(
                        main_start + widget.slide_x,
                        cross_start,
                        main_end + widget.slide_x,
                        cross_end,
                    ),
                ));
            }
        }
        let bin = self.settings.show_recycle_bin.then(|| {
            let r = sm.right_anchor_x;
            axis.rect(
                r - self.size_profile().cell,
                cross_start + inset,
                r,
                cross_end - inset,
            )
        });
        let tray = self.tray_button_rect_in(&cells, pill);
        (tray, bin, widget_rects)
    }

    /// Folder-stack cells indexed by backing visual identity, with mixed placement.
    pub(crate) fn stack_rects_dips(&self) -> Vec<DipRect> {
        if self.stack_visuals.is_empty() {
            return Vec::new();
        }
        let (_, pill_top, _, pill_h) = self.live_pill_geometry();
        let sm = self.live_scroll_metrics();
        let mut cells = Vec::new();
        let mut rects = Vec::new();
        self.stack_rects_into(&sm, pill_top, pill_h, &mut cells, &mut rects);
        rects
    }

    /// [`Self::stack_rects_dips`] into caller-owned buffers, for hot paths that
    /// must not allocate per call.
    pub(crate) fn stack_rects_into(
        &self,
        sm: &ScrollMetrics,
        pill_top: f32,
        pill_h: f32,
        cells: &mut Vec<layout::PlacedCell>,
        out: &mut Vec<DipRect>,
    ) {
        out.clear();
        out.resize(self.stack_visuals.len(), DipRect::default());
        self.placed_content_cells_into(cells, sm, pill_top, pill_h, Instant::now(), false);
        for cell in cells.iter() {
            if let layout::ContentItem::Stack(index) = cell.item {
                out[index] = cell.rect;
            }
        }
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        for (rect, stack) in out.iter_mut().zip(&self.stack_visuals) {
            let (main_start, main_end) = axis.main_span(*rect);
            let (cross_start, cross_end) = axis.cross_span(*rect);
            *rect = axis.rect(
                main_start + stack.slide_x,
                cross_start,
                main_end + stack.slide_x,
                cross_end,
            );
        }
    }

    /// App and folder springs share one resting layout. During drag, auto-hide
    /// or hover decay their neutral targets require no strip layout at all.
    pub(crate) fn fisheye_targets(
        &self,
        now: Instant,
        scratch: &mut HoverScratch,
        growth: &mut Option<f32>,
    ) {
        let HoverScratch {
            apps,
            stacks,
            cells,
        } = scratch;
        apps.clear();
        stacks.clear();
        if !fisheye_enabled(&self.settings)
            || self.drag.is_some_and(|drag| drag.active)
            || self.stack_drag.is_some_and(|drag| drag.active)
            || self.widget_drag.is_some_and(|drag| drag.active)
            || ((self.hover_mouse_x.is_none() || self.slots.is_empty())
                && (self.stack_visuals.is_empty()
                    || self.stack_hover_x.or(self.hover_mouse_x).is_none()))
        {
            return;
        }
        let sm = self.rest_scroll_metrics();
        let budget =
            self.fisheye_budget(*growth.get_or_insert_with(|| self.fisheye_growth_available(now)));
        let (_, top, _, height) = self.rest_pill_geometry_at(now);
        apps.resize(self.slots.len(), 1.0);
        stacks.resize(self.stack_visuals.len(), 1.0);
        self.placed_content_cells_into(cells, &sm, top, height, now, true);
        for cell in cells {
            match cell.item {
                layout::ContentItem::App(i) => {
                    apps[i] = self.target_scale_with(cell.center(), &budget);
                }
                layout::ContentItem::Stack(i) => {
                    stacks[i] = layout::fisheye_target_scale_with_profile(
                        &self.settings,
                        &self.icon_animations,
                        self.size_profile(),
                        self.stack_hover_x.or(self.hover_mouse_x),
                        cell.center(),
                        budget.effective_max_scale,
                        0.0,
                    );
                }
                _ => {}
            }
        }
    }
    pub(crate) fn hit_stack(&self, mx: f32, my: f32) -> Option<usize> {
        if self.stack_visuals.is_empty() {
            return None;
        }
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        let sm = self.live_scroll_metrics();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let main = axis.phys_main_x(
            (pill_left, pill_left + pill_w),
            axis.main_coordinate(mx, my),
        );
        let cross = if axis == layout::DockAxis::Vertical {
            mx
        } else {
            my
        };
        if main < sm.vp_left || main > sm.vp_right {
            return None;
        }
        let pill = (pill_left, pill_top, pill_left + pill_w, pill_top + pill_h);
        let (cross_start, cross_end) = axis.cross_span(pill);
        let in_pill_cross = cross >= cross_start && cross <= cross_end;
        let in_fitts_cross = axis == layout::DockAxis::Horizontal && my > pill_top + pill_h;
        let icon_size = self.size_profile().icon;
        let (_, icon_base_bottom, _) = app_icon_vertical_metrics(pill_top, pill_h, icon_size);
        let icon_cross_center = if axis == layout::DockAxis::Vertical {
            (cross_start + cross_end) * 0.5
        } else {
            icon_base_bottom - icon_size * 0.5
        };
        let artwork_size = if self.icon_bubble.is_some() {
            icon_container_size_dips_with(self.size_profile())
        } else {
            icon_size
        };
        let mut cache = self.hit_test.borrow_mut();
        let HitTestCache {
            stack_cells,
            stack_rects,
            ..
        } = &mut *cache;
        self.stack_rects_into(&sm, pill_top, pill_h, stack_cells, stack_rects);
        for (idx, &rect) in stack_rects.iter().enumerate() {
            let (main_start, main_end) = axis.main_span(rect);
            if main < main_start || main > main_end {
                continue;
            }
            if in_pill_cross || in_fitts_cross {
                return Some(idx);
            }
            if let Some(sv) = self.stack_visuals.get(idx) {
                let scale = sv.scale.max(1.0);
                let dim = artwork_size * scale;
                let cross_center = if axis == layout::DockAxis::Vertical {
                    icon_cross_center
                } else {
                    icon_base_bottom - (icon_size * scale + dim) * 0.5
                };
                if (cross - cross_center).abs() <= dim * 0.5 {
                    return Some(idx);
                }
            }
        }
        None
    }

    /// DIP rect of a shell button, resolved from the *resting* layout so the
    /// Start/Search anchors (and their flyouts) never follow magnification.
    /// `None` means the button is hidden.
    pub(crate) fn shell_button_anchor_dips(&self, kind: ShellButton) -> Option<DipRect> {
        if !is_shell_button_visible(&self.settings, kind) {
            return None;
        }
        let base = self.size_profile().cell;
        let now = Instant::now();
        let (pill_left, pill_top, pill_w, pill_h) = self.rest_pill_geometry_at(now);
        let rest_sm = self.rest_scroll_metrics();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let pill = (pill_left, pill_top, pill_left + pill_w, pill_top + pill_h);
        let (main_start, main_end) = axis.main_span(pill);
        let (cross_start, cross_end) = axis.cross_span(pill);
        let center = self
            .shell_center_x_with(kind, &rest_sm, true)
            .clamp(main_start + 1.0, (main_end - 1.0).max(main_start + 1.0));
        Some(axis.rect(
            center - base * 0.5,
            cross_start + 4.0,
            center + base * 0.5,
            cross_end - 4.0,
        ))
    }

    /// Physical screen rect of a shell button in the current dock window, built
    /// on `shell_button_anchor_dips` (the resting layout). This is exactly the
    /// rect `refresh_shell_button_anchors` publishes, so the press-time anchor
    /// and the registry agree and a magnified/pressed hover can never shift the
    /// menu away from the painted cell.
    pub(crate) fn shell_button_screen_anchor(&self, kind: ShellButton) -> (i32, i32, i32, i32) {
        let mut win_rc: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(self.hwnd as HWND, &mut win_rc);
        }
        let window = (win_rc.left, win_rc.top, win_rc.right, win_rc.bottom);
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (pill_left, _, pill_w, _) = self.live_pill_geometry();
        let cell = self
            .shell_button_anchor_dips(kind)
            .map(|rc| axis.phys_rect((pill_left, pill_left + pill_w), rc));
        shell_button_screen_anchor_in(window, cell, self.dpi)
    }

    /// Publishes the screen rects of the dock's Start, Search and tray/notification
    /// buttons. Start feeds the `on_opened` hook; Search and Control Center are
    /// resolved from the same registry when their flyouts open. Start and Search
    /// use the resting shell-button layout (identical to the press-time anchor),
    /// so a flyout lands on the painted button cell, never on a magnified one.
    pub(crate) fn refresh_shell_button_anchors(&self) {
        let mut win_rc: RECT = unsafe { std::mem::zeroed() };
        unsafe {
            GetWindowRect(self.hwnd as HWND, &mut win_rc);
        }
        let window = (win_rc.left, win_rc.top, win_rc.right, win_rc.bottom);
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (pill_left, _, pill_w, _) = self.live_pill_geometry();
        let pill_span = (pill_left, pill_left + pill_w);

        for (shell, kind) in [
            (ShellButton::Start, FlyoutKind::Start),
            (ShellButton::Search, FlyoutKind::Search),
        ] {
            let anchor = shell_button_screen_anchor_in(
                window,
                self.shell_button_anchor_dips(shell)
                    .map(|rc| axis.phys_rect(pill_span, rc)),
                self.dpi,
            );
            publish_shell_button_anchor(self.hwnd, kind, anchor);
        }

        // Control Center follows the tray/notification button at the trailing
        // edge of the pill (the same rect used for tray hit testing).
        let (tray, _, _) = self.right_widget_rects_dips();
        let anchor = tray
            .map(|rc| anchor_from_window_rect(window, axis.phys_rect(pill_span, rc), self.dpi))
            .unwrap_or((0, 0, 0, 0));
        publish_shell_button_anchor(self.hwnd, FlyoutKind::ControlCenter, anchor);
    }

    /// Non-blocking flyout trigger: open paths only post a message, leaving the
    /// anchor lookup and worker spawn to the UI thread's normal message pump.
    pub(crate) fn request_flyout_anchor(&self, kind: FlyoutKind) {
        if kind == FlyoutKind::Search {
            crate::platform::start_menu_state::bind_search_owner(self.hwnd);
        }
        unsafe {
            let _ = PostMessageW(
                self.hwnd as HWND,
                WM_APP_SHELL_FLYOUT,
                flyout_code(kind),
                self.hwnd as isize,
            );
        }
    }

    /// Visible dock pill in physical screen pixels: excludes the transparent
    /// magnification/tooltip headroom and follows the auto-hide slide, so menus
    /// and flyouts attach to what the user actually sees.
    pub(crate) fn visible_pill_screen_rect(&self) -> Option<windows::Win32::Foundation::RECT> {
        use opentaskbar_core::settings::DockEdge;
        let mut bounds = RECT::default();
        if unsafe { GetWindowRect(self.hwnd as HWND, &mut bounds) } == 0
            || bounds.right <= bounds.left
            || bounds.bottom <= bounds.top
        {
            return None;
        }
        let px = |v: f32| (v * self.dpi).round() as i32;
        // The pill rect is the one effective geometry for every edge: it
        // already carries the centered cross-axis offset (headroom/2 per side),
        // while the window bounds include the full transparent headroom.
        let (x, y, w, h) = self.live_pill_geometry();
        let edge = effective_edge(&self.settings);
        // Auto-hide slides along the cross axis by the pill thickness, matching
        // `draw_frame`'s root offset.
        let cross = if layout::is_vertical(edge) { w } else { h };
        let slide =
            px(self.hide_motion.value * hide_offset(edge, cross + VERTICAL_EDGE_GAP + 10.0));
        let (left, top, right, bottom) = match edge {
            DockEdge::Left | DockEdge::Right => (
                (bounds.left + px(x) + slide).clamp(bounds.left, bounds.right - 1),
                bounds.top + px(y),
                (bounds.left + px(x + w) + slide).clamp(bounds.left + 1, bounds.right),
                bounds.top + px(y + h),
            ),
            DockEdge::Bottom | DockEdge::Unknown => (
                bounds.left + px(x),
                (bounds.top + px(y) + slide).min(bounds.bottom - 1),
                bounds.left + px(x + w),
                (bounds.top + px(y + h) + slide).min(bounds.bottom),
            ),
        };
        Some(windows::Win32::Foundation::RECT {
            left,
            top,
            right: right.max(left + 1),
            bottom: bottom.max(top + 1),
        })
    }

    /// Popup-menu anchor for every dock context menu: the visible pill plus the
    /// dock edge, so menus open beside the dock instead of at the raw cursor.
    pub(crate) fn dock_menu_anchor(&self) -> Option<menu::MenuAnchor> {
        use opentaskbar_core::settings::DockEdge;
        let edge = match effective_edge(&self.settings) {
            DockEdge::Bottom | DockEdge::Unknown => menu::MenuEdge::Bottom,
            DockEdge::Left => menu::MenuEdge::Left,
            DockEdge::Right => menu::MenuEdge::Right,
        };
        Some(menu::MenuAnchor {
            visible_rect: self.visible_pill_screen_rect()?,
            edge: Some(edge),
        })
    }

    /// Which way dock flyouts open (away from the dock's screen edge).
    pub(crate) fn dock_flyout_edge(&self) -> FlyoutEdge {
        use opentaskbar_core::settings::DockEdge;
        match effective_edge(&self.settings) {
            DockEdge::Bottom | DockEdge::Unknown => FlyoutEdge::Bottom,
            DockEdge::Left => FlyoutEdge::Left,
            DockEdge::Right => FlyoutEdge::Right,
        }
    }

    /// Spawn arguments for the app-group editor filled with this dock's
    /// monitor work area and, on a bottom dock, the room the dock occupies at
    /// the bottom of that work area.
    pub(crate) fn app_group_editor_args(
        &self,
        group_id: Option<String>,
        seed_specs: Vec<String>,
    ) -> opentaskbar_core::settings::AppGroupEditorArgs {
        let center_x = self.monitor.left + self.monitor.width() / 2;
        let center_y = self.monitor.top + self.monitor.height() / 2;
        let (work, _) = crate::ui::flyout::monitor_work_area_at(center_x, center_y);
        let work_area = (work.left, work.top, work.right, work.bottom);
        let (_, dock_top, _, _) = self.dock_screen_rect();
        let gap_px = (8.0 * self.dpi).round() as i32;
        let dock_reserve_px = group_editor_dock_reserve(
            self.dock_flyout_edge() == FlyoutEdge::Bottom,
            dock_top,
            work_area.3,
            gap_px,
        );
        opentaskbar_core::settings::AppGroupEditorArgs {
            group_id,
            seed_specs,
            monitor_work_area: Some(work_area),
            dock_reserve_px,
        }
    }

    /// Spawns the app-group editor for this dock.
    pub(crate) fn open_app_group_editor(&self, group_id: Option<String>, seed_specs: Vec<String>) {
        spawn_app_group_editor(&self.app_group_editor_args(group_id, seed_specs));
    }

    /// Screen anchor for a flyout opened from the dock item `rect` (DIPs).
    /// Bottom docks anchor above the visible pill, centered on the item; side
    /// docks anchor beside the pill.
    pub(crate) fn flyout_anchor_px(&self, rect: DipRect) -> (i32, i32) {
        let gap = (8.0 * self.dpi).round() as i32;
        let edge = self.dock_flyout_edge();
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let rect = axis.phys_rect((pill_left, pill_left + pill_w), rect);
        let Some(pill) = self.visible_pill_screen_rect() else {
            let (win_x, win_y, _, _) = self.dock_screen_rect();
            return match edge {
                FlyoutEdge::Left => {
                    let center_y = ((rect.1 + rect.3) * 0.5).clamp(pill_top, pill_top + pill_h);
                    (
                        win_x + ((pill_left + pill_w) * self.dpi).round() as i32 + gap,
                        win_y + (center_y * self.dpi).round() as i32,
                    )
                }
                FlyoutEdge::Right => {
                    let center_y = ((rect.1 + rect.3) * 0.5).clamp(pill_top, pill_top + pill_h);
                    (
                        win_x + (pill_left * self.dpi).round() as i32 - gap,
                        win_y + (center_y * self.dpi).round() as i32,
                    )
                }
                FlyoutEdge::Bottom | FlyoutEdge::Top => {
                    let sm = self.live_scroll_metrics();
                    let center_x = ((rect.0 + rect.2) * 0.5).clamp(sm.vp_left, sm.vp_right);
                    (
                        win_x + (center_x * self.dpi).round() as i32,
                        win_y + ((pill_top - 8.0) * self.dpi).round() as i32,
                    )
                }
            };
        };
        match edge {
            FlyoutEdge::Left => {
                let center_y = ((rect.1 + rect.3) * 0.5).clamp(pill_top, pill_top + pill_h);
                (
                    pill.right + gap,
                    pill.top + ((center_y - pill_top) * self.dpi).round() as i32,
                )
            }
            FlyoutEdge::Right => {
                let center_y = ((rect.1 + rect.3) * 0.5).clamp(pill_top, pill_top + pill_h);
                (
                    pill.left - gap,
                    pill.top + ((center_y - pill_top) * self.dpi).round() as i32,
                )
            }
            FlyoutEdge::Bottom | FlyoutEdge::Top => {
                let sm = self.live_scroll_metrics();
                let center = ((rect.0 + rect.2) * 0.5).clamp(sm.vp_left, sm.vp_right);
                (
                    pill.left + ((center - pill_left) * self.dpi).round() as i32,
                    pill.top - gap,
                )
            }
        }
    }

    /// Flyout anchor at the middle of the visible pill (group flyouts).
    pub(crate) fn flyout_anchor_center_px(&self) -> (i32, i32) {
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        self.flyout_anchor_px((pill_left, pill_top, pill_left + pill_w, pill_top + pill_h))
    }

    pub(crate) fn hit_rect(rc: Option<(f32, f32, f32, f32)>, mx: f32, my: f32) -> bool {
        rc.is_some_and(|(l, t, r, b)| mx >= l && mx <= r && my >= t && my <= b)
    }

    pub(crate) fn hit_rect_in_viewport(
        sm: &ScrollMetrics,
        axis: layout::DockAxis,
        rc: Option<DipRect>,
        mx: f32,
        my: f32,
    ) -> bool {
        let main = axis.main_coordinate(mx, my);
        main >= sm.vp_left && main <= sm.vp_right && Self::hit_rect(rc, mx, my)
    }

    pub(crate) fn hit_rect_in_dock_viewport(
        &self,
        sm: &ScrollMetrics,
        rc: Option<DipRect>,
        mx: f32,
        my: f32,
    ) -> bool {
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (mx, my) = if layout::rtl_horizontal(axis) {
            (self.logical_main_coordinate(axis, mx, my), my)
        } else {
            (mx, my)
        };
        Self::hit_rect_in_viewport(sm, axis, rc, mx, my)
    }

    pub(crate) fn hit_tray_pin(&self, tray: Option<DipRect>, mx: f32, my: f32) -> Option<usize> {
        let sm = self.live_scroll_metrics();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (pill_left, _, pill_w, _) = self.live_pill_geometry();
        let main = axis.phys_main_x(
            (pill_left, pill_left + pill_w),
            axis.main_coordinate(mx, my),
        );
        let (mx, my) = if layout::rtl_horizontal(axis) {
            (main, my)
        } else {
            (mx, my)
        };
        if main < sm.vp_left || main > sm.vp_right {
            return None;
        }
        let tray = tray?;
        let cell = tray_pin_cell(self.size_profile().cell);
        let count = self.tray_pin_visuals.len();
        (0..count).find(|&index| {
            Self::hit_rect(
                Some(tray_pin_rect_for_axis(
                    axis,
                    tray,
                    cell,
                    self.widget_gap(),
                    count,
                    index,
                )),
                mx,
                my,
            )
        })
    }

    /// Cross-axis span of the app icon artwork for `slot`, in client DIPs.
    /// Pointer hit testing and the accessible bridge share this one band.
    pub(crate) fn app_icon_hit_band(&self, slot: &DockSlot, pill: DipRect) -> (f32, f32) {
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let (cross_start, cross_end) = axis.cross_span(pill);
        let pill_cross_center = (cross_start + cross_end) * 0.5;
        let pill_top = pill.1;
        let pill_h = (pill.3 - pill.1).max(0.0);
        let icon_size = self.size_profile().icon;
        let (_, icon_base_bottom, _) = app_icon_vertical_metrics(pill_top, pill_h, icon_size);
        let artwork_size = if self.icon_bubble.is_some() {
            icon_container_size_dips_with(self.size_profile())
        } else {
            icon_size
        };
        let dim = artwork_size * slot.scale;
        let lift = self.slot_lift(slot.scale, pill_top, pill_h);
        if axis == layout::DockAxis::Vertical {
            let center =
                pill_cross_center + bounce_direction(effective_edge(&self.settings)) * lift;
            (center - dim * 0.5, center + dim * 0.5)
        } else {
            (
                icon_base_bottom - lift - (icon_size * slot.scale + dim) * 0.5,
                icon_base_bottom,
            )
        }
    }

    pub(crate) fn hit_test_dips(&self, mx: f32, my: f32) -> bool {
        // A hidden dock is fully transparent to input: no bottom HTCLIENT band.
        // Reveal is driven by the WH_MOUSE_LL hook (WM_APP_EDGE_REVEAL), not by
        // this window receiving a mouse message at the screen edge.
        let any_drag = self.any_drag_active();
        if crate::dock::autohide::dock_input_transparent(
            self.target_hidden,
            any_drag,
            self.resize_drag.is_some(),
            self.scroll_pan.is_some(),
        ) {
            return false;
        }
        if any_drag || self.edit.hits_control(mx, my) {
            return true;
        }
        let mut cache = self.hit_test.borrow_mut();
        let key = HitTestKey {
            layout: self.invalidation.layout(),
            structure: self.invalidation.structure(),
            slots: self.slots.len(),
            stacks: self.stack_visuals.len(),
            widgets: self.widget_visuals.len(),
            scroll_offset: self.scroll_offset.to_bits(),
            scroll_target: self.scroll_target.to_bits(),
        };
        // Reuse the last frame only while nothing can have moved: animated
        // layout fractions depend on `now`, so a frame in flight always
        // remeasures (into the same scratch, never a fresh allocation).
        if cache.key != Some(key) || self.last_frame.is_some() || self.dock_frame_due {
            cache.frame = Some(self.frame_geometry(Instant::now(), &mut cache.scratch));
            cache.key = Some(key);
        }
        let Some(frame) = cache.frame else {
            return false;
        };
        let (_, pill_top, _, pill_h) = frame.pill;
        let pill = frame.rect();
        let cells = &cache.scratch.placed_cells;
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let pill_span = axis.main_span(pill);
        let main = axis.phys_main_x(pill_span, axis.main_coordinate(mx, my));
        let (hit_mx, hit_my) = if layout::rtl_horizontal(axis) {
            (main, my)
        } else {
            (mx, my)
        };
        let cross = if axis == layout::DockAxis::Vertical {
            mx
        } else {
            my
        };
        let sm = frame.scroll;
        let (apps, tray) = self.shell_island_spans(&sm, pill, frame.apps_w, cells);
        if tray.is_some_and(|tray| main > apps.1 && main < tray.0) {
            return false;
        }
        if Self::hit_rect(Some(pill), hit_mx, hit_my) {
            return true;
        }
        if main < sm.vp_left || main > sm.vp_right {
            return false;
        }
        // Fitts's law: the strip between the pill and the screen edge (bottom
        // inset) still belongs to the app icons above it, so slamming the
        // pointer to the edge keeps the app under it hoverable and clickable.
        if !layout::is_vertical(effective_edge(&self.settings))
            && my > pill_top + pill_h
            && cells.iter().any(|cell| {
                matches!(
                    cell.item,
                    layout::ContentItem::App(_) | layout::ContentItem::Stack(_)
                ) && main >= axis.main_span(cell.rect).0
                    && main <= axis.main_span(cell.rect).1
            })
        {
            return true;
        }
        let icon_size = self.size_profile().icon;
        let (_, icon_base_bottom, _) = app_icon_vertical_metrics(pill_top, pill_h, icon_size);
        let artwork_size = if self.icon_bubble.is_some() {
            icon_container_size_dips_with(self.size_profile())
        } else {
            icon_size
        };
        let (cross_start, cross_end) = axis.cross_span(pill);
        let pill_cross_center = (cross_start + cross_end) * 0.5;
        for cell in cells {
            let layout::ContentItem::App(idx) = cell.item else {
                continue;
            };
            let slot = &self.slots[idx];
            if slot.is_exiting() {
                continue;
            }
            let dim = artwork_size * slot.scale;
            let main_center = cell.center() + slot.slide_x;
            let (band_start, band_end) = self.app_icon_hit_band(slot, pill);
            let cross_hit = if axis == layout::DockAxis::Vertical {
                cross >= band_start && cross <= band_end
            } else {
                my >= band_start && my <= band_end
            };
            if (main - main_center).abs() <= dim * 0.5 && cross_hit {
                return true;
            }
        }
        if !self.stack_visuals.is_empty() {
            for cell in cells {
                let layout::ContentItem::Stack(index) = cell.item else {
                    continue;
                };
                let sv = &self.stack_visuals[index];
                let scale = sv.scale.max(1.0);
                let dim = artwork_size * scale;
                let (start, end) = axis.main_span(cell.rect);
                let main_center = ((start + sv.slide_x) + (end + sv.slide_x)) * 0.5;
                let cross_hit = if axis == layout::DockAxis::Vertical {
                    (cross - pill_cross_center).abs() <= dim * 0.5
                } else {
                    let top = icon_base_bottom - (icon_size * scale + dim) * 0.5;
                    my >= top && my <= icon_base_bottom
                };
                if (main - main_center).abs() <= dim * 0.5 && cross_hit {
                    return true;
                }
            }
        }
        false
    }

    /// Magnification must start on visible app artwork, not on the empty
    /// pill padding or the invisible window reserved for the animation.
    pub(crate) fn app_fisheye_hit(&self, mx: f32, my: f32) -> bool {
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        let sm = self.live_scroll_metrics();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let main = axis.phys_main_x(
            (pill_left, pill_left + pill_w),
            axis.main_coordinate(mx, my),
        );
        let cross = if axis == layout::DockAxis::Vertical {
            mx
        } else {
            my
        };
        if main < sm.vp_left || main > sm.vp_right {
            return false;
        }
        let icon_size = self.size_profile().icon;
        let (_, bottom, _) = app_icon_vertical_metrics(pill_top, pill_h, icon_size);
        let cross_center = if axis == layout::DockAxis::Vertical {
            pill_left + pill_w * 0.5
        } else {
            bottom
        };
        let artwork = if self.icon_bubble.is_some() {
            icon_container_size_dips_with(self.size_profile())
        } else {
            icon_size
        };
        let centers = self.slot_centers(&sm, false);
        self.slots.iter().enumerate().any(|(idx, slot)| {
            if slot.is_exiting() {
                return false;
            }
            let dim = artwork * slot.scale;
            let lift = self.slot_lift(slot.scale, pill_top, pill_h);
            let main_center = centers[idx] + slot.slide_x;
            let cross_hit = if axis == layout::DockAxis::Vertical {
                (cross - (cross_center + bounce_direction(effective_edge(&self.settings)) * lift))
                    .abs()
                    <= dim * 0.5
            } else {
                let icon_bottom = bottom - lift;
                let top = icon_bottom - (icon_size * slot.scale + dim) * 0.5;
                my >= top && my <= icon_bottom
            };
            (main - main_center).abs() <= dim * 0.5 && cross_hit
        })
    }

    /// Whether the pointer should keep magnifying the app strip: over artwork,
    /// or, while a hover session is running, anywhere on the dock's app strip.
    pub(crate) fn app_fisheye_continues(&self, mx: f32, my: f32) -> bool {
        let over_artwork = self.app_fisheye_hit(mx, my);
        if over_artwork || self.hover_mouse_x.is_none() {
            return over_artwork;
        }
        let sm = self.live_scroll_metrics();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let main = self.logical_main_coordinate(axis, mx, my);
        let over_app_strip =
            main >= sm.vp_left && main <= sm.vp_right && self.hit_test_dips(mx, my);
        layout::hover_session_continues(true, over_artwork, over_app_strip)
    }

    pub(crate) fn hit_shell_button(&self, mx: f32, my: f32) -> Option<ShellButton> {
        let base = self.size_profile().cell;
        let (pill_left, pill_top, pill_w, pill_h) = self.live_pill_geometry();
        let sm = self.live_scroll_metrics();
        let axis = layout::axis_for_edge(effective_edge(&self.settings));
        let main = axis.phys_main_x(
            (pill_left, pill_left + pill_w),
            axis.main_coordinate(mx, my),
        );
        let cross = if axis == layout::DockAxis::Vertical {
            mx
        } else {
            my
        };
        let (cross_start, cross_end) =
            axis.cross_span((pill_left, pill_top, pill_left + pill_w, pill_top + pill_h));
        if cross < cross_start || cross > cross_end {
            return None;
        }
        for kind in ShellButton::ALL {
            if !is_shell_button_visible(&self.settings, kind) {
                continue;
            }
            let center = self.shell_center_x_in(kind, &sm);
            let start = center - base * 0.5;
            if main >= sm.vp_left.max(start) && main <= sm.vp_right.min(start + base) {
                return Some(kind);
            }
        }
        None
    }

    pub(crate) fn update_hovered_index_from_mouse(&mut self) {
        self.hovered_idx = self.hover_mouse_x.and_then(|mx| self.slot_index_at(mx));
    }

    /// App slot under the pointer, using live geometry after centered expansion.
    pub(crate) fn slot_index_at(&self, main: f32) -> Option<usize> {
        let sm = self.live_scroll_metrics();
        if main < sm.vp_left || main > sm.vp_right {
            return None;
        }
        let now = Instant::now();
        let (_, top, _, height) = self.live_pill_geometry_at(now);
        let cells = self.content_cells(&sm, top, height, now, false);
        // A mixed neighbor is not an app's clickable padding, even when the
        // app and widget use different widths or are still sliding.
        for cell in &cells {
            let offset = match cell.item {
                layout::ContentItem::Stack(index) => self.stack_visuals[index].slide_x,
                layout::ContentItem::Widget(index) => self.widget_visuals[index].slide_x,
                layout::ContentItem::Start | layout::ContentItem::Tray => 0.0,
                layout::ContentItem::App(_) => continue,
            };
            let (start, end) = cell.axis.main_span(cell.rect);
            if main >= start + offset && main <= end + offset {
                return None;
            }
        }
        let padding = self.slot_gap() * 0.5;
        cells
            .iter()
            .filter_map(|cell| {
                let layout::ContentItem::App(index) = cell.item else {
                    return None;
                };
                let slot = &self.slots[index];
                let offset = slot.slide_x;
                let (start, end) = cell.axis.main_span(cell.rect);
                (!slot.is_exiting()
                    && main >= start + offset - padding
                    && main <= end + offset + padding)
                    .then_some((index, (main - cell.center() - offset).abs()))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    /// Resting (unmagnified, unshifted) center of slot `idx` (P1-4 keyboard
    /// focus, P2 preview anchor).
    pub(crate) fn rest_slot_center_x(&self, idx: usize) -> f32 {
        let sm = self.rest_scroll_metrics();
        self.slot_centers(&sm, true)
            .get(idx)
            .copied()
            .unwrap_or(sm.apps_start_x)
    }

    /// Raised-cosine target for a resting center. `budget` is computed once per
    /// frame (not per slot). Fixed-width docks have no budget, so the peak is the
    /// no-overlap scale (`compute_no_overlap_max_scale`).
    pub(crate) fn target_scale_with(&self, center_x: f32, budget: &layout::ExpansionBudget) -> f32 {
        if self.drag.is_some_and(|d| d.active)
            || self.stack_drag.is_some_and(|d| d.active)
            || self.widget_drag.is_some_and(|d| d.active)
        {
            return 1.0;
        }
        if !fisheye_enabled(&self.settings) || self.hover_mouse_x.is_none() {
            return 1.0;
        }
        layout::fisheye_target_scale_with_profile(
            &self.settings,
            &self.icon_animations,
            self.size_profile(),
            self.hover_mouse_x,
            center_x,
            budget.effective_max_scale,
            budget.fraction,
        )
    }
}

#[cfg(test)]
mod stabilization_tests {
    use super::{SNAPSHOT_LIVENESS_MAX_AGE, SnapshotLiveness, stabilize_window_snapshot};
    use crate::dock::{RunningWindow, prune_hidden_windows};
    use std::collections::HashMap;
    use std::time::Instant;

    fn window(hwnd: usize, pid: u32) -> RunningWindow {
        RunningWindow {
            hwnd,
            pid,
            title: format!("window-{hwnd}").into(),
            exe_path: format!("C:\\apps\\app-{pid}.exe").into(),
            aumid: "".into(),
            is_foreground: false,
        }
    }

    #[test]
    fn new_window_must_appear_in_consecutive_snapshots() {
        let candidate = window(1, 10);
        let first = stabilize_window_snapshot(&[], &[], std::slice::from_ref(&candidate), |_| true);
        assert!(first.is_empty());

        let confirmed = stabilize_window_snapshot(
            &first,
            std::slice::from_ref(&candidate),
            std::slice::from_ref(&candidate),
            |_| true,
        );
        assert_eq!(confirmed.len(), 1);
        assert_eq!(confirmed[0].hwnd, candidate.hwnd);
    }

    #[test]
    fn a_transient_new_window_never_becomes_a_dock_slot() {
        let candidate = window(1, 10);
        let first = stabilize_window_snapshot(&[], &[], std::slice::from_ref(&candidate), |_| true);
        let gone =
            stabilize_window_snapshot(&first, std::slice::from_ref(&candidate), &[], |_| true);
        assert!(gone.is_empty());
    }

    #[test]
    fn one_missing_snapshot_does_not_remove_a_live_window() {
        let existing = window(1, 10);
        let stable = stabilize_window_snapshot(
            std::slice::from_ref(&existing),
            std::slice::from_ref(&existing),
            &[],
            |_| true,
        );
        assert_eq!(stable.len(), 1);

        let returned =
            stabilize_window_snapshot(&stable, &[], std::slice::from_ref(&existing), |_| true);
        assert_eq!(returned.len(), 1);
    }

    #[test]
    fn two_missing_snapshots_remove_a_window_and_destroyed_windows_leave_immediately() {
        let existing = window(1, 10);
        let first_missing = stabilize_window_snapshot(
            std::slice::from_ref(&existing),
            std::slice::from_ref(&existing),
            &[],
            |_| true,
        );
        let second_missing = stabilize_window_snapshot(&first_missing, &[], &[], |_| true);
        assert!(second_missing.is_empty());

        let destroyed = stabilize_window_snapshot(
            std::slice::from_ref(&existing),
            std::slice::from_ref(&existing),
            &[],
            |_| false,
        );
        assert!(destroyed.is_empty());
    }

    #[test]
    fn a_pruned_window_still_needs_two_sightings_to_return() {
        let pruned = window(1, 10);
        // Absent from `previous` after the prune and missed by the last pass.
        let first = stabilize_window_snapshot(&[], &[], std::slice::from_ref(&pruned), |_| true);
        assert!(first.is_empty());
        let second = stabilize_window_snapshot(
            &first,
            std::slice::from_ref(&pruned),
            std::slice::from_ref(&pruned),
            |_| true,
        );
        assert_eq!(second.len(), 1);
    }

    #[test]
    fn recycled_hwnd_with_a_new_pid_is_not_treated_as_the_old_window() {
        let old = window(1, 10);
        let reused = window(1, 11);
        let stable = stabilize_window_snapshot(
            std::slice::from_ref(&old),
            std::slice::from_ref(&old),
            std::slice::from_ref(&reused),
            |_| false,
        );
        assert!(stable.is_empty());
    }

    #[test]
    fn worker_snapshot_answers_liveness_without_a_second_win32_query() {
        let now = Instant::now();
        let tracked = window(0x5000_0004, 42);
        let snapshot = [tracked.clone()];
        let liveness = SnapshotLiveness::new(&snapshot, Some(now), now);
        assert!(liveness.is_alive(&tracked));
        assert!(liveness.is_visible(tracked.hwnd));
        // A recycled HWND owned by another process is not vouched for.
        let recycled = window(0x5000_0004, 43);
        assert!(!liveness.is_alive(&recycled));
        // Windows missing from the snapshot fall back to the real query; an
        // invalid handle is neither alive nor visible.
        let gone = window(0x7FFF_FFF0, 42);
        assert!(!liveness.is_alive(&gone));
        assert!(!liveness.is_visible(gone.hwnd));
        // A stale snapshot trusts nothing and verifies with Win32 again.
        let stale =
            SnapshotLiveness::new(&snapshot, Some(now), now + SNAPSHOT_LIVENESS_MAX_AGE * 2);
        assert!(!stale.is_alive(&gone));
        assert!(!stale.is_visible(gone.hwnd));
    }

    #[test]
    fn snapshot_confirmed_window_is_not_pruned_on_a_stale_visibility_query() {
        let now = Instant::now();
        let tracked = window(1, 10);
        let snapshot = [tracked.clone()];
        let mut windows = vec![tracked];
        let mut hidden_since = HashMap::new();
        let liveness = SnapshotLiveness::new(&snapshot, Some(now), now);
        let pruned = prune_hidden_windows(
            &mut windows,
            &mut hidden_since,
            now,
            |window| liveness.is_alive(window),
            |hwnd| liveness.is_visible(hwnd),
        );
        assert!(!pruned);
        assert!(hidden_since.is_empty());
    }
}

/// Room kept above the pill when the input region is trimmed, for notification
/// badges that overhang an icon's top edge.
const INPUT_BAND_MARGIN_DIPS: f32 = 6.0;

/// Client-pixel rectangle `(left, top, right, bottom)` that takes pointer input
/// while the dock is at rest: the pill row and everything between it and the
/// screen edge. The headroom above it only hosts hover tooltips, magnified icons
/// and event hops, and `HTTRANSPARENT` does not pass clicks to other processes, so
/// at rest it must be outside the window region. `None` keeps the whole window
/// (side docks keep their full width).
fn resting_input_band(
    edge: DockEdge,
    client: (i32, i32),
    pill_top_dips: f32,
    dpi: f32,
) -> Option<(i32, i32, i32, i32)> {
    // `Unknown` is the default edge and every layout/metric path lays it out
    // like `Bottom`, so the input band must treat it the same.
    if !matches!(edge, DockEdge::Bottom | DockEdge::Unknown) || client.0 <= 0 || client.1 <= 0 {
        return None;
    }
    let top = (((pill_top_dips - INPUT_BAND_MARGIN_DIPS) * dpi).floor() as i32).clamp(0, client.1);
    (top > 0).then_some((0, top, client.0, client.1))
}

impl DockState {
    /// Keeps the window region in step with what may draw in the headroom: the whole
    /// window while the pointer is over dock content or a gesture runs; only the
    /// resting input band otherwise, so apps under the empty headroom receive their
    /// clicks. Animation alone must not keep the headroom: hover magnification and
    /// tooltips need it only while the pointer is over content, and a stale full
    /// region would silently block the app behind it. Win32 is touched only on a
    /// change.
    pub(crate) fn sync_input_region(&mut self) {
        self.sync_input_region_at(None);
    }

    pub(crate) fn sync_input_region_at(&mut self, frame_top: Option<f32>) -> bool {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, SetWindowRgn};
        use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

        if self.hwnd == 0 {
            return true;
        }
        // The cached hover flag can outlive a mouse-leave that never arrived
        // (pointer moved to another window, a flyout took input over, capture
        // changed). While it stays set the whole headroom keeps the window
        // region and, because `HTTRANSPARENT` does not forward clicks to other
        // processes, the next click there is lost. Re-run the same hit test
        // the flag was set from instead of trusting the cache.
        if self.pointer_over_content && !self.cursor_is_over_content() {
            self.pointer_over_content = false;
            // Bounded to the rare missed-leave transition, never per frame.
            opentaskbar_core::log::debug(
                "Dock input region: cleared a stale pointer-over-content flag.",
            );
        }
        let busy = self.edit.active()
            || self.pointer_over_content
            || self.drag.is_some()
            || self.stack_drag.is_some()
            || self.widget_drag.is_some()
            || self.resize_drag.is_some()
            || self.scroll_pan.is_some();
        let band = if busy {
            None
        } else {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: `self.hwnd` is this dock's live window; `rect` is a valid out pointer.
            if unsafe { GetClientRect(self.hwnd as HWND, &mut rect) } == 0 {
                return false;
            }
            let pill_top = frame_top.unwrap_or_else(|| self.live_pill_geometry().1);
            resting_input_band(
                effective_edge(&self.settings),
                (rect.right - rect.left, rect.bottom - rect.top),
                pill_top,
                self.dpi,
            )
        };
        if band == self.input_band {
            return true;
        }
        let region = match band {
            // SAFETY: plain GDI region creation; ownership passes to SetWindowRgn below.
            Some((left, top, right, bottom)) => unsafe { CreateRectRgn(left, top, right, bottom) },
            None => std::ptr::null_mut(),
        };
        if band.is_some() && region.is_null() {
            opentaskbar_core::log::warn("Dock input region could not be created");
            return false;
        }
        // SAFETY: on success the system owns `region`; on failure it is still ours.
        if unsafe { SetWindowRgn(self.hwnd as HWND, region, 0) } == 0 {
            if !region.is_null() {
                // SAFETY: the failed call did not take ownership of `region`.
                unsafe { DeleteObject(region) };
            }
            opentaskbar_core::log::warn("Dock input region could not be applied");
            return false;
        }
        crate::dock::input_trace::region(self.hwnd as HWND, self.input_band, band);
        self.input_band = band;
        true
    }

    /// Whether the physical cursor is still over dock content, using the same
    /// hit test that set `pointer_over_content`. A failed probe keeps the
    /// cached hover state rather than disabling the headroom the magnified
    /// icons need.
    fn cursor_is_over_content(&self) -> bool {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

        let mut point = POINT::default();
        // SAFETY: both calls only read the cursor state and convert a local point.
        if self.hwnd == 0 || unsafe { GetCursorPos(&raw mut point) } == 0 {
            return true;
        }
        // SAFETY: `self.hwnd` is this dock's live window.
        if unsafe { ScreenToClient(self.hwnd as HWND, &raw mut point) } == 0 {
            return true;
        }
        self.hit_test_dips(point.x as f32 / self.dpi, point.y as f32 / self.dpi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_fill_spans_the_full_main_axis_like_horizontal_fill() {
        // Fill: the vertical analog of horizontal full-width.
        assert_eq!(
            side_dock_main_dips(true, Some(280.0), 420.0, 1056.0),
            1056.0
        );
        assert_eq!(
            side_pill_height_dips(true, Some(280.0), 420.0, 1056.0),
            1056.0
        );
        // Non-Fill keeps custom/natural content sizing, clamped both ways.
        assert_eq!(
            side_dock_main_dips(false, Some(280.0), 420.0, 1056.0),
            280.0
        );
        assert_eq!(side_dock_main_dips(false, None, 420.0, 1056.0), 420.0);
        assert_eq!(side_dock_main_dips(false, None, 5000.0, 1056.0), 1056.0);
        assert_eq!(side_pill_height_dips(false, None, 420.0, 1056.0), 420.0);
        assert_eq!(
            side_pill_height_dips(false, Some(5000.0), 420.0, 1056.0),
            1056.0
        );
    }

    #[test]
    fn resting_band_starts_just_above_the_pill_of_a_bottom_dock() {
        let band = resting_input_band(DockEdge::Bottom, (1920, 150), 60.0, 1.5);
        assert_eq!(band, Some((0, 81, 1920, 150)));
    }

    #[test]
    fn dock_without_headroom_keeps_its_whole_window() {
        assert_eq!(
            resting_input_band(DockEdge::Bottom, (1920, 60), 4.0, 1.0),
            None
        );
    }

    #[test]
    fn side_docks_and_empty_windows_keep_their_whole_window() {
        assert_eq!(
            resting_input_band(DockEdge::Left, (80, 900), 0.0, 1.0),
            None
        );
        assert_eq!(
            resting_input_band(DockEdge::Right, (80, 900), 0.0, 1.0),
            None
        );
        assert_eq!(
            resting_input_band(DockEdge::Bottom, (0, 0), 60.0, 1.0),
            None
        );
    }

    fn window(hwnd: usize, is_foreground: bool) -> RunningWindow {
        RunningWindow {
            hwnd,
            pid: 1,
            title: "".into(),
            exe_path: "".into(),
            aumid: "".into(),
            is_foreground,
        }
    }

    #[test]
    fn live_focus_overrides_stale_snapshot_flags() {
        let mut windows = [window(10, true), window(20, false)];
        refresh_foreground_flags(&mut windows, 20);
        assert!(!windows[0].is_foreground);
        assert!(windows[1].is_foreground);

        refresh_foreground_flags(&mut windows, 10);
        assert!(windows[0].is_foreground);
        assert!(!windows[1].is_foreground);
    }

    #[test]
    fn untracked_or_empty_foreground_clears_all_flags() {
        let mut windows = [window(10, true), window(20, false)];
        refresh_foreground_flags(&mut windows, 99);
        assert!(windows.iter().all(|window| !window.is_foreground));

        refresh_foreground_flags(&mut windows, 20);
        refresh_foreground_flags(&mut windows, 0);
        assert!(windows.iter().all(|window| !window.is_foreground));
    }
}
