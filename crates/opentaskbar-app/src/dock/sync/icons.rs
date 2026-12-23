#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
use crate::dock::worker_queue::IdleExitQueue;
use crate::dock::*;

/// Longest a dock goes without validating tray registrations when nothing asks for it.
/// Tray changes arrive as events; this only covers what they cannot report, and a
/// validation is identity-only work (no artwork decode), so two minutes is cheap.
const TRAY_VALIDATION_BACKOFF: Duration = Duration::from_secs(120);

/// What the last tray validation of a dock saw.
#[derive(Default)]
pub(crate) struct TrayValidationState {
    last_run: Option<Instant>,
    taskbar_generation: usize,
    running_set: u64,
    unobserved_pins: Vec<String>,
}

/// Facts about the present that can make a validation due.
struct TrayValidationInputs<'a> {
    observer_running: bool,
    taskbar_generation: usize,
    running_set: u64,
    unobserved_pins: &'a [String],
    pin_owner_gone: bool,
}

/// Tray changes arrive as events, so validation only has to cover what those
/// events cannot report.
fn tray_validation_due(
    state: &TrayValidationState,
    inputs: &TrayValidationInputs<'_>,
    now: Instant,
) -> bool {
    !inputs.observer_running
        || inputs.pin_owner_gone
        || inputs.taskbar_generation != state.taskbar_generation
        || inputs.unobserved_pins != state.unobserved_pins
        // Only unobserved pins can change their answer when processes come and go.
        || (!inputs.unobserved_pins.is_empty() && inputs.running_set != state.running_set)
        || state
            .last_run
            .is_none_or(|last| now.saturating_duration_since(last) >= TRAY_VALIDATION_BACKOFF)
}

/// Order-independent fingerprint of the tracked windows.
fn running_set_signature(windows: &[RunningWindow]) -> u64 {
    windows.iter().fold(0, |signature: u64, window| {
        signature.wrapping_add(
            (window.hwnd as u64 ^ (u64::from(window.pid) << 32))
                .wrapping_mul(0x9E37_79B9_7F4A_7C15),
        )
    })
}

struct TrayValidationRequest {
    hwnd: usize,
    pins: Vec<String>,
    reply: mpsc::Sender<Vec<String>>,
}

static TRAY_VALIDATION_REQUESTS: IdleExitQueue<TrayValidationRequest> = IdleExitQueue::new();

/// Serves every dock's pending validation, then exits.
fn tray_validation_worker_main() {
    while let Some(request) = TRAY_VALIDATION_REQUESTS.next_or_retire() {
        // A panic drops the reply sender, which the dock reads as "try again".
        let active = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = crate::platform::live_tray::snapshot();
            tray::fallback_active_pins(&request.pins)
        }));
        if let Ok(active) = active
            && request.reply.send(active).is_ok()
        {
            // SAFETY: posting a wake-up message to the dock window.
            unsafe {
                PostMessageW(request.hwnd as HWND, WM_APP_ICONS, 0, 0);
            }
        }
    }
}

fn queue_tray_validation(request: TrayValidationRequest) -> bool {
    if !TRAY_VALIDATION_REQUESTS.push(request) {
        return true;
    }
    let started = std::thread::Builder::new()
        .name("otb-tray-validate".into())
        .spawn(tray_validation_worker_main);
    if started.is_err() {
        drop(TRAY_VALIDATION_REQUESTS.abort_start());
    }
    started.is_ok()
}

impl DockState {
    /// Binds a glyph surface and its optional silhouette halo onto the two
    /// child visuals of an icon group (halo first in z-order at creation).
    pub(crate) fn bind_icon_group(
        glyph: &VisualNode,
        backdrop: &VisualNode,
        surface: Option<&IDCompositionSurface>,
        backdrop_surface: Option<&IDCompositionSurface>,
    ) {
        backdrop.set_content(backdrop_surface);
        glyph.set_content(surface);
    }

