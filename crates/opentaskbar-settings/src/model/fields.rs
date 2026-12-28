// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::assigning_clones)]
use crate::components::hold_stepper;
use crate::components::{FocusPolicy, apply_focus_ring};
use crate::*;
use opentaskbar_ui::text_input::{TextInput, selected_text_line};

/// Handler for a [`BoolSwitchBinding::Custom`] toggle; receives the window like the
/// old `cx.listener` closures did.
pub(crate) type BoolToggleHandler =
    std::rc::Rc<dyn Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>)>;

/// How a [`SettingsView::bool_switch`] reads and writes its value. `Field` and the
/// `Extra` variants flip and `auto_save` exactly as the retired per-store wrappers did;
/// `Custom` is for computed getter/setter pairs, guards and side-effecting toggles
/// (the old direct `ios_switch` call sites), whose handler keeps its exact save path.
pub(crate) enum BoolSwitchBinding {
    /// Typed `bool` field on `DockSettings`; `checked` is the current value snapshot.
    Field {
        checked: bool,
        field: fn(&mut DockSettings) -> &mut bool,
    },
    /// Boolean key in the widget `extra` settings map, read with an explicit default
    /// so a setting whose documented default is ON reads as ON before it is ever flipped.
    Extra { key: String, default: bool },
    /// `extra` key whose displayed value is supplied by the caller (used when a legacy
    /// global key acts as the fallback).
    ExtraChecked { key: String, checked: bool },
    /// Fully custom toggle: `checked` snapshot plus the handler, which receives the
    /// window like the old `cx.listener` closures did.
    Custom {
        checked: bool,
        on_toggle: BoolToggleHandler,
    },
}

impl SettingsView {
    /// Search-highlight treatment for blocks that aren't setting rows (section
    /// descriptions, filter pills, surface rows, widget placement rows when empty):
    /// the same stable id, scroll anchor and accent tint [`Self::setting_row`] applies,
    /// without the row layout or accent bar.
    pub(crate) fn highlight_target(
        &self,
        id: &'static str,
        t: &UiTheme,
        el: gpui::Div,
    ) -> gpui::Stateful<gpui::Div> {
        let highlighted = self.highlight_row.as_deref() == Some(id);
        let anchor = if highlighted {
            self.scroll_anchor.clone()
        } else {
            None
        };
        let el = if highlighted {
            el.bg(rgba(t.accent_soft)).rounded(px(8.0))
        } else {
            el
        };
        el.id(SharedString::from(id)).anchor_scroll(anchor)
    }

    pub(crate) fn make_dropdown(
        &self,
        id: impl Into<String>,
        t: &UiTheme,
        options: Vec<DropdownOption>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.make_dropdown_with_state(id, t, true, options, cx)
    }

    /// [`Self::make_dropdown`] with an explicit enabled state for dependent rows.
    pub(crate) fn make_dropdown_with_state(
        &self,
        id: impl Into<String>,
        t: &UiTheme,
        enabled: bool,
        options: Vec<DropdownOption>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let id = id.into();
        let is_open = self.open_dropdown.as_deref() == Some(id.as_str());
        let entity = cx.entity().downgrade();
        let toggle_id = id.clone();
        dropdown_with_state(id, t, is_open, enabled, options, move |_win, app| {
            let _ = entity.update(app, |this, cx| {
                if this.open_dropdown.as_deref() == Some(toggle_id.as_str()) {
                    this.open_dropdown = None;
                } else {
                    this.open_dropdown = Some(toggle_id.clone());
                }
                cx.notify();
            });
        })
    }

    pub(crate) fn make_dropdown_labeled(
        &self,
        id: impl Into<String>,
        label: impl Into<SharedString>,
        t: &UiTheme,
        options: Vec<DropdownOption>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.make_dropdown_labeled_with_state(id, label, t, true, options, cx)
    }

    /// [`Self::make_dropdown_labeled`] with an explicit enabled state for dependent rows.
    pub(crate) fn make_dropdown_labeled_with_state(
        &self,
        id: impl Into<String>,
        label: impl Into<SharedString>,
        t: &UiTheme,
        enabled: bool,
        options: Vec<DropdownOption>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let id = id.into();
        let is_open = self.open_dropdown.as_deref() == Some(id.as_str());
        let entity = cx.entity().downgrade();
        let toggle_id = id.clone();
        crate::components::dropdown_labeled_with_state(
            id,
            t,
            is_open,
            enabled,
            Some(label.into()),
            options,
            move |_win, app| {
                let _ = entity.update(app, |this, cx| {
                    if this.open_dropdown.as_deref() == Some(toggle_id.as_str()) {
                        this.open_dropdown = None;
                    } else {
                        this.open_dropdown = Some(toggle_id.clone());
                    }
                    cx.notify();
                });
            },
        )
    }

    /// Builds a dropdown for a copyable enum without repeating entity/closure boilerplate,
    /// passing `&mut Window` when the selection also syncs window-level state (glass/theme).
    pub(crate) fn enum_dropdown_win<S, T, F>(
        &self,
        id: impl Into<String>,
        t: &UiTheme,
        options: Vec<(S, T)>,
        current: T,
        on_select: F,
        cx: &mut Context<Self>,
    ) -> gpui::Div
    where
        S: Into<SharedString>,
        T: Copy + Eq + 'static,
        F: Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    {
        self.enum_dropdown_win_with_state(id, t, true, options, current, on_select, cx)
    }

