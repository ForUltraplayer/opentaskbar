//! Pointer handling for the System & Controls island cards and the compact
//! Quick Settings capsule: value sliders, split toggles, network pickers and
//! the audio output selector.

use crate::dock::dynamic_island::*;
use crate::widgets::island_system::{self, SystemSlider};

/// What a press on the compact Quick Settings capsule hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum QuickPillHit {
    /// A detail action id shared with the expanded card.
    Action(&'static str),
    /// The opacity track, in island-local DIPs.
    Opacity(DipRect),
}

/// Maps a slider position to its value: island opacity spans `20..=100`, the
/// other sliders `0..=100`.
pub(crate) fn slider_percent(kind: SystemSlider, ratio: f32) -> u8 {
    let ratio = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let percent = match kind {
        SystemSlider::Opacity => {
            f32::from(island_system::opacity_percent(
                island_system::MIN_ISLAND_OPACITY,
            )) + ratio * (100.0 - island_system::MIN_ISLAND_OPACITY as f32 * 100.0)
        }
        SystemSlider::Volume | SystemSlider::Brightness => ratio * 100.0,
    };
    percent.round().clamp(0.0, 100.0) as u8
}

/// Converts a displayed percentage to the track's normalized position.
pub(crate) fn slider_ratio(kind: SystemSlider, percent: u8) -> f32 {
    match kind {
        SystemSlider::Opacity => {
            let minimum = f32::from(island_system::opacity_percent(
                island_system::MIN_ISLAND_OPACITY,
            ));
            ((f32::from(percent) - minimum) / (100.0 - minimum)).clamp(0.0, 1.0)
        }
        SystemSlider::Volume | SystemSlider::Brightness => f32::from(percent) / 100.0,
    }
}

/// The value currently presented by the card, including muted audio.
pub(crate) fn slider_value(kind: SystemSlider, card: &island_system::SystemCard) -> Option<u8> {
    match (kind, card) {
        (SystemSlider::Volume, island_system::SystemCard::Audio(audio)) => Some(if audio.muted {
            0
        } else {
            audio.volume.min(100) as u8
        }),
        (SystemSlider::Brightness, island_system::SystemCard::Quick(quick)) => quick.brightness,
        (SystemSlider::Opacity, island_system::SystemCard::Quick(quick)) => Some(quick.opacity),
        _ => None,
    }
}

pub(crate) fn slider_key_percent(current: u8, key: u16, rtl: bool) -> Option<u8> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_UP,
    };
    Some(match key {
        VK_HOME => 0,
        VK_END => 100,
        VK_UP => current.saturating_add(5).min(100),
        VK_DOWN => current.saturating_sub(5),
        VK_RIGHT | VK_LEFT if (key == VK_RIGHT) != rtl => current.saturating_add(5).min(100),
        VK_RIGHT | VK_LEFT => current.saturating_sub(5),
        _ => return None,
    })
}

/// Quick Settings capsule region under `(x, y)`, in capsule-local DIPs.
pub(crate) fn quick_pill_hit(width: f32, height: f32, x: f32, y: f32) -> Option<QuickPillHit> {
    let regions = quick_pill_layout(width, height);
    let actions = [
        (regions.wifi, "wifi"),
        (regions.wifi_more, "wifi_more"),
        (regions.bluetooth, "bluetooth"),
        (regions.bluetooth_more, "bluetooth_more"),
        (regions.night_light, "nightlight"),
        (regions.do_not_disturb, "dnd"),
    ];
    if let Some((_, id)) = actions.iter().find(|(rect, _)| rect_contains(*rect, x, y)) {
        return Some(QuickPillHit::Action(id));
    }
    let track = regions.opacity_track;
    let grab = (track.0 - 6.0, 0.0, track.2 + 6.0, height);
    rect_contains(grab, x, y).then_some(QuickPillHit::Opacity(track))
}

impl DynamicIslandWindow {
    /// Keyboard traversal places sliders after the card's buttons.
    pub(crate) fn focused_system_slider(&self) -> Option<SystemSlider> {
        if !self.island.expanded || self.current_presentation() != Presentation::Full {
            return None;
        }
        let layout = self.detail_layout.as_ref()?;
        let index = self.hovered_action?.checked_sub(layout.buttons.len())?;
        Some(layout.system.as_ref()?.sliders.get(index)?.kind)
    }

    pub(crate) fn adjust_focused_system_slider(&mut self, key: u16) -> bool {
        let Some(kind) = self.focused_system_slider() else {
            return false;
        };
        let Some((_, _, card)) = self.active_system_card() else {
            return false;
        };
        let Some(current) = slider_value(kind, card) else {
            return false;
        };
        let rtl = opentaskbar_ui::direction::direction().is_rtl();
        let Some(next) = slider_key_percent(current, key, rtl) else {
            return false;
        };
        let ratio = slider_ratio(kind, next);
        if slider_percent(kind, ratio) != current {
            self.apply_system_slider(kind, ratio);
            if kind == SystemSlider::Opacity {
                self.save_and_broadcast();
            }
        }
        true
    }

