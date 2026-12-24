//! Icon looks on the dock: decides which look each icon key shows and swaps in
//! artwork baked off the UI thread. The loader keeps owning the source pixels.

use crate::dock::worker_queue::IdleExitQueue;
use crate::dock::*;
use opentaskbar_core::settings::{AppIconStyle, IconStyle};
use opentaskbar_platform::icon_cache::GlyphTone;
use opentaskbar_platform::icon_style::{self, IconLook};
use std::hash::{Hash, Hasher};

/// Look rules of one dock and its background bakes.
#[derive(Default)]
pub(crate) struct IconStyleSync {
    rules: IconLookRules,
    rules_revision: Option<u64>,
    in_flight: HashSet<(String, IconLook)>,
    finished: Arc<Mutex<Vec<BakedIcon>>>,
}

/// Which icon keys depart from the global look.
#[derive(Default)]
struct IconLookRules {
    /// Per-app choices by icon key.
    apps: HashMap<String, IconStyle>,
    /// Executable icons that only stand in for notification-area artwork.
    tray_only: HashSet<String>,
}

struct BakeRequest {
    hwnd: usize,
    key: String,
    source: RawIcon,
    look: IconLook,
    requested_px: u32,
    finished: Arc<Mutex<Vec<BakedIcon>>>,
}

/// A finished bake on its way back to the dock that asked for it.
struct BakedIcon {
    key: String,
    source: RawIcon,
    look: IconLook,
    requested_px: u32,
    /// `None` when the artwork cannot be restyled and stays as it is.
    icon: Option<RawIcon>,
}

impl BakeRequest {
    fn finish(self, icon: Option<RawIcon>) {
        if let Ok(mut finished) = self.finished.lock() {
            finished.push(BakedIcon {
                key: self.key,
                source: self.source,
                look: self.look,
                requested_px: self.requested_px,
                icon,
            });
        }
        // SAFETY: posting a wake-up message carries no pointers.
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_APP_ICONS, 0, 0);
        }
    }
}

static BAKE_REQUESTS: IdleExitQueue<BakeRequest> = IdleExitQueue::new();

/// Serves every dock's pending bakes, then exits.
fn icon_bake_worker_main() {
    while let Some(request) = BAKE_REQUESTS.next_or_retire() {
        // A panic must not strand the queue, which would keep waiting for this worker.
        let icon = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            icon_style::bake(&request.source, request.look, request.requested_px)
        }))
        .ok()
        .flatten();
        request.finish(icon);
    }
}

fn queue_bake(request: BakeRequest) {
    if !BAKE_REQUESTS.push(request) {
        return;
    }
    let started = std::thread::Builder::new()
        .name("dock-icon-looks".into())
        .spawn(icon_bake_worker_main);
    if started.is_err() {
        for request in BAKE_REQUESTS.abort_start() {
            request.finish(None);
        }
    }
}

/// Icon keys drawn for `slot`, each with the group member it stands for.
fn drawn_icon_keys(slot: &DockSlot) -> Vec<(Cow<'_, str>, Option<&GroupMemberIcon>)> {
    let mut members = slot.group_members.iter();
    // A group draws its first member under the slot's own key.
    let first = slot_icon_key(slot).map(|key| (key, members.next()));
    first
        .into_iter()
        .chain(members.filter_map(|member| Some((group_member_icon_key(member)?, Some(member)))))
        .collect()
}

fn app_spec_matches_member(spec: &str, member: &GroupMemberIcon, pins: &[PinnedApp]) -> bool {
    let (spec, launch_path) = (spec.trim(), member.launch_path.trim());
    if spec.is_empty() {
        return false;
    }
    let spec_aumid = apps_folder_aumid_from_spec(spec).unwrap_or(spec);
    let member_aumid = member
        .aumid
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .or_else(|| apps_folder_aumid_from_spec(launch_path));
    launch_path.eq_ignore_ascii_case(spec)
        || member_aumid.is_some_and(|id| id.eq_ignore_ascii_case(spec_aumid))
        || specs_share_pin(spec, launch_path, pins)
}