    /// [`Self::enum_dropdown_win`] with an explicit enabled state for dependent rows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn enum_dropdown_win_with_state<S, T, F>(
        &self,
        id: impl Into<String>,
        t: &UiTheme,
        enabled: bool,
        options: Vec<(S, T)>,
        current: T,
        on_select: F,
        cx: &mut Context<Self>,
    ) -> gpui::Div
    where
        S: Into<SharedString>,
        T: Copy + Eq + 'static,
        F: Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    {
        let entity = cx.entity().downgrade();
        let callback = std::rc::Rc::new(on_select);
        let opts = options
            .into_iter()
            .map(|(label, value)| {
                let entity = entity.clone();
                let callback = callback.clone();
                DropdownOption {
                    label: label.into(),
                    flag_path: None,
                    glyph: None,
                    selected: current == value,
                    on_select: std::rc::Rc::new(move |win, app| {
                        let callback = callback.clone();
                        let _ = entity.update(app, move |this, cx| {
                            this.open_dropdown = None;
                            callback(this, value, win, cx);
                        });
                    }),
                }
            })
            .collect();
        self.make_dropdown_with_state(id, t, enabled, opts, cx)
    }

    /// Builds a dropdown for a copyable enum without repeating the entity/closure boilerplate.
    pub(crate) fn enum_dropdown<S, T, F>(
        &self,
        id: impl Into<String>,
        t: &UiTheme,
        options: Vec<(S, T)>,
        current: T,
        on_select: F,
        cx: &mut Context<Self>,
    ) -> gpui::Div
    where
        S: Into<SharedString>,
        T: Copy + Eq + 'static,
        F: Fn(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.enum_dropdown_with_state(id, t, true, options, current, on_select, cx)
    }

    /// [`Self::enum_dropdown`] with an explicit enabled state for dependent rows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn enum_dropdown_with_state<S, T, F>(
        &self,
        id: impl Into<String>,
        t: &UiTheme,
        enabled: bool,
        options: Vec<(S, T)>,
        current: T,
        on_select: F,
        cx: &mut Context<Self>,
    ) -> gpui::Div
    where
        S: Into<SharedString>,
        T: Copy + Eq + 'static,
        F: Fn(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.enum_dropdown_win_with_state(
            id,
            t,
            enabled,
            options,
            current,
            move |this, value, _win, cx| on_select(this, value, cx),
            cx,
        )
    }

    /// The one toggle-switch entry point for Settings pages; the backing store and
    /// save path are named by the [`BoolSwitchBinding`] instead of by which wrapper
    /// function happens to be called. Pages never build a switch directly.
    ///
    /// The theme argument is kept for call-site stability: switch colours come from
    /// the global PlainUI theme, which is synced from the same [`UiTheme`].
    pub(crate) fn bool_switch(
        &self,
        id: impl Into<gpui::ElementId>,
        _t: &UiTheme,
        binding: BoolSwitchBinding,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.bool_switch_with_state(id, _t, true, binding, cx)
    }

    /// [`Self::bool_switch`] with an explicit enabled state: a disabled switch is a
    /// real disabled control with no focus handle or tab stop.
    pub(crate) fn bool_switch_with_state(
        &self,
        id: impl Into<gpui::ElementId>,
        _t: &UiTheme,
        enabled: bool,
        binding: BoolSwitchBinding,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = id.into();
        match binding {
            BoolSwitchBinding::Field { checked, field } => {
                let entity = cx.entity().downgrade();
                self.build_switch(id, checked, enabled, cx, move |next, _win, app| {
                    let _ = entity.update(app, |this, cx| {
                        *field(&mut this.settings) = next;
                        this.auto_save(cx);
                    });
                })
            }
            BoolSwitchBinding::Extra { key, default } => {
                let checked = widgets::setting_bool(&self.settings, &key, default);
                self.extra_switch(id, key, checked, enabled, cx)
            }
            BoolSwitchBinding::ExtraChecked { key, checked } => {
                self.extra_switch(id, key, checked, enabled, cx)
            }
            BoolSwitchBinding::Custom { checked, on_toggle } => {
                let entity = cx.entity().downgrade();
                self.build_switch(id, checked, enabled, cx, move |_next, win, app| {
                    let _ = entity.update(app, |this, cx| on_toggle(this, win, cx));
                })
            }
        }
    }

    /// [`BoolSwitchBinding::Extra`] / [`BoolSwitchBinding::ExtraChecked`] write path:
    /// store the toggled value (`!checked`) in the `extra` key and save.
    fn extra_switch(
        &self,
        id: gpui::ElementId,
        key: String,
        checked: bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity().downgrade();
        self.build_switch(id, checked, enabled, cx, move |next, _win, app| {
            let _ = entity.update(app, |this, cx| {
                widgets::set_setting(&mut this.settings, &key, serde_json::Value::Bool(next));
                this.auto_save(cx);
            });
        })
    }

    /// Shared PlainUI switch builder. The cached per-id focus handle makes every
    /// enabled switch a stable Tab stop; GPUI turns Space/Enter on the focused
    /// switch into the same click that toggles it with the pointer. Disabled
    /// switches are built by PlainUI without a focus handle or tab stop.
    fn build_switch(
        &self,
        id: gpui::ElementId,
        checked: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let focus = enabled.then(|| self.switch_focus_handle(&id, cx));
        crate::a11y::labelled(id.clone(), move |name, _, _| {
            let mut switch = plainui::components::Switch::new(id, checked).disabled(!enabled);
            if enabled
                && !checked
                && let Some(mut theme) = plainui::theme::global_theme()
            {
                // PlainUI uses input_border as the entire off track, including on glass.
                theme.colors.input_border = theme.colors.muted_foreground;
                switch = switch.theme(theme);
            }
            if let Some(focus) = focus {
                switch = switch.focus_handle(focus);
            }
            switch = switch.on_change(on_change);
            match name {
                Some(name) => switch.accessible_label(name),
                None => switch,
            }
            .into_any_element()
        })
        .into_any_element()
    }

    /// Returns the focus handle cached for the switch `id`, creating it on first use.
    pub(crate) fn switch_focus_handle(
        &self,
        id: &gpui::ElementId,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        self.switch_focus
            .borrow_mut()
            .entry(id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// Continuous-value control (ratios, percentages, fine-grained sizes): pages
    /// use this gate, never a raw slider directly, and handlers mark edits
    /// dirty through `auto_save`/`live_save` instead of writing to disk.
    ///
    /// Stepped PlainUI slider that forwards each step index directly to a
    /// `&mut Self` handler. The index range `[0, steps)` maps onto
    /// `min = 0`, `max = steps - 1` with `step = 1`, so PlainUI's step
    /// snapping matches the old ratio-to-index rounding, its pointer capture
    /// keeps a drag tracking outside the track, and its keyboard contract
    /// (left/down decrease, right/up increase, Home/End jump, PageUp/PageDown
    /// step by page) covers the previous arrows/Home/End handling. The
    /// cached focus handle keeps every slider a stable Tab stop like the
    /// switches; the slider is controlled, so no idle redraws occur.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn setting_slider<F>(
        &self,
        id: &'static str,
        t: &UiTheme,
        ratio: f32,
        steps: usize,
        label: impl Into<SharedString>,
        on_step: F,
        cx: &mut Context<Self>,
    ) -> gpui::Div
    where
        F: Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
    {
        self.setting_slider_with_state(id, t, true, ratio, steps, label, on_step, cx)
    }

    /// [`Self::setting_slider`] with an explicit enabled state: a disabled slider
    /// is a real disabled control with no focus handle or tab stop.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn setting_slider_with_state<F>(
        &self,
        id: &'static str,
        t: &UiTheme,
        enabled: bool,
        ratio: f32,
        steps: usize,
        label: impl Into<SharedString>,
        on_step: F,
        cx: &mut Context<Self>,
    ) -> gpui::Div
    where
        F: Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static,
    {
        let entity = cx.entity().downgrade();
        let on_step = std::rc::Rc::new(on_step);
        let max_idx = steps.max(2) - 1;
        let max = max_idx as f32;
        let clamped = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Distinct map key so a slider never collides with a switch of the
        // same row id in the shared focus-handle cache.
        let focus = enabled.then(|| {
            self.switch_focus_handle(
                &gpui::ElementId::from(SharedString::from(format!("{id}-slider"))),
                cx,
            )
        });
        let label: SharedString = label.into();
        let value_text = label.clone();
        let slider_theme = crate::plainui_theme::slider_theme(t);
        // The readout beside the track is the value a screen reader announces;
        // the row title is the name.
        let slider = crate::a11y::labelled(gpui::ElementId::from(id), move |name, _, _| {
            let mut slider = plainui::components::Slider::new(id, 0.0, max, clamped * max)
                .step(1.0)
                .theme(slider_theme)
                .disabled(!enabled)
                .value_format(move |_| value_text.to_string())
                .on_change(move |value, win, app| {
                    let index = value.round().clamp(0.0, max) as usize;
                    let on_step = on_step.clone();
                    let _ = entity.update(app, move |this, cx| on_step(this, index, win, cx));
                });
            if let Some(focus) = focus {
                slider = slider.focus_handle(focus);
            }
            match name {
                Some(name) => slider.accessible_label(name),
                None => slider,
            }
            .into_any_element()
        });
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .flex_shrink_0()
            // 132 DIP track, as the retired hand-rolled track drew.
            .child(div().w(px(132.0)).h(px(20.0)).child(slider))
            .child(
                div()
                    .w(px(144.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .overflow_hidden()
                    .text_size(px(opentaskbar_design::fonts::scaled_size(
                        opentaskbar_design::tokens::TypeRole::Control
                            .spec()
                            .size_dip,
                    )))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgba(t.text_primary))
                    .child(label),
            )
    }

    /// Bounded integer stepper for whole-number steps (indices, exact pixel
    /// counts); each click marks the settings dirty. Bounds are inclusive and
    /// the read/write pair keeps each row tied to its own field. Continuous
    /// values use [`Self::setting_slider`] instead.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn number_stepper(
        &self,
        id: &'static str,
        t: &UiTheme,
        value: i32,
        min: i32,
        max: i32,
        read: impl Fn(&DockSettings) -> i32 + 'static,
        write: impl Fn(&mut DockSettings, i32) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.number_stepper_with_state(id, t, true, value, min, max, read, write, cx)
    }

    /// [`Self::number_stepper`] with an explicit enabled state for dependent rows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn number_stepper_with_state(
        &self,
        id: &'static str,
        t: &UiTheme,
        enabled: bool,
        value: i32,
        min: i32,
        max: i32,
        read: impl Fn(&DockSettings) -> i32 + 'static,
        write: impl Fn(&mut DockSettings, i32) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.number_stepper_with_suffix_with_state(
            id, t, enabled, value, "", min, max, 1, read, write, cx,
        )
    }

    /// [`Self::number_stepper`] whose readout carries a unit suffix (`px` / `%`) and step increment.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn number_stepper_with_suffix(
        &self,
        id: &'static str,
        t: &UiTheme,
        value: i32,
        suffix: &str,
        min: i32,
        max: i32,
        step: i32,
        read: impl Fn(&DockSettings) -> i32 + 'static,
        write: impl Fn(&mut DockSettings, i32) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.number_stepper_with_suffix_with_state(
            id, t, true, value, suffix, min, max, step, read, write, cx,
        )
    }

    /// [`Self::number_stepper_with_suffix`] with an explicit enabled state: while
    /// disabled the readout is not editable and both step buttons are real
    /// disabled controls.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn number_stepper_with_suffix_with_state(
        &self,
        id: &'static str,
        t: &UiTheme,
        enabled: bool,
        value: i32,
        suffix: &str,
        min: i32,
        max: i32,
        step: i32,
        read: impl Fn(&DockSettings) -> i32 + 'static,
        write: impl Fn(&mut DockSettings, i32) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let step = step.max(1);
        let read: std::rc::Rc<StepperRead> = std::rc::Rc::new(read);
        let write: std::rc::Rc<StepperWrite> = std::rc::Rc::new(write);
        let edit_write = write.clone();
        let step_read = read.clone();
        let readout = if enabled
            && let Some(edit) = self.stepper_edit.as_ref().filter(|edit| edit.id == id)
        {
            let focus = self.stepper_edit_focus.clone();
            let key_entity = cx.entity().downgrade();
            let input = apply_focus_ring(
                div()
                    .id(SharedString::from(format!("{id}-value-input")))
                    .track_focus(&focus)
                    .tab_index(0)
                    .border_1()
                    .border_color(rgba(t.border)),
                t,
                FocusPolicy::Always,
            )
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(move |event: &KeyDownEvent, window, app| {
                let key = event.keystroke.key.as_str();
                let _ = key_entity.update(app, |this, cx| match key {
                    "enter" => {
                        if this.commit_stepper_edit(cx) {
                            this.focus.focus(window, cx);
                        }
                        cx.stop_propagation();
                    }
                    "escape" => {
                        this.cancel_stepper_edit(cx);
                        this.focus.focus(window, cx);
                        cx.stop_propagation();
                    }
                    _ if this.handle_text_field_key_down(
                        ActiveTextField::Stepper(id),
                        event,
                        cx,
                    ) =>
                    {
                        cx.stop_propagation();
                    }
                    _ => {}
                });
            })
            .child(selected_text_line(
                SharedString::from(format!("{id}-value-caret")),
                &edit.value,
                edit.selection.clone(),
                true,
                fonts::scaled_role_size(opentaskbar_design::tokens::TypeRole::ControlNumeric),
                t.text_primary,
                t.accent_soft,
            ))
            .child(edit.suffix.clone());
            TextInput::new(input, focus, cx.entity()).into_any_element()
        } else {
            let display_value = SharedString::from(format!("{value}{suffix}"));
            let mut readout = div()
                .id(SharedString::from(format!("{id}-value")))
                .flex()
                .items_center()
                .justify_center();
            if enabled {
                let edit_suffix = suffix.to_owned();
                let writer = edit_write.clone();
                readout =
                    readout
                        .cursor_text()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.begin_stepper_edit(
                                StepperEdit {
                                    id,
                                    value: value.to_string(),
                                    selection: 0..0,
                                    min,
                                    max,
                                    suffix: edit_suffix.clone(),
                                    read: read.clone(),
                                    write: writer.clone(),
                                },
                                window,
                                cx,
                            );
                        }));
            }
            readout.child(display_value).into_any_element()
        };
        let value_text = SharedString::from(format!("{value}{suffix}"));
        self.stepper_with_readout_with_state(
            id, t, enabled, readout, value_text, min, max, step, step_read, write, cx,
        )
    }

    /// Hold-to-repeat stepper with a caller-formatted readout. This is the one
    /// gate pages use for steppers whose display is not a plain integer (for
    /// example "Off" at zero or a one-decimal thickness); the press/hold/repeat
    /// plumbing stays here so pages never call `hold_stepper` directly.
    ///
    /// The readout is exposed as a slider named after the setting row whose value
    /// text is `value_text` (what the readout shows) and whose range is the raw
    /// stepper range; Increment/Decrement apply one normal step like a -/+ press
    /// and SetValue clamps, writes and marks the settings dirty.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn stepper_with_readout(
        &self,
        id: &'static str,
        t: &UiTheme,
        readout: impl IntoElement + 'static,
        value_text: SharedString,
        min: i32,
        max: i32,
        step: i32,
        read: std::rc::Rc<StepperRead>,
        write: std::rc::Rc<StepperWrite>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.stepper_with_readout_with_state(
            id, t, true, readout, value_text, min, max, step, read, write, cx,
        )
    }

    /// [`Self::stepper_with_readout`] with an explicit enabled state for dependent rows.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn stepper_with_readout_with_state(
        &self,
        id: &'static str,
        t: &UiTheme,
        enabled: bool,
        readout: impl IntoElement + 'static,
        value_text: SharedString,
        min: i32,
        max: i32,
        step: i32,
        read: std::rc::Rc<StepperRead>,
        write: std::rc::Rc<StepperWrite>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let readout = self.stepper_readout_accessible(
            id,
            readout,
            value_text,
            [min, max, step],
            read.clone(),
            write.clone(),
            enabled,
            cx,
        );
        let entity = cx.entity().downgrade();
        let end_repeat = move |_window: &mut Window, app: &mut App| {
            let _ = entity.update(app, SettingsView::end_stepper_repeat);
        };
        let minus_read = read.clone();
        let minus_write = write.clone();
        let plus_read = read;
        let plus_write = write;
        hold_stepper(
            SharedString::from(format!("{id}-minus")),
            SharedString::from(format!("{id}-plus")),
            t,
            enabled,
            readout,
            cx.listener(move |this, kind, _, cx| {
                this.begin_stepper_repeat(
                    min,
                    max,
                    step,
                    *kind,
                    -1,
                    minus_read.clone(),
                    minus_write.clone(),
                    cx,
                );
            }),
            cx.listener(move |this, kind, _, cx| {
                this.begin_stepper_repeat(
                    min,
                    max,
                    step,
                    *kind,
                    1,
                    plus_read.clone(),
                    plus_write.clone(),
                    cx,
                );
            }),
            end_repeat,
        )
    }

    /// Wraps a stepper readout in its slider node (see [`Self::stepper_with_readout`]).
    #[allow(clippy::too_many_arguments)]
    fn stepper_readout_accessible(
        &self,
        id: &'static str,
        readout: impl IntoElement + 'static,
        value_text: SharedString,
        [min, max, step]: [i32; 3],
        read: std::rc::Rc<StepperRead>,
        write: std::rc::Rc<StepperWrite>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> crate::a11y::Labelled {
        use plainui::accessibility::{
            AccessibilityInfo, SemanticRole, wrap_accessible_with_actions,
        };
        use plainui::semantic_actions::{ActionError, SemanticAction};
        let now = read(&self.settings);
        let entity = cx.entity().downgrade();
        let readout_id = gpui::ElementId::from(SharedString::from(format!("{id}-readout")));
        crate::a11y::labelled(readout_id, move |name, _, _| {
            let mut info = AccessibilityInfo::for_role(SemanticRole::Slider);
            info.name = name;
            info.value_text = Some(value_text);
            info.value_min = Some(f64::from(min));
            info.value_max = Some(f64::from(max));
            info.value_now = Some(f64::from(now.clamp(min, max)));
            info.disabled = !enabled;
            wrap_accessible_with_actions(
                readout.into_any_element(),
                info,
                None,
                std::rc::Rc::new(move |action, _, _, app| {
                    if !enabled {
                        return Err(ActionError::Disabled);
                    }
                    enum Request {
                        Step(i32),
                        Set(i32),
                    }
                    let request = match action {
                        SemanticAction::Increment => Request::Step(1),
                        SemanticAction::Decrement => Request::Step(-1),
                        SemanticAction::SetValue(value) if value.is_finite() => {
                            Request::Set(value.round().clamp(f64::from(min), f64::from(max)) as i32)
                        }
                        SemanticAction::SetValue(_) => return Err(ActionError::InvalidValue),
                        _ => return Err(ActionError::Unsupported),
                    };
                    let (read, write) = (read.clone(), write.clone());
                    entity
                        .update(app, move |this, cx| match request {
                            Request::Step(direction) => {
                                this.begin_stepper_repeat(
                                    min,
                                    max,
                                    step,
                                    crate::components::StepKind::Normal,
                                    direction,
                                    read,
                                    write,
                                    cx,
                                );
                                this.end_stepper_repeat(cx);
                            }
                            Request::Set(target) => {
                                if this.stepper_edit.is_some() && !this.commit_stepper_edit(cx) {
                                    return;
                                }
                                if read(&this.settings) != target {
                                    write(&mut this.settings, target);
                                    this.auto_save(cx);
                                }
                            }
                        })
                        .map_err(|_| ActionError::NotRegistered)
                }),
            )
        })
    }
}

