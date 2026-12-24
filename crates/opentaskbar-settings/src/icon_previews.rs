//! Background app-list loader and icon-look preview cache for the Themes page.
//!
//! Source icons (64 px straight BGRA) are resolved once per app on a single
//! worker thread, baked into the requested [`IconLook`]s, and converted to
//! [`RenderImage`]s. Rendering reads only finished images and shows neutral
//! placeholders until they arrive.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Context, RenderImage};
use opentaskbar_core::settings::{AppIconStyle, DockAppGroup, DockSettings, IconStyle};
use opentaskbar_platform::icon_cache::{self, ICON_PX, RawIcon};
use opentaskbar_platform::icon_style::{self, IconLook};
use opentaskbar_platform::pins::{self, PinnedApp};
use opentaskbar_platform::win32_helpers;

use crate::SettingsView;

/// Maximum number of user app icons shown side by side in each look card.
pub(crate) const CARD_PREVIEW_MAX_APPS: usize = 4;

/// One app row in the per-app icon look list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppIconRow {
    /// Stored spec: the matching override's spec if one exists, else `pin.launch_path`.
    pub(crate) spec: String,
    pub(crate) name: String,
    pub(crate) icon_candidates: Vec<String>,
}

/// Source artwork behind a preview image.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PreviewSource {
    /// One of the user's apps, identified by its row `spec`.
    App(String),
    /// Built-in artwork (`icon_style::sample_icon`) when no app icon is available.
    Sample,
}

/// Unique key for one baked preview image.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PreviewKey {
    pub(crate) source: PreviewSource,
    pub(crate) look: IconLook,
}

/// Effective icon style for an app row, resolving any `Unknown` value to `Original`.
#[must_use]
pub(crate) fn effective_app_style(settings: &DockSettings, spec: &str) -> IconStyle {
    settings
        .app_icon_style(spec)
        .unwrap_or(settings.icon_style)
        .resolved()
}

fn pin_icon_candidates(pin: &PinnedApp) -> Vec<String> {
    let mut out = Vec::with_capacity(4);
    let primary = pin.icon_source.trim();
    if !primary.is_empty() {
        out.push(primary.to_owned());
    }
    let exe = pin.target_exe.as_deref().unwrap_or(&pin.launch_path);
    for candidate in
        pins::icon_candidates_for_app(pin.aumid.as_deref(), exe, Some(&pin.launch_path))
    {
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&candidate))
        {
            out.push(candidate);
        }
    }
    out
}

fn fallback_app_name(spec: &str) -> String {
    let trimmed = spec.trim();
    if let Some(stem) = Path::new(trimmed).file_stem().and_then(|s| s.to_str())
        && !stem.trim().is_empty()
    {
        return stem.trim().to_owned();
    }
    trimmed.to_owned()
}

/// Builds the deduplicated dock app list plus any stored overrides that match
/// none of the pinned apps, so every override can be reset from Settings.
pub(crate) fn build_app_list<F>(
    system_pins: Vec<PinnedApp>,
    settings: &DockSettings,
    resolve_path: F,
) -> Vec<AppIconRow>
where
    F: Fn(&str) -> Option<PinnedApp>,
{
    let mut pins_out: Vec<PinnedApp> = Vec::new();
    let push_unique = |list: &mut Vec<PinnedApp>, pin: PinnedApp| {
        if !list
            .iter()
            .any(|existing| pins::pins_share_identity(existing, &pin))
        {
            list.push(pin);
        }
    };

    for pin in system_pins {
        let unpinned = settings
            .user_unpinned_apps
            .iter()
            .any(|spec| pins::spec_matches_pin(spec, &pin));
        if !unpinned {
            push_unique(&mut pins_out, pin);
        }
    }

    for spec in &settings.user_pinned_apps {
        if let Some(pin) = resolve_path(spec) {
            push_unique(&mut pins_out, pin);
        }
    }

    for group in &settings.app_groups {
        for member in &group.executable_paths {
            if let Some(pin) = resolve_path(member) {
                push_unique(&mut pins_out, pin);
            }
        }
    }

    let mut matched_overrides = vec![false; settings.app_icon_styles.len()];
    let mut rows = Vec::with_capacity(pins_out.len() + settings.app_icon_styles.len());

    for pin in pins_out {
        let matched = settings
            .app_icon_styles
            .iter()
            .enumerate()
            .find(|(idx, entry)| {
                !matched_overrides[*idx] && pins::spec_matches_pin(&entry.app, &pin)
            });
        let spec = if let Some((idx, entry)) = matched {
            matched_overrides[idx] = true;
            entry.app.clone()
        } else {
            pin.launch_path.clone()
        };
        let icon_candidates = pin_icon_candidates(&pin);
        rows.push(AppIconRow {
            spec,
            name: pin.name,
            icon_candidates,
        });
    }

    for (idx, entry) in settings.app_icon_styles.iter().enumerate() {
        if matched_overrides[idx] || entry.app.trim().is_empty() {
            continue;
        }
        if let Some(pin) = resolve_path(&entry.app) {
            let icon_candidates = pin_icon_candidates(&pin);
            rows.push(AppIconRow {
                spec: entry.app.clone(),
                name: pin.name,
                icon_candidates,
            });
        } else {
            rows.push(AppIconRow {
                spec: entry.app.clone(),
                name: fallback_app_name(&entry.app),
                icon_candidates: vec![entry.app.clone()],
            });
        }
    }

    rows
}

