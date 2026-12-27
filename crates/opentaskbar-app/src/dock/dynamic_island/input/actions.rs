#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::single_match_else)]
use crate::dock::dynamic_island::*;

/// Builds a smooth Volume HUD event immediately for wheel and hardware-key adjustments
/// without waiting for the 250-400 ms background service poll tick.
pub(crate) fn make_volume_hud_event(pct: u8, muted: bool, settings: &DockSettings) -> HudEvent {
    crate::platform::hud_monitor::volume_event(pct.min(100), muted, settings.hud_duration_ms())
}

/// Builds a smooth Brightness HUD event immediately for wheel adjustments without waiting
/// for the background HUD poll tick.
pub(crate) fn make_brightness_hud_event(pct: u8, settings: &DockSettings) -> HudEvent {
    crate::platform::hud_monitor::brightness_event(pct.min(100), settings.hud_duration_ms())
}

pub(crate) fn morph_pose_peek(morph: Option<(Instant, bool)>, now: Instant) -> (f32, f32, f32) {
    let Some((start, expanding)) = morph else {
        return (1.0, 1.0, 1.0);
    };
    let t = (now.saturating_duration_since(start).as_secs_f32() / MORPH_DURATION_SECS).min(1.0);
    if t >= 1.0 {
        return (1.0, 1.0, 1.0);
    }
    let ease = cubic_ease_out(t);
    if expanding {
        let s = ease + 0.025 * (t * std::f32::consts::PI).sin() * (1.0 - t);
        (0.88 + 0.12 * s, 0.38 + 0.62 * s, 0.55 + 0.45 * ease)
    } else {
        (1.10 - 0.10 * ease, 1.24 - 0.24 * ease, 0.72 + 0.28 * ease)
    }
}

fn morph_pose(morph: &mut Option<(Instant, bool)>, now: Instant) -> (f32, f32, f32) {
    let Some((start, _)) = *morph else {
        return (1.0, 1.0, 1.0);
    };
    let pose = morph_pose_peek(*morph, now);
    if now.saturating_duration_since(start).as_secs_f32() >= MORPH_DURATION_SECS {
        *morph = None;
    }
    pose
}

#[test]
fn collapse_keeps_its_scale_until_settled() {
    let now = Instant::now();
    let mut morph = Some((now, false));
    assert_eq!(morph_pose(&mut morph, now).1, 1.24);
    assert_eq!(
        morph_pose(&mut morph, now + std::time::Duration::from_secs(1)),
        (1.0, 1.0, 1.0)
    );
    assert!(morph.is_none());
}

fn minimal_ai_text(spec: &WidgetChipSpec) -> Option<String> {
    let line = |label: &str, value: &str| Some(truncate_line(&format!("{label} {value}"), 32));
    // Some OpenCode looks print usage. The closed line always shows quota left.
    let (label, used) = match spec.unstyled() {
        WidgetChipSpec::AiDual { rows, .. } => rows.first().map(|row| (&row.0, row.1))?,
        WidgetChipSpec::AiOpenCode { columns, .. } => columns.first().map(|col| (&col.0, col.2))?,
        WidgetChipSpec::AiCopilot { value_text, .. } => {
            let provider = widgets::telemetry::ai_provider_meta("aiusage_copilot")?;
            return line(provider.short, value_text);
        }
        WidgetChipSpec::AiBalance {
            name, value_text, ..
        } => return line(name, value_text),
        _ => return None,
    };
    let value = used.map_or_else(
        || "–".to_owned(),
        |used| widgets::format_percent((design::remaining_quota_ratio(used) * 100.0).round() as u32),
    );
    line(label, &value)
}

#[test]
fn minimal_ai_text_uses_the_focused_opencode_period_and_remaining_quota() {
    use settings::{OpenCodeAppearance, OpenCodeFocusPeriod};
    use widgets::telemetry::{AiUsageSnapshot, AiWindowData};

    let _guard = design::theme::theme_test_guard();
    let snap = AiUsageSnapshot {
        windows: vec![AiWindowData {
            label: "7d".into(),
            used: 0.25,
            reset_text: "4d".into(),
            reset_unix_ms: None,
        }],
        ..Default::default()
    };
    let pal = design::active_palette(true);
    for appearance in OpenCodeAppearance::ALL {
        let line = |focus| {
            let settings = DockSettings {
                opencode_focus_period: focus,
                opencode_appearance: appearance,
                ..Default::default()
            };
            minimal_ai_text(&widgets::opencode::build_opencode_chip_spec_at(
                &snap, &settings, &pal, 0,
            ))
        };
        assert_eq!(
            line(OpenCodeFocusPeriod::Highest),
            Some(format!(
                "{} {}",
                widgets::ai_period_label("7d"),
                widgets::format_percent(75)
            ))
        );
        assert_eq!(
            line(OpenCodeFocusPeriod::Session),
            Some(format!("{} –", widgets::ai_period_label("5h")))
        );
    }
}