impl SettingsView {
    /// Synchronizes the Settings window's Clear Crystal optical glass host (`topmost = false`)
    /// underneath GPUI's premultiplied DComp swapchain strictly when `settings_background == Glass`.
    pub(crate) fn sync_settings_glass(&mut self, window: &Window) -> bool {
        let is_dark = self.resolve_is_dark();
        let glass_cfg = crate::settings_glass_config(&self.settings, is_dark);
        let transparent = crate::needs_transparent_surface(
            glass_cfg.enabled,
            self.settings.settings_background,
            self.settings.settings_opacity,
        );
        let hwnd = if self.last_glass_hwnd_state != Some((is_dark, glass_cfg.enabled, transparent))
        {
            self.last_glass_hwnd_state = Some((is_dark, glass_cfg.enabled, transparent));
            window.set_background_appearance(crate::settings_window_background(transparent));
            let hwnd = configure_settings_glass_hwnd(window, is_dark, glass_cfg.enabled);
            // `configure_host_backdrop_window` just reset the DWM frame margins: re-apply the
            // rounded chrome on top (idempotent; the NC subclass is installed only once).
            // GPUI test windows have no HWND or Common Controls v6 activation context.
            #[cfg(not(test))]
            window_chrome::apply_window_chrome(hwnd);
            hwnd
        } else {
            Self::window_hwnd(window)
        };
        if glass_cfg.enabled {
            let freshly_attached = self.spatial_glass.is_none();
            if freshly_attached {
                self.spatial_glass = SpatialGlassHost::attach(hwnd, false, glass_cfg);
                self.last_glass_sync = None;
            }
            if let Some(ref mut g) = self.spatial_glass {
                let dpi = win32::dpi_scale(hwnd);
                let vp = window.viewport_size();
                let w_px = (f32::from(vp.width) * dpi).max(2.0);
                let h_px = (f32::from(vp.height) * dpi).max(2.0);
                // Energy saver takes the live backdrop away without changing a setting.
                let live = opentaskbar_design::windows_palette::live_backdrop_available();
                let sync_key = (
                    glass_cfg,
                    w_px.to_bits(),
                    h_px.to_bits(),
                    dpi.to_bits(),
                    live,
                );
                if self.last_glass_sync != Some(sync_key) {
                    self.last_glass_sync = Some(sync_key);
                    g.apply_config(glass_cfg);
                    // Remote Desktop can return a flat HostBackdropBrush even with effects
                    // enabled. Fade only the glass visual so the desktop shows through
                    // without reducing the contrast of the GPUI controls above it.
                    let remote = window_chrome::is_remote_session();
                    if glass_cfg.frosted.is_some() {
                        g.set_opacity(glass_cfg.frosted_opacity(remote));
                    } else if remote {
                        g.set_opacity(opentaskbar_design::theme::clamp_opacity(
                            self.settings.settings_opacity,
                        ) as f32);
                    }
                    let radius_px =
                        (settings_corner_radius(window_chrome::is_windows_11()) * dpi).round();
                    g.sync_rect(0.0, 0.0, w_px, h_px, radius_px, dpi, 0.0, 0.0);
                }
            }
        } else {
            self.spatial_glass = None;
            self.last_glass_sync = None;
        }
        transparent
    }

