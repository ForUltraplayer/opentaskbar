#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::struct_excessive_bools)]
use crate::dock::dynamic_island::*;

pub(crate) const CLOCK_NOTE_MAX_CHARS: usize = 120;
pub use opentaskbar_platform::monitors::{
    resolve_dynamic_island_displays, resolve_effective_dynamic_island_displays,
    resolve_island_target_monitor,
};

pub struct DynamicIslandManager {
    pub(crate) windows: HashMap<String, Box<DynamicIslandWindow>>,
    pub(crate) reload_msg: u32,
    pub(crate) runtime: SharedRuntime,
    /// Island that owns the shared services (HUD / notifications / privacy) and
    /// shows the transient overlays: the primary monitor's island, else the first one.
    pub(crate) owner_key: Option<String>,
    /// Session locked or display off; also applies to islands created meanwhile.
    pub(crate) suspended: bool,
}

/// Resolves the user's chosen main display using the same rules as the dock.
/// Falls back to the Windows-primary monitor, then the first connected monitor.
fn main_dock_monitor<'a>(
    monitors: &'a [MonitorInfo],
    settings: &DockSettings,
) -> Option<&'a MonitorInfo> {
    super::super::monitors::main_dock_monitor_index(monitors, settings)
        .and_then(|idx| monitors.get(idx))
}

/// Returns whether Dynamic Island is effectively active on `device_name` given the
/// current connected monitor snapshot and settings (ignoring follow-mouse relocation).
#[allow(dead_code)]
pub fn is_dynamic_island_active_on_monitor(
    monitors: &[MonitorInfo],
    settings: &DockSettings,
    device_name: &str,
) -> bool {
    if !settings.dynamic_island_enable {
        return false;
    }
    let focus_filter = settings.focus_mode;
    let show_focus_widgets = settings.dynamic_island_show_focus_widgets();
    let selected: Vec<String> = widgets::active_widgets(settings)
        .into_iter()
        .map(|w| w.id.to_string())
        .filter(|id| !focus_filter || (show_focus_widgets && is_focus_mode_widget(id)))
        .collect();
    resolve_effective_dynamic_island_displays(monitors, settings, &selected)
        .iter()
        .any(|(_, mon, _)| super::super::monitors::monitor_matches_target(mon, device_name))
}

impl DynamicIslandManager {
    pub fn new(runtime: SharedRuntime) -> Self {
        register_island_class();
        let reload_msg =
            unsafe { RegisterWindowMessageW(wide(settings_ui::RELOAD_MSG_NAME).as_ptr()) };
        Self {
            windows: HashMap::new(),
            reload_msg,
            runtime,
            owner_key: None,
            suspended: false,
        }
    }

    /// Finishes painting any visible island whose pages stayed stale while a
    /// modal menu/flyout guard was held.
    pub(crate) fn render_pending_after_modal(&mut self) {
        if is_modal_flyout_active() {
            return;
        }
        for win in self.windows.values_mut() {
            if win.is_visible
                && !win.page_ids.is_empty()
                && win.page_keys.iter().any(String::is_empty)
            {
                win.render_all();
            }
        }
    }