#[test]
fn minimal_ai_text_keeps_the_copilot_reading_without_the_reset() {
    let _guard = design::theme::theme_test_guard();
    let value = widgets::format_percent(100);
    let spec = WidgetChipSpec::AiStyled {
        base: Box::new(WidgetChipSpec::AiCopilot {
            value_text: value.clone(),
            meta_text: "4d".into(),
            used: Some(0.0),
            bar_color: (0, 0, 0),
        }),
        appearance: settings::AiChipAppearance::Rings,
        show_reset: true,
    };
    assert_eq!(minimal_ai_text(&spec), Some(format!("Copilot {value}")));
}

#[test]
fn minimal_ai_text_keeps_the_provider_and_formatted_balance() {
    let balance = |value: &str| WidgetChipSpec::AiBalance {
        provider_id: "aiusage_openrouter",
        name: "OpenRouter",
        brand_color: (0, 0, 0),
        credit_ratio: None,
        value_text: value.into(),
    };
    assert_eq!(
        minimal_ai_text(&balance("$0.00")),
        Some("OpenRouter $0.00".into())
    );
    assert_eq!(minimal_ai_text(&balance("–")), Some("OpenRouter –".into()));
}

#[test]
fn minimal_ai_text_preserves_the_leading_dual_row_under_a_custom_look() {
    let _guard = design::theme::theme_test_guard();
    let spec = WidgetChipSpec::AiStyled {
        base: Box::new(WidgetChipSpec::AiDual {
            provider_id: "aiusage_claude",
            brand_color: None,
            rows: vec![
                ("7d".into(), Some(1.0), (0, 0, 0), "2d".into()),
                ("5h".into(), None, (0, 0, 0), "–".into()),
            ],
            session_row: 1,
            percent: widgets::telemetry::AiPercentMode::Used,
        }),
        appearance: settings::AiChipAppearance::Focus,
        show_reset: false,
    };
    assert_eq!(
        minimal_ai_text(&spec),
        Some(format!("7d {}", widgets::format_percent(0)))
    );
}

impl DynamicIslandWindow {
    /// Attaches the visuals of `presentation`: page viewport + detail card for Full, the
    /// overlay node for Overlay, chrome only for Minimal. The overlay surface is released as
    /// soon as no overlay shows (zero overlay memory and zero commits while idle).
    pub(crate) fn sync_presentation_nodes(&mut self, presentation: Presentation) -> bool {
        if presentation == self.presentation {
            return false;
        }
        let previous = self.presentation;
        self.presentation = presentation;
        if previous == Presentation::Full {
            self.viewport_node.hide();
            if let Some(ambient) = self.media_ambient.as_deref_mut() {
                ambient.hide_and_pause();
            }
            self.details_node.set_content(None);
            self.details_node.set_opacity(0.0);
            for ((node, key), surface) in self
                .page_nodes
                .iter()
                .zip(&mut self.page_keys)
                .zip(&mut self.page_surfaces)
            {
                node.set_content(None);
                key.clear();
                *surface = None;
            }
            self.details_node.hide();
            self.details_visible = false;
            self.detail_key.clear();
        }
        if previous == Presentation::Overlay {
            self.release_overlay_surface();
        }
        if presentation == Presentation::Full {
            if self.unified_detail_expanded() {
                self.viewport_node.set_opacity(0.0);
                self.viewport_node.hide();
            } else {
                self.viewport_node.set_transform(1.0, 1.0, 0.0, 0.0);
            }
            self.detail_key.clear();
            for key in &mut self.page_keys {
                key.clear();
            }
        }
        self.chrome_key.clear();
        if self.is_visible
            && (previous == Presentation::Minimal || presentation == Presentation::Minimal)
        {
            self.start_morph_animation(presentation == Presentation::Full);
        }
        true
    }

    pub(crate) fn release_overlay_surface(&mut self) {
        if let Some(node) = &self.overlay_node {
            node.set_content(None);
            node.hide();
        }
        self.overlay_key.clear();
    }

    /// Draws the active overlay into the lazily created overlay node.
    pub(crate) fn render_overlay(&mut self) -> bool {
        if self.active_overlay.is_none() {
            return false;
        }
        let Some(layout) = self.overlay_layout.clone() else {
            return false;
        };
        let dpi = self.dpi();
        let mut key = String::with_capacity(256);
        if let Some(overlay) = self.active_overlay.as_deref() {
            let _ = write!(
                key,
                "{overlay:?}|{layout:?}|{dpi}|{}|{:?}|{:?}",
                self.is_dark, self.hovered_overlay_btn, self.pressed_overlay_btn,
            );
        }
        if key == self.overlay_key {
            return false;
        }
        if self.overlay_node.is_none() {
            let Ok(node) = self.dcomp.create_node() else {
                return false;
            };
            // Added last: always above chrome, pages and the detail card.
            self.entrance_node.add_child(&node);
            self.overlay_node = Some(node);
        }
        let Some(overlay) = self.active_overlay.as_deref() else {
            return false;
        };
        let content = match overlay {
            IslandOverlay::Hud(event) => IslandOverlayContent::Hud {
                icon: event.icon,
                title: &event.title,
                subtitle: &event.subtitle,
                progress: event.progress,
                accent_rgb: event.accent_rgb,
            },
            IslandOverlay::Notification(n) => IslandOverlayContent::Notification {
                app_name: &n.app_name,
                title: &n.title,
                body: &n.body,
            },
        };
        let render = IslandOverlayRender {
            content,
            layout: &layout,
            dpi,
            is_dark: self.is_dark,
            hovered: self.hovered_overlay_btn,
            pressed: self.pressed_overlay_btn,
        };
        let result = self.dcomp.create_island_overlay_surface(&render);
        let Some(node) = &self.overlay_node else {
            return false;
        };
        match result {
            Ok(surface) => {
                if node.try_set_content(Some(&surface)).is_err() {
                    return false;
                }
                node.set_transform(1.0, 1.0, 0.0, 0.0);
                self.overlay_key = key;
            }
            Err(_) => {
                node.set_content(None);
                node.hide();
                self.overlay_key.clear();
            }
        }
        true
    }