    pub(crate) fn insert_loaded_icon_surface(
        &mut self,
        key: String,
        surface: IDCompositionSurface,
        surface_px: u32,
        requested_px: u32,
        raw: Option<RawIcon>,
        upgrade_prefix_len: usize,
    ) {
        self.icon_cache_epoch = self.icon_cache_epoch.wrapping_add(1);
        if upgrade_prefix_len == 0 {
            self.icon_retries.remove(&key);
        }
        let generation = self.next_icon_surface_gen;
        self.next_icon_surface_gen = self.next_icon_surface_gen.wrapping_add(1).max(1);
        // The glyph verdict is a single pixel scan, paid once here at load;
        // the entry caches it (and the halo surface) until the pill tone flips.
        let tone = raw.as_ref().map_or(
            opentaskbar_platform::icon_cache::GlyphTone::None,
            RawIcon::glyph_tone,
        );
        let backdrop_halo = dcomp::glyph_halo(tone, self.is_dark);
        let backdrop = match (backdrop_halo, raw.as_ref()) {
            (Some(halo), Some(raw)) => self.dcomp.create_glyph_backdrop_surface(raw, halo).ok(),
            _ => None,
        };
        self.icon_surfaces.insert(
            key,
            LoadedIconSurface {
                surface,
                surface_px: surface_px.max(1),
                requested_px: requested_px.max(1),
                generation,
                upgrade_prefix_len,
                raw,
                tone,
                backdrop_halo,
                backdrop,
            },
        );
    }

    /// Rebuilds glyph halos after a pill-tone change. Only entries whose
    /// required halo actually changed pay for a new surface, and each such
    /// entry gets a fresh generation so bound visuals rebind their backdrop.
    pub(crate) fn refresh_icon_backdrops(&mut self) {
        let pill_is_dark = self.is_dark;
        let mut entries: Vec<(String, Option<RawIcon>, Option<dcomp::GlyphHalo>)> = Vec::new();
        for (key, entry) in &self.icon_surfaces {
            let want = dcomp::glyph_halo(entry.tone, pill_is_dark);
            if want != entry.backdrop_halo {
                entries.push((key.clone(), entry.raw.clone(), want));
            }
        }
        for (key, raw, want) in entries {
            let backdrop = match (want, raw.as_ref()) {
                (Some(halo), Some(raw)) => self.dcomp.create_glyph_backdrop_surface(raw, halo).ok(),
                _ => None,
            };
            let generation = self.next_icon_surface_gen;
            self.next_icon_surface_gen = self.next_icon_surface_gen.wrapping_add(1).max(1);
            if let Some(entry) = self.icon_surfaces.get_mut(&key) {
                entry.backdrop = backdrop;
                entry.backdrop_halo = want;
                entry.generation = generation;
            }
        }
    }

    /// Validate registrations and resolve missing legacy registrations off the dock thread.
    pub(crate) fn request_tray_refresh(&mut self) {
        if self.tray_refresh_rx.is_none() {
            let pins = self.unobserved_tray_pins();
            self.start_tray_validation(pins, Instant::now());
        }
    }

    /// Periodic variant of [`Self::request_tray_refresh`]: validates only when
    /// something the tray events cannot report may have changed.
    pub(crate) fn request_tray_refresh_if_stale(&mut self, now: Instant) {
        if self.tray_refresh_rx.is_some() {
            return;
        }
        let pins = self.unobserved_tray_pins();
        let running_set = if pins.is_empty() {
            0
        } else {
            running_set_signature(&self.running_windows)
        };
        let inputs = TrayValidationInputs {
            observer_running: crate::platform::live_tray::is_running(),
            taskbar_generation: crate::platform::live_tray::taskbar_generation(),
            running_set,
            unobserved_pins: &pins,
            pin_owner_gone: self.tray_pin_owner_gone,
        };
        if tray_validation_due(&self.tray_validation, &inputs, now) {
            self.start_tray_validation(pins, now);
        }
    }

    fn unobserved_tray_pins(&self) -> Vec<String> {
        if self.settings.user_pinned_background_apps.is_empty() {
            return Vec::new();
        }
        let observed = crate::platform::live_tray::observed_pin_keys();
        self.settings
            .user_pinned_background_apps
            .iter()
            .filter(|pin| !observed.contains(&tray_host::canonical_pin_key(pin)))
            .cloned()
            .collect()
    }