    /// Synchronizes `ThemeManager` and the Clear Crystal glass tint, leaving the
    /// theme edit pending like every other setting (footer Save persists it).
    pub(crate) fn apply_theme_change(&mut self, window: Option<&Window>, cx: &mut Context<Self>) {
        sync_from_settings(&self.settings);
        if let Some(win) = window {
            self.sync_settings_glass(win);
        }
        self.auto_save(cx);
    }

    /// Opens the shared Brush Picker modal preloaded with the live brush of `token_key`.
    pub(crate) fn open_token_brush_picker(&mut self, token_key: &str, cx: &mut Context<Self>) {
        self.token_name = token_key.to_owned();
        let value = ThemeManager::resolve(token_key);
        self.load_brush_token(value.as_ref());
        self.open_brush_picker(BrushPickerTarget::ThemeToken, cx);
    }

    /// Returns the widget id currently open in the widget editor modal, if any.
    pub(crate) fn glass_editor_widget(&self) -> Option<&str> {
        match self.widget_panel.as_ref().map(|panel| &panel.editor) {
            Some(WidgetEditor::Widget(id)) => Some(id.as_str()),
            _ => None,
        }
    }

    /// Opens the shared Figma-style Color & Gradient Brush Picker modal.
    pub(crate) fn open_brush_picker(&mut self, target: BrushPickerTarget, cx: &mut Context<Self>) {
        if target == BrushPickerTarget::WidgetGlass && self.glass_editor_widget().is_none() {
            return;
        }
        self.open_dropdown = None;
        self.brush_picker_target = target;
        match target {
            BrushPickerTarget::ThemeToken => {}
            BrushPickerTarget::BorderSurface(index) => {
                let existing = match index {
                    0 => self.settings.dock_border_color.as_deref(),
                    1 => self.settings.menu_border_color.as_deref(),
                    2 => self.settings.widget_border_color.as_deref(),
                    _ => self.settings.settings_border_color.as_deref(),
                };
                let parsed = existing
                    .and_then(opentaskbar_design::brush::parse_hex)
                    .unwrap_or_else(|| {
                        let rgb = opentaskbar_design::active_palette(self.is_dark()).border_rgb;
                        opentaskbar_design::tokens::Rgba::from_rgb(rgb.0, rgb.1, rgb.2)
                    });
                self.load_brush_token(Some(&opentaskbar_design::tokens::TokenValue::Solid(parsed)));
            }
            BrushPickerTarget::ShellButton(kind) => {
                let existing = opentaskbar_ui::chip_spec::shell_button_color(&self.settings, kind);
                // Start from the theme colour the button has while unset.
                let parsed = existing.unwrap_or_else(|| {
                    let palette = opentaskbar_design::active_palette(self.is_dark());
                    let (r, g, b) = if kind == opentaskbar_ui::chip_spec::ShellButton::Start {
                        palette.accent
                    } else {
                        palette.text_primary
                    };
                    opentaskbar_design::tokens::Rgba::from_rgb(r, g, b)
                });
                self.load_brush_token(Some(&opentaskbar_design::tokens::TokenValue::Solid(parsed)));
            }
            BrushPickerTarget::DynamicIslandBackground => {
                let parsed = self
                    .settings
                    .dynamic_island_background_hex()
                    .and_then(opentaskbar_design::brush::parse_hex)
                    .unwrap_or_else(|| {
                        let rgb = opentaskbar_design::active_palette(self.is_dark()).dock_pill;
                        opentaskbar_design::tokens::Rgba::from_rgb(rgb.0, rgb.1, rgb.2)
                    });
                self.load_brush_token(Some(&opentaskbar_design::tokens::TokenValue::Solid(parsed)));
            }
            BrushPickerTarget::WidgetGlass => {
                let Some(widget_id) = self.glass_editor_widget() else {
                    return;
                };
                let parsed = self
                    .settings
                    .widget_personal(widget_id)
                    .and_then(|personal| personal.glass.as_ref())
                    .and_then(|glass| {
                        let (r, g, b) = glass.rgb()?;
                        let alpha =
                            crate::widget_cards::personalize::glass_opacity_to_alpha(glass.opacity);
                        Some(opentaskbar_design::tokens::Rgba::new(r, g, b, alpha))
                    })
                    .unwrap_or_else(|| {
                        let accent = opentaskbar_design::active_palette(self.is_dark()).accent;
                        let alpha = crate::widget_cards::personalize::glass_opacity_to_alpha(
                            opentaskbar_core::settings::DEFAULT_GLASS_OPACITY,
                        );
                        opentaskbar_design::tokens::Rgba::new(accent.0, accent.1, accent.2, alpha)
                    });
                self.load_brush_token(Some(&opentaskbar_design::tokens::TokenValue::Solid(parsed)));
            }
        }
        self.brush_snapshot = Some((
            self.brush_hsv,
            self.brush_alpha,
            self.brush_stops.clone(),
            self.brush_selected_stop,
        ));
        self.brush_modal_offset = (0.0, 0.0);
        self.brush_drag_origin = None;
        let hex_len = self.brush_hex.encode_utf16().count();
        self.brush_hex_selection = hex_len..hex_len;
        self.brush_picker_open = true;
        cx.notify();
    }

