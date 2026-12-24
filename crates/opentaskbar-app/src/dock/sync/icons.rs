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

/// One icon on its way through the loaders, with the dock that asked for it.
struct IconLoadJob {
    hwnd: usize,
    request: IconLoadRequest,
    finished: IconResultQueue,
}

impl IconLoadJob {
    /// Loads the icon and hands the outcome to the dock, also when nothing came of it: an
    /// unanswered icon would stay in flight and never be asked for again.
    fn run(self, resolve: impl Fn(&IconLoadRequest) -> Option<(usize, RawIcon)>) {
        let result = load_icon(self.request, resolve);
        if let Ok(mut finished) = self.finished.lock() {
            finished.push(result);
        }
        // SAFETY: posting a wake-up message carries no pointers.
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_APP_ICONS, 0, 0);
        }
    }
}

/// Icons of every dock. The loader count bounds the threads and extraction processes that a
/// burst of requests can start, and leaves one free while another waits for a slow icon.
static ICON_LOADS: IdleExitQueue<IconLoadJob> = IdleExitQueue::with_workers(2);
/// Icons on network drives, which can block for many seconds, never hold up the local ones.
static REMOTE_ICON_LOADS: IdleExitQueue<IconLoadJob> = IdleExitQueue::new();

/// Serves queued loads until none are left.
fn run_icon_loader(
    queue: &IdleExitQueue<IconLoadJob>,
    resolve: impl Fn(&IconLoadRequest) -> Option<(usize, RawIcon)>,
) {
    while let Some(job) = queue.next_or_retire() {
        // A rebuilt dock has a new window and asks for its icons itself.
        // SAFETY: `IsWindow` only inspects the handle value.
        if unsafe { IsWindow(job.hwnd as HWND) } != 0 {
            job.run(&resolve);
        }
    }
}

fn queue_icon_load(job: IconLoadJob) {
    let remote = job
        .request
        .candidates
        .iter()
        .any(|spec| icon_cache::is_remote_spec(spec));
    let queue = if remote {
        &REMOTE_ICON_LOADS
    } else {
        &ICON_LOADS
    };
    if !queue.push(job) {
        return;
    }
    let started = std::thread::Builder::new()
        .name("dock-icons".to_owned())
        .spawn(move || run_icon_loader(queue, resolve_icon));
    if started.is_err() {
        for job in queue.abort_start() {
            job.run(|_| None);
        }
    }
}

/// Resolves one request away from the dock thread. A miss stays a miss: the dock keeps the icon
/// it has, or its letter tile, and asks again, instead of settling on a blank document. A panic
/// over damaged artwork counts as a miss of this one icon.
fn load_icon(
    req: IconLoadRequest,
    resolve: impl Fn(&IconLoadRequest) -> Option<(usize, RawIcon)>,
) -> IconLoadResult {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let icon = catch_unwind(AssertUnwindSafe(|| resolve(&req)))
        .ok()
        .flatten();
    if !req.look.is_original()
        && let Some((_, icon)) = &icon
    {
        // Fills the bake cache, so the icon appears restyled at once.
        drop(catch_unwind(AssertUnwindSafe(|| {
            opentaskbar_platform::icon_style::bake(icon, req.look, req.size_px)
        })));
    }
    IconLoadResult {
        key: req.key,
        signature: req.candidates,
        requested_px: req.size_px,
        icon,
    }
}