/// Computes the exact set of preview keys needed for the current page state:
/// the 8 style cards (up to 4 apps, or `Sample`) plus each app row in its
/// effective look.
pub(crate) fn desired_preview_keys(
    apps: &[AppIconRow],
    card_sources: &[PreviewSource],
    available_sources: &HashSet<String>,
    settings: &DockSettings,
    is_dark: bool,
) -> Vec<PreviewKey> {
    let mut keys = Vec::with_capacity(card_sources.len() * IconStyle::ALL.len() + apps.len());
    let mut seen = HashSet::with_capacity(keys.capacity());

    for style in IconStyle::ALL {
        let look = IconLook::new(style, is_dark);
        for source in card_sources {
            let available = match source {
                PreviewSource::Sample => true,
                PreviewSource::App(spec) => available_sources.contains(spec),
            };
            if !available {
                continue;
            }
            let key = PreviewKey {
                source: source.clone(),
                look,
            };
            if seen.insert(key.clone()) {
                keys.push(key);
            }
        }
    }

    for app in apps {
        if !available_sources.contains(&app.spec) {
            continue;
        }
        let style = effective_app_style(settings, &app.spec);
        let key = PreviewKey {
            source: PreviewSource::App(app.spec.clone()),
            look: IconLook::new(style, is_dark),
        };
        if seen.insert(key.clone()) {
            keys.push(key);
        }
    }

    keys
}

/// Finished and in-flight preview images, bounded to the keys currently in use.
#[derive(Default)]
pub(crate) struct PreviewCache {
    pub(crate) finished: HashMap<PreviewKey, Arc<RenderImage>>,
    pub(crate) in_flight: HashSet<PreviewKey>,
    pub(crate) failed: HashSet<PreviewKey>,
}

impl PreviewCache {
    /// Drops images that are no longer needed and returns only the missing keys
    /// that are neither finished nor already in flight.
    pub(crate) fn sync_requests(&mut self, desired: &[PreviewKey]) -> Vec<PreviewKey> {
        let desired_set: HashSet<&PreviewKey> = desired.iter().collect();
        self.finished.retain(|key, _| desired_set.contains(key));
        self.failed.retain(|key| desired_set.contains(key));
        self.in_flight.retain(|key| desired_set.contains(key));

        let mut to_request = Vec::new();
        for key in desired {
            if !self.finished.contains_key(key)
                && !self.failed.contains(key)
                && self.in_flight.insert(key.clone())
            {
                to_request.push(key.clone());
            }
        }
        to_request
    }

    pub(crate) fn complete(&mut self, key: PreviewKey, image: Option<Arc<RenderImage>>) {
        self.in_flight.remove(&key);
        match image {
            Some(image) => {
                self.finished.insert(key, image);
            }
            None => {
                self.failed.insert(key);
            }
        }
    }

    pub(crate) fn get(&self, key: &PreviewKey) -> Option<Arc<RenderImage>> {
        self.finished.get(key).cloned()
    }
}