impl IconLookRules {
    /// The first matching choice wins for an app, and the first app on the strip
    /// wins for a key that several of them draw.
    fn new(
        slots: &[DockSlot],
        pins: &[PinnedApp],
        running_windows: &[RunningWindow],
        choices: &[AppIconStyle],
        tray_pins: &[String],
    ) -> Self {
        let mut apps = HashMap::new();
        let mut tray_only: HashSet<String> = tray_pins.iter().cloned().collect();
        for slot in slots {
            for (key, member) in drawn_icon_keys(slot) {
                tray_only.remove(key.as_ref());
                let choice = choices.iter().find(|choice| match member {
                    Some(member) => app_spec_matches_member(&choice.app, member, pins),
                    None => app_spec_matches_slot(&choice.app, slot, pins, running_windows),
                });
                if let Some(choice) = choice {
                    apps.entry(key.into_owned()).or_insert(choice.style);
                }
            }
        }
        Self { apps, tray_only }
    }

    /// High contrast shows every icon as its app made it. Notification-area artwork
    /// reports state through its colours and stays original too, but an app tile
    /// that shares its executable icon is still restyled.
    fn style_for(&self, key: &str, global: IconStyle, high_contrast: bool) -> IconStyle {
        if high_contrast
            || key.starts_with(tray::LIVE_PIN_KEY_PREFIX)
            || self.tray_only.contains(key)
        {
            IconStyle::Original
        } else {
            self.apps.get(key).copied().unwrap_or(global)
        }
    }
}

/// Identity of every input [`IconLookRules::new`] reads. A window's executable
/// is fixed for its handle and process, so those two stand in for it.
fn rules_revision(slots: &[DockSlot], pins: &[PinnedApp], settings: &DockSettings) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for slot in slots {
        slot.launch_path.hash(&mut hasher);
        slot.aumid.hash(&mut hasher);
        slot.icon_key.hash(&mut hasher);
        slot.icon_candidates.hash(&mut hasher);
        slot.windows.len().hash(&mut hasher);
        for window in &slot.windows {
            (window.hwnd, window.pid).hash(&mut hasher);
        }
        slot.group_members.len().hash(&mut hasher);
        for member in &slot.group_members {
            member.launch_path.hash(&mut hasher);
            member.aumid.hash(&mut hasher);
            group_member_icon_key(member).hash(&mut hasher);
        }
    }
    for pin in pins {
        (&pin.launch_path, &pin.target_exe, &pin.aumid).hash(&mut hasher);
    }
    for choice in &settings.app_icon_styles {
        (&choice.app, choice.style).hash(&mut hasher);
    }
    settings.user_pinned_background_apps.hash(&mut hasher);
    hasher.finish()
}

/// The look `slot` was given on its own, or `None` when it follows the global one.
pub(crate) fn slot_icon_style(
    slot: &DockSlot,
    pins: &[PinnedApp],
    running_windows: &[RunningWindow],
    choices: &[AppIconStyle],
) -> Option<IconStyle> {
    if slot.group_index.is_some() {
        return None;
    }
    choices
        .iter()
        .find(|choice| app_spec_matches_slot(&choice.app, slot, pins, running_windows))
        .map(|choice| choice.style.resolved())
}

/// Stores `style` for the app in `slot`, or drops its choice for `None`. The app
/// may be saved under another form of its path, so matching entries are reused.
/// Returns whether the settings changed.
pub(crate) fn set_slot_icon_style(
    settings: &mut DockSettings,
    slot: &DockSlot,
    pins: &[PinnedApp],
    running_windows: &[RunningWindow],
    style: Option<IconStyle>,
) -> bool {
    let matches =
        |choice: &AppIconStyle| app_spec_matches_slot(&choice.app, slot, pins, running_windows);
    let Some(style) = style else {
        let before = settings.app_icon_styles.len();
        settings.app_icon_styles.retain(|choice| !matches(choice));
        return settings.app_icon_styles.len() != before;
    };
    let app = settings
        .app_icon_styles
        .iter()
        .find(|choice| matches(choice))
        .map_or_else(|| slot.launch_path.clone(), |choice| choice.app.clone());
    settings.set_app_icon_style(&app, style)
}