    /// Stops or restarts every island with the dock's session-lock / display-off state.
    pub fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
        for win in self.windows.values_mut() {
            if suspended {
                win.suspend();
            } else {
                win.resume();
            }
        }
    }

    pub fn apply(&mut self, settings: &DockSettings, monitors: &[MonitorInfo], is_dark: bool) {
        if !settings.dynamic_island_enable {
            // Tear down any existing islands: a disabled feature owns no windows and renders nothing.
            self.destroy_all();
            return;
        }

        let focus_filter = settings.focus_mode;
        let show_focus_widgets = settings.dynamic_island_show_focus_widgets();
        let selected: Vec<String> = widgets::active_widgets(settings)
            .into_iter()
            .map(|w| w.id.to_string())
            .filter(|id| !focus_filter || (show_focus_widgets && is_focus_mode_widget(id)))
            .collect();

        // Follow-mouse takes precedence over per-monitor toggles and manual positions:
        // one island (one HWND, one DComp engine) carries every assigned widget and
        // relocates to the monitor under the cursor.
        let desired: HashMap<String, (MonitorInfo, Vec<String>)> =
            if settings.dynamic_island_follow_mouse() {
                let mut merged: Vec<String> = Vec::new();
                for mon in monitors {
                    for id in policy::widgets_for_display(
                        &selected,
                        &settings.dynamic_island_placements,
                        mon.settings_id(),
                    ) {
                        if !merged.iter().any(|m| island_widget_matches(m, &id)) {
                            merged.push(id);
                        }
                    }
                }
                let cursor_monitor = cursor_monitor_handle();
                let monitor = monitors
                    .iter()
                    .find(|m| cursor_monitor != 0 && m.handle == cursor_monitor)
                    .or_else(|| main_dock_monitor(monitors, settings))
                    .cloned();
                let mut map = HashMap::new();
                if let Some(monitor) = monitor {
                    map.insert(FOLLOW_MOUSE_KEY.to_owned(), (monitor, merged));
                }
                map
            } else {
                resolve_effective_dynamic_island_displays(monitors, settings, &selected)
                    .into_iter()
                    .map(|(key, mon, assigned)| (key, (mon, assigned)))
                    .collect()
            };

        let stale_keys: Vec<String> = self
            .windows
            .keys()
            .filter(|k| !desired.contains_key(*k))
            .cloned()
            .collect();
        for k in stale_keys {
            if let Some(win) = self.windows.remove(&k) {
                win.destroy();
            }
        }

        // For follow-mouse mode, apply any saved landing monitor when still connected.
        // Per-monitor entries already ran `resolve_island_target_monitor` above.
        let claimed_devices: std::collections::HashSet<String> = desired
            .values()
            .map(|(mon, _)| mon.settings_id().to_ascii_lowercase())
            .collect();
        for (key, (default_mon, widget_ids)) in desired {
            let mon = if key == FOLLOW_MOUSE_KEY {
                resolve_island_target_monitor(
                    &key,
                    default_mon,
                    monitors,
                    settings,
                    &claimed_devices,
                )
            } else {
                default_mon
            };
            if let Some(win) = self.windows.get_mut(&key) {
                win.position_key.clone_from(&key);
                win.apply(mon, widget_ids, settings, monitors, is_dark);
            } else if let Some(mut win) = DynamicIslandWindow::create(
                mon,
                widget_ids,
                settings,
                monitors,
                is_dark,
                self.reload_msg,
                self.runtime,
                &key,
            ) {
                win.position_key.clone_from(&key);
                self.windows.insert(key, win);
            }
        }
        let preferred_owner =
            main_dock_monitor(monitors, settings).map(|m| m.settings_id().to_ascii_lowercase());
        self.assign_owner(preferred_owner.as_deref());
        if self.suspended {
            self.set_suspended(true);
        }
    }

    /// Keeps exactly one island holding the shared services (moved, not duplicated).
    /// The owner follows the user's main dock display, not the Windows-primary flag.
    pub(crate) fn assign_owner(&mut self, preferred_device: Option<&str>) {
        let mut keys: Vec<&String> = self.windows.keys().collect();
        keys.sort();
        let preferred = preferred_device
            .filter(|dev| self.windows.contains_key(*dev))
            .map(std::borrow::ToOwned::to_owned)
            .or_else(|| {
                keys.iter()
                    .find(|k| {
                        self.windows
                            .get(k.as_str())
                            .is_some_and(|w| w.monitor.is_primary)
                    })
                    .or_else(|| keys.first())
                    .map(|k| k.as_str().to_owned())
            });
        let mut services: Option<Box<IslandServices>> = None;
        for (key, win) in &mut self.windows {
            if Some(key) != preferred.as_ref()
                && let Some(moved) = win.services.take()
            {
                services.get_or_insert(moved);
            }
        }
        if let Some(key) = &preferred
            && let Some(win) = self.windows.get_mut(key)
            && win.services.is_none()
        {
            win.services = Some(services.unwrap_or_else(|| Box::new(IslandServices::new())));
        }
        self.owner_key = preferred;
    }

    pub(crate) fn owner_mut(&mut self) -> Option<&mut DynamicIslandWindow> {
        let key = self.owner_key.as_ref()?;
        self.windows.get_mut(key).map(|win| &mut **win)
    }

    /// N1 / N5 / N8: shows a transient HUD (OCR, screenshot, reminders, shelf drops).
    pub fn push_hud_event(&mut self, ev: HudEvent) {
        if let Some(win) = self.owner_mut() {
            win.push_overlay(IslandOverlay::Hud(ev));
        }
    }

    /// O5: shows a mirrored notification pill.
    pub fn push_notification(&mut self, n: IslandNotification) {
        if let Some(win) = self.owner_mut() {
            win.push_overlay(IslandOverlay::Notification(n));
        }
    }

    /// O5 portable fallback: a flashing / alerting background window becomes a notification
    /// pill (filtered by the mirror's mute list, Focus and duplicate cooldown).
    pub fn push_shell_alert(&mut self, app_name: String, title: String, hwnd: isize) {
        if let Some(win) = self.owner_mut() {
            win.push_shell_alert(app_name, title, hwnd);
        }
    }

    /// Global `IslandToggleHotkey`: opens (reveal + expand) or closes the island on the
    /// monitor under the cursor, falling back to the owner island.
    pub fn toggle_open(&mut self) {
        if is_modal_flyout_active() {
            return;
        }
        let cursor_monitor = cursor_monitor_handle();
        let key = self
            .windows
            .iter()
            .find(|(_, w)| cursor_monitor != 0 && w.monitor.handle == cursor_monitor)
            .map(|(k, _)| k.clone())
            .or_else(|| self.owner_key.clone());
        if let Some(key) = key
            && let Some(win) = self.windows.get_mut(&key)
        {
            win.toggle_open();
        }
    }

    /// `true` while at least one island window exists (the feature is enabled).
    pub fn has_islands(&self) -> bool {
        !self.windows.is_empty()
    }

    /// Called from the dock's widget tick right after it advanced the shared runtime:
    /// visible islands re-render dirty surfaces, hidden islands do nothing.
    pub fn tick(&mut self) {
        if is_modal_flyout_active() {
            return;
        }
        if let Some(win) = self.owner_mut()
            && let Some(ev) = win.runtime.get().take_pending_prayer_reminder()
        {
            let start = ev.event_utc_sec - i64::from(ev.lead_minutes) * 60;
            let now = crate::widgets::telemetry::now_unix_sec().unwrap_or_default();
            if (start..start + 60).contains(&now)
                && win.settings.prayer_reminder_enabled
                && !win.settings.focus_mode
                && !win.fullscreen_on_monitor()
            {
                let name = ev.period.localized();
                let title = if ev.lead_minutes == 0 {
                    name
                } else {
                    loc::t(
                        loc::Key::PrayerReminderTitleLead
                            .args(&[&name, &ev.lead_minutes.to_string()]),
                    )
                };
                let time = crate::widgets::telemetry::format_prayer_time(
                    ev.event_utc_sec / 60,
                    ev.offset_min,
                    win.settings.clock_24_hour,
                );
                let body = format!("{time} · {}", win.settings.prayer_city);
                self.push_notification(IslandNotification {
                    prayer_reminder: true,
                    id: (1u64 << 63) | ev.event_utc_sec.unsigned_abs(),
                    app_name: loc::t(loc::Key::WidgetPrayer).to_owned(),
                    title,
                    body,
                    timestamp_unix: start.unsigned_abs(),
                    target_hwnd: 0,
                });
            }
        }
        for win in self.windows.values_mut() {
            win.tick();
        }
    }

    pub fn destroy_all(&mut self) {
        for (_, win) in self.windows.drain() {
            win.destroy();
        }
        self.owner_key = None;
    }
}