    /// Hover/action index of the expanded System card slider under the pointer.
    pub(crate) fn hit_system_slider_action(&self, mx: f32, my: f32) -> Option<usize> {
        if !self.island.expanded || self.current_presentation() != Presentation::Full {
            return None;
        }
        let layout = self.detail_layout.as_ref()?;
        let system = layout.system.as_ref()?;
        system_slider_action_index(layout.buttons.len(), &system.sliders, mx, my)
    }

    /// Slider track of the expanded System & Controls card under the pointer.
    pub(crate) fn hit_system_slider(&self, mx: f32, my: f32) -> Option<(SystemSlider, DipRect)> {
        let action = self.hit_system_slider_action(mx, my)?;
        let layout = self.detail_layout.as_ref()?;
        let slider = layout
            .system
            .as_ref()?
            .sliders
            .get(action.checked_sub(layout.buttons.len())?)?;
        Some((slider.kind, slider.track))
    }

    /// Compact Quick Settings capsule control under the pointer, with tracks in
    /// island-local DIPs.
    pub(crate) fn hit_quick_pill(&self, mx: f32, my: f32) -> Option<QuickPillHit> {
        let (idx, (l, t, r, b)) = self.hit_chip(mx, my)?;
        let id = self.page_ids.get(idx)?;
        if registry::canonical_widget_id(id) != "quicksettings" {
            return None;
        }
        Some(match quick_pill_hit(r - l, b - t, mx - l, my - t)? {
            QuickPillHit::Opacity(track) => {
                QuickPillHit::Opacity((track.0 + l, track.1 + t, track.2 + l, track.3 + t))
            }
            action @ QuickPillHit::Action(_) => action,
        })
    }

    /// Starts a slider drag and applies the pressed position.
    pub(crate) fn begin_slider_drag(&mut self, kind: SystemSlider, track: DipRect, mx: f32) {
        self.slider_drag = Some((kind, track));
        self.drag_start_x = 0.0;
        self.apply_system_slider(kind, island_slider_ratio(track, mx));
    }

    /// Applies a slider position live; island opacity is persisted on release.
    pub(crate) fn apply_system_slider(&mut self, kind: SystemSlider, ratio: f32) {
        let percent = slider_percent(kind, ratio);
        match kind {
            SystemSlider::Volume => {
                if self.preview_mode {
                    self.runtime.get().audio_vol = u32::from(percent);
                } else {
                    self.runtime.get().set_island_volume(u32::from(percent));
                }
            }
            SystemSlider::Brightness => {
                if !self.preview_mode {
                    self.runtime
                        .get()
                        .set_island_brightness(percent, &self.settings);
                }
            }
            SystemSlider::Opacity => {
                let opacity = island_system::opacity_from_percent(percent);
                if (self.settings.dynamic_island_opacity - opacity).abs() < f64::EPSILON {
                    return;
                }
                self.settings.dynamic_island_opacity = opacity;
                self.chrome_key.clear();
                self.apply_glass_config();
            }
        }
        self.detail_key.clear();
        self.page_keys.iter_mut().for_each(String::clear);
        self.render_all();
    }

    /// Ends a slider drag; returns `true` when one was active.
    pub(crate) fn finish_slider_drag(&mut self, mx: Option<f32>) -> bool {
        let Some((kind, track)) = self.slider_drag.take() else {
            return false;
        };
        if let Some(mx) = mx {
            self.apply_system_slider(kind, island_slider_ratio(track, mx));
        }
        if kind == SystemSlider::Opacity {
            self.save_and_broadcast();
        }
        true
    }

    /// Detail actions the window handles itself; `true` when `action_id` was one.
    pub(crate) fn dispatch_window_action(&mut self, action_id: &str) -> bool {
        match action_id {
            "wifi_more" => self.open_flyout_unchecked("quicknetworkwifi"),
            "bluetooth_more" => self.open_flyout_unchecked("quicknetworkbt"),
            "output_device" => self.show_output_device_menu(),
            _ => return false,
        }
        true
    }

    /// Runs a compact Quick Settings action.
    pub(crate) fn dispatch_quick_pill_action(&mut self, action_id: &str) {
        if self.dispatch_window_action(action_id) {
            return;
        }
        if self.runtime.get().handle_island_detail_action(
            "quicksettings",
            action_id,
            &self.settings,
        ) {
            self.runtime.get().tick(&self.settings);
            self.page_keys.iter_mut().for_each(String::clear);
            self.detail_key.clear();
            self.render_all();
        }
    }