    pub(crate) fn overlay_max_width(&self) -> f32 {
        self.monitor_width_dips() - 2.0 * island_geo::EDGE_INSET_DIPS
    }

    /// Shows `overlay` now when it outranks (or equals) the active one, otherwise queues it.
    /// Wakes a hidden / Closed island; never renders while a modal flyout pumps messages.
    pub(crate) fn push_overlay(&mut self, overlay: IslandOverlay) {
        let active = self.active_overlay.as_ref().map(|o| o.kind());
        if is_modal_flyout_active() || !overlay_preempts(active, overlay.kind()) {
            self.enqueue_overlay(overlay);
            return;
        }
        self.start_overlay(overlay);
    }

    pub(crate) fn enqueue_overlay(&mut self, overlay: IslandOverlay) {
        // Bursts of the same HUD (volume ticks) coalesce to the newest reading.
        if let IslandOverlay::Hud(event) = &overlay {
            self.overlay_queue
                .retain(|queued| !matches!(queued, IslandOverlay::Hud(q) if q.kind == event.kind));
        }
        while self.overlay_queue.len() >= MAX_QUEUED_OVERLAYS {
            self.overlay_queue.pop_front();
        }
        self.overlay_queue.push_back(overlay);
    }

    pub(crate) fn start_overlay(&mut self, overlay: IslandOverlay) {
        if self.active_overlay.as_deref() == Some(&overlay) {
            return;
        }
        let prev_kind = self.active_overlay.as_ref().map(|o| o.kind());
        let incoming_kind = overlay.kind();
        let layout = island_overlay_layout(
            incoming_kind,
            overlay.has_progress(),
            self.overlay_max_width(),
        );
        let duration = overlay.duration_ms(&self.settings);
        self.overlay_deadline =
            duration.map(|ms| Instant::now() + Duration::from_millis(u64::from(ms.max(500))));
        let geometry_changed =
            self.active_overlay.is_none() || self.overlay_layout.as_ref() != Some(&layout);
        self.overlay_layout = Some(layout);
        self.active_overlay = Some(Box::new(overlay));
        self.hovered_overlay_btn = None;
        self.pressed_overlay_btn = None;
        self.overlay_key.clear();
        // SAFETY: `self.hwnd` is this island's live window.
        unsafe {
            if let Some(ms) = duration {
                SetTimer(self.hwnd as HWND, TIMER_OVERLAY, ms.max(500), None);
            } else {
                KillTimer(self.hwnd as HWND, TIMER_OVERLAY);
            }
        }
        if geometry_changed {
            self.on_geometry_changed();
        } else {
            self.render_all();
        }
        self.refresh_visibility();
        if prev_kind != Some(incoming_kind) {
            self.start_entrance();
        }
    }

    /// Ends the active overlay; the next queued one (if any) takes its place, otherwise the
    /// island returns to its resting presentation (or hides again in `Closed` mode).
    pub(crate) fn next_overlay(&mut self) -> Option<IslandOverlay> {
        while let Some(next) = self.overlay_queue.pop_front() {
            if let IslandOverlay::Notification(n) = &next
                && n.prayer_reminder
                && (!self.settings.is_widget_enabled("prayer")
                    || !self.settings.prayer_reminder_enabled
                    || self.settings.focus_mode
                    || self.fullscreen_on_monitor()
                    || !crate::widgets::telemetry::now_unix_sec()
                        .is_some_and(|now| next.is_current_prayer_reminder(now.unsigned_abs())))
            {
                continue;
            }
            return Some(next);
        }
        None
    }

    pub(crate) fn finish_overlay(&mut self) {
        // SAFETY: `self.hwnd` is this island's live window.
        unsafe {
            KillTimer(self.hwnd as HWND, TIMER_OVERLAY);
        }
        self.overlay_deadline = None;
        if self.active_overlay.take().is_none() {
            return;
        }
        self.overlay_layout = None;
        self.hovered_overlay_btn = None;
        self.pressed_overlay_btn = None;
        if let Some(next) = self.next_overlay() {
            self.start_overlay(next);
            return;
        }
        self.on_geometry_changed();
        self.refresh_visibility();
    }