/// Converts a straight-BGRA [`RawIcon`] into a GPUI [`RenderImage`].
pub(crate) fn raw_icon_to_render_image(icon: &RawIcon) -> Option<Arc<RenderImage>> {
    let image = image::RgbaImage::from_raw(icon.width, icon.height, icon.pixels.to_vec())?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

struct AppListInput {
    user_unpinned_apps: Vec<String>,
    user_pinned_apps: Vec<String>,
    app_groups: Vec<DockAppGroup>,
    app_icon_styles: Vec<AppIconStyle>,
}

impl AppListInput {
    fn from_settings(settings: &DockSettings) -> Self {
        Self {
            user_unpinned_apps: settings.user_unpinned_apps.clone(),
            user_pinned_apps: settings.user_pinned_apps.clone(),
            app_groups: settings.app_groups.clone(),
            app_icon_styles: settings.app_icon_styles.clone(),
        }
    }

    fn into_settings(self) -> DockSettings {
        DockSettings {
            user_unpinned_apps: self.user_unpinned_apps,
            user_pinned_apps: self.user_pinned_apps,
            app_groups: self.app_groups,
            app_icon_styles: self.app_icon_styles,
            ..Default::default()
        }
    }
}

enum WorkItem {
    LoadApps(AppListInput),
    Bake(PreviewKey),
}

struct LoadedApps {
    apps: Vec<AppIconRow>,
    available_sources: HashSet<String>,
    card_sources: Vec<PreviewSource>,
}

impl Default for LoadedApps {
    fn default() -> Self {
        Self {
            apps: Vec::new(),
            available_sources: HashSet::new(),
            card_sources: vec![PreviewSource::Sample],
        }
    }
}

#[derive(Default)]
struct WorkerState {
    queue: VecDeque<WorkItem>,
    running: bool,
    loaded: Option<LoadedApps>,
    sources: HashMap<String, RawIcon>,
    sample_source: Option<RawIcon>,
    completed: Vec<(PreviewKey, Option<Arc<RenderImage>>)>,
}

#[derive(Default)]
struct WorkerShared {
    state: Mutex<WorkerState>,
    cancelled: AtomicBool,
}

/// Clears `running` when a worker panics. A normal exit clears it under the
/// queue lock instead, so a worker started right afterwards keeps its flag.
struct PanicGuard(Arc<WorkerShared>);

impl Drop for PanicGuard {
    fn drop(&mut self) {
        if std::thread::panicking()
            && let Ok(mut state) = self.0.state.lock()
        {
            state.running = false;
        }
    }
}

fn preview_image(raw: RawIcon, look: IconLook) -> Option<Arc<RenderImage>> {
    let baked = if look.is_original() {
        raw
    } else {
        icon_style::bake(&raw, look, ICON_PX).unwrap_or(raw)
    };
    raw_icon_to_render_image(&baked)
}

/// Runs one work item. A panic over damaged artwork costs only that item; the page would
/// otherwise wait forever for it and for everything queued behind it.
fn guarded<T>(work: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok()
}

/// Resolves the app list with its source icons, or `None` once the page is closed.
fn load_apps(
    input: AppListInput,
    cancelled: &AtomicBool,
) -> Option<(LoadedApps, HashMap<String, RawIcon>)> {
    let _com = opentaskbar_platform::com::ComApartment::sta();
    let snapshot = input.into_settings();
    let apps = build_app_list(pins::load_pins(), &snapshot, pins::pin_from_path);
    let mut resolved_sources = HashMap::with_capacity(apps.len());
    let mut available_sources = HashSet::with_capacity(apps.len());
    let mut card_sources = Vec::with_capacity(CARD_PREVIEW_MAX_APPS);

    for app in &apps {
        if cancelled.load(Ordering::Acquire) {
            return None;
        }
        if let Some(raw) =
            guarded(|| icon_cache::resolve_first_valid(&app.icon_candidates, ICON_PX)).flatten()
        {
            if card_sources.len() < CARD_PREVIEW_MAX_APPS {
                card_sources.push(PreviewSource::App(app.spec.clone()));
            }
            available_sources.insert(app.spec.clone());
            resolved_sources.insert(app.spec.clone(), raw);
        }
    }
    if card_sources.is_empty() {
        card_sources.push(PreviewSource::Sample);
    }
    let loaded = LoadedApps {
        apps,
        available_sources,
        card_sources,
    };
    Some((loaded, resolved_sources))
}

fn run_worker_loop(shared: Arc<WorkerShared>) {
    let _guard = PanicGuard(Arc::clone(&shared));
    loop {
        if shared.cancelled.load(Ordering::Acquire) {
            break;
        }
        let next = match shared.state.lock() {
            Ok(mut state) => {
                if let Some(item) = state.queue.pop_front() {
                    item
                } else {
                    state.running = false;
                    break;
                }
            }
            Err(_) => break,
        };

        match next {
            WorkItem::LoadApps(input) => {
                let Some((loaded, sources)) = guarded(|| load_apps(input, &shared.cancelled))
                    .unwrap_or_else(|| Some(Default::default()))
                else {
                    return;
                };
                if let Ok(mut state) = shared.state.lock() {
                    state.sources = sources;
                    state.loaded = Some(loaded);
                }
            }
            WorkItem::Bake(key) => {
                let source = match shared.state.lock() {
                    Ok(mut state) => match &key.source {
                        PreviewSource::App(spec) => state.sources.get(spec).cloned(),
                        PreviewSource::Sample => Some(
                            state
                                .sample_source
                                .get_or_insert_with(|| icon_style::sample_icon(ICON_PX))
                                .clone(),
                        ),
                    },
                    Err(_) => break,
                };
                let image =
                    guarded(|| source.and_then(|raw| preview_image(raw, key.look))).flatten();
                if let Ok(mut state) = shared.state.lock() {
                    state.completed.push((key, image));
                }
            }
        }
    }
}

/// View-owned icon-appearance preview state and single background worker.
#[allow(clippy::struct_excessive_bools)] // independent view flags, not a state machine
pub(crate) struct IconPreviews {
    high_contrast: bool,
    apps: Vec<AppIconRow>,
    apps_requested: bool,
    apps_loaded: bool,
    available_sources: HashSet<String>,
    card_sources: Vec<PreviewSource>,
    cache: PreviewCache,
    shared: Arc<WorkerShared>,
    polling: bool,
}

impl IconPreviews {
    pub(crate) fn new() -> Self {
        Self {
            high_contrast: win32_helpers::forced_colors_enabled(),
            apps: Vec::new(),
            apps_requested: false,
            apps_loaded: false,
            available_sources: HashSet::new(),
            card_sources: Vec::new(),
            cache: PreviewCache::default(),
            shared: Arc::new(WorkerShared::default()),
            polling: false,
        }
    }

    pub(crate) fn high_contrast(&self) -> bool {
        self.high_contrast
    }

    pub(crate) fn apps_loaded(&self) -> bool {
        self.apps_loaded
    }

    pub(crate) fn apps(&self) -> &[AppIconRow] {
        &self.apps
    }

    pub(crate) fn card_sources(&self) -> &[PreviewSource] {
        &self.card_sources
    }

    pub(crate) fn image_for(
        &self,
        source: &PreviewSource,
        look: IconLook,
    ) -> Option<Arc<RenderImage>> {
        self.cache.get(&PreviewKey {
            source: source.clone(),
            look,
        })
    }

    pub(crate) fn app_image(&self, spec: &str, look: IconLook) -> Option<Arc<RenderImage>> {
        self.cache.get(&PreviewKey {
            source: PreviewSource::App(spec.to_owned()),
            look,
        })
    }

    /// Drains finished worker output and enqueues any newly needed preview work.
    pub(crate) fn sync(
        &mut self,
        settings: &DockSettings,
        is_dark: bool,
        cx: &mut Context<SettingsView>,
    ) {
        let _ = self.drain();

        if !self.apps_requested {
            self.apps_requested = true;
            if let Ok(mut state) = self.shared.state.lock() {
                state
                    .queue
                    .push_back(WorkItem::LoadApps(AppListInput::from_settings(settings)));
            }
            self.ensure_worker_started(cx);
            return;
        }

        if !self.apps_loaded {
            return;
        }

        let desired = desired_preview_keys(
            &self.apps,
            &self.card_sources,
            &self.available_sources,
            settings,
            is_dark,
        );
        let to_request = self.cache.sync_requests(&desired);
        if !to_request.is_empty() {
            if let Ok(mut state) = self.shared.state.lock() {
                for key in to_request {
                    state.queue.push_back(WorkItem::Bake(key));
                }
            }
            self.ensure_worker_started(cx);
        }
    }

    /// Installs finished worker items; returns `(changed, still_running)`.
    fn drain(&mut self) -> (bool, bool) {
        let mut changed = false;
        let running = if let Ok(mut state) = self.shared.state.lock() {
            if let Some(loaded) = state.loaded.take() {
                self.apps = loaded.apps;
                self.available_sources = loaded.available_sources;
                self.card_sources = loaded.card_sources;
                self.apps_loaded = true;
                changed = true;
            }
            for (key, image) in state.completed.drain(..) {
                self.cache.complete(key, image);
                changed = true;
            }
            state.running || state.loaded.is_some() || !state.completed.is_empty()
        } else {
            false
        };
        (changed, running)
    }

    fn ensure_worker_started(&mut self, cx: &mut Context<SettingsView>) {
        let should_spawn = match self.shared.state.lock() {
            Ok(mut state) => {
                if state.running || state.queue.is_empty() {
                    false
                } else {
                    state.running = true;
                    true
                }
            }
            Err(_) => return,
        };

        if should_spawn {
            let shared = Arc::clone(&self.shared);
            let spawned = std::thread::Builder::new()
                .name("otb-icon-previews".into())
                .spawn(move || run_worker_loop(shared));
            if spawned.is_err() {
                if let Ok(mut state) = self.shared.state.lock() {
                    state.running = false;
                    state.queue.clear();
                }
                return;
            }
        }

        if !self.polling {
            self.polling = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(33))
                        .await;
                    let keep_polling = this
                        .update(cx, |view, cx| {
                            let mut slot = view.icon_previews.borrow_mut();
                            let Some(previews) = slot.as_mut() else {
                                return false;
                            };
                            let (changed, running) = previews.drain();
                            if !running {
                                previews.polling = false;
                            }
                            if changed {
                                cx.notify();
                            }
                            running
                        })
                        .unwrap_or(false);
                    if !keep_polling {
                        break;
                    }
                }
            })
            .detach();
        }
    }
}