/// HUD monitor, notification mirror and privacy probe of the owner island. Every probe is
/// gated by its own setting, so a disabled feature does no work and keeps no state.
pub struct IslandServices {
    pub(crate) hud: HudMonitor,
    pub(crate) notifications: NotificationMirror,
    pub(crate) privacy: PrivacyProbe,
    pub(crate) last_poll: Option<Instant>,
}

impl IslandServices {
    pub(crate) fn new() -> Self {
        Self {
            hud: HudMonitor::new(),
            notifications: NotificationMirror::new(),
            privacy: PrivacyProbe::new(),
            last_poll: None,
        }
    }
}

/// What the island window currently draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    /// Header with widget pages (and the expanded detail card).
    Full,
    /// Slim resting capsule (`DynamicIslandIdleMode::Minimal`).
    Minimal,
    /// Transient overlay (HUD / notification).
    Overlay,
}

/// Mutually exclusive view mode of the unified Dynamic Island widget host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandViewMode {
    Minimized,
    Compact,
    Expanded,
    Maximized,
}

/// Derives the single mutually exclusive [`IslandViewMode`] from the window's
/// presentation and expansion flags. `maximized` can never take effect unless
/// the host is in `Presentation::Full` and expanded.
#[must_use]
pub const fn derive_view_mode(
    presentation: Presentation,
    expanded: bool,
    maximized: bool,
) -> IslandViewMode {
    match presentation {
        Presentation::Minimal => IslandViewMode::Minimized,
        Presentation::Overlay => {
            if expanded {
                IslandViewMode::Expanded
            } else {
                IslandViewMode::Compact
            }
        }
        Presentation::Full => {
            if !expanded {
                IslandViewMode::Compact
            } else if maximized {
                IslandViewMode::Maximized
            } else {
                IslandViewMode::Expanded
            }
        }
    }
}