    pub(crate) fn on_overlay_timer(&mut self) {
        if self.pointer_inside && self.active_overlay.is_some() {
            self.overlay_deadline =
                Some(Instant::now() + Duration::from_millis(u64::from(OVERLAY_HOVER_RECHECK_MS)));
            // Never yank a pill away from under the pointer; look again shortly.
            // SAFETY: `self.hwnd` is this island's live window.
            unsafe {
                SetTimer(
                    self.hwnd as HWND,
                    TIMER_OVERLAY,
                    OVERLAY_HOVER_RECHECK_MS,
                    None,
                );
            }
            return;
        }
        self.finish_overlay();
    }

    /// Presentation or size change: re-layout, resize and redraw.
    pub(crate) fn on_geometry_changed(&mut self) {
        self.chrome_key.clear();
        self.detail_key.clear();
        self.apply_glass_config();
        self.relayout();
        self.position_window();
        self.render_all();
        self.update_fast_tick();
    }

    pub(crate) fn push_shell_alert(&mut self, app_name: String, title: String, hwnd: isize) {
        let Some(services) = self.services.as_mut() else {
            return;
        };
        let accepted = services.notifications.push_shell_alert(
            app_name,
            title,
            hwnd,
            &self.settings,
            self.settings.focus_mode,
        );
        if let Some(notification) = accepted {
            self.push_overlay(IslandOverlay::Notification(notification));
        }
    }

    /// Owner island only: N9 privacy, N1 HUD and O5 Action Center polls on the existing
    /// visibility tick (rate-limited, each gated by its setting).
    pub(crate) fn poll_services(&mut self) {
        if self.services.is_none() || self.suspended || is_modal_flyout_active() {
            return;
        }
        let now = Instant::now();
        let Some(mut services) = self.services.take() else {
            return;
        };
        if services
            .last_poll
            .is_some_and(|last| now.saturating_duration_since(last) < SERVICES_POLL_INTERVAL)
        {
            self.services = Some(services);
            return;
        }
        services.last_poll = Some(now);
        let mut incoming: Vec<IslandOverlay> = Vec::new();

        // N9: zero registry access while disabled.
        let bits = services
            .privacy
            .poll(PRIVACY_DOTS_ON_CAPSULE && self.settings.privacy_indicators_enabled())
            .bitmask();
        PRIVACY_BITS.with(|cell| cell.set(bits));

        // N1: the monitor drops all baselines when every HUD is off.
        let volume = if self.settings.hud_volume_enabled() {
            self.runtime.get().audio_volume_snapshot()
        } else {
            None
        };
        let bluetooth = if self.settings.hud_bluetooth_enabled() {
            self.runtime.get().wireless_battery_summary_pairs()
        } else {
            Vec::new()
        };
        if let Some(event) = services.hud.poll(&self.settings, volume, &bluetooth) {
            incoming.push(IslandOverlay::Hud(event));
        }

        // O5: packaged builds only; returns without WinRT work otherwise.
        if let Some(notification) = services
            .notifications
            .poll_msix(&self.settings, self.settings.focus_mode)
        {
            incoming.push(IslandOverlay::Notification(notification));
        }
        self.services = Some(services);

        for overlay in incoming {
            self.push_overlay(overlay);
        }
    }

    pub(crate) fn sync_privacy_dots(&mut self) {
        let bits = if PRIVACY_DOTS_ON_CAPSULE {
            PRIVACY_BITS.with(std::cell::Cell::get)
        } else {
            0
        };
        if bits == self.privacy_dots {
            return;
        }
        self.privacy_dots = bits;
        self.chrome_key.clear();
        if self.current_presentation() == Presentation::Minimal {
            self.on_geometry_changed();
        } else {
            self.render_all();
        }
    }

    /// Minimal capsule line: synced lyric first, then the `DynamicIslandClosedDisplay`
    /// content. Returns `true` when the text changed.
    pub(crate) fn refresh_minimal_text(&mut self) -> bool {
        let (text, is_lyric) = if self.idle_mode == DynamicIslandIdleMode::Minimal {
            self.compute_minimal_text()
        } else {
            (None, false)
        };
        if text == self.minimal_text && is_lyric == self.minimal_is_lyric {
            return false;
        }
        self.minimal_text = text;
        self.minimal_is_lyric = is_lyric;
        self.chrome_key.clear();
        true
    }

    pub(crate) fn compute_minimal_text(&mut self) -> (Option<String>, bool) {
        if self.settings.media_lyrics_pill_enabled()
            && let Some(line) = self.runtime.get().current_lyric_line(&self.settings)
            && !line.trim().is_empty()
        {
            return (Some(truncate_line(&line, 48)), true);
        }
        let text = match self.closed_display {
            DynamicIslandClosedDisplay::MinimalLine | DynamicIslandClosedDisplay::Hidden => None,
            DynamicIslandClosedDisplay::Clock => {
                match self
                    .runtime
                    .get()
                    .chip_spec("clock", &self.settings, self.is_dark)
                {
                    WidgetChipSpec::Clock { time, .. } if !time.trim().is_empty() => Some(time),
                    _ => None,
                }
            }
            DynamicIslandClosedDisplay::Music => {
                match self
                    .runtime
                    .get()
                    .chip_spec("media", &self.settings, self.is_dark)
                {
                    WidgetChipSpec::Media { title, artist, .. } if !title.trim().is_empty() => {
                        let line = if artist.trim().is_empty() {
                            title
                        } else {
                            format!("{} · {}", title.trim(), artist.trim())
                        };
                        Some(truncate_line(&line, 40))
                    }
                    _ => None,
                }
            }
            DynamicIslandClosedDisplay::AiUsage => {
                let id = self
                    .page_ids
                    .iter()
                    .find(|id| registry::canonical_widget_id(id).starts_with("aiusage"))
                    .cloned()
                    .unwrap_or_else(|| "aiusage_claude".to_owned());
                let spec = self
                    .runtime
                    .get()
                    .chip_spec(&id, &self.settings, self.is_dark);
                minimal_ai_text(&spec)
            }
        };
        (text, false)
    }