    pub(crate) fn apply_brush_picker_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.brush_picker_target {
            BrushPickerTarget::ShellButton(kind) => {
                let color = self.brush_active_color();
                let hex = if color.a == u8::MAX {
                    format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b)
                } else {
                    format!(
                        "#{:02X}{:02X}{:02X}{:02X}",
                        color.a, color.r, color.g, color.b
                    )
                };
                if let Some(slot) = shell_color_slot(&mut self.settings, kind) {
                    *slot = Some(hex);
                }
                self.close_brush_picker(window, cx);
                self.auto_save(cx);
            }
            BrushPickerTarget::BorderSurface(index) => {
                let color = self.brush_active_color();
                let hex = format!(
                    "#{:02X}{:02X}{:02X}{:02X}",
                    color.a, color.r, color.g, color.b
                );
                let slot = match index {
                    0 => &mut self.settings.dock_border_color,
                    1 => &mut self.settings.menu_border_color,
                    2 => &mut self.settings.widget_border_color,
                    _ => &mut self.settings.settings_border_color,
                };
                *slot = Some(hex);
                self.close_brush_picker(window, cx);
                self.apply_theme_change(Some(window), cx);
            }
            BrushPickerTarget::DynamicIslandBackground => {
                let color = self.brush_active_color();
                let hex = format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b);
                self.settings.dynamic_island_background_color = Some(hex);
                self.settings.dynamic_island_use_theme = false;
                self.close_brush_picker(window, cx);
                self.apply_theme_change(Some(window), cx);
            }
            BrushPickerTarget::WidgetGlass => {
                let color = self.brush_active_color();
                let hex = format!("#{:02X}{:02X}{:02X}", color.r, color.g, color.b);
                let opacity = crate::widget_cards::personalize::glass_alpha_to_opacity(color.a);
                let widget_id = self.glass_editor_widget().map(str::to_owned);
                self.close_brush_picker(window, cx);
                if let Some(widget_id) = widget_id
                    && let Some(glass) = opentaskbar_core::settings::WidgetGlass::new(&hex, opacity)
                {
                    self.settings.set_widget_glass(&widget_id, Some(glass));
                    self.auto_save(cx);
                }
            }
            BrushPickerTarget::ThemeToken => {
                let name = self.token_name.trim().to_owned();
                if !name.is_empty() {
                    let current = ThemeManager::resolve(&name);
                    if let Some(value) = self.brush_token_override(current.as_ref()) {
                        let mut map = self
                            .settings
                            .extra
                            .get("ThemeTokens")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        map.insert(name.clone(), value);
                        persist_theme_tokens(&mut self.settings, map);
                        self.token_apply_status = loc::t(loc::Key::BrushTokenSaved.arg(&name));
                        self.sync_settings_glass(window);
                        self.auto_save(cx);
                    }
                }
                self.close_brush_picker(window, cx);
            }
        }
    }

    /// Puts a Start, Search or Task View icon back on the theme colour.
    pub(crate) fn reset_shell_button_color(
        &mut self,
        kind: opentaskbar_ui::chip_spec::ShellButton,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(slot) = shell_color_slot(&mut self.settings, kind) {
            *slot = None;
        }
        self.close_brush_picker(window, cx);
        self.auto_save(cx);
    }

    /// Removes the per-widget glass override for the widget currently open in the editor.
    pub(crate) fn reset_widget_glass_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let widget_id = self.glass_editor_widget().map(str::to_owned);
        self.close_brush_picker(window, cx);
        if let Some(widget_id) = widget_id {
            self.settings.set_widget_glass(&widget_id, None);
            self.auto_save(cx);
        }
    }

    pub(crate) fn reset_border_picker_color(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let slot = match index {
            0 => &mut self.settings.dock_border_color,
            1 => &mut self.settings.menu_border_color,
            2 => &mut self.settings.widget_border_color,
            _ => &mut self.settings.settings_border_color,
        };
        *slot = None;
        self.close_brush_picker(window, cx);
        self.apply_theme_change(Some(window), cx);
    }

    pub(crate) fn picker_state(&self, id: &str) -> &SearchableDropdownState {
        match id {
            "weather-city" => &self.city_picker,
            "weather-place" => &self.place_picker,
            "prayer-country" => &self.prayer_country_picker,
            "prayer-city" => &self.prayer_city_picker,
            "ui-font-family" => &self.font_picker,
            _ => &self.country_picker,
        }
    }

    pub(crate) fn picker_state_mut(&mut self, id: &str) -> &mut SearchableDropdownState {
        match id {
            "weather-city" => &mut self.city_picker,
            "weather-place" => &mut self.place_picker,
            "prayer-country" => &mut self.prayer_country_picker,
            "prayer-city" => &mut self.prayer_city_picker,
            "ui-font-family" => &mut self.font_picker,
            _ => &mut self.country_picker,
        }
    }

    pub(crate) fn clear_picker_state(&mut self, id: &str) {
        self.picker_state_mut(id).clear();
    }

    /// Searchable variant of [`Self::make_dropdown`]: text edits and arrow navigation update the
    /// shared state; Enter/Escape are resolved by the component against the filtered list.
    pub(crate) fn make_searchable_dropdown(
        &self,
        id: &'static str,
        t: &UiTheme,
        focus: &FocusHandle,
        options: &[DropdownOption],
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        self.make_searchable_dropdown_with_state(id, t, true, focus, options, cx)
    }

    /// [`Self::make_searchable_dropdown`] with an explicit enabled state for dependent rows.
    pub(crate) fn make_searchable_dropdown_with_state(
        &self,
        id: &'static str,
        t: &UiTheme,
        enabled: bool,
        focus: &FocusHandle,
        options: &[DropdownOption],
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let entity = cx.entity().downgrade();
        let toggle_id = id.to_owned();
        let toggle_focus = focus.clone();
        let on_toggle: DropdownSelectHandler = std::rc::Rc::new(move |window, app| {
            let mut opened = false;
            let _ = entity.update(app, |this, cx| {
                opened = this.open_dropdown.as_deref() != Some(toggle_id.as_str());
                if opened {
                    this.open_dropdown = Some(toggle_id.clone());
                    match toggle_id.as_str() {
                        "weather-city" => this.ensure_weather_cities_loaded(cx),
                        "weather-place" => this.ensure_weather_district_list(cx),
                        "prayer-city" => this.ensure_prayer_cities_loaded(cx),
                        _ => {}
                    }
                } else {
                    this.open_dropdown = None;
                    this.clear_picker_state(&toggle_id);
                }
                cx.notify();
            });
            if opened {
                toggle_focus.focus(window, app);
            }
        });

        let entity = cx.entity().downgrade();
        let key_id = id.to_owned();
        let key_options = options.to_vec();
        let on_key_down = std::rc::Rc::new(
            move |event: &KeyDownEvent, _window: &mut gpui::Window, app: &mut gpui::App| {
                let _ = entity.update(app, |this, cx| {
                    let key = event.keystroke.key.as_str();
                    match key {
                        "up" | "down" => {
                            let len = this
                                .picker_state(&key_id)
                                .filtered_indices(&key_options)
                                .len();
                            this.picker_state_mut(&key_id)
                                .move_active(if key == "up" { -1 } else { 1 }, len);
                        }
                        _ => {
                            let mut buffer = this.picker_state(&key_id).query.clone();
                            if apply_keystroke_event(&mut buffer, &event.keystroke, false) {
                                this.picker_state_mut(&key_id).set_query(buffer);
                                if key_id == "weather-place" {
                                    this.search_weather_places(cx);
                                }
                            }
                        }
                    }
                    cx.notify();
                });
            },
        );

        let entity = cx.entity().downgrade();
        let close_id = id.to_owned();
        let on_close: DropdownSelectHandler = std::rc::Rc::new(move |_window, app| {
            let _ = entity.update(app, |this, cx| {
                this.open_dropdown = None;
                this.clear_picker_state(&close_id);
                cx.notify();
            });
        });

        let entity = cx.entity().downgrade();
        let active_id = id.to_owned();
        let read_active: crate::components::SearchableDropdownActiveHandler =
            std::rc::Rc::new(move |app| {
                entity
                    .update(app, |this, _| this.picker_state(&active_id).active)
                    .unwrap_or(0)
            });

        // The district picker searches by typing (no offline list to browse),
        // so its placeholder says what to type instead of a generic "Search...".
        let placeholder = if id == "weather-place" {
            loc::t(loc::Key::WeatherPlaceSearchPlaceholder)
        } else {
            loc::t(loc::Key::DropdownSearchPlaceholder)
        };

        searchable_dropdown_with_state(
            id,
            t,
            self.open_dropdown.as_deref() == Some(id),
            enabled,
            self.picker_state(id),
            focus,
            options,
            placeholder,
            loc::t(loc::Key::DropdownNoResults),
            SearchableDropdownHandlers {
                on_toggle,
                on_key_down,
                on_close,
                active: read_active,
            },
        )
    }
}