/// The best icon available for `req` and the rank of the candidate it came from.
fn resolve_icon(req: &IconLoadRequest) -> Option<(usize, RawIcon)> {
    let size_px = req.size_px;
    let window_icon = || {
        let exe = req
            .candidates
            .iter()
            .map(String::as_str)
            .rfind(|spec| spec.to_ascii_lowercase().ends_with(".exe"));
        req.rep_hwnd
            .filter(|&hwnd| hwnd != 0)
            .and_then(|hwnd| icon_cache::extract_hwnd_icon_bgra(hwnd, exe, size_px))
    };
    let file_icon = || icon_cache::resolve_ranked(&req.candidates, size_px);
    if req.key.starts_with("hwnd:") {
        let icon = window_icon().or_else(|| file_icon().map(|(_, icon)| icon));
        if let Some(icon) = &icon {
            icon_cache::insert_memory_cache_sized(&req.key, size_px, icon);
        }
        icon.map(|icon| (0, icon))
    } else {
        file_icon().or_else(|| window_icon().map(|icon| (req.candidates.len(), icon)))
    }
}

/// Candidates to load for an icon, or its bare source when the list is empty.
fn icon_candidates_or_source(candidates: &[String], source: &str) -> Vec<String> {
    if !candidates.is_empty() {
        candidates.to_vec()
    } else if !source.trim().is_empty() && !is_frame_host_exe(source) {
        vec![source.to_owned()]
    } else {
        Vec::new()
    }
}

#[derive(Debug, PartialEq, Eq)]
enum IconResultUse {
    /// The icon left the dock, or changed its identity or size, while this was loading.
    Stale,
    /// Nothing better than what is on screen; try again later.
    Failed,
    Show,
}