impl Drop for DynamicIslandManager {
    fn drop(&mut self) {
        self.destroy_all();
    }
}

pub struct SlideAnim {
    pub(crate) from_px: f32,
    pub(crate) to_px: f32,
    pub(crate) start: Instant,
}

/// Reusable buffers for the island render pass.
///
/// `render_all` runs at pointer-move and 120/400 ms timer frequency, so the
/// page rects and the candidate surface keys are derived into these buffers and
/// only their contents are compared: a steady-state render allocates nothing.
#[derive(Default)]
pub struct IslandRenderScratch {
    /// Chip rects of one page while pages are grouped.
    pub(crate) page_rects: Vec<(usize, DipRect)>,
    /// Divider midpoints of the strip chrome.
    pub(crate) dividers: Vec<f32>,
    /// Candidate chrome surface key.
    pub(crate) chrome_key: String,
    /// Candidate page surface key.
    pub(crate) page_key: String,
    /// Candidate detail surface key.
    pub(crate) detail_key: String,
}

pub struct DynamicIslandWindow {
    pub(crate) hwnd: usize,
    pub(crate) monitor: MonitorInfo,
    pub(crate) all_monitors: Vec<MonitorInfo>,
    pub(crate) settings: DockSettings,
    /// Last island-known persisted snapshot; the 3-way merge baseline for
    /// island-originated saves so a concurrent Settings edit is kept
    /// instead of overwritten (same contract as the dock's baseline).
    pub(crate) settings_baseline: DockSettings,
    pub(crate) is_dark: bool,
    /// Windows contrast colours, refreshed when system colours change.
    pub(crate) system_colors: Option<(Rgb, Rgb)>,
    pub(crate) reload_msg: u32,
    pub(crate) runtime: SharedRuntime,
    /// True when backed by an isolated preview runtime (`RuntimeMode::Preview`):
    /// disables settings persistence, broadcasts, external launches, OS pickers,
    /// and live hardware writes.
    pub(crate) preview_mode: bool,
    pub(crate) dcomp: DcompEngine,
    pub(crate) spatial_glass: Option<design::spatial_glass::SpatialGlassHost>,
    pub(crate) entrance_node: VisualNode,
    pub(crate) entrance: Option<Instant>,
    pub(crate) entrance_center: f32,
    pub(crate) wave_nodes: [VisualNode; 4],
    pub(crate) wave_color: Option<Rgb>,
    pub(crate) wave_rect: Option<DipRect>,
    pub(crate) modal_paused: bool,
    /// Session locked or display off: no island timer runs until the dock resumes it.
    pub(crate) suspended: bool,
    /// Current cadence of `TIMER_VISIBILITY`; re-armed by `retune_visibility_timer`
    /// whenever the island's pointer/activity state changes what the tick must notice.
    pub(crate) visibility_interval_ms: u32,
    pub(crate) overlay_deadline: Option<Instant>,
    pub(crate) paused_overlay_ms: Option<u32>,
    pub(crate) chrome_node: VisualNode,
    /// Long-lived texture behind `chrome_node`, reused across resize frames.
    pub(crate) chrome_surface: Option<crate::dock::dcomp::OwnedSurface>,
    /// GPU-composited organic mesh gradient behind Media, Weather, and Clock pages.
    pub(crate) media_ambient: Option<Box<crate::dock::state::MediaAmbientVisuals>>,
    /// Atmospheric particle/celestial Direct2D visual behind Weather and Clock pages.
    pub(crate) atmosphere_node: VisualNode,
    pub(crate) atmosphere_clip: IDCompositionRectangleClip,
    pub(crate) atmosphere: IslandAtmosphereState,
    pub(crate) atmosphere_timer: bool,
    pub(crate) viewport_node: VisualNode,
    pub(crate) viewport_clip: IDCompositionRectangleClip,
    /// One visual per widget (`page_ids`), positioned by its page group.
    pub(crate) page_nodes: Vec<VisualNode>,
    pub(crate) page_ids: Vec<String>,
    /// Widths computed together with the page groups, shared by drawing and hit testing.
    pub(crate) chip_widths: Vec<f32>,
    /// Pages: `Paged` = one widget each, `Strip` = packed widget indices.
    pub(crate) groups: Vec<Vec<usize>>,
    pub(crate) current_page: usize,
    /// Widget (index inside the current page) whose details the expanded card shows.
    pub(crate) focus_slot: usize,
    /// Stable widget id selected when expanded details were opened.
    pub(crate) expanded_focus_id: Option<String>,
    /// Scroll position for the Notch System Stats body only.
    pub(crate) detail_scroll_offset: f32,
    /// Clipboard History row copied from the expanded card, shown as copied briefly.
    pub(crate) copied_clip: Option<(u64, std::time::Instant)>,
    /// Hover tooltip of capsules that hide their label, created on first use.
    pub(crate) chip_tooltip: Option<super::tooltip::ChipTooltip>,
    pub(crate) width_dips: f32,
    pub(crate) slide_offset_px: f32,
    pub(crate) slide_anim: Option<SlideAnim>,
    pub(crate) pointer_down: bool,
    pub(crate) is_dragging: bool,
    pub(crate) drag_start_x: f32,
    pub(crate) drag_start_page: usize,
    /// Manager key (`FOLLOW_MOUSE_KEY` or a lowercased device name) used to
    /// persist this island's custom landing spot.
    pub(crate) position_key: String,
    pub(crate) hovered_btn: Option<IslandButton>,
    /// Pointer over the expanded Media timeline bar (thumb grows on the next repaint).
    pub(crate) hovered_media_bar: bool,
    /// Active drag-scrub preview ratio (`0.0..=1.0`) on the expanded Media timeline.
    /// Committed as a single coalesced seek on pointer release; discarded on capture cancel.
    pub(crate) media_scrub_ratio: Option<f32>,
    /// Expanded System & Controls card of the current widget: `(widget id, spec, card)`,
    /// rebuilt at the start of every render so the capsule height follows its content.
    /// Measured height of the expanded page named by the id (see `may_be_measured`).
    pub(crate) measured_card: Option<(String, f32)>,
    pub(crate) system_card: Option<(
        String,
        crate::widgets::IslandDetailSpec,
        crate::widgets::island_system::SystemCard,
    )>,
    /// Slider dragged on an expanded card or the compact Quick Settings capsule, with its
    /// track in island-local DIPs.
    pub(crate) slider_drag: Option<(crate::widgets::island_system::SystemSlider, DipRect)>,
    /// Compact Quick Settings control under the pressed pointer (action id).
    pub(crate) pressed_quick: Option<&'static str>,
    pub(crate) pressed_btn: Option<IslandButton>,
    pub(crate) hovered_chip: Option<usize>,
    pub(crate) hovered_widget_sub: Option<u8>,
    pub(crate) pressed_chip: Option<usize>,
    pub(crate) hovered_action: Option<usize>,
    /// Keyboard focus on the header's maximize/restore control.
    pub(crate) maximize_keyboard_focus: bool,
    pub(crate) pressed_action: Option<usize>,
    /// Selected calendar day `(year, month, day)` for the Dynamic Island Clock bottom note drawer.
    pub(crate) clock_selected_day: Option<(i32, u32, u32)>,
    /// Calendar geometry from the last painted clock detail.
    pub(crate) clock_calendar: Option<(i32, u32, widgets::telemetry::CalendarGridInfo)>,
    pub(crate) clock_hovered_day: Option<u32>,
    pub(crate) clock_note_draft: String,
    pub(crate) clock_note_input_focused: bool,
    pub(crate) clock_note_ids: Vec<u64>,
    pub(crate) clock_hovered_drawer_target: Option<ClockDrawerTarget>,
    pub(crate) tracking_mouse: bool,
    /// Pure touch gesture state machine fed by this island's `WM_TOUCH`
    /// contacts. One instance per island; the UI thread owns it, no locking.
    pub(crate) touch: crate::touch::TouchRecognizer,
    pub(crate) is_visible: bool,
    pub(crate) target_hidden: bool,
    pub(crate) hide_progress: f32,
    pub(crate) hide_last_tick: Option<Instant>,
    /// Expanded-details state machine. Shared with the dock host so Escape and
    /// paging follow one policy.
    pub(crate) island: IslandState,
    pub(crate) details_node: VisualNode,
    /// Long-lived texture behind `details_node`, reused across resize frames.
    pub(crate) detail_surface: Option<crate::dock::dcomp::OwnedSurface>,
    /// `VisualNode::hide()` only parks the node with a zero transform; an
    /// expand/collapse morph must not re-apply a live transform to a parked
    /// node or its stale expanded surface reappears over the collapsed chip.
    pub(crate) details_visible: bool,
    pub(crate) detail_page_id: Option<String>,
    pub(crate) detail_spec: Option<IslandDetailSpec>,
    pub(crate) detail_layout: Option<IslandDetailLayout>,
    pub(crate) detail_pack7: Option<crate::dock::dcomp::IslandPack7Detail>,
    /// Pairs the hook-routed wheel notch with its `WM_MOUSEWHEEL` twin.
    pub(crate) wheel_dedup: WheelDedup,
    pub(crate) last_wheel_page: Option<Instant>,
    /// Monitor refresh rate cached at creation / display change (no per-frame
    /// `EnumDisplaySettingsW`).
    pub(crate) refresh_hz: u32,
    pub(crate) last_fullscreen_scan: Option<Instant>,
    pub(crate) fullscreen_cached: bool,
    /// Effective pointer passthrough from the user setting, screen capture, or hiding.
    pub(crate) input_passthrough: bool,
    /// Surface cache keys: an unchanged key skips the redraw, and a render pass that
    /// changed nothing skips `IDCompositionDevice::Commit`.
    pub(crate) page_keys: Vec<String>,
    /// Persistent chip surfaces reused in place whenever pixel dimensions match.
    pub(crate) page_surfaces: Vec<Option<crate::dock::dcomp::OwnedSurface>>,
    pub(crate) page_pos: Vec<(f32, f32)>,
    pub(crate) page_base: Vec<(f32, f32)>,
    /// Buffers reused by every render pass (page rects, dividers, surface keys).
    pub(crate) render_scratch: IslandRenderScratch,
    pub(crate) window_bounds: Option<(i32, i32, i32, i32)>,
    pub(crate) chrome_key: String,
    pub(crate) detail_key: String,
    pub(crate) fast_tick: bool,
    /// A modal widget flyout opened from this island is running.
    pub(crate) flyout_open: bool,
    /// `DynamicIslandScale` (`0.8..=1.35`), folded into the effective DPI.
    pub(crate) scale: f32,
    pub(crate) idle_mode: DynamicIslandIdleMode,
    pub(crate) closed_display: DynamicIslandClosedDisplay,
    /// Shared services; `Some` only on the owner island.
    pub(crate) services: Option<Box<IslandServices>>,
    /// Lazily created overlay visual; its surface is released whenever no overlay shows.
    pub(crate) overlay_node: Option<VisualNode>,
    pub(crate) active_overlay: Option<Box<IslandOverlay>>,
    pub(crate) overlay_queue: VecDeque<IslandOverlay>,
    pub(crate) overlay_layout: Option<IslandOverlayLayout>,
    pub(crate) overlay_key: String,
    pub(crate) hovered_overlay_btn: Option<IslandOverlayButton>,
    pub(crate) pressed_overlay_btn: Option<IslandOverlayButton>,
    /// Presentation whose visuals are currently attached (viewport / details / overlay).
    pub(crate) presentation: Presentation,
    /// Opened by hover, click, edge hover, file drag or the toggle hotkey; cleared by
    /// auto-close. Minimal shows Full content and Closed is visible while revealed.
    pub(crate) revealed: bool,
    pub(crate) pinned: bool,
    pub(crate) pointer_inside: bool,
    pub(crate) privacy_dots: u8,
    pub(crate) waveform_bars: [u8; 4],
    pub(crate) waveform_timer: bool,
    pub(crate) minimal_text: Option<String>,
    pub(crate) minimal_is_lyric: bool,
    /// Active expand/collapse morph animation `(start, expanding)`.
    pub(crate) morph_anim: Option<(Instant, bool)>,
    /// Functional maximized state inside the single Dynamic Island host.
    pub(crate) maximized: bool,
    /// Spring progress (`0.0` = Expanded, `1.0` = Maximized) driven by the
    /// shared `opentaskbar_ui::motion` core engine.
    pub(crate) maximize_motion: opentaskbar_ui::motion::MotionChannel,
    pub(crate) maximize_last_tick: Option<Instant>,
    /// Active expanded page/slot transition `(start, direction)`: the detail
    /// card slides in from the navigation direction while fading in.
    pub(crate) detail_transition: Option<(Instant, i32)>,
    /// MSAA/UIA child elements mirroring the painted controls.
    pub(crate) accessible: AccessibleElements,
}