impl DockState {
    pub(crate) fn wanted_icon_look(&self, key: &str) -> IconLook {
        let high_contrast = self.system_colors.is_some();
        let rules = &self.icon_styles.rules;
        let style = rules.style_for(key, self.settings.icon_style, high_contrast);
        IconLook::new(style, self.is_dark)
    }

    /// Brings every loaded icon to the look it should have. Returns whether an
    /// icon changed on the spot; the others follow through [`WM_APP_ICONS`].
    pub(crate) fn sync_icon_styles(&mut self) -> bool {
        let revision = rules_revision(&self.slots, &self.pins, &self.settings);
        if self.icon_styles.rules_revision != Some(revision) {
            self.icon_styles.rules_revision = Some(revision);
            self.icon_styles.rules = IconLookRules::new(
                &self.slots,
                &self.pins,
                &self.running_windows,
                &self.settings.app_icon_styles,
                &self.settings.user_pinned_background_apps,
            );
        }
        let outdated: Vec<(String, IconLook)> = self
            .icon_surfaces
            .iter()
            .map(|(key, entry)| (key, entry.look, self.wanted_icon_look(key)))
            .filter(|(_, shown, wanted)| shown != wanted)
            .map(|(key, _, wanted)| (key.clone(), wanted))
            .collect();
        let mut changed = false;
        for (key, wanted) in outdated {
            changed |= self.apply_icon_look(&key, wanted);
        }
        changed
    }

    /// Settles the look of a just loaded icon. `previous` is the styled artwork it
    /// replaces, kept on screen while the new bake runs so upgrades never flash.
    pub(crate) fn settle_inserted_icon(
        &mut self,
        key: &str,
        previous: Option<(IDCompositionSurface, u32, IconLook)>,
    ) {
        let wanted = self.wanted_icon_look(key);
        if wanted.is_original() || self.apply_icon_look(key, wanted) {
            return;
        }
        if let Some((surface, surface_px, look)) = previous
            && let Some(entry) = self.icon_surfaces.get_mut(key)
            && entry.raw.is_some()
        {
            entry.surface = surface;
            entry.surface_px = surface_px;
            entry.tone = GlyphTone::None;
            entry.backdrop_halo = None;
            entry.backdrop = None;
            entry.look = look;
        }
    }

    /// Shows `look` when its pixels are ready. Otherwise the worker bakes them and
    /// the icon stays as it is until then. Returns whether the icon changed.
    fn apply_icon_look(&mut self, key: &str, look: IconLook) -> bool {
        let Some(entry) = self.icon_surfaces.get_mut(key) else {
            return false;
        };
        let requested_px = entry.requested_px;
        let Some(source) = entry.raw.clone() else {
            // Without source pixels there is nothing to restyle.
            entry.look = look;
            return false;
        };
        if look.is_original() {
            return self.show_icon_art(key, &source, None, look);
        }
        if let Some(styled) = icon_style::baked(&source, look, requested_px) {
            return self.show_icon_art(key, &source, Some(&styled), look);
        }
        if self.icon_styles.in_flight.insert((key.to_owned(), look)) {
            queue_bake(BakeRequest {
                hwnd: self.hwnd,
                key: key.to_owned(),
                source,
                look,
                requested_px,
                finished: Arc::clone(&self.icon_styles.finished),
            });
        }
        false
    }

    /// Puts `styled`, or the untouched source, on screen and records it as `look`.
    fn show_icon_art(
        &mut self,
        key: &str,
        source: &RawIcon,
        styled: Option<&RawIcon>,
        look: IconLook,
    ) -> bool {
        let art = styled.unwrap_or(source);
        let Ok(surface) = self.dcomp.create_app_icon_surface(art) else {
            return false;
        };
        // Looks bring their own contrast; only source artwork may need a halo.
        let (tone, backdrop_halo, backdrop) = if styled.is_some() {
            (GlyphTone::None, None, None)
        } else {
            self.compute_icon_backdrop(Some(source))
        };
        let Some(entry) = self.icon_surfaces.get_mut(key) else {
            return false;
        };
        entry.surface = surface;
        entry.surface_px = art.width.max(1);
        entry.generation = self.next_icon_surface_gen;
        entry.tone = tone;
        entry.backdrop_halo = backdrop_halo;
        entry.backdrop = backdrop;
        entry.look = look;
        self.next_icon_surface_gen = self.next_icon_surface_gen.wrapping_add(1).max(1);
        true
    }