#[cfg(test)]
mod switch_keyboard_tests {
    use super::*;
    use gpui::{Entity, KeyDownEvent, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};

    const SWITCH_ID: &str = "test-sw-previews";

    /// Renders one `SettingsView::bool_switch` and forwards `TabNext` to
    /// `focus_next`, as the Settings root does when no overlay is open.
    struct SwitchHost {
        view: Entity<SettingsView>,
        focus: FocusHandle,
    }

    impl Render for SwitchHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let switch = self.view.update(cx, |view, cx| {
                let t = UiTheme::for_settings_background(
                    false,
                    view.settings.settings_background,
                    view.settings.settings_opacity,
                );
                let checked = view.settings.previews_enabled;
                view.bool_switch(
                    SWITCH_ID,
                    &t,
                    BoolSwitchBinding::Field {
                        checked,
                        field: |s| &mut s.previews_enabled,
                    },
                    cx,
                )
            });
            div()
                .size_full()
                .track_focus(&self.focus)
                .on_action(|_: &TabNext, window, cx| window.focus_next(cx))
                .child(switch)
        }
    }

    fn press(cx: &mut VisualTestContext, key: &'static str) {
        let keystroke = Keystroke {
            key: key.into(),
            ..Default::default()
        };
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
    }

    fn previews_enabled(cx: &mut VisualTestContext, view: &Entity<SettingsView>) -> bool {
        cx.update(|_, app| view.read(app).settings.previews_enabled)
    }

    fn cached_focus(cx: &mut VisualTestContext, view: &Entity<SettingsView>) -> FocusHandle {
        cx.update(|_, app| {
            let view = view.read(app);
            assert_eq!(view.switch_focus.borrow().len(), 1);
            view.switch_focus.borrow()[&gpui::ElementId::from(SWITCH_ID)].clone()
        })
    }

    #[gpui::test]
    fn bool_switch_is_a_stable_tab_stop_toggled_by_space_and_enter(cx: &mut TestAppContext) {
        let _window_guard = crate::window_chrome::settings_view_test_guard();
        cx.update(|app| app.bind_keys([KeyBinding::new("tab", TabNext, None)]));
        let (host, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                SettingsView::new_with_recovery(
                    DockSettings::default(),
                    None,
                    gpui::size(px(960.0), px(720.0)),
                    window,
                    cx,
                )
            });
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            SwitchHost { view, focus }
        });
        cx.run_until_parked();
        let view = cx.update(|_, app| host.read(app).view.clone());

        let switch_focus = cached_focus(cx, &view);
        assert!(!cx.update(|window, _| switch_focus.is_focused(window)));

        cx.simulate_keystrokes("tab");
        assert!(
            cx.update(|window, _| switch_focus.is_focused(window)),
            "Tab must land on the switch"
        );

        let initial = previews_enabled(cx, &view);
        press(cx, "space");
        assert_eq!(previews_enabled(cx, &view), !initial, "Space toggles");
        press(cx, "enter");
        assert_eq!(previews_enabled(cx, &view), initial, "Enter toggles back");

        // Re-renders reuse the cached handle, so focus stays on the switch.
        assert_eq!(cached_focus(cx, &view), switch_focus);
        assert!(cx.update(|window, _| switch_focus.is_focused(window)));

        // SettingsView parks a waker from this test's scheduler in the
        // process-wide window-change signal; drop it while the scheduler is
        // alive so a later test's reset cannot wake a dead executor.
        crate::window_chrome::reset_window_change_signal();
    }
}