/// A parked details visual must stay parked for the whole morph: `hide()`
/// only applies a zero transform, so re-applying a live transform would bring
/// the stale expanded surface back over the collapsed capsule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DetailsMorph {
    Park,
    Transform {
        sx: f32,
        sy: f32,
        tx: f32,
        ty: f32,
        alpha: f32,
    },
}

#[allow(clippy::too_many_arguments)] // explicit morph inputs keep the test vectors readable
pub fn details_morph(
    visible: bool,
    sx: f32,
    sy: f32,
    alpha: f32,
    tx: f32,
    ty: f32,
    dx: f32,
    dy: f32,
) -> DetailsMorph {
    if visible {
        DetailsMorph::Transform {
            sx,
            sy,
            tx: tx + dx * sx,
            ty: ty + dy * sy,
            alpha,
        }
    } else {
        DetailsMorph::Park
    }
}

/// `WidthForCurrentPage`: reference grows the island *height* to 246 DIP and picks an
/// expanded width of at least 540 DIP (560 for media), never "collapsed + 246".
#[allow(dead_code)]
pub fn width_for_page(widget_id: &str, expanded: bool) -> f32 {
    let page = page_width(widget_id);
    if expanded {
        page.expanded
    } else {
        page.collapsed
    }
}

#[allow(dead_code)]
pub fn page_width(widget_id: &str) -> PageWidth {
    match widget_id.to_ascii_lowercase().as_str() {
        "media" => MEDIA_PAGE,
        "focus" | "stopwatch" | "countdown" => TIMED_PAGE,
        _ => STANDARD_PAGE,
    }
}