impl Drop for IconPreviews {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Release);
        if let Ok(mut state) = self.shared.state.lock() {
            state.queue.clear();
            state.sources.clear();
            state.sample_source = None;
            state.completed.clear();
            state.loaded = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bake_request(source: PreviewSource, style: IconStyle) -> WorkItem {
        WorkItem::Bake(PreviewKey {
            source,
            look: IconLook::new(style, true),
        })
    }

    #[test]
    fn a_panic_costs_only_its_own_work_item() {
        assert_eq!(guarded(|| 7), Some(7));
        assert_eq!(
            guarded(|| assert_eq!(1, 2, "simulated decoder panic")),
            None
        );
    }

    #[test]
    fn every_requested_preview_is_answered_and_the_worker_retires() {
        let shared = Arc::new(WorkerShared::default());
        {
            let mut state = shared.state.lock().unwrap();
            // Claims 64 px but holds a single pixel, like a damaged source.
            let damaged = RawIcon {
                width: ICON_PX,
                height: ICON_PX,
                pixels: Arc::from([1u8, 2, 3, 255]),
            };
            state.sources.insert("damaged".to_owned(), damaged);
            for source in [
                PreviewSource::App("damaged".to_owned()),
                PreviewSource::App("unknown".to_owned()),
                PreviewSource::Sample,
            ] {
                for style in IconStyle::ALL {
                    state.queue.push_back(bake_request(source.clone(), style));
                }
            }
            state.running = true;
        }
        run_worker_loop(Arc::clone(&shared));

        let state = shared.state.lock().unwrap();
        assert!(!state.running && state.queue.is_empty());
        assert_eq!(state.completed.len(), 3 * IconStyle::ALL.len());
        for (key, image) in &state.completed {
            assert_eq!(image.is_some(), key.source == PreviewSource::Sample);
        }
    }
}
