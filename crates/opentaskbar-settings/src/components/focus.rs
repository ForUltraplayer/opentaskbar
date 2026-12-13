//! Window-scoped input-modality and focus-visible policy for GPUI controls.
//!
//! GPUI 0.2.2 evaluates `.focus(...)` whenever an element's `FocusHandle` is
//! focused, without distinguishing pointer clicks from keyboard navigation.
//! [`FocusModalityObserver`] tracks the active [`InputModality`] per
//! `WindowId` during event capture so standard interactive controls show focus
//! rings only under keyboard navigation ([`FocusPolicy::FocusVisible`]), while
//! text inputs keep their focus ring and caret on pointer clicks
//! ([`FocusPolicy::Always`]).

use std::collections::HashMap;

use gpui::{
    DispatchPhase, Global, InteractiveElement, KeyDownEvent, MouseDownEvent, Styled as _, rgba,
};

use crate::components::UiTheme;

/// Last input modality observed for one GPUI window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputModality {
    /// Mouse / pointer interaction: suppresses focus rings on `FocusVisible` controls
    /// while preserving keyboard tab-stop position and `Always` text-input focus.
    #[default]
    Pointer,
    /// Keyboard navigation or keyboard activation: shows focus rings on focused controls.
    Keyboard,
}

/// Focus indicator visibility policy for a control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusPolicy {
    /// Show the focus ring only when the owning window is in [`InputModality::Keyboard`].
    FocusVisible,
    /// Always show the focus ring when focused (text inputs and editable fields).
    Always,
}

/// Per-window input modality store keyed by `WindowId::as_u64()`.
#[derive(Clone, Debug, Default)]
pub struct FocusModalityRegistry {
    windows: HashMap<u64, InputModality>,
}

impl Global for FocusModalityRegistry {}

impl FocusModalityRegistry {
    pub fn modality(&self, window_id: u64) -> InputModality {
        self.windows.get(&window_id).copied().unwrap_or_default()
    }

    /// Updates the modality for `window_id` and returns `true` only when the
    /// state changed, avoiding redundant window repaints.
    pub fn set_modality(&mut self, window_id: u64, next: InputModality) -> bool {
        let prev = self.modality(window_id);
        if prev == next && self.windows.contains_key(&window_id) {
            return false;
        }
        self.windows.insert(window_id, next);
        prev != next
    }

    pub fn remove_window(&mut self, window_id: u64) {
        self.windows.remove(&window_id);
    }

    pub fn window_count(&self) -> usize {
        self.windows.len()
    }
}

/// Pure policy check deciding whether a control should attach its focus ring.
#[must_use]
pub const fn should_show_focus_ring(policy: FocusPolicy, modality: InputModality) -> bool {
    match policy {
        FocusPolicy::FocusVisible => matches!(modality, InputModality::Keyboard),
        FocusPolicy::Always => true,
    }
}

/// Returns `true` when `key` represents keyboard navigation or control activation
/// (and is not a shortcut chord like `Ctrl+C` or `Alt+Tab`).
#[must_use]
pub fn is_keyboard_focus_trigger(key: &str, control: bool, alt: bool, platform: bool) -> bool {
    if control || alt || platform {
        return false;
    }
    matches!(
        key,
        "tab"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "enter"
            | "space"
    )
}

/// Returns the stable GPUI window identifier without colliding with `raw_window_handle`.
pub fn window_id_u64(window: &gpui::Window) -> u64 {
    gpui::Window::window_handle(window).window_id().as_u64()
}

/// Reads the current [`InputModality`] for `window`.
pub fn current_focus_modality(window: &gpui::Window, cx: &gpui::App) -> InputModality {
    cx.try_global::<FocusModalityRegistry>()
        .map(|reg| reg.modality(window_id_u64(window)))
        .unwrap_or_default()
}

/// Updates the [`InputModality`] for `window_id`; returns `true` if the visible
/// modality changed.
pub fn set_window_focus_modality(window_id: u64, next: InputModality, cx: &mut gpui::App) -> bool {
    cx.default_global::<FocusModalityRegistry>()
        .set_modality(window_id, next)
}

/// Drops per-window modality state when a window closes.
pub fn remove_window_focus_modality(window_id: u64, cx: &mut gpui::App) {
    if let Some(reg) = cx.try_global::<FocusModalityRegistry>()
        && reg.windows.contains_key(&window_id)
    {
        cx.global_mut::<FocusModalityRegistry>()
            .remove_window(window_id);
    }
}

/// Attaches the shared semantic focus ring to `el` when `policy` and
/// `theme.focus_visible` require it, without altering layout dimensions.
pub fn apply_focus_ring<E: InteractiveElement>(el: E, theme: &UiTheme, policy: FocusPolicy) -> E {
    let modality = if theme.focus_visible {
        InputModality::Keyboard
    } else {
        InputModality::Pointer
    };
    if should_show_focus_ring(policy, modality) {
        let ring = theme.focus_indicator;
        el.focus(move |style| style.border_color(rgba(ring)))
    } else {
        el
    }
}

/// Zero-layout element mounted at a window root to track per-window pointer vs
/// keyboard modality across occluded popovers and nested controls.
pub struct FocusModalityObserver;

impl gpui::Element for FocusModalityObserver {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style {
            position: gpui::Position::Absolute,
            ..Default::default()
        };
        style.size.width = gpui::px(0.0).into();
        style.size.height = gpui::px(0.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut gpui::Window,
        _cx: &mut gpui::App,
    ) {
        let window_id = window_id_u64(window);
        let view_id = window.current_view();

        window.on_mouse_event(move |_: &MouseDownEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture
                && set_window_focus_modality(window_id, InputModality::Pointer, cx)
            {
                cx.notify(view_id);
            }
        });

        window.on_key_event(move |event: &KeyDownEvent, phase, _window, cx| {
            if phase == DispatchPhase::Capture
                && is_keyboard_focus_trigger(
                    event.keystroke.key.as_str(),
                    event.keystroke.modifiers.control,
                    event.keystroke.modifiers.alt,
                    event.keystroke.modifiers.platform,
                )
                && set_window_focus_modality(window_id, InputModality::Keyboard, cx)
            {
                cx.notify(view_id);
            }
        });
    }
}

impl gpui::IntoElement for FocusModalityObserver {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}