// Policy functions live only in `opentaskbar_core::dynamic_island` (`policy::*`).
// The former local copies silently diverged from production (different arity,
// different `move_widget` offset type) and were tested instead of the real code.

/// Mutable island state.
/// `pre_process_input` consumes navigation keys while expanded.
pub struct IslandState {
    pub visible: bool,
    pub page_index: usize,
    pub expanded: bool,
    pub page_ids: Vec<String>,
    pub details: Option<WidgetDetails>,
    pub(crate) details_requested: bool,
}

/// Interactive hit target inside the expanded Clock card's bottom day-notes drawer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClockDrawerTarget {
    Close,
    Input,
    Add,
    DeleteNote(usize),
}

impl IslandState {
    pub fn new(page_ids: Vec<String>) -> Self {
        Self {
            visible: true,
            page_index: 0,
            expanded: false,
            page_ids,
            details: None,
            details_requested: false,
        }
    }

    #[allow(dead_code)]
    pub fn current_widget(&self) -> Option<&str> {
        self.page_ids.get(self.page_index).map(String::as_str)
    }

    /// `SetExpanded()`.
    pub fn set_expanded(&mut self, expanded: bool) -> bool {
        if self.expanded == expanded {
            return false;
        }
        self.expanded = expanded;
        if !expanded {
            self.details = None;
            self.details_requested = false;
        }
        true
    }

    pub fn go_page(&mut self, direction: isize) -> bool {
        if self.page_ids.is_empty() {
            return false;
        }
        let len = self.page_ids.len() as isize;
        let next = (self.page_index as isize + direction).rem_euclid(len) as usize;
        if next == self.page_index {
            return false;
        }
        self.page_index = next;
        self.details = None;
        self.details_requested = false;
        true
    }

    /// Global input pre-process: Escape collapses, arrows switch pages while expanded.
    pub fn pre_process_input(&mut self, input: IslandInput) -> InputDisposition {
        if !self.visible {
            return InputDisposition::PassThrough;
        }
        match input {
            IslandInput::Escape if self.expanded => {
                self.set_expanded(false);
                InputDisposition::Consumed
            }
            IslandInput::Left if self.expanded && self.page_ids.len() > 1 => {
                self.go_page(-1);
                InputDisposition::Consumed
            }
            IslandInput::Right if self.expanded && self.page_ids.len() > 1 => {
                self.go_page(1);
                InputDisposition::Consumed
            }
            _ => InputDisposition::PassThrough,
        }
    }

    pub fn reset_transient(&mut self) {
        self.expanded = false;
        self.details = None;
        self.details_requested = false;
        self.page_index = 0;
    }
}