    fn start_tray_validation(&mut self, pins: Vec<String>, now: Instant) {
        let (reply, rx) = mpsc::channel();
        let state = TrayValidationState {
            last_run: Some(now),
            taskbar_generation: crate::platform::live_tray::taskbar_generation(),
            running_set: running_set_signature(&self.running_windows),
            unobserved_pins: pins.clone(),
        };
        let request = TrayValidationRequest {
            hwnd: self.hwnd,
            pins,
            reply,
        };
        if queue_tray_validation(request) {
            self.tray_validation = state;
            self.tray_refresh_rx = Some(rx);
        }
    }

    fn sync_tray_update_subscription(&self) {
        // Unpinned tray artwork can change continuously. The dock only consumes
        // these updates when it has pinned background apps.
        if self.settings.user_pinned_background_apps.is_empty() {
            crate::platform::live_tray::unsubscribe_updates(self.hwnd);
        } else {
            crate::platform::live_tray::subscribe_updates(self.hwnd, WM_APP_ICONS);
        }
    }

    /// Refresh actual notification-area artwork independently of executable icons.
    pub(crate) fn sync_live_tray_icons(&mut self) -> bool {
        self.sync_tray_update_subscription();
        if let Some(rx) = &self.tray_refresh_rx {
            match rx.try_recv() {
                Ok(active) => {
                    self.fallback_tray_pins = active;
                    self.tray_refresh_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.tray_refresh_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        // Avoid locking `live_tray::store()` and cloning every icon and observed
        // pin key every 800 ms on idle docks that have no pinned background apps.
        if self.settings.user_pinned_background_apps.is_empty() {
            self.tray_pin_owner_gone = false;
            if self.active_tray_pins.is_empty() && self.tray_live_labels.is_empty() {
                return false;
            }
            self.active_tray_pins.clear();
            self.tray_live_labels.clear();
            self.hovered_tray_pin = None;
            self.tooltip_cache = None;
            self.rebuild_visual_tree();
            self.sync_window_bounds();
            return true;
        }
        let icons = crate::platform::live_tray::cached_snapshot();
        let observed = crate::platform::live_tray::observed_pin_keys();
        let active: Vec<_> = self
            .settings
            .user_pinned_background_apps
            .iter()
            .filter(|pin| {
                tray::live_pin_icon(&icons, pin).is_some()
                    || (!observed.contains(&tray_host::canonical_pin_key(pin))
                        && self.fallback_tray_pins.contains(pin))
            })
            .cloned()
            .collect();
        // A process that died without deregistering leaves its icon behind until
        // the next validation prunes it, so ask for one right away.
        self.tray_pin_owner_gone = active.iter().any(|pin| {
            tray::live_pin_icon(&icons, pin).is_some_and(|icon| {
                // SAFETY: `IsWindow` only inspects the handle value.
                unsafe { IsWindow(icon.hwnd as HWND) == 0 }
            })
        });
        let mut changed = self.active_tray_pins != active;
        if changed {
            self.active_tray_pins = active;
            self.hovered_tray_pin = None;
            self.tooltip_cache = None;
            self.rebuild_visual_tree();
            self.sync_window_bounds();
        }
        let labels = self
            .active_tray_pins
            .iter()
            .filter_map(|pin| {
                let icon = tray::live_pin_icon(&icons, pin)?;
                let label = if icon.tooltip.trim().is_empty() {
                    tray::friendly_name(&icon.exe_path)
                } else {
                    icon.tooltip.clone()
                };
                Some((pin.clone(), label))
            })
            .collect();
        if self.tray_live_labels != labels {
            self.tray_live_labels = labels;
            self.tooltip_cache = None;
            changed = true;
        }
        for pin in self.active_tray_pins.clone() {
            let key = tray::live_pin_surface_key(&pin);
            let image = tray::live_pin_icon(&icons, &pin).and_then(|icon| icon.image.as_ref());
            if let Some(image) = image {
                if self
                    .icon_surfaces
                    .get(&key)
                    .and_then(|entry| entry.raw.as_ref())
                    == Some(image)
                {
                    continue;
                }
                if let Ok(surface) = self.dcomp.create_scaled_icon_surface(
                    image,
                    icon_cache::ICON_PX,
                    icon_cache::ICON_PX,
                ) {
                    self.insert_loaded_icon_surface(
                        key,
                        surface,
                        icon_cache::ICON_PX,
                        icon_cache::ICON_PX,
                        Some(image.clone()),
                        0,
                    );
                    changed = true;
                }
            } else if self.icon_surfaces.remove(&key).is_some() {
                self.icon_cache_epoch = self.icon_cache_epoch.wrapping_add(1);
                changed = true;
            }
        }
        if changed {
            self.request_missing_icons();
        }
        changed
    }

    /// Whether a request for a key is already settled: a surface at the
    /// requested size is loaded and no candidate upgrade is pending. Mirrors
    /// the skip conditions of the request loop, so not queueing such a key is
    /// equivalent to queueing and then skipping it.
    pub(crate) fn icon_request_settled(
        loaded_px: Option<u32>,
        upgrade_prefix_len: usize,
        hwnd_keyed: bool,
        size_px: u32,
    ) -> bool {
        loaded_px == Some(size_px) && (upgrade_prefix_len == 0 || hwnd_keyed)
    }

    pub(crate) fn request_missing_icons(&mut self) {
        self.sync_tray_update_subscription();
        let now = Instant::now();
        let target_px = self.dock_icon_target_px();
        // Left empty on the steady path: tuples are only materialized for keys
        // that are not settled yet.
        let mut requested: Vec<(String, Vec<String>, Option<isize>, u32)> = Vec::new();
        for slot in &self.slots {
            let Some(key) = slot_icon_key(slot) else {
                continue;
            };
            let key = key.as_ref();
            let loaded = self.icon_surfaces.get(key);
            if !Self::icon_request_settled(
                loaded.map(|loaded| loaded.requested_px),
                loaded.map_or(0, |loaded| loaded.upgrade_prefix_len),
                key.starts_with("hwnd:") && slot.rep_hwnd.is_some(),
                target_px,
            ) {
                let candidates = if !slot.icon_candidates.is_empty() {
                    slot.icon_candidates.clone()
                } else if !slot.icon_source.trim().is_empty()
                    && !is_frame_host_exe(&slot.icon_source)
                {
                    vec![slot.icon_source.clone()]
                } else {
                    Vec::new()
                };
                requested.push((key.to_owned(), candidates, slot.rep_hwnd, target_px));
            }
            if slot.group_members.len() <= 1 {
                continue;
            }
            // Mosaic members 2-4 load through the same cache/worker path;
            // member 1 is the slot's own icon above. Identical keys (two
            // members sharing an executable) collapse to one load.
            let mut seen: Vec<String> = vec![key.to_owned()];
            for member in slot.group_members.iter().skip(1).take(3) {
                let Some(member_key) = group_member_icon_key(member) else {
                    continue;
                };
                let member_key = member_key.into_owned();
                if seen.iter().any(|k| k.eq_ignore_ascii_case(&member_key)) {
                    continue;
                }
                seen.push(member_key.clone());
                let loaded = self.icon_surfaces.get(&member_key);
                if Self::icon_request_settled(
                    loaded.map(|loaded| loaded.requested_px),
                    loaded.map_or(0, |loaded| loaded.upgrade_prefix_len),
                    member_key.starts_with("hwnd:") && member.rep_hwnd.is_some(),
                    target_px,
                ) {
                    continue;
                }
                let member_candidates = if !member.icon_candidates.is_empty() {
                    member.icon_candidates.clone()
                } else if !member.icon_source.trim().is_empty()
                    && !is_frame_host_exe(&member.icon_source)
                {
                    vec![member.icon_source.clone()]
                } else {
                    Vec::new()
                };
                requested.push((member_key, member_candidates, member.rep_hwnd, target_px));
            }
        }
        for pin in self
            .active_tray_pins
            .iter()
            .take(self.tray_pin_visuals.len())
        {
            if !pin.is_empty()
                && !self
                    .icon_surfaces
                    .contains_key(&tray::live_pin_surface_key(pin))
            {
                let resolved =
                    tray_host::resolve_pin_path(pin).unwrap_or_else(|| pin.trim().to_owned());
                let mut candidates = Vec::new();
                if !resolved.is_empty() && !resolved.starts_with("guid:") {
                    candidates.push(resolved);
                }
                if !pin.starts_with("guid:")
                    && !candidates
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(pin))
                {
                    candidates.push(pin.clone());
                }
                if !candidates.is_empty() {
                    requested.push((pin.clone(), candidates, None, icon_cache::ICON_PX));
                }
            }
        }
        for sv in &self.stack_visuals {
            if sv.path.is_empty() {
                continue;
            }
            let loaded = self.icon_surfaces.get(&sv.path);
            if Self::icon_request_settled(
                loaded.map(|loaded| loaded.requested_px),
                loaded.map_or(0, |loaded| loaded.upgrade_prefix_len),
                false,
                target_px,
            ) {
                continue;
            }
            requested.push((sv.path.clone(), vec![sv.path.clone()], None, target_px));
        }

        let mut missing: Vec<IconLoadRequest> = Vec::new();
        for (key, candidates, rep_hwnd, size_px) in requested {
            // Window-keyed icons must be obtained from their own HWND first.
            // A cached executable icon might otherwise hide a Chrome profile badge.
            if key.starts_with("hwnd:") && rep_hwnd.is_some() {
                let needs_load = self
                    .icon_surfaces
                    .get(&key)
                    .is_none_or(|loaded| loaded.requested_px != size_px);
                if needs_load
                    && IconRetryState::should_attempt(self.icon_retries.get(&key), &candidates, now)
                    && self.in_flight_icons.insert(key.clone())
                {
                    missing.push(IconLoadRequest {
                        key,
                        candidates,
                        rep_hwnd,
                        size_px,
                    });
                }
                continue;
            }
            if let Some(loaded) = self.icon_surfaces.get(&key)
                && loaded.requested_px == size_px
            {
                let prefix_len = loaded.upgrade_prefix_len.min(candidates.len());
                if prefix_len == 0 {
                    continue;
                }
                let upgrade_candidates = candidates[..prefix_len].to_vec();
                match probe_cached_icon_candidates(&upgrade_candidates, |cand| {
                    icon_cache::read_cached_raw_sized(cand, size_px).and_then(|raw| {
                        self.dcomp
                            .create_app_icon_surface(&raw)
                            .ok()
                            .map(|surface| (surface, raw))
                    })
                }) {
                    IconCacheProbe::PrimaryHit((surf, raw)) => {
                        let surf_px = raw.width.max(1);
                        self.insert_loaded_icon_surface(key, surf, surf_px, size_px, Some(raw), 0);
                        continue;
                    }
                    IconCacheProbe::FallbackHit {
                        surface: (surface, raw),
                        upgrade_prefix_len,
                    } => {
                        let surf_px = raw.width.max(1);
                        self.insert_loaded_icon_surface(
                            key.clone(),
                            surface,
                            surf_px,
                            size_px,
                            Some(raw),
                            upgrade_prefix_len,
                        );
                        let higher = upgrade_candidates[..upgrade_prefix_len].to_vec();
                        if IconRetryState::should_attempt(self.icon_retries.get(&key), &higher, now)
                            && self.in_flight_icons.insert(key.clone())
                        {
                            missing.push(IconLoadRequest {
                                key,
                                candidates: higher,
                                rep_hwnd: None,
                                size_px,
                            });
                        }
                        continue;
                    }
                    IconCacheProbe::Miss => {
                        if IconRetryState::should_attempt(
                            self.icon_retries.get(&key),
                            &upgrade_candidates,
                            now,
                        ) && self.in_flight_icons.insert(key.clone())
                        {
                            missing.push(IconLoadRequest {
                                key,
                                candidates: upgrade_candidates,
                                rep_hwnd: None,
                                size_px,
                            });
                        }
                        continue;
                    }
                }
            }
            // Fast synchronous hit from memory/disk cache before spawning a worker.
            match probe_cached_icon_candidates(&candidates, |cand| {
                icon_cache::read_cached_raw_sized(cand, size_px).and_then(|raw| {
                    self.dcomp
                        .create_app_icon_surface(&raw)
                        .ok()
                        .map(|surface| (surface, raw))
                })
            }) {
                IconCacheProbe::PrimaryHit((surf, raw)) => {
                    let surf_px = raw.width.max(1);
                    self.insert_loaded_icon_surface(key, surf, surf_px, size_px, Some(raw), 0);
                    continue;
                }
                IconCacheProbe::FallbackHit {
                    surface: (surface, raw),
                    upgrade_prefix_len,
                } => {
                    let surf_px = raw.width.max(1);
                    self.insert_loaded_icon_surface(
                        key.clone(),
                        surface,
                        surf_px,
                        size_px,
                        Some(raw),
                        upgrade_prefix_len,
                    );
                    let upgrade_candidates = candidates[..upgrade_prefix_len].to_vec();
                    if IconRetryState::should_attempt(
                        self.icon_retries.get(&key),
                        &upgrade_candidates,
                        now,
                    ) && self.in_flight_icons.insert(key.clone())
                    {
                        missing.push(IconLoadRequest {
                            key,
                            candidates: upgrade_candidates,
                            rep_hwnd: None,
                            size_px,
                        });
                    }
                    continue;
                }
                IconCacheProbe::Miss => {}
            }
            if !IconRetryState::should_attempt(self.icon_retries.get(&key), &candidates, now) {
                continue;
            }
            if self.in_flight_icons.insert(key.clone()) {
                missing.push(IconLoadRequest {
                    key,
                    candidates,
                    rep_hwnd,
                    size_px,
                });
            }
        }
        if missing.is_empty() {
            return;
        }
        let rollback_keys: Vec<String> = missing.iter().map(|req| req.key.clone()).collect();
        let pending = self.pending_icons.clone();
        let hwnd_val = self.hwnd;
        let spawned = std::thread::Builder::new()
            .name("dock-icons".to_owned())
            .spawn(move || {
                let mut results = Vec::with_capacity(missing.len());
                for req in missing {
                    let size_px = req.size_px;
                    let window_icon = || {
                        req.rep_hwnd
                            .filter(|&hwnd| hwnd != 0)
                            .and_then(|hwnd| icon_cache::extract_hwnd_icon_bgra(hwnd, size_px))
                    };
                    let candidate_icon =
                        || icon_cache::resolve_first_valid(&req.candidates, size_px);
                    let resolved = if req.key.starts_with("hwnd:") {
                        window_icon().or_else(candidate_icon)
                    } else {
                        candidate_icon().or_else(window_icon)
                    }
                    .or_else(|| {
                        req.candidates.iter().find_map(|c| {
                            if c.starts_with("guid:") {
                                return None;
                            }
                            let path = Path::new(c);
                            // Prefer a real icon from an executable target over the
                            // generic shell "unknown file" (globe) icon.
                            if path
                                .extension()
                                .and_then(|ext| ext.to_str())
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                                && let Some(icon) = icon_cache::resolve_first_valid(
                                    std::slice::from_ref(c),
                                    size_px,
                                )
                            {
                                return Some(icon);
                            }
                            icon_cache::instant_generic_icon_for_path(path, false)
                        })
                    });
                    results.push(IconLoadResult {
                        key: req.key,
                        signature: req.candidates,
                        requested_px: size_px,
                        icon: resolved,
                    });
                }
                if let Ok(mut queue) = pending.lock() {
                    queue.push(results);
                }
                unsafe {
                    let _ = PostMessageW(hwnd_val as HWND, WM_APP_ICONS, 0, 0);
                }
            });
        if spawned.is_err() {
            for key in rollback_keys {
                self.in_flight_icons.remove(&key);
            }
        }
    }

    pub(crate) fn drain_loaded_icons(&mut self) {
        let batches: Vec<Vec<IconLoadResult>> = {
            let Ok(mut queue) = self.pending_icons.lock() else {
                return;
            };
            std::mem::take(&mut *queue)
        };
        if batches.is_empty() {
            return;
        }
        let now = Instant::now();
        for batch in batches {
            for item in batch {
                self.in_flight_icons.remove(&item.key);
                if let Some(raw) = item.icon
                    && let Ok(surface) = self.dcomp.create_app_icon_surface(&raw)
                {
                    let surf_px = raw.width.max(1);
                    self.insert_loaded_icon_surface(
                        item.key,
                        surface,
                        surf_px,
                        item.requested_px,
                        Some(raw),
                        0,
                    );
                } else {
                    let next = IconRetryState::record_failure(
                        self.icon_retries.get(&item.key),
                        item.signature,
                        now,
                    );
                    self.icon_cache_epoch = self.icon_cache_epoch.wrapping_add(1);
                    self.icon_retries.insert(item.key, next);
                }
            }
        }
        self.update_visuals();
    }

    pub(crate) fn refresh_folder_snapshot_async(&mut self, path: &str) {
        if path.trim().is_empty() {
            return;
        }
        let Some(scan_gen) = self.folder_snapshots.mark_in_flight(path) else {
            return;
        };
        let folder_path = path.to_owned();
        let key = canonical_folder_key(&folder_path);
        let pending = self.pending_folder_snapshots.clone();
        let hwnd_val = self.hwnd;
        let spawned = std::thread::Builder::new()
            .name("dock-folder-snap".to_owned())
            .spawn(move || {
                let result = match read_stack_entries_bounded(
                    &folder_path,
                    layout::STACK_FLYOUT_MAX_ITEMS,
                ) {
                    Some((entries, total_count)) => FolderSnapshotResult {
                        key,
                        generation: scan_gen,
                        entries: Some(entries),
                        total_count,
                        refreshed_at: Instant::now(),
                    },
                    None => FolderSnapshotResult {
                        key,
                        generation: scan_gen,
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
            });
        if spawned.is_err() {
            self.folder_snapshots.clear_in_flight(path, scan_gen);
        }
    }

    pub(crate) fn drain_folder_snapshots(&mut self) {
        let updates: Vec<FolderSnapshotResult> = {
            let Ok(mut queue) = self.pending_folder_snapshots.lock() else {
                return;
            };
            std::mem::take(&mut *queue)
        };
        if updates.is_empty() {
            return;
        }
        let mut any_applied = false;
        for update in updates {
            any_applied |= self.folder_snapshots.complete(update);
        }
        self.folder_snapshots.prune(&self.settings.stack_folders);
        if any_applied && self.hovered_stack.is_some() {
            self.tooltip_cache = None;
            self.update_visuals();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_validation_runs_on_generation_change_or_backoff_but_not_steady_state() {
        assert_eq!(TRAY_VALIDATION_BACKOFF, Duration::from_secs(120));
        let start = Instant::now();
        let pins = vec![r"path:c:\apps\tray.exe".to_owned()];
        let state = TrayValidationState {
            last_run: Some(start),
            taskbar_generation: 3,
            running_set: 7,
            unobserved_pins: pins.clone(),
        };
        let steady = || TrayValidationInputs {
            observer_running: true,
            taskbar_generation: 3,
            running_set: 7,
            unobserved_pins: &pins,
            pin_owner_gone: false,
        };
        for tick in 0..150 {
            let now = start + Duration::from_millis(800) * tick;
            assert!(!tray_validation_due(&state, &steady(), now), "tick {tick}");
        }
        let due = |inputs: TrayValidationInputs<'_>| tray_validation_due(&state, &inputs, start);
        assert!(due(TrayValidationInputs {
            observer_running: false,
            ..steady()
        }));
        assert!(due(TrayValidationInputs {
            taskbar_generation: 4,
            ..steady()
        }));
        assert!(due(TrayValidationInputs {
            running_set: 8,
            ..steady()
        }));
        assert!(due(TrayValidationInputs {
            unobserved_pins: &[],
            ..steady()
        }));
        assert!(due(TrayValidationInputs {
            pin_owner_gone: true,
            ..steady()
        }));
        assert!(tray_validation_due(
            &state,
            &steady(),
            start + TRAY_VALIDATION_BACKOFF
        ));
        assert!(tray_validation_due(
            &TrayValidationState::default(),
            &steady(),
            start
        ));

        let observed = TrayValidationState {
            unobserved_pins: Vec::new(),
            ..state
        };
        let processes_changed = TrayValidationInputs {
            running_set: 8,
            unobserved_pins: &[],
            ..steady()
        };
        assert!(!tray_validation_due(&observed, &processes_changed, start));
    }
}
