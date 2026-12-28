// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use crate::*;

// GPUI test windows have no HWND or Common Controls v6 activation context, so
// static `comctl32.dll` v6 subclass imports must stay out of test binaries.
#[cfg(not(test))]
fn begin_hotkey_capture_hwnd(hwnd: isize) {
    hotkey_capture::begin(hwnd);
}

#[cfg(test)]
fn begin_hotkey_capture_hwnd(_hwnd: isize) {}

#[cfg(not(test))]
fn end_hotkey_capture_hwnd(hwnd: isize) {
    hotkey_capture::end(hwnd);
}

#[cfg(test)]
fn end_hotkey_capture_hwnd(_hwnd: isize) {}

impl SettingsView {
    // ---- Settings feature panels --------------------------------------------
    pub(crate) fn window_hwnd(window: &Window) -> usize {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return 0;
        };
        match handle.as_raw() {
            RawWindowHandle::Win32(raw) => raw.hwnd.get() as usize,
            _ => 0,
        }
    }

    pub(crate) fn is_dark(&self) -> bool {
        match self.settings.theme {
            AppTheme::Dark => true,
            AppTheme::Light => false,
            AppTheme::System | AppTheme::Unknown => {
                opentaskbar_design::windows_palette::system_is_dark()
            }
        }
    }

    pub(crate) fn themes_root() -> std::path::PathBuf {
        paths::theme_root()
    }

    /// Imports a theme pack. The file picker is a blocking Win32 modal, so it runs on the
    /// background executor and only the result is applied here (see [`run_modal_then`]).
    pub(crate) fn import_theme(&mut self, cx: &mut Context<Self>) {
        if self.isolated_preview {
            loc::t(loc::Key::WidgetPreviewSampleData).clone_into(&mut self.theme_status);
            cx.notify();
            return;
        }
        let title = loc::t(loc::Key::ThemePackChooseFile);
        let filter_name = loc::t(loc::Key::ThemePack);
        run_modal_then(
            cx,
            move || prompt::open_file(title, filter_name, "*.ottheme;*.zip"),
            |this, picked, cx| {
                let Some(archive) = picked else {
                    return;
                };
                if !archive.is_file() {
                    loc::t(loc::Key::ThemePackMissing).clone_into(&mut this.theme_status);
                    cx.notify();
                    return;
                }
                this.theme_status = match theme_packs::import_theme(&Self::themes_root(), &archive)
                {
                    Ok(id) => {
                        this.theme_packs_cache = None;
                        loc::t(loc::Key::ThemePackImported.arg(&id))
                    }
                    Err(error) => localize_theme_error(&error),
                };
                cx.notify();
            },
        );
    }

    /// Exports a theme pack. Same background-modal rule as [`Self::import_theme`].
    pub(crate) fn export_theme(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.isolated_preview {
            loc::t(loc::Key::WidgetPreviewSampleData).clone_into(&mut self.theme_status);
            cx.notify();
            return;
        }
        let title = loc::t(loc::Key::ThemePackSaveFile);
        let filter_name = loc::t(loc::Key::ThemePack);
        let default_name = format!("{id}.ottheme");
        let pack_id = id.to_owned();
        run_modal_then(
            cx,
            move || prompt::save_file(title, &default_name, filter_name, "*.ottheme"),
            move |this, picked, cx| {
                let Some(path) = picked else {
                    return;
                };
                this.theme_status =
                    match theme_packs::export_theme(&Self::themes_root(), &pack_id, &path) {
                        Ok(()) => loc::t(loc::Key::ThemePackExported).to_owned(),
                        Err(error) => localize_theme_error(&error),
                    };
                cx.notify();
            },
        );
    }

    pub(crate) fn delete_theme(
        &mut self,
        id: &str,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        if self.isolated_preview {
            loc::t(loc::Key::WidgetPreviewSampleData).clone_into(&mut self.theme_status);
            cx.notify();
            return;
        }
        if theme_packs::is_built_in(id) {
            return;
        }
        let was_active = self.settings.theme_pack.eq_ignore_ascii_case(id);
        match theme_packs::delete_theme(&Self::themes_root(), id) {
            Ok(()) => {
                self.theme_packs_cache = None;
                loc::t(loc::Key::ThemePackDeleted).clone_into(&mut self.theme_status);
                if was_active {
                    self.settings.theme_pack.clear();
                    self.custom_theme_name.clear();
                    self.custom_theme_name_selection = 0..0;
                    self.apply_theme_change(window, cx);
                    return;
                }
            }
            Err(error) => {
                self.theme_status = localize_theme_error(&error);
            }
        }
        cx.notify();
    }

    pub(crate) fn start_hotkey_recording(
        &mut self,
        slot: HotkeySlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.recording_hotkey.is_some_and(|rec| rec.slot == slot) {
            return;
        }
        let hwnd = Self::window_hwnd(window) as isize;
        if self.recording_hotkey.is_some() {
            self.cancel_hotkey_recording(hwnd, cx);
        }
        self.hotkey_error = None;
        self.open_dropdown = None;
        self.recording_generation = self.recording_generation.wrapping_add(1);
        let generation = self.recording_generation;
        self.recording_hotkey = Some(HotkeyRecording {
            slot,
            modifiers: 0,
            generation,
        });
        begin_hotkey_capture_hwnd(hwnd);
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let mut ticks: u32 = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                ticks = ticks.wrapping_add(1);
                let keep_going = this
                    .update(cx, |view, cx| {
                        let active = view.pump_hotkey_capture(generation, hwnd, cx);
                        if active && ticks.is_multiple_of(31) {
                            // ~496 ms watchdog heartbeat so the dock keeps global hotkeys
                            // suspended while Settings is alive and auto-recovers within 2 s on a crash.
                            hotkey_capture::heartbeat(true);
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn cancel_hotkey_recording(&mut self, hwnd: isize, cx: &mut Context<Self>) {
        if self.recording_hotkey.take().is_some() {
            self.recording_generation = self.recording_generation.wrapping_add(1);
            self.hotkey_error = None;
            end_hotkey_capture_hwnd(hwnd);
            cx.notify();
        }
    }

    pub(crate) fn pump_hotkey_capture(
        &mut self,
        generation: u64,
        hwnd: isize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut rec) = self.recording_hotkey else {
            return false;
        };
        if rec.generation != generation {
            return false;
        }
        let events = hotkey_capture::drain();
        if events.is_empty() {
            return true;
        }

        let mut dirty = false;
        for event in events {
            match event {
                CaptureEvent::Modifiers(mods) => {
                    if rec.modifiers != mods {
                        rec.modifiers = mods;
                        self.recording_hotkey = Some(rec);
                        dirty = true;
                    }
                }
                CaptureEvent::Cancel => {
                    self.recording_hotkey = None;
                    self.hotkey_error = None;
                    end_hotkey_capture_hwnd(hwnd);
                    cx.notify();
                    return false;
                }
                CaptureEvent::Chord { modifiers, vk } => {
                    // Bare Esc cancels recording and keeps the previous binding intact.
                    if vk == 0x1B && modifiers == 0 {
                        self.recording_hotkey = None;
                        self.hotkey_error = None;
                        end_hotkey_capture_hwnd(hwnd);
                        cx.notify();
                        return false;
                    }
                    // Bare Backspace or Delete clears the shortcut (Ctrl+Backspace / Ctrl+Delete
                    // fall through and record as normal chords).
                    if (vk == 0x08 || vk == 0x2E) && modifiers == 0 {
                        rec.slot
                            .set_value(&mut self.settings, "Disabled".to_owned());
                        self.recording_hotkey = None;
                        self.hotkey_error = None;
                        end_hotkey_capture_hwnd(hwnd);
                        self.auto_save(cx);
                        return false;
                    }
                    match hotkey::HotkeyBinding::try_from_key_event(
                        hotkey::Modifiers(modifiers),
                        vk,
                    ) {
                        Err(err) => {
                            self.hotkey_error =
                                Some((rec.slot, loc::t(err.error_key()).to_owned()));
                            rec.modifiers = modifiers;
                            self.recording_hotkey = Some(rec);
                            dirty = true;
                        }
                        Ok(binding) => {
                            if let Some(conflict_slot) = HotkeySlot::ALL.into_iter().find(|other| {
                                *other != rec.slot
                                    && hotkey::HotkeyBinding::equals_binding(
                                        other.binding(&self.settings).as_ref(),
                                        Some(&binding),
                                    )
                            }) {
                                self.hotkey_error = Some((
                                    rec.slot,
                                    loc::t(
                                        loc::Key::HotkeyConflict
                                            .arg(loc::t(conflict_slot.title_key())),
                                    ),
                                ));
                                rec.modifiers = modifiers;
                                self.recording_hotkey = Some(rec);
                                dirty = true;
                            } else {
                                rec.slot.set_value(&mut self.settings, binding.display);
                                self.recording_hotkey = None;
                                self.hotkey_error = None;
                                end_hotkey_capture_hwnd(hwnd);
                                self.auto_save(cx);
                                return false;
                            }
                        }
                    }
                }
            }
        }

        if dirty {
            cx.notify();
        }
        true
    }

    pub(crate) fn clear_hotkey(
        &mut self,
        slot: HotkeySlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_hotkey_recording(Self::window_hwnd(window) as isize, cx);
        slot.set_value(&mut self.settings, "Disabled".to_owned());
        if self.hotkey_error.as_ref().is_some_and(|(s, _)| *s == slot) {
            self.hotkey_error = None;
        }
        self.auto_save(cx);
    }

    pub(crate) fn sync_text_buffers_from_settings(&mut self) {
        self.plausible_site_id_buf = self.settings.plausible_site_id.clone();
        let len = self.plausible_site_id_buf.encode_utf16().count();
        self.plausible_site_id_selection = len..len;
        for (wid, val) in [
            (
                widgets::telemetry::SOCIAL_YOUTUBE_ID,
                self.settings.youtube_channel_id.clone(),
            ),
            (
                widgets::telemetry::SOCIAL_TWITCH_ID,
                self.settings.social_twitch_handle.clone(),
            ),
            (
                widgets::telemetry::SOCIAL_KICK_ID,
                self.settings.social_kick_handle.clone(),
            ),
            (
                widgets::telemetry::SOCIAL_INSTAGRAM_ID,
                self.settings.social_instagram_handle.clone(),
            ),
            (
                widgets::telemetry::SOCIAL_X_ID,
                self.settings.social_x_handle.clone(),
            ),
        ] {
            let len = val.encode_utf16().count();
            self.social_id_buffers.insert(wid, val);
            self.social_id_selections.insert(wid, len..len);
        }
    }

    // ---- Theme brush picker value helpers -----------------------------------
    // One authoritative brush model: in Gradient mode the selected stop
    // (`brush_stops[brush_selected_stop]`) is the colour; in Solid mode it is
    // `brush_hsv` + `brush_alpha`. `brush_hex` is only the HEX input's text
    // buffer, and `brush_hsv` keeps the hue when the colour is achromatic
    // (HSV hue is undefined for gray/black/white). Every mutation goes through
    // these helpers so the stop, HSV, alpha and HEX never disagree.

    /// Canonical colour of the brush being edited.
    pub(crate) fn brush_active_color(&self) -> opentaskbar_design::tokens::Rgba {
        if self.brush_mode == BrushMode::Gradient
            && let Some(stop) = self.brush_stops.get(self.brush_selected_stop)
        {
            *stop
        } else {
            self.brush_hsv.to_rgba(self.brush_alpha)
        }
    }

    pub(crate) fn brush_active_hsv(&self) -> Hsv {
        Hsv::from(self.brush_active_color())
    }

    /// HSV for `color`, keeping the current hue when the colour is achromatic.
    fn hsv_for(&self, color: opentaskbar_design::tokens::Rgba) -> Hsv {
        let mut hsv = Hsv::from(color);
        if color.r == color.g && color.g == color.b {
            hsv.h = self.brush_hsv.h;
        }
        hsv
    }

    /// Publishes one canonical colour to every derived field and to the selected
    /// gradient stop. `sync_hex` is false while the user edits the HEX buffer.
    fn publish_brush_color(&mut self, color: opentaskbar_design::tokens::Rgba, sync_hex: bool) {
        self.brush_hsv = self.hsv_for(color);
        self.brush_alpha = color.a;
        if sync_hex {
            self.brush_hex = color.hex();
        }
        if self.brush_mode == BrushMode::Gradient
            && let Some(stop) = self.brush_stops.get_mut(self.brush_selected_stop)
        {
            *stop = color;
        }
    }

    /// Applies a parsed HEX value without replacing the text the user typed.
    pub(crate) fn apply_typed_brush_hex(
        &mut self,
        color: opentaskbar_design::tokens::Rgba,
        cx: &mut Context<Self>,
    ) {
        self.publish_brush_color(color, false);
        cx.notify();
    }

    /// Sets HSV explicitly: the SV field already preserves hue for achromatic
    /// cells, so it must not be re-derived from the rounded RGB value.
    pub(crate) fn set_brush_hsv(&mut self, hsv: Hsv, cx: &mut Context<Self>) {
        self.brush_hsv = hsv;
        let color = hsv.to_rgba(self.brush_alpha);
        self.brush_alpha = color.a;
        self.brush_hex = color.hex();
        if self.brush_mode == BrushMode::Gradient
            && let Some(stop) = self.brush_stops.get_mut(self.brush_selected_stop)
        {
            *stop = color;
        }
        cx.notify();
    }

    /// Sets one component of the active brush colour from a bar fraction.
    pub(crate) fn set_brush_component(
        &mut self,
        component: BrushComponent,
        fraction: f32,
        cx: &mut Context<Self>,
    ) {
        let f = fraction.clamp(0.0, 1.0);
        match component {
            BrushComponent::Hue => {
                let cur = self.brush_active_hsv();
                self.set_brush_hsv(Hsv::new(f64::from(f) * 359.0, cur.s, cur.v), cx);
            }
            BrushComponent::Alpha => {
                self.set_brush_alpha((f * 255.0).round() as u8, cx);
            }
        }
    }

    /// Sets the alpha of the active colour (solid value or selected stop).
    pub(crate) fn set_brush_alpha(&mut self, alpha: u8, cx: &mut Context<Self>) {
        let color = self.brush_hsv.to_rgba(alpha);
        self.publish_brush_color(color, true);
        cx.notify();
    }

    /// Selects a gradient stop and makes it the active colour.
    pub(crate) fn select_brush_stop(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(stop) = self.brush_stops.get(index).copied() else {
            return;
        };
        self.brush_selected_stop = index;
        self.publish_brush_color(stop, true);
        cx.notify();
    }

    /// Switches between solid and gradient editing without losing either side
    /// of the model: entering Gradient seeds the selected stop with the solid
    /// colour; entering Solid adopts the selected stop.
    pub(crate) fn set_brush_mode(&mut self, mode: BrushMode, cx: &mut Context<Self>) {
        if self.brush_mode == mode {
            return;
        }
        let current = self.brush_active_color();
        self.brush_mode = mode;
        match mode {
            BrushMode::Solid => self.publish_brush_color(current, true),
            BrushMode::Gradient => {
                if self.brush_stops.len() < 2 {
                    self.brush_stops = vec![current, current];
                }
                self.brush_selected_stop = self.brush_selected_stop.min(self.brush_stops.len() - 1);
                if let Some(stop) = self.brush_stops.get_mut(self.brush_selected_stop) {
                    *stop = current;
                }
                self.publish_brush_color(current, true);
            }
        }
        cx.notify();
    }

    pub(crate) fn move_brush_stop(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let target = reorder_gradient_stop(&mut self.brush_stops, from, to);
        self.brush_selected_stop = target;
        if let Some(stop) = self.brush_stops.get(target).copied() {
            self.publish_brush_color(stop, true);
        }
        cx.notify();
    }

    pub(crate) fn add_brush_stop(&mut self, cx: &mut Context<Self>) {
        if self.brush_stops.len() >= MAX_GRADIENT_STOPS {
            return;
        }
        let color = self.brush_active_color();
        let at = (self.brush_selected_stop + 1).min(self.brush_stops.len());
        self.brush_stops.insert(at, color);
        self.brush_selected_stop = at;
        self.publish_brush_color(color, true);
        cx.notify();
    }

    pub(crate) fn remove_brush_stop(&mut self, cx: &mut Context<Self>) {
        if self.brush_stops.len() <= 2 {
            return;
        }
        let at = self.brush_selected_stop.min(self.brush_stops.len() - 1);
        self.brush_stops.remove(at);
        self.brush_selected_stop = at.saturating_sub(1);
        if let Some(stop) = self.brush_stops.get(self.brush_selected_stop).copied() {
            self.publish_brush_color(stop, true);
        }
        cx.notify();
    }

    /// Loads a complete token brush into the picker. Gradients keep every stop
    /// (up to the shared cap) and their direction, converted from the theme
    /// angle convention to the picker's. The picker's even-spacing format has
    /// no per-stop positions, so authored positions are not carried through
    /// it; the theme-pack layer itself is never rewritten.
    pub(crate) fn load_brush_token(
        &mut self,
        value: Option<&opentaskbar_design::tokens::TokenValue>,
    ) {
        use opentaskbar_design::tokens::{TokenValue, theme_to_picker_angle};
        let fallback = {
            let accent = opentaskbar_design::active_palette(self.is_dark()).accent;
            TokenRgba::from_rgb(accent.0, accent.1, accent.2)
        };
        // Theme angle → picker angle at the single load boundary.
        let gradient_angle = value
            .and_then(opentaskbar_design::theme::token_gradient_angle)
            .map(theme_to_picker_angle);
        let (color, stops, mode, angle) = match value {
            Some(TokenValue::Solid(color) | TokenValue::Color(color)) => (
                *color,
                vec![*color, *color],
                BrushMode::Solid,
                self.brush_angle,
            ),
            Some(TokenValue::Gradient(gradient)) => {
                let mut stops: Vec<_> = gradient
                    .stops
                    .iter()
                    .take(MAX_GRADIENT_STOPS)
                    .map(|stop| stop.color)
                    .collect();
                let first = stops.first().copied().unwrap_or(fallback);
                while stops.len() < 2 {
                    stops.push(first);
                }
                let angle = gradient_angle.unwrap_or(self.brush_angle);
                (first, stops, BrushMode::Gradient, angle)
            }
            Some(TokenValue::RadialGradient(gradient)) => {
                // The picker edits linear brushes only: edit the representative
                // first stop as a solid brush; the radial value stays in its layer.
                let first = gradient.stops.first().map_or(fallback, |stop| stop.color);
                (
                    first,
                    vec![first, first],
                    BrushMode::Solid,
                    self.brush_angle,
                )
            }
            _ => (
                fallback,
                vec![fallback, fallback],
                BrushMode::Solid,
                self.brush_angle,
            ),
        };
        self.brush_mode = mode;
        self.brush_angle = angle;
        self.brush_stops = stops;
        self.brush_selected_stop = 0;
        self.brush_hsv = Hsv::from(color);
        self.brush_alpha = color.a;
        self.brush_hex = color.hex();
    }

    /// JSON override for the current picker brush.
    ///
    /// A radial token keeps its kind and geometry instead of becoming a solid
    /// override; `None` means the picker only displayed its representative
    /// colour and nothing changed, so no override should shadow the pack.
    pub(crate) fn brush_token_override(
        &self,
        current: Option<&opentaskbar_design::tokens::TokenValue>,
    ) -> Option<Value> {
        if let Some(opentaskbar_design::tokens::TokenValue::RadialGradient(gradient)) = current {
            let representative = gradient
                .stops
                .first()
                .map_or_else(|| self.brush_active_color(), |stop| stop.color);
            // `load_brush_token` seeds HSV/alpha from the representative stop, so
            // identical values mean the picker displayed the radial without an edit.
            if self.brush_mode == BrushMode::Solid
                && self.brush_alpha == representative.a
                && self.brush_hsv == Hsv::from(representative)
            {
                return None;
            }
            let stops: Vec<opentaskbar_design::tokens::Rgba> =
                if self.brush_mode == BrushMode::Gradient {
                    self.brush_stops.clone()
                } else {
                    let mut stops: Vec<_> = gradient.stops.iter().map(|stop| stop.color).collect();
                    if stops.is_empty() {
                        stops.push(self.brush_active_color());
                    } else {
                        stops[0] = self.brush_active_color();
                    }
                    stops
                };
            return Some(radial_brush_to_json(gradient, &stops));
        }
        // The picker edits colours per stop index; when the stop count is
        // unchanged the authored positions still line up and are carried
        // through. Adding/removing a stop drops them (even spacing).
        let positions: Option<Vec<f64>> = match current {
            Some(opentaskbar_design::tokens::TokenValue::Gradient(gradient))
                if self.brush_mode == BrushMode::Gradient
                    && gradient.stops.len() == self.brush_stops.len() =>
            {
                Some(
                    gradient
                        .stops
                        .iter()
                        .map(|stop| stop.position * 100.0)
                        .collect(),
                )
            }
            _ => None,
        };
        Some(crate::theme_editor::brush_to_json_with_positions(
            &build_brush(
                self.brush_mode,
                self.brush_hsv,
                self.brush_alpha,
                self.brush_angle,
                &self.brush_stops,
            ),
            positions.as_deref(),
        ))
    }

    pub(crate) fn edit_border_color(&mut self, surface: usize, cx: &mut Context<Self>) {
        self.open_brush_picker(BrushPickerTarget::BorderSurface(surface), cx);
    }

    /// Swatch that opens the colour picker for a Start, Search or Task View
    /// icon, with a clear button once a colour is set.
    pub(crate) fn shell_color_control(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
        kind: opentaskbar_ui::chip_spec::ShellButton,
    ) -> gpui::Div {
        let Some(key) = shell_color_key(kind) else {
            return gpui::div();
        };
        let color = opentaskbar_ui::chip_spec::shell_button_color(&self.settings, kind);
        let label = color.map_or_else(
            || loc::t(loc::Key::Automatic).to_owned(),
            |c| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b),
        );
        color_field(
            key,
            t,
            true,
            color.map(TokenRgba::to_gpui),
            label,
            None,
            false,
            cx.listener(move |this, _, _, cx| {
                this.open_brush_picker(BrushPickerTarget::ShellButton(kind), cx);
            }),
            Some(cx.listener(move |this, _, window, cx| {
                this.reset_shell_button_color(kind, window, cx);
            })),
        )
    }

    #[allow(clippy::too_many_arguments)] // merged settings row helper signature
    pub(crate) fn surface_row(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
        id: &str,
        row_id: &'static str,
        enabled: bool,
        label: String,
        current: SurfaceBackground,
        apply: fn(&mut DockSettings, SurfaceBackground),
    ) -> AnyElement {
        let dd = self.enum_dropdown_win_with_state(
            id,
            t,
            enabled,
            vec![
                (loc::t(loc::Key::SurfaceGlass), SurfaceBackground::Glass),
                (loc::t(loc::Key::SurfaceSolid), SurfaceBackground::Solid),
                (loc::t(loc::Key::SurfaceNone), SurfaceBackground::None),
                (
                    loc::t(loc::Key::SurfaceTrueBlack),
                    SurfaceBackground::TrueBlack,
                ),
            ],
            current,
            move |this, background, win, cx| {
                apply(&mut this.settings, background);
                this.sync_settings_glass(win);
                this.auto_save(cx);
            },
            cx,
        );
        let glyph = match id {
            "surf-dock" => "\u{E90E}",
            "surf-menu" => "\u{E700}",
            "surf-widget" => "\u{F246}",
            "surf-settings" => "\u{E713}",
            _ => "\u{E81E}",
        };
        self.setting_row(
            Some(row_id),
            t,
            Some(glyph),
            label,
            None,
            dd,
            SettingRowLayout::Inline,
        )
    }

    /// One independent opacity row per surface (dock / menu / widget / settings).
    ///
    /// NOTE: the planned `SurfaceStyle::set_opacity(kind, f64)` API has not
    /// landed in this worktree yet; the live preview goes through the existing per-surface
    /// `ThemeManager::set_surface(kind, background, opacity)`; persistence uses the matching
    /// `DockSettings` typed opacity field read by `opentaskbar_design::theme::style_from_settings`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn surface_opacity_row(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
        row_id: &'static str,
        slider_id: &'static str,
        enabled: bool,
        kind: SurfaceKind,
        label: String,
        background: SurfaceBackground,
        current: f64,
    ) -> AnyElement {
        let glyph = match kind {
            SurfaceKind::Dock => "\u{E90E}",
            SurfaceKind::Menu => "\u{E700}",
            SurfaceKind::Widget => "\u{F246}",
            SurfaceKind::Settings => "\u{E713}",
        };
        self.setting_row(
            Some(row_id),
            t,
            Some(glyph),
            label,
            None,
            self.setting_slider_with_state(
                slider_id,
                t,
                enabled,
                ((current as f32) - 0.2) / 0.8,
                17,
                {
                    let pct = (current * 100.0).round() as i32;
                    loc::t(loc::Key::OpacityPercent.arg(&pct.to_string()))
                },
                move |this, i, win, cx| {
                    let next = (0.20 + (i as f64) * 0.05).clamp(0.20, 1.0);
                    let (old, target) = match kind {
                        SurfaceKind::Dock => {
                            (this.settings.dock_opacity, &mut this.settings.dock_opacity)
                        }
                        SurfaceKind::Menu => {
                            (this.settings.menu_opacity, &mut this.settings.menu_opacity)
                        }
                        SurfaceKind::Widget => (
                            this.settings.widget_opacity,
                            &mut this.settings.widget_opacity,
                        ),
                        SurfaceKind::Settings => (
                            this.settings.settings_opacity,
                            &mut this.settings.settings_opacity,
                        ),
                    };
                    let changed = (old - next).abs() > 0.001;
                    *target = next;
                    let _ = ThemeManager::set_surface(kind, background, next);
                    if kind == SurfaceKind::Settings {
                        this.sync_settings_glass(win);
                    }
                    if changed {
                        // Explicit-save model: the drag only previews
                        // here (set_surface above); the dock reads the
                        // new value after the user presses Save.
                        this.live_save(cx);
                    } else {
                        cx.notify();
                    }
                },
                cx,
            ),
            SettingRowLayout::Inline,
        )
    }

    pub(crate) fn check_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use opentaskbar_platform::app_identity;

        if app_identity::is_packaged() {
            pins::launch(app_identity::store_update_uri());
            return;
        }

        loc::t(loc::Key::QuickLoading).clone_into(&mut self.update_status);
        self.update_release = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { update::find_newer_packaged_guard() })
                .await;
            let _ = this.update(cx, |view, cx| {
                match result {
                    Ok(Some(release)) => {
                        view.update_status =
                            loc::t(loc::Key::UpdateAvailable.arg(&release.version));
                        view.update_release = Some(release);
                    }
                    Ok(None) => {
                        view.update_status =
                            loc::t(loc::Key::UpdateCurrent.arg(update::DISPLAY_VERSION));
                    }
                    Err(()) => {
                        loc::t(loc::Key::ErrorUpdateCheck).clone_into(&mut view.update_status);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn download_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(release) = self.update_release.clone() else {
            return;
        };
        self.update_status = loc::t(loc::Key::UpdateDownloading.arg(&release.version));
        cx.notify();
        let task_release = release.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    update::apply_in_place(&update::DetailedRelease::from(&task_release))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if result.handoff_started {
                    let title = loc::t(loc::Key::UpdateAvailableTitle);
                    let body = loc::t(loc::Key::UpdateToastBody.arg(&release.version));
                    let action = loc::t(loc::Key::UpdateDownload.arg(&release.version));
                    toast::show_update_toast(title, &body, &action, &release.url);
                    // Release this process's COM/WinRT/D2D resources before exiting so
                    // `LdrShutdownProcess` never drops them under the loader lock.
                    crate::release_chip_preview_renderer();
                    view.spatial_glass = None;
                    opentaskbar_design::d2d::release_thread_resources();
                    opentaskbar_design::spatial_glass::release_thread_resources();
                    opentaskbar_design::spatial_glass::release_shared_resources();
                    opentaskbar_design::fonts::release_inter_fonts();
                    // Release this process's lock so the updater can replace the executable.
                    std::process::exit(0);
                }
                let key = result.error_key.unwrap_or("UpdateFailed");
                view.update_status = if key.is_empty() {
                    loc::t(loc::Key::UpdateFailed).to_owned()
                } else {
                    loc::t(key).to_owned()
                };
                cx.notify();
            });
        })
        .detach();
    }
}