/// What a finished load is good for now. `loaded_rank` is the candidate rank of the surface on
/// screen, if any (0 = first choice).
fn icon_result_use(
    wanted: &[IconLoadRequest],
    loaded_rank: Option<usize>,
    item: &IconLoadResult,
) -> IconResultUse {
    let current = wanted.iter().any(|req| {
        req.key == item.key
            && req.candidates.starts_with(&item.signature)
            && (req.size_px == item.requested_px || loaded_rank.is_none())
    });
    if !current {
        return IconResultUse::Stale;
    }
    match &item.icon {
        Some((rank, _)) if loaded_rank.is_none_or(|loaded| loaded >= *rank) => IconResultUse::Show,
        _ => IconResultUse::Failed,
    }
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

    pub(crate) fn compute_icon_backdrop(
        &self,
        raw: Option<&RawIcon>,
    ) -> (
        opentaskbar_platform::icon_cache::GlyphTone,
        Option<dcomp::GlyphHalo>,
        Option<IDCompositionSurface>,
    ) {
        // The glyph verdict is a single pixel scan, paid once here at load;
        // the entry caches it (and the halo surface) until the pill tone flips.
        let tone = raw.map_or(
            opentaskbar_platform::icon_cache::GlyphTone::None,
            RawIcon::glyph_tone,
        );
        let backdrop_halo = dcomp::glyph_halo(tone, self.is_dark);
        let backdrop = match (backdrop_halo, raw) {
            (Some(halo), Some(raw)) => self.dcomp.create_glyph_backdrop_surface(raw, halo).ok(),
            _ => None,
        };
        (tone, backdrop_halo, backdrop)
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
        let prev_styled = self
            .icon_surfaces
            .get(&key)
            .filter(|entry| !entry.look.is_original())
            .map(|entry| (entry.surface.clone(), entry.surface_px, entry.look));
        let generation = self.next_icon_surface_gen;
        self.next_icon_surface_gen = self.next_icon_surface_gen.wrapping_add(1).max(1);
        let (tone, backdrop_halo, backdrop) = self.compute_icon_backdrop(raw.as_ref());
        self.icon_surfaces.insert(
            key.clone(),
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
                look: opentaskbar_platform::icon_style::IconLook::default(),
            },
        );
        self.settle_inserted_icon(&key, prev_styled);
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

    /// Every icon in the dock without a final surface at the current size.
    fn wanted_icons(&self) -> Vec<IconLoadRequest> {
        let target_px = self.dock_icon_target_px();
        // Left empty on the steady path: tuples are only materialized for keys
        // that are not settled yet.
        let mut requested = Vec::new();
        let mut want = |key: String, candidates, rep_hwnd, size_px| {
            let look = self.wanted_icon_look(&key);
            requested.push(IconLoadRequest {
                key,
                candidates,
                rep_hwnd,
                size_px,
                look,
            });
        };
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
                want(
                    key.to_owned(),
                    icon_candidates_or_source(&slot.icon_candidates, &slot.icon_source),
                    slot.rep_hwnd,
                    target_px,
                );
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
                want(
                    member_key,
                    icon_candidates_or_source(&member.icon_candidates, &member.icon_source),
                    member.rep_hwnd,
                    target_px,
                );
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
                    want(pin.clone(), candidates, None, icon_cache::ICON_PX);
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
            want(sv.path.clone(), vec![sv.path.clone()], None, target_px);
        }
        requested
    }

    pub(crate) fn request_missing_icons(&mut self) {
        self.sync_tray_update_subscription();
        let now = Instant::now();
        for mut req in self.wanted_icons() {
            if self.in_flight_icons.contains(&req.key) {
                continue;
            }
            if let Some(loaded) = self
                .icon_surfaces
                .get(&req.key)
                .filter(|loaded| loaded.requested_px == req.size_px)
            {
                // Only candidates that rank above the surface on screen are still open.
                req.candidates.truncate(loaded.upgrade_prefix_len);
                req.rep_hwnd = None;
                if req.candidates.is_empty() {
                    continue;
                }
            }
            // Checked before the cache probe: an icon that ran out of attempts must not
            // cost disk reads on every poll.
            if !self.icon_attempt_due(&req, now) {
                continue;
            }
            // Window-keyed icons must be obtained from their own HWND first.
            // A cached executable icon might otherwise hide a Chrome profile badge.
            if !req.key.starts_with("hwnd:") {
                match probe_cached_icon_candidates(&req.candidates, |cand| {
                    icon_cache::read_cached_raw_local(cand, req.size_px).and_then(|raw| {
                        self.dcomp
                            .create_app_icon_surface(&raw)
                            .ok()
                            .map(|surface| (surface, raw))
                    })
                }) {
                    IconCacheProbe::PrimaryHit((surface, raw)) => {
                        let surface_px = raw.width;
                        self.insert_loaded_icon_surface(
                            req.key,
                            surface,
                            surface_px,
                            req.size_px,
                            Some(raw),
                            0,
                        );
                        continue;
                    }
                    IconCacheProbe::FallbackHit {
                        surface: (surface, raw),
                        upgrade_prefix_len,
                    } => {
                        // The first choice at another size still beats a lesser candidate.
                        if self
                            .icon_surfaces
                            .get(&req.key)
                            .is_none_or(|loaded| loaded.upgrade_prefix_len >= upgrade_prefix_len)
                        {
                            let surface_px = raw.width;
                            self.insert_loaded_icon_surface(
                                req.key.clone(),
                                surface,
                                surface_px,
                                req.size_px,
                                Some(raw),
                                upgrade_prefix_len,
                            );
                        }
                        req.candidates.truncate(upgrade_prefix_len);
                        req.rep_hwnd = None;
                        if !self.icon_attempt_due(&req, now) {
                            continue;
                        }
                    }
                    IconCacheProbe::Miss => {}
                }
            }
            self.show_interim_icon(&req);
            self.in_flight_icons.insert(req.key.clone());
            queue_icon_load(IconLoadJob {
                hwnd: self.hwnd,
                request: req,
                finished: Arc::clone(&self.pending_icons),
            });
        }
    }

    fn icon_attempt_due(&self, req: &IconLoadRequest, now: Instant) -> bool {
        let failed = self.icon_retries.get(&req.key);
        IconRetryState::should_attempt(failed, &req.candidates, now)
            || (!self.icon_surfaces.contains_key(&req.key)
                && failed.is_some_and(|failed| failed.blank_retry_due(now)))
    }

    /// Bridges a load with the same icon at another size when memory still has it, so a
    /// display or DPI change does not fall back to letter tiles.
    fn show_interim_icon(&mut self, req: &IconLoadRequest) {
        if self.icon_surfaces.contains_key(&req.key) {
            return;
        }
        let known = std::iter::once((0, &req.key))
            .chain(req.candidates.iter().enumerate())
            .find_map(|(rank, spec)| {
                icon_cache::cached_at_any_size(spec, req.size_px).map(|raw| (rank, raw))
            });
        if let Some((rank, raw)) = known
            && let Ok(surface) = self.dcomp.create_app_icon_surface(&raw)
        {
            // No requested size: the entry stays unsettled until the real load arrives.
            let surface_px = raw.width;
            self.insert_loaded_icon_surface(
                req.key.clone(),
                surface,
                surface_px,
                0,
                Some(raw),
                rank,
            );
        }
    }

    fn record_icon_failure(&mut self, key: String, signature: Vec<String>) {
        let next =
            IconRetryState::record_failure(self.icon_retries.get(&key), signature, Instant::now());
        self.icon_cache_epoch = self.icon_cache_epoch.wrapping_add(1);
        self.icon_retries.insert(key, next);
    }

    pub(crate) fn drain_loaded_icons(&mut self) {
        let restyled = self.drain_baked_icons();
        let results: Vec<IconLoadResult> = {
            let Ok(mut queue) = self.pending_icons.lock() else {
                return;
            };
            std::mem::take(&mut *queue)
        };
        if results.is_empty() {
            if restyled {
                self.update_visuals();
            }
            return;
        }
        let wanted = self.wanted_icons();
        let mut stale = false;
        for item in results {
            self.in_flight_icons.remove(&item.key);
            let loaded_rank = self
                .icon_surfaces
                .get(&item.key)
                .map(|loaded| loaded.upgrade_prefix_len);
            match icon_result_use(&wanted, loaded_rank, &item) {
                IconResultUse::Stale => {
                    stale = true;
                    continue;
                }
                IconResultUse::Failed => {
                    self.record_icon_failure(item.key, item.signature);
                    continue;
                }
                IconResultUse::Show => {}
            }
            if let Some((rank, raw)) = item.icon
                && let Ok(surface) = self.dcomp.create_app_icon_surface(&raw)
            {
                let surface_px = raw.width;
                self.insert_loaded_icon_surface(
                    item.key.clone(),
                    surface,
                    surface_px,
                    item.requested_px,
                    Some(raw),
                    rank,
                );
                if rank > 0 {
                    // A better candidate missed its turn; it gets the usual bounded retries.
                    let mut open = item.signature;
                    open.truncate(rank);
                    self.record_icon_failure(item.key, open);
                }
            } else {
                self.record_icon_failure(item.key, item.signature);
            }
        }
        if stale {
            self.request_missing_icons();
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

    fn load(key: &str, candidates: &[&str]) -> IconLoadResult {
        load_icon(wanted(key, candidates, 96), resolve_icon)
    }

    /// A window of this thread that takes the loaders' wake-up messages.
    struct ReplyWindow(HWND);

    impl ReplyWindow {
        fn new() -> Self {
            // SAFETY: creates a message-only window of a system class, destroyed on drop.
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    windows_sys::w!("STATIC"),
                    std::ptr::null(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    windows_sys::Win32::UI::WindowsAndMessaging::HWND_MESSAGE,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null(),
                )
            };
            assert!(!hwnd.is_null());
            Self(hwnd)
        }
    }

    impl Drop for ReplyWindow {
        fn drop(&mut self) {
            // SAFETY: owns the window created in `new` on this thread.
            unsafe { DestroyWindow(self.0) };
        }
    }

    fn finished_keys(finished: &IconResultQueue) -> Vec<String> {
        finished
            .lock()
            .unwrap()
            .iter()
            .map(|result| result.key.clone())
            .collect()
    }

    fn art(edge: u32, bgr: [u8; 3]) -> RawIcon {
        let pixel = [bgr[0], bgr[1], bgr[2], 255];
        RawIcon {
            width: edge,
            height: edge,
            pixels: pixel.repeat((edge * edge) as usize).into(),
        }
    }

    fn wanted(key: &str, candidates: &[&str], size_px: u32) -> IconLoadRequest {
        IconLoadRequest {
            key: key.to_owned(),
            candidates: candidates.iter().map(|spec| (*spec).to_owned()).collect(),
            rep_hwnd: None,
            size_px,
            look: opentaskbar_platform::icon_style::IconLook::default(),
        }
    }

    #[test]
    fn a_slow_icon_does_not_hold_up_the_others_and_loaders_stay_bounded() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static QUEUE: IdleExitQueue<IconLoadJob> = IdleExitQueue::with_workers(2);
        let window = ReplyWindow::new();
        let finished = IconResultQueue::default();
        let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let (active, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut loaders = Vec::new();
        let sizes = [80, 112, 160, 224];
        for index in 0..40 {
            let (key, size) = if index == 0 {
                ("slow".to_owned(), 96)
            } else {
                (format!("app{index}"), sizes[index % sizes.len()])
            };
            let job = IconLoadJob {
                hwnd: window.0 as usize,
                request: wanted(&key, &[&key], size),
                finished: Arc::clone(&finished),
            };
            if QUEUE.push(job) {
                let (gate, active, peak) =
                    (Arc::clone(&gate), Arc::clone(&active), Arc::clone(&peak));
                loaders.push(std::thread::spawn(move || {
                    run_icon_loader(&QUEUE, |req| {
                        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(now, Ordering::SeqCst);
                        if req.key == "slow" {
                            let (open, opened) = &*gate;
                            drop(opened.wait_while(open.lock().unwrap(), |open| !*open));
                        }
                        active.fetch_sub(1, Ordering::SeqCst);
                        Some((0, art(req.size_px, [1, 2, 3])))
                    });
                }));
            }
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while finished_keys(&finished).len() < 39 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let before = finished_keys(&finished);
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        for loader in loaders {
            loader.join().unwrap();
        }
        assert_eq!(before.len(), 39, "the other icons must not wait");
        assert!(!before.contains(&"slow".to_owned()));
        assert_eq!(finished_keys(&finished).len(), 40);
        assert!(peak.load(Ordering::SeqCst) <= 2);
    }

    #[test]
    fn a_panic_over_one_icon_answers_it_and_the_rest_still_load() {
        let queue = IdleExitQueue::new();
        let window = ReplyWindow::new();
        let finished = IconResultQueue::default();
        for key in ["damaged", "next", "last"] {
            queue.push(IconLoadJob {
                hwnd: window.0 as usize,
                request: wanted(key, &[key], 96),
                finished: Arc::clone(&finished),
            });
        }
        run_icon_loader(&queue, |req| {
            assert_ne!(req.key, "damaged", "simulated decoder panic");
            Some((0, art(96, [1, 2, 3])))
        });
        let results = std::mem::take(&mut *finished.lock().unwrap());
        let loaded: Vec<_> = results
            .iter()
            .map(|result| (result.key.as_str(), result.icon.is_some()))
            .collect();
        assert_eq!(
            loaded,
            [("damaged", false), ("next", true), ("last", true)],
            "an unanswered icon would stay in flight for good"
        );
    }

    #[test]
    fn every_request_of_many_bursts_is_answered_across_display_scales() {
        static QUEUE: IdleExitQueue<IconLoadJob> = IdleExitQueue::with_workers(2);
        const BURSTS: usize = 200;
        let window = ReplyWindow::new();
        let finished = IconResultQueue::default();
        // The sizes one icon takes while its dock moves between displays.
        let sizes = [64, 80, 96, 112, 160, 224];
        for burst in 0..BURSTS {
            let mut loaders = Vec::new();
            for index in 0..12 {
                let key = format!("app{index}");
                let job = IconLoadJob {
                    hwnd: window.0 as usize,
                    request: wanted(&key, &[&key], sizes[(burst + index) % sizes.len()]),
                    finished: Arc::clone(&finished),
                };
                if QUEUE.push(job) {
                    loaders.push(std::thread::spawn(move || {
                        run_icon_loader(&QUEUE, |req| {
                            match (burst + req.size_px as usize / 16) % 7 {
                                0 => std::panic::resume_unwind(Box::new("damaged artwork")),
                                1 => None,
                                _ => Some((0, art(req.size_px, [1, 2, 3]))),
                            }
                        });
                    }));
                }
            }
            for loader in loaders {
                loader.join().expect("a loader survives damaged artwork");
            }
            let results = std::mem::take(&mut *finished.lock().unwrap());
            assert_eq!(results.len(), 12, "burst {burst}");
            for icon in results.iter().filter_map(|result| {
                let (_, icon) = result.icon.as_ref()?;
                Some((result.requested_px, icon.width))
            }) {
                assert_eq!(icon.0, icon.1);
            }
        }
    }

    #[test]
    fn a_failed_load_never_answers_with_a_blank_document() {
        for spec in [
            r"shell:AppsFolder\Missing.App_0000000000000!App",
            r"C:\icon-test-missing\app.exe",
            r"C:\icon-test-missing\app.lnk",
            r"C:\icon-test-missing\Downloads",
        ] {
            let result = load(spec, &[spec]);
            assert!(
                result.icon.is_none(),
                "{spec} must stay a failure that is retried"
            );
        }
    }

    #[test]
    fn a_lesser_candidate_is_reported_as_such() {
        let missing = r"shell:AppsFolder\Missing.App_0000000000000!App";
        let exe = r"C:\icon-test-rank\app.exe";
        icon_cache::insert_memory_cache_sized(exe, 96, &art(96, [10, 20, 200]));
        let result = load(missing, &[missing, exe]);
        assert_eq!(result.icon.map(|(rank, _)| rank), Some(1));
        assert_eq!(load(exe, &[exe]).icon.map(|(rank, _)| rank), Some(0));
    }

    #[test]
    fn late_results_never_replace_a_newer_or_better_icon() {
        let result = |rank: Option<usize>, signature: &[&str], px| IconLoadResult {
            key: "app".to_owned(),
            signature: signature.iter().map(|spec| (*spec).to_owned()).collect(),
            requested_px: px,
            icon: rank.map(|rank| (rank, art(8, [1, 2, 3]))),
        };
        let now = [wanted("app", &["app", "exe"], 96)];
        let judge = |loaded, item| icon_result_use(&now, loaded, &item);
        assert_eq!(
            judge(None, result(Some(0), &["app", "exe"], 96)),
            IconResultUse::Show
        );
        assert_eq!(
            judge(None, result(Some(1), &["app", "exe"], 96)),
            IconResultUse::Show
        );
        assert_eq!(
            judge(Some(1), result(Some(0), &["app"], 96)),
            IconResultUse::Show
        );
        // A failed or lesser load keeps the right icon on screen.
        assert_eq!(
            judge(Some(1), result(None, &["app"], 96)),
            IconResultUse::Failed
        );
        assert_eq!(
            judge(Some(0), result(Some(1), &["app", "exe"], 96)),
            IconResultUse::Failed
        );
        // Another size only bridges an empty slot; another identity never lands.
        assert_eq!(
            judge(Some(0), result(Some(0), &["app", "exe"], 64)),
            IconResultUse::Stale
        );
        assert_eq!(
            judge(None, result(Some(0), &["app", "exe"], 64)),
            IconResultUse::Show
        );
        assert_eq!(
            judge(None, result(Some(0), &["app", "old"], 96)),
            IconResultUse::Stale
        );
        assert_eq!(
            icon_result_use(&[], None, &result(Some(0), &["app"], 96)),
            IconResultUse::Stale
        );
    }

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