    /// Default output device picker for the expanded Audio card.
    fn show_output_device_menu(&mut self) {
        if self.preview_mode {
            return;
        }
        let devices = widgets::audio_output_devices();
        if devices.is_empty() {
            return;
        }
        let entries: Vec<crate::ui::menu::MenuEntry> = devices
            .iter()
            .enumerate()
            .map(|(i, (_, name))| {
                crate::ui::menu::MenuEntry::item(
                    u32::try_from(i + 1).unwrap_or(u32::MAX),
                    crate::ui::menu::MenuIcon::None,
                    name.clone(),
                )
            })
            .collect();
        self.flyout_open = true;
        self.pause_modal_timers();
        let chosen = {
            let _modal_guard = ModalFlyoutGuard::enter();
            crate::ui::menu::show_popup_menu_with_anchor(
                self.hwnd,
                self.is_dark,
                &entries,
                crate::ui::menu::BorderStyle::from_menu_settings(self.is_dark, &self.settings),
                self.island_menu_anchor(),
            )
        };
        self.flyout_open = false;
        self.resume_modal_timers();
        if let Some((device_id, _)) = chosen
            .and_then(|id| usize::try_from(id).ok()?.checked_sub(1))
            .and_then(|index| devices.get(index))
        {
            crate::platform::core_audio::set_default_device(device_id);
            self.runtime.get().invalidate_audio_detail();
        }
        self.detail_key.clear();
        self.render_all();
        self.update_fast_tick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_keyboard_steps_respect_direction_and_limits() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_UP,
        };

        assert_eq!(slider_key_percent(50, VK_RIGHT, false), Some(55));
        assert_eq!(slider_key_percent(50, VK_RIGHT, true), Some(45));
        assert_eq!(slider_key_percent(50, VK_LEFT, true), Some(55));
        assert_eq!(slider_key_percent(98, VK_UP, false), Some(100));
        assert_eq!(slider_key_percent(2, VK_DOWN, false), Some(0));
        assert_eq!(slider_key_percent(50, VK_HOME, false), Some(0));
        assert_eq!(slider_key_percent(50, VK_END, false), Some(100));
        assert_eq!(
            slider_percent(
                SystemSlider::Opacity,
                slider_ratio(SystemSlider::Opacity, 0)
            ),
            20
        );
        assert_eq!(
            slider_percent(
                SystemSlider::Opacity,
                slider_ratio(SystemSlider::Opacity, 60)
            ),
            60
        );
        assert_eq!(slider_key_percent(50, 0, false), None);
    }

    #[test]
    fn slider_percent_maps_opacity_onto_its_floor() {
        assert_eq!(slider_percent(SystemSlider::Opacity, 0.0), 20);
        assert_eq!(slider_percent(SystemSlider::Opacity, 1.0), 100);
        assert_eq!(slider_percent(SystemSlider::Opacity, 0.5), 60);
        assert_eq!(slider_percent(SystemSlider::Volume, 0.64), 64);
        assert_eq!(slider_percent(SystemSlider::Brightness, f32::NAN), 0);
        assert_eq!(slider_percent(SystemSlider::Volume, 2.0), 100);
    }

    #[test]
    fn quick_pill_hits_split_halves_and_the_opacity_track() {
        let regions = quick_pill_layout(QUICK_PILL_WIDTH_DIPS, 38.0);
        let center = |r: DipRect| ((r.0 + r.2) * 0.5, (r.1 + r.3) * 0.5);
        let (x, y) = center(regions.wifi);
        assert_eq!(
            quick_pill_hit(QUICK_PILL_WIDTH_DIPS, 38.0, x, y),
            Some(QuickPillHit::Action("wifi"))
        );
        let (x, y) = center(regions.bluetooth_more);
        assert_eq!(
            quick_pill_hit(QUICK_PILL_WIDTH_DIPS, 38.0, x, y),
            Some(QuickPillHit::Action("bluetooth_more"))
        );
        let (x, y) = center(regions.opacity_track);
        assert_eq!(
            quick_pill_hit(QUICK_PILL_WIDTH_DIPS, 38.0, x, y),
            Some(QuickPillHit::Opacity(regions.opacity_track))
        );
        assert_eq!(
            quick_pill_hit(QUICK_PILL_WIDTH_DIPS, 38.0, regions.separator_x, y),
            None
        );
    }

    #[test]
    fn quick_pill_regions_stay_ordered_inside_the_capsule() {
        let r = quick_pill_layout(QUICK_PILL_WIDTH_DIPS, 38.0);
        assert!(r.wifi.2 <= r.wifi_more.0 + 0.01);
        assert!(r.wifi_more.2 < r.bluetooth.0);
        assert!(r.do_not_disturb.2 < r.separator_x);
        assert!(r.separator_x < r.opacity_track.0);
        assert!(r.opacity_track.2 < r.opacity_value.0);
        assert!(r.opacity_value.2 <= QUICK_PILL_WIDTH_DIPS);
        assert!(r.opacity_track.2 - r.opacity_track.0 >= 96.0);
    }
}