    /// Applies finished bakes. Returns whether an icon changed.
    pub(crate) fn drain_baked_icons(&mut self) -> bool {
        let results = self
            .icon_styles
            .finished
            .lock()
            .map(|mut finished| std::mem::take(&mut *finished))
            .unwrap_or_default();
        let mut changed = false;
        for baked in results {
            let BakedIcon {
                key,
                source,
                look,
                requested_px,
                icon,
            } = baked;
            let current = self.icon_surfaces.get(&key).is_some_and(|entry| {
                entry.requested_px == requested_px
                    && entry
                        .raw
                        .as_ref()
                        .is_some_and(|raw| Arc::ptr_eq(&raw.pixels, &source.pixels))
            });
            let wanted = self.wanted_icon_look(&key);
            let request = (key, look);
            self.icon_styles.in_flight.remove(&request);
            let key = &request.0;
            changed |= if current && wanted == look {
                self.show_icon_art(key, &source, icon.as_ref(), look)
            } else {
                // The artwork or the setting moved on while the worker was busy.
                self.apply_icon_look(key, wanted)
            };
        }
        changed
    }

    /// Pixels on screen for `key`, for effects that redraw the icon themselves.
    pub(crate) fn displayed_icon_art(&self, key: &str) -> Option<RawIcon> {
        let entry = self.icon_surfaces.get(key)?;
        let source = entry.raw.as_ref()?;
        icon_style::baked(source, entry.look, entry.requested_px).or_else(|| Some(source.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITOR: &str = r"C:\Apps\Editor.exe";
    const EDITOR_LINK: &str = r"C:\Pins\Editor.lnk";
    const NOTES_ID: &str = "Contoso.Notes_8wekyb3d8bbwe!App";
    const NOTES: &str = r"shell:AppsFolder\Contoso.Notes_8wekyb3d8bbwe!App";

    fn test_slot(
        key: &str,
        pinned: bool,
        launch_path: &str,
        aumid: Option<&str>,
        icon_source: &str,
    ) -> DockSlot {
        let mut slot = DockSlot {
            key: key.to_owned(),
            pinned,
            label: "App".to_owned(),
            launch_path: launch_path.to_owned(),
            aumid: aumid.map(str::to_owned),
            icon_source: icon_source.to_owned(),
            icon_candidates: vec![icon_source.to_owned()],
            rep_hwnd: None,
            windows: Vec::new(),
            is_foreground: false,
            scale: 1.0,
            scale_velocity: 0.0,
            slide_x: 0.0,
            slide_vel_x: 0.0,
            press_scale: 1.0,
            press_vel: 0.0,
            bounce_started: None,
            bounce_kind: BounceKind::Launch,
            open_started: None,
            close_started: None,
            open_duration: Duration::ZERO,
            close_duration: Duration::ZERO,
            indicator_presence: 0.0,
            indicator_presence_vel: 0.0,
            indicator_active: 0.0,
            indicator_active_vel: 0.0,
            attention_started: None,
            attention_active: false,
            attention_dimmed: false,
            alert_badge: 0,
            badge: 0,
            group_index: None,
            group_members: Vec::new(),
            group_id: String::new(),
            secondary_icon_source: None,
            icon_key: None,
        };
        slot.icon_key = compute_slot_icon_key(&slot).map(Cow::into_owned);
        slot
    }

    fn test_pin(
        name: &str,
        launch_path: &str,
        target_exe: Option<&str>,
        aumid: Option<&str>,
    ) -> PinnedApp {
        PinnedApp {
            name: name.to_owned(),
            launch_path: launch_path.to_owned(),
            target_exe: target_exe.map(str::to_owned),
            aumid: aumid.map(str::to_owned),
            icon_source: target_exe.unwrap_or(launch_path).to_owned(),
        }
    }

    fn test_window(hwnd: usize, exe_path: &str, aumid: &str) -> RunningWindow {
        RunningWindow {
            hwnd,
            pid: 100,
            title: Arc::from("App"),
            exe_path: Arc::from(exe_path),
            aumid: Arc::from(aumid),
            is_foreground: false,
        }
    }

    fn choice(app: &str, style: IconStyle) -> AppIconStyle {
        AppIconStyle {
            app: app.to_owned(),
            style,
        }
    }

    fn member(launch_path: &str, aumid: Option<&str>) -> GroupMemberIcon {
        GroupMemberIcon {
            launch_path: launch_path.to_owned(),
            aumid: aumid.map(str::to_owned),
            icon_source: launch_path.to_owned(),
            icon_candidates: vec![launch_path.to_owned()],
            rep_hwnd: None,
            label: "App".to_owned(),
        }
    }

    /// An unpinned window of the editor, which draws its own window icon.
    fn running_editor_slot() -> DockSlot {
        let mut slot = test_slot("exe:editor", false, EDITOR, None, EDITOR);
        slot.rep_hwnd = Some(42);
        slot.windows.push(PreviewItem {
            hwnd: 42,
            pid: 100,
            title: "Editor".to_owned(),
        });
        slot.icon_key = compute_slot_icon_key(&slot).map(Cow::into_owned);
        slot
    }

    #[test]
    fn app_choice_beats_the_global_look_except_in_high_contrast() {
        let slots = [test_slot("pin:editor", true, EDITOR, None, EDITOR)];
        let choices = [choice(EDITOR, IconStyle::Original)];
        let rules = IconLookRules::new(&slots, &[], &[], &choices, &[]);
        let global = IconStyle::Neon;
        assert_eq!(rules.style_for(EDITOR, global, false), IconStyle::Original);
        assert_eq!(rules.style_for(r"C:\Apps\Other.exe", global, false), global);
        assert_eq!(
            rules.style_for(r"C:\Apps\Other.exe", global, true),
            IconStyle::Original
        );
    }

    #[test]
    fn tray_artwork_stays_original_unless_an_app_tile_draws_it() {
        let tray_pins = [EDITOR.to_owned(), r"C:\Apps\Mixer.exe".to_owned()];
        let slots = [test_slot("pin:editor", true, EDITOR, None, EDITOR)];
        let rules = IconLookRules::new(&slots, &[], &[], &[], &tray_pins);
        let global = IconStyle::Round;
        assert_eq!(rules.style_for(EDITOR, global, false), global);
        assert_eq!(
            rules.style_for(&tray_pins[1], global, false),
            IconStyle::Original
        );
        assert_eq!(
            rules.style_for(&tray::live_pin_surface_key(EDITOR), global, false),
            IconStyle::Original
        );
    }

    #[test]
    fn choices_follow_an_app_across_pinned_and_running_forms() {
        let pins = [
            test_pin("Editor", EDITOR_LINK, Some(EDITOR), None),
            test_pin("Notes", NOTES, None, Some(NOTES_ID)),
        ];
        let running = [test_window(42, EDITOR, "")];
        let slots = [
            test_slot("pin:editor", true, EDITOR_LINK, None, EDITOR),
            test_slot("pin:notes", true, NOTES, Some(NOTES_ID), NOTES),
            running_editor_slot(),
        ];
        let window_key = slots[2].icon_key.clone().unwrap();
        for saved_as in [EDITOR, EDITOR_LINK] {
            let choices = [
                choice(saved_as, IconStyle::Squircle),
                choice(NOTES, IconStyle::LiquidGlass),
            ];
            let rules = IconLookRules::new(&slots, &pins, &running, &choices, &[]);
            assert_eq!(rules.apps.get(EDITOR), Some(&IconStyle::Squircle));
            assert_eq!(rules.apps.get(&window_key), Some(&IconStyle::Squircle));
            assert_eq!(rules.apps.get(NOTES), Some(&IconStyle::LiquidGlass));
        }
    }

    #[test]
    fn choices_reach_every_group_member() {
        let pins = [test_pin("Editor", EDITOR_LINK, Some(EDITOR), None)];
        let mail = r"C:\Apps\Mail.exe";
        let mut group = test_slot("group:work", true, mail, None, mail);
        group.group_index = Some(0);
        group.group_members = vec![
            member(mail, None),
            member(NOTES, Some(NOTES_ID)),
            member(EDITOR, None),
        ];
        group.icon_key = compute_slot_icon_key(&group).map(Cow::into_owned);
        let choices = [
            choice(mail, IconStyle::Neon),
            choice(NOTES_ID, IconStyle::MinimalLine),
            choice(EDITOR_LINK, IconStyle::Round),
        ];
        let rules = IconLookRules::new(&[group], &pins, &[], &choices, &[]);
        assert_eq!(rules.apps.get(mail), Some(&IconStyle::Neon));
        assert_eq!(rules.apps.get(NOTES), Some(&IconStyle::MinimalLine));
        assert_eq!(rules.apps.get(EDITOR), Some(&IconStyle::Round));
    }

    #[test]
    fn first_app_on_the_strip_wins_for_shared_artwork() {
        let shared = r"C:\Apps\Shared.ico";
        let slots = [
            test_slot("pin:a", true, r"C:\Apps\A.exe", None, shared),
            test_slot("pin:b", true, r"C:\Apps\B.exe", None, shared),
        ];
        let choices = [
            choice(r"C:\Apps\B.exe", IconStyle::FrostedGlass),
            choice(r"C:\Apps\A.exe", IconStyle::Monochrome),
        ];
        let rules = IconLookRules::new(&slots, &[], &[], &choices, &[]);
        assert_eq!(rules.apps.get(shared), Some(&IconStyle::Monochrome));
    }

    #[test]
    fn rules_revision_follows_windows_pins_and_choices() {
        let pins = [test_pin("Editor", EDITOR_LINK, Some(EDITOR), None)];
        let mut slots = [test_slot("pin:editor", true, EDITOR_LINK, None, EDITOR)];
        let mut settings = DockSettings::default();
        let idle = rules_revision(&slots, &pins, &settings);
        assert_eq!(idle, rules_revision(&slots, &pins, &settings));
        assert_ne!(idle, rules_revision(&slots, &[], &settings));

        slots[0].windows = running_editor_slot().windows;
        let running = rules_revision(&slots, &pins, &settings);
        assert_ne!(idle, running);

        settings
            .app_icon_styles
            .push(choice(EDITOR, IconStyle::Neon));
        assert_ne!(running, rules_revision(&slots, &pins, &settings));
    }

    #[test]
    fn menu_choice_reuses_and_clears_other_saved_forms_of_the_app() {
        let pins = [test_pin("Editor", EDITOR_LINK, Some(EDITOR), None)];
        let running = [test_window(42, EDITOR, "")];
        let slot = running_editor_slot();
        let other = choice(r"C:\Apps\Other.exe", IconStyle::Round);
        let mut settings = DockSettings {
            app_icon_styles: vec![choice(EDITOR_LINK, IconStyle::Neon), other.clone()],
            ..DockSettings::default()
        };
        let set = |settings: &mut DockSettings, style| {
            set_slot_icon_style(settings, &slot, &pins, &running, style)
        };

        assert!(set(&mut settings, Some(IconStyle::Squircle)));
        assert_eq!(
            settings.app_icon_styles,
            [choice(EDITOR_LINK, IconStyle::Squircle), other.clone()]
        );
        assert!(!set(&mut settings, Some(IconStyle::Squircle)));

        settings
            .app_icon_styles
            .push(choice(EDITOR, IconStyle::Monochrome));
        assert!(set(&mut settings, None));
        assert_eq!(settings.app_icon_styles, std::slice::from_ref(&other));

        assert!(set(&mut settings, Some(IconStyle::Original)));
        assert_eq!(
            settings.app_icon_styles,
            [other, choice(EDITOR, IconStyle::Original)]
        );
        assert_eq!(
            slot_icon_style(&slot, &pins, &running, &settings.app_icon_styles),
            Some(IconStyle::Original)
        );
    }
}