    /// Where the waveform would be drawn right now.
    pub(crate) fn waveform_slot_visible(&self) -> bool {
        match self.current_presentation() {
            Presentation::Minimal => {
                self.minimal_is_lyric || self.closed_display == DynamicIslandClosedDisplay::Music
            }
            Presentation::Full | Presentation::Overlay => false,
        }
    }

    /// 15 Hz waveform timer: armed only while visible, enabled, in a waveform slot and
    /// a media session is playing.
    pub(crate) fn update_waveform_timer(&mut self) {
        let wanted = self.is_visible
            && !self.suspended
            && !self.flyout_open
            && !is_modal_flyout_active()
            && effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            )
            && self.settings.media_waveform_enabled()
            && self.waveform_slot_visible()
            && self.runtime.get().is_media_playing();
        if wanted == self.waveform_timer {
            return;
        }
        self.waveform_timer = wanted;
        // SAFETY: `self.hwnd` is this island's live window.
        unsafe {
            if wanted {
                SetTimer(
                    self.hwnd as HWND,
                    TIMER_WAVEFORM,
                    WAVEFORM_INTERVAL_MS,
                    None,
                );
            } else {
                KillTimer(self.hwnd as HWND, TIMER_WAVEFORM);
            }
        }
        if !wanted {
            self.waveform_bars = [0; 4];
        }
        self.chrome_key.clear();
        if self.current_presentation() == Presentation::Minimal {
            // The waveform reserve changes the Minimal capsule width.
            self.position_window();
        }
        self.render_all();
    }

    pub(crate) fn step_waveform(&mut self) {
        if !self.waveform_timer || !self.is_visible || is_modal_flyout_active() {
            return;
        }
        let bars = self.runtime.get().media_waveform_bars(&self.settings);
        if bars != self.waveform_bars {
            self.waveform_bars = bars;
            self.position_waveform();
            self.dcomp.commit_if_dirty();
        }
    }

    pub(crate) fn position_waveform(&self) {
        let Some((l, t, r, b)) = self.wave_rect else {
            for n in &self.wave_nodes {
                n.hide();
            }
            return;
        };
        let dpi = self.dpi();
        let w = (r - l).max(4.0);
        let bw = (w / 7.0).clamp(1.5, 3.5);
        let step = bw + ((w - 4.0 * bw) / 3.0).max(1.0);
        for (i, node) in self.wave_nodes.iter().enumerate() {
            let h = (f32::from(self.waveform_bars[i].min(100)) * (b - t) / 100.0).max(2.0);
            node.set_transform(
                bw * dpi / 8.0,
                h * dpi / 16.0,
                (l + step * i as f32) * dpi,
                (t + b - h) * 0.5 * dpi,
            );
        }
    }

    /// Follow-mouse: moves this single island to the monitor under the cursor.
    pub(crate) fn follow_cursor_monitor(&mut self) {
        if crate::dock::widget_transfer::active()
            || self.pointer_down
            || self.is_dragging
            || self.flyout_open
            || self.pointer_inside
        {
            return;
        }
        // A custom drop position wins: follow-mouse must not drag it back to
        // the cursor's monitor on the next visibility tick.
        if self
            .settings
            .dynamic_island_custom_position(&self.position_key)
            .is_some()
        {
            return;
        }
        let handle = cursor_monitor_handle();
        if handle == 0 || handle == self.monitor.handle {
            return;
        }
        let Some(monitor) = self
            .all_monitors
            .iter()
            .find(|m| m.handle == handle)
            .cloned()
        else {
            return;
        };
        self.monitor = monitor;
        crate::dock::widget_transfer::register_surface(
            crate::dock::widget_transfer::WidgetTransferSurface::Island,
            self.hwnd,
            self.monitor.settings_id(),
        );
        self.refresh_hz = win32::monitor_refresh_hz(&self.monitor.device_name);
        self.last_fullscreen_scan = None;
        self.invalidate_surfaces();
        self.relayout();
        self.position_window();
        self.render_all();
    }

    /// `Closed` / hidden-resting island: an edge hover or a file drag near the top edge of
    /// this monitor reveals it.
    pub(crate) fn edge_reveal_requested(&self) -> bool {
        let Some(pt) = cursor_pos() else {
            return false;
        };
        if pt.x < self.monitor.left
            || pt.x >= self.monitor.right
            || pt.y < self.monitor.top
            || pt.y >= self.monitor.bottom
        {
            return false;
        }
        let dpi = self.dpi();
        // Anchor on the island's real (possibly dragged) resting rect, not on
        // the monitor's top-center.
        let rect = self.resting_island_rect();
        let half = ((self.width_dips.max(MIN_COMPACT_WIDTH_DIPS) * 0.5 + 24.0) * dpi) as i32;
        let cx = (rect.left + rect.right) / 2;
        if (pt.x - cx).abs() > half {
            return false;
        }
        if pt.y <= rect.top + (EDGE_REVEAL_DIPS * dpi).round().max(3.0) as i32 {
            return true;
        }
        // N2: dragging files toward the island opens it so it can take the drop.
        // A widget dragged out of a Dock is routed through the source window's
        // hook, so this island sees no pointer messages; its transfer session
        // proves the button is held and that the drop belongs to an island.
        let drag_zone = rect.top + (COMPACT_HEIGHT_DIPS * dpi).round() as i32;
        // SAFETY: plain key state query.
        let lbutton = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) } < 0;
        pt.y <= drag_zone
            && lbutton
            && (crate::dock::external_file_drag_active() || crate::dock::widget_transfer::active())
    }

    /// Opens / closes the user reveal (Minimal shows Full content, Closed becomes visible).
    pub(crate) fn set_revealed(&mut self, revealed: bool) {
        if self.revealed == revealed {
            return;
        }
        self.revealed = revealed;
        if !revealed {
            if self.island.expanded {
                let _ = self.island.set_expanded(false);
            }
            self.details_node.set_content(None);
            self.details_node.set_opacity(0.0);
            self.details_node.hide();
            self.details_visible = false;
            self.detail_key.clear();
        }
        if revealed && !self.pointer_inside {
            self.arm_auto_close();
        }
        self.on_geometry_changed();
        self.refresh_visibility();
        self.start_entrance();
    }

    pub(crate) fn auto_close_delay_ms(&self) -> Option<u32> {
        compute_auto_close_delay_ms(
            self.pinned,
            self.flyout_open,
            self.settings.dynamic_island_auto_hide,
            self.revealed,
            self.island.expanded,
            self.settings.dynamic_island_auto_close_secs(),
        )
    }

    pub(crate) fn arm_auto_close(&mut self) {
        let delay = self.auto_close_delay_ms();
        // SAFETY: `self.hwnd` is this island's live window.
        unsafe {
            if let Some(ms) = delay {
                SetTimer(self.hwnd as HWND, TIMER_AUTO_CLOSE, ms, None);
            } else {
                KillTimer(self.hwnd as HWND, TIMER_AUTO_CLOSE);
            }
        }
    }

    pub(crate) fn on_auto_close_timer(&mut self) {
        // SAFETY: one-shot timer on this island's live window.
        unsafe {
            KillTimer(self.hwnd as HWND, TIMER_AUTO_CLOSE);
        }
        if self.pointer_inside
            || self.pinned
            || self.flyout_open
            || self.pointer_down
            || self.clock_note_input_focused
        {
            return;
        }
        // A cross-surface widget drag never enters this island as a pointer,
        // so a reveal made for its drop would close again after
        // `REVEAL_CLOSE_MS` before the button is released. Keep the target
        // open for the rest of the drag and let the next expiry close it.
        if crate::dock::widget_transfer::active() {
            self.arm_auto_close();
            return;
        }
        if self.island.expanded {
            self.set_expanded(false);
            if effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            ) {
                // Let the detail panel finish its collapse before removing its content or
                // hiding the island, so pointer exit does not make it snap shut.
                unsafe {
                    SetTimer(
                        self.hwnd as HWND,
                        TIMER_AUTO_CLOSE,
                        CLOSE_AFTER_MORPH_MS,
                        None,
                    );
                }
                return;
            }
        }
        if self.revealed {
            self.set_revealed(false);
        }
    }

    pub(crate) fn on_pointer_enter(&mut self) {
        // SAFETY: `self.hwnd` is this island's live window.
        unsafe {
            KillTimer(self.hwnd as HWND, TIMER_AUTO_CLOSE);
        }
        let presentation = self.current_presentation();
        let hover_expand = match presentation {
            // The slim capsule always grows to Full on hover.
            Presentation::Minimal => true,
            Presentation::Full => {
                self.settings.dynamic_island_hover_expand()
                    && !self.island.expanded
                    && !self.page_ids.is_empty()
            }
            Presentation::Overlay => false,
        };
        if hover_expand {
            let delay = self.settings.dynamic_island_hover_delay_ms();
            // SAFETY: `self.hwnd` is this island's live window.
            unsafe {
                SetTimer(self.hwnd as HWND, TIMER_HOVER_EXPAND, delay, None);
            }
        }
        // Page indicators appear on hover.
        self.chrome_key.clear();
        self.render_all();
        self.update_waveform_timer();
        self.retune_visibility_timer();
    }

    pub(crate) fn on_hover_expand_timer(&mut self) {
        // SAFETY: one-shot timer on this island's live window.
        unsafe {
            KillTimer(self.hwnd as HWND, TIMER_HOVER_EXPAND);
        }
        if !self.pointer_inside || self.pointer_down || self.flyout_open {
            return;
        }
        match self.current_presentation() {
            Presentation::Minimal => self.set_revealed(true),
            Presentation::Full
                if self.settings.dynamic_island_hover_expand()
                    && !self.island.expanded
                    && !self.page_ids.is_empty() =>
            {
                self.set_expanded(true);
            }
            _ => {}
        }
    }

    pub(crate) fn toggle_pin(&mut self) {
        self.pinned = !self.pinned;
        self.settings.set_dynamic_island_pinned(self.pinned);
        self.save_and_broadcast();
        if self.pinned {
            // SAFETY: `self.hwnd` is this island's live window.
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_AUTO_CLOSE);
            }
            if self.idle_mode != DynamicIslandIdleMode::Full {
                self.revealed = true;
            }
        } else if !self.pointer_inside {
            self.arm_auto_close();
        }
        self.on_geometry_changed();
        self.refresh_visibility();
    }

    /// Global toggle hotkey: reveal + expand, or collapse + hide again.
    pub(crate) fn toggle_open(&mut self) {
        let open = self.is_visible
            && self.current_presentation() == Presentation::Full
            && (self.island.expanded || self.revealed);
        if open {
            if self.pinned {
                self.pinned = false;
                self.settings.set_dynamic_island_pinned(false);
                self.save_and_broadcast();
            }
            if self.island.expanded {
                self.set_expanded(false);
            }
            self.revealed = false;
            self.on_geometry_changed();
            self.refresh_visibility();
            return;
        }
        self.revealed = true;
        self.on_geometry_changed();
        self.refresh_visibility();
        if !self.page_ids.is_empty() {
            self.set_expanded(true);
        }
        if !self.pointer_inside {
            self.arm_auto_close();
        }
    }

    pub(crate) fn handle_drop_files(&mut self, hdrop: usize) {
        // Release the HDROP handle cleanly now that File Shelf is removed.
        let _ = win32::extract_dropped_files(hdrop);
    }

    pub(crate) fn details_resting_origin_px(&self) -> (f32, f32) {
        let dpi = self.dpi();
        if let Some(layout) = &self.detail_layout {
            (
                (layout.panel.0 * dpi).round(),
                (layout.panel.1 * dpi).round(),
            )
        } else if self.page_ids.is_empty() {
            ((14.0 * dpi).round(), (5.0 * dpi).round())
        } else {
            (0.0, 0.0)
        }
    }

    pub(crate) fn sync_glass_morph(&self, sx: f32, sy: f32, opacity: f32) {
        if let Some(ref glass) = self.spatial_glass {
            let dpi = self.dpi();
            let (ox, oy) = self.origin_dips();
            let hide_y = -(self.hide_progress * self.hide_slide_px()).round();
            let tf = design::attached_island::glass_morph_transform(
                ox * dpi,
                oy * dpi,
                self.capsule_width() * dpi,
                sx,
                sy,
                hide_y,
                opacity.clamp(0.0, 1.0),
            );
            glass.set_morph_transform(tf.sx, tf.sy, tf.tx, tf.ty, tf.opacity);
            glass.commit_if_dirty();
        }
    }

    pub(crate) fn apply_capsule_transform(&self, sx: f32, sy: f32, opacity: f32, now: Instant) {
        let dpi = self.dpi();
        let tx = self.capsule_width() * dpi * (1.0 - sx) * 0.5;
        let ty = 0.0;
        let alpha = opacity.clamp(0.0, 1.0);
        // Attached chrome surfaces include both concave shoulder ears, so shift
        // left by `shoulder_radius * sx` to stay aligned with body children.
        let ear_shift = self.attached_shoulder_dips() * dpi * sx;
        self.chrome_node.set_transform(sx, sy, tx - ear_shift, ty);
        self.chrome_node.set_opacity(alpha);
        self.sync_glass_morph(sx, sy, alpha);
        match self.presentation {
            Presentation::Full => {
                if self.unified_detail_expanded() {
                    self.viewport_node.set_opacity(0.0);
                    self.viewport_node.hide();
                } else {
                    self.viewport_node.set_transform(sx, sy, tx, ty);
                    self.viewport_node.set_opacity(alpha);
                }
                if let Some(ambient) = self.media_ambient.as_deref()
                    && ambient.bound_mode.is_active()
                {
                    ambient.clip_node.set_transform(sx, sy, tx, ty);
                    ambient.clip_node.set_opacity(alpha);
                }
                let (dx, dy) = self.details_resting_origin_px();
                match details_morph(self.details_visible, sx, sy, alpha, tx, ty, dx, dy) {
                    DetailsMorph::Transform {
                        sx,
                        sy,
                        tx,
                        ty,
                        alpha,
                    } => {
                        let (shift_x, fade) = self.detail_transition_effect(now);
                        self.details_node.set_transform(sx, sy, tx + shift_x, ty);
                        self.details_node.set_opacity(alpha * fade);
                    }
                    DetailsMorph::Park => {
                        self.details_node.set_opacity(0.0);
                        self.details_node.hide();
                    }
                }
            }
            Presentation::Overlay => {
                if let Some(node) = &self.overlay_node {
                    node.set_transform(sx, sy, tx, ty);
                    node.set_opacity(alpha);
                }
            }
            Presentation::Minimal => {
                self.details_node.set_opacity(0.0);
                self.details_node.hide();
            }
        }
    }

    pub(crate) fn start_morph_animation(&mut self, expanding: bool) {
        if !crate::dock::layout::effective_animations_enabled(
            self.settings.animations_enabled,
            self.settings.focus_mode,
        ) {
            return;
        }
        self.morph_anim = Some((Instant::now(), expanding));
        self.arm_transition_timer();
        self.step_transition();
    }

    pub(crate) fn arm_transition_timer(&mut self) {
        // A suspended island has no timer to finish a transition: settle it at once.
        if self.suspended
            || unsafe {
                SetTimer(
                    self.hwnd as HWND,
                    TIMER_TRANSITION,
                    self.anim_interval_ms(),
                    None,
                )
            } == 0
        {
            self.morph_anim = None;
            self.entrance = None;
            self.detail_transition = None;
            self.apply_capsule_transform(1.0, 1.0, 1.0, Instant::now());
        }
    }

    /// `(extra x offset px, opacity factor)` for the active detail transition
    /// at `now`: the card slides in from the navigation direction over
    /// `SLIDE_DURATION_SECS` while fading from transparent to opaque.
    pub(crate) fn detail_transition_effect(&self, now: std::time::Instant) -> (f32, f32) {
        let Some((start, direction)) = self.detail_transition else {
            return (0.0, 1.0);
        };
        let t = (now.saturating_duration_since(start).as_secs_f32() / SLIDE_DURATION_SECS)
            .clamp(0.0, 1.0);
        let ease = cubic_ease_out(t);
        let dir_sign = if opentaskbar_ui::direction::direction().is_rtl() {
            -1.0
        } else {
            1.0
        };
        (
            (1.0 - ease) * direction as f32 * dir_sign * 28.0 * self.dpi(),
            ease,
        )
    }

    /// Arms a slide-in/fade transition for the expanded detail card after a
    /// page or slot switch. No-ops when animations are disabled.
    pub(crate) fn start_detail_transition(&mut self, direction: i32) {
        if direction == 0
            || !crate::dock::layout::effective_animations_enabled(
                self.settings.animations_enabled,
                self.settings.focus_mode,
            )
        {
            return;
        }
        self.detail_transition = Some((std::time::Instant::now(), direction.signum()));
        self.arm_transition_timer();
        self.step_transition();
    }

    pub(crate) fn step_transition(&mut self) {
        let now = Instant::now();
        if self.morph_anim.is_some() || self.detail_transition.is_some() {
            if self.detail_transition.is_some_and(|(start, _)| {
                now.saturating_duration_since(start).as_secs_f32() >= SLIDE_DURATION_SECS
            }) {
                self.detail_transition = None;
            }
            let (sx, sy, alpha) = morph_pose(&mut self.morph_anim, now);
            self.apply_capsule_transform(sx, sy, alpha, now);
        }
        if self.maximize_motion.active {
            let dt = self
                .maximize_last_tick
                .replace(now)
                .map_or(1.0 / 60.0, |prev| {
                    now.saturating_duration_since(prev)
                        .as_secs_f32()
                        .clamp(0.001, 0.05)
                });
            let _ = self.maximize_motion.step(dt);
            if !self.maximize_motion.active {
                self.maximize_last_tick = None;
            }
            self.detail_key.clear();
            self.chrome_key.clear();
            self.relayout();
            self.position_window();
            self.render_all();
        }
        self.step_entrance(now);
        if self.morph_anim.is_none()
            && self.entrance.is_none()
            && self.detail_transition.is_none()
            && !self.maximize_motion.active
        {
            unsafe {
                KillTimer(self.hwnd as HWND, TIMER_TRANSITION);
            }
        }
        self.dcomp.commit_if_dirty();
    }

    /// Overlay buttons under the pointer.
    pub(crate) fn hit_overlay_button(&self, mx: f32, my: f32) -> Option<IslandOverlayButton> {
        if self.current_presentation() != Presentation::Overlay {
            return None;
        }
        self.overlay_layout
            .as_ref()?
            .buttons
            .iter()
            .find(|(_, rect)| rect_contains(*rect, mx, my))
            .map(|(button, _)| *button)
    }

    pub(crate) fn dispatch_overlay_button(&mut self, button: IslandOverlayButton) {
        match button {
            IslandOverlayButton::Dismiss => self.finish_overlay(),
        }
    }

    /// Click on the overlay body (outside its buttons).
    pub(crate) fn activate_overlay_body(&mut self) {
        match self.active_overlay.as_deref() {
            Some(IslandOverlay::Notification(n)) => {
                if n.prayer_reminder && n.target_hwnd == 0 {
                    self.finish_overlay();
                    return;
                }
                focus_target_window(n.target_hwnd);
                self.finish_overlay();
            }
            Some(IslandOverlay::Hud(_)) => self.finish_overlay(),
            None => {}
        }
    }
}
