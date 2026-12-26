// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use plainui::components::{Button, ButtonSize, ButtonVariant as PlainButtonVariant};

use crate::components::DisabledReasons;
use crate::components::setting_section;
use crate::*;

impl SettingsView {
    pub(crate) fn render_dynamic_island(
        &self,
        t: &UiTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let di_scale = self.settings.dynamic_island_scale();
        let di_scale_pct = (di_scale * 100.0).round() as i32;
        let idle_mode = self.settings.dynamic_island_idle_mode();
        let closed_display_dim = idle_mode == DynamicIslandIdleMode::Full;
        let auto_close_secs = self.settings.dynamic_island_auto_close_secs() as i32;
        let auto_close_label = if auto_close_secs == 0 {
            loc::t(loc::Key::QuickOff).to_owned()
        } else {
            loc::t(loc::Key::SecondsValue.arg(&auto_close_secs.to_string()))
        };
        let auto_close_read: std::rc::Rc<StepperRead> =
            std::rc::Rc::new(|settings| settings.dynamic_island_auto_close_secs() as i32);
        let auto_close_write: std::rc::Rc<StepperWrite> = std::rc::Rc::new(|settings, value| {
            settings.set_dynamic_island_auto_close_secs(value.clamp(0, 120) as u32);
        });
        let di_disabled = !self.settings.dynamic_island_enable;
        // Island-specific appearance rows, moved here from Themes > Surfaces so
        // everything that changes how the island looks lives on this page.
        // Per-display placement stays on Displays; the bridge row in the main
        // card above links there.
        let appearance_rows: Vec<AnyElement> = vec![
            disabled_hint_with_state(
                SharedString::from("hint-island-25"),
                t,
                di_disabled,
                loc::t(
                    loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::DynamicIslandEnable)),
                ),
                |enabled, cx| {
                    self.surface_row(
                        t,
                        cx,
                        "surf-island",
                        "DynamicIslandSurface",
                        enabled,
                        loc::t(loc::Key::DynamicIslandTitle).to_owned(),
                        self.settings.dynamic_island_background,
                        |settings, value| settings.dynamic_island_background = value,
                    )
                },
                self.disabled_hint_state(),
                cx,
            )
            .into_any_element(),
            disabled_hint_with_state(
                SharedString::from("hint-island-26"),
                t,
                di_disabled || self.settings.dynamic_island_background == SurfaceBackground::None,
                DisabledReasons::from_reasons(
                    [
                        di_disabled.then(|| {
                            loc::t(
                                loc::Key::DisabledReasonEnableAbove
                                    .arg(loc::t(loc::Key::DynamicIslandEnable)),
                            )
                        }),
                        (self.settings.dynamic_island_background == SurfaceBackground::None).then(
                            || loc::t(loc::Key::DisabledReasonOpacityNeedsSurface).to_owned(),
                        ),
                    ]
                    .into_iter()
                    .flatten(),
                ),
                |enabled, cx| {
                    self.setting_row(
                        Some("DynamicIslandOpacity"),
                        t,
                        Some("\u{E8A1}"),
                        loc::t(loc::Key::SurfaceOpacityLabel),
                        Some(loc::t(loc::Key::DynamicIslandOpacityDescription).into()),
                        self.setting_slider_with_state(
                            "di-opacity",
                            t,
                            enabled,
                            ((self.settings.dynamic_island_opacity as f32) - 0.1) / 0.9,
                            19,
                            {
                                let pct =
                                    (self.settings.dynamic_island_opacity * 100.0).round() as i32;
                                loc::t(loc::Key::OpacityPercent.arg(&pct.to_string()))
                            },
                            |this, i, _, cx| {
                                let next = (0.10 + (i as f64) * 0.05).clamp(0.10, 1.0);
                                if (this.settings.dynamic_island_opacity - next).abs() > 0.001 {
                                    this.settings.dynamic_island_opacity = next;
                                    this.live_save(cx);
                                }
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                },
                self.disabled_hint_state(),
                cx,
            )
            .into_any_element(),
            disabled_hint_with_state(
                SharedString::from("hint-island-27"),
                t,
                di_disabled,
                loc::t(
                    loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::DynamicIslandEnable)),
                ),
                |enabled, cx| {
                    self.setting_row(
                        Some("DynamicIslandUseTheme"),
                        t,
                        Some("\u{E790}"),
                        loc::t(loc::Key::DynamicIslandUseTheme),
                        Some(loc::t(loc::Key::SettingDescDynamicIslandUseTheme).into()),
                        self.bool_switch_with_state(
                            "di-use-theme",
                            t,
                            enabled,
                            BoolSwitchBinding::Field {
                                checked: self.settings.dynamic_island_use_theme,
                                field: |s| &mut s.dynamic_island_use_theme,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    )
                },
                self.disabled_hint_state(),
                cx,
            )
            .into_any_element(),
            disabled_hint_with_state(
                SharedString::from("hint-island-28"),
                t,
                di_disabled,
                loc::t(
                    loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::DynamicIslandEnable)),
                ),
                |enabled, cx| {
                    let island_color = self
                        .settings
                        .dynamic_island_background_hex()
                        .map(str::to_owned);
                    let color_btn = color_field(
                        "di-bg-color",
                        t,
                        enabled,
                        island_color.as_deref().and_then(parse_hex_color),
                        island_color.unwrap_or_else(|| loc::t(loc::Key::Automatic).to_owned()),
                        None,
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.open_brush_picker(BrushPickerTarget::DynamicIslandBackground, cx);
                        }),
                        Some(cx.listener(|this, _, win, cx| {
                            this.settings.dynamic_island_background_color = None;
                            this.settings.dynamic_island_use_theme = true;
                            this.apply_theme_change(Some(win), cx);
                        })),
                    );
                    self.setting_row(
                        Some("DynamicIslandBackground"),
                        t,
                        Some("\u{E790}"),
                        loc::t(loc::Key::DynamicIslandBackground),
                        Some(loc::t(loc::Key::DynamicIslandBackgroundDescription).into()),
                        color_btn,
                        SettingRowLayout::Inline,
                    )
                },
                self.disabled_hint_state(),
                cx,
            )
            .into_any_element(),
        ];
        let open_displays_entity = cx.entity().downgrade();
        vec![
            setting_section(
                loc::t(loc::Key::DynamicIslandTitle),
                vec![
                    self.setting_row(
                        Some("DynamicIslandEnable"),
                        t,
                        Some("\u{E8A1}"),
                        loc::t(loc::Key::DynamicIslandEnable),
                        Some(loc::t(loc::Key::DynamicIslandEnableDescription).into()),
                        self.bool_switch(
                            "di-enable",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.dynamic_island_enable,
                                field: |s| &mut s.dynamic_island_enable,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-0"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandIdleMode"),
                                t,
                                Some("\u{E8A1}"),
                                loc::t(loc::Key::DynamicIslandIdleMode),
                                None,
                                self.enum_dropdown_with_state(
                                    "di-idle-mode",
                                    t,
                                    enabled,
                                    vec![
                                        (
                                            loc::t(loc::Key::DynamicIslandIdleFull),
                                            DynamicIslandIdleMode::Full,
                                        ),
                                        (
                                            loc::t(loc::Key::DynamicIslandIdleMinimal),
                                            DynamicIslandIdleMode::Minimal,
                                        ),
                                        (
                                            loc::t(loc::Key::DynamicIslandIdleClosed),
                                            DynamicIslandIdleMode::Closed,
                                        ),
                                    ],
                                    idle_mode,
                                    |this, value, cx| {
                                        this.settings.set_dynamic_island_idle_mode(value);
                                        this.auto_save(cx);
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-1"),
                        t,
                        di_disabled || closed_display_dim,
                        DisabledReasons::from_reasons(
                            [
                                di_disabled.then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::DynamicIslandEnable)),
                                    )
                                }),
                                closed_display_dim.then(|| {
                                    loc::t(loc::Key::DisabledReasonClosedDisplayFull).to_owned()
                                }),
                            ]
                            .into_iter()
                            .flatten(),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandClosedDisplay"),
                                t,
                                Some("\u{E80A}"),
                                loc::t(loc::Key::DynamicIslandClosedDisplay),
                                None,
                                self.enum_dropdown_with_state(
                                    "di-closed-display",
                                    t,
                                    enabled,
                                    vec![
                                        (
                                            loc::t(loc::Key::DynamicIslandClosedLine),
                                            DynamicIslandClosedDisplay::MinimalLine,
                                        ),
                                        (
                                            loc::t(loc::Key::WidgetClock),
                                            DynamicIslandClosedDisplay::Clock,
                                        ),
                                        (
                                            loc::t(loc::Key::WidgetMedia),
                                            DynamicIslandClosedDisplay::Music,
                                        ),
                                        (
                                            loc::t(loc::Key::WidgetAiUsage),
                                            DynamicIslandClosedDisplay::AiUsage,
                                        ),
                                        (
                                            loc::t(loc::Key::QuickOff),
                                            DynamicIslandClosedDisplay::Hidden,
                                        ),
                                    ],
                                    self.settings.dynamic_island_closed_display(),
                                    |this, value, cx| {
                                        this.settings.set_dynamic_island_closed_display(value);
                                        this.auto_save(cx);
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-2"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandHoverExpand"),
                                t,
                                Some("\u{E8B0}"),
                                loc::t(loc::Key::DynamicIslandHoverExpand),
                                None,
                                self.bool_switch_with_state(
                                    "di-hover-expand",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.dynamic_island_hover_expand(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.dynamic_island_hover_expand();
                                            this.settings.set_dynamic_island_hover_expand(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-3"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandAutoClose"),
                                t,
                                Some("\u{E916}"),
                                loc::t(loc::Key::DynamicIslandAutoClose),
                                None,
                                self.stepper_with_readout_with_state(
                                    "di-auto-close",
                                    t,
                                    enabled,
                                    auto_close_label.clone(),
                                    SharedString::from(auto_close_label),
                                    0,
                                    120,
                                    2,
                                    auto_close_read,
                                    auto_close_write,
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-4"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, _cx| {
                            self.setting_row(
                                None,
                                t,
                                Some("\u{E7F4}"),
                                loc::t(loc::Key::SectionDisplays),
                                Some(loc::t(loc::Key::SettingsPageDisplaysDescription).into()),
                                Button::with_id(
                                    "di-open-displays",
                                    loc::t(loc::Key::DisplayOpenSettings),
                                )
                                .variant(PlainButtonVariant::Secondary)
                                .size(ButtonSize::Md)
                                .disabled(!enabled)
                                .style_override(crate::plainui_theme::secondary_button_override(t))
                                .on_click(move |_, _, app| {
                                    let _ = open_displays_entity.update(app, |this, cx| {
                                        this.open_dropdown = None;
                                        this.finish_stepper_edit(cx);
                                        this.page = SettingsPage::Displays;
                                        this.refresh_display_monitors(cx);
                                        this.highlight_row = None;
                                        this.scroll_anchor = None;
                                        this.scroll_handle
                                            .set_offset(gpui::point(px(0.0), px(0.0)));
                                        cx.notify();
                                    });
                                }),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-5"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandScale"),
                                t,
                                Some("\u{E71E}"),
                                loc::t(loc::Key::DynamicIslandScale),
                                None,
                                self.setting_slider_with_state(
                                    "di-scale",
                                    t,
                                    enabled,
                                    ((di_scale - 0.80) / 0.55).clamp(0.0, 1.0),
                                    12,
                                    loc::t(loc::Key::Percent.arg(&di_scale_pct.to_string())),
                                    move |this, i, _, cx| {
                                        let next = (0.80 + (i as f32) * 0.05).clamp(0.80, 1.35);
                                        if (this.settings.dynamic_island_scale() - next).abs()
                                            > 0.001
                                        {
                                            this.settings.set_dynamic_island_scale(next);
                                            this.auto_save(cx);
                                        }
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-6"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("PrivacyIndicatorsEnabled"),
                                t,
                                Some("\u{E720}"),
                                loc::t(loc::Key::PrivacyIndicatorsEnabled),
                                None,
                                self.bool_switch_with_state(
                                    "di-privacy-dots",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.privacy_indicators_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.privacy_indicators_enabled();
                                            this.settings.set_privacy_indicators_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-7"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandStyleLabel"),
                                t,
                                Some("\u{E8A1}"),
                                loc::t(loc::Key::DynamicIslandStyleLabel),
                                None,
                                {
                                    let current = self.settings.dynamic_island_style();
                                    let choices = [
                                        (
                                            "di-style-attached",
                                            loc::t(loc::Key::DynamicIslandStyleAttached),
                                            DynamicIslandStyle::Attached,
                                        ),
                                        (
                                            "di-style-floating",
                                            loc::t(loc::Key::DynamicIslandStyleFloating),
                                            DynamicIslandStyle::Floating,
                                        ),
                                        (
                                            "di-style-notch",
                                            loc::t(loc::Key::DynamicIslandStyleNotch),
                                            DynamicIslandStyle::Notch,
                                        ),
                                    ];
                                    let mut row = div().flex().items_center().gap(px(6.0));
                                    for (id, label, value) in choices {
                                        let active = current == value;
                                        let preview = match value {
                                            DynamicIslandStyle::Attached => div()
                                                .w(px(34.0))
                                                .h(px(18.0))
                                                .rounded(px(4.0))
                                                .bg(rgba(t.surface_muted))
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .justify_start()
                                                .child(div().w_full().h(px(3.0)).bg(rgba(t.border)))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_start()
                                                        .child(
                                                            div()
                                                                .w(px(4.0))
                                                                .h(px(4.0))
                                                                .bg(rgba(if active {
                                                                    t.accent
                                                                } else {
                                                                    t.text_secondary
                                                                }))
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .h_full()
                                                                        .rounded_tr(px(4.0))
                                                                        .bg(rgba(t.surface_muted)),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(px(18.0))
                                                                .h(px(9.0))
                                                                .rounded_b(px(5.0))
                                                                .bg(rgba(if active {
                                                                    t.accent
                                                                } else {
                                                                    t.text_secondary
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(px(4.0))
                                                                .h(px(4.0))
                                                                .bg(rgba(if active {
                                                                    t.accent
                                                                } else {
                                                                    t.text_secondary
                                                                }))
                                                                .child(
                                                                    div()
                                                                        .w_full()
                                                                        .h_full()
                                                                        .rounded_tl(px(4.0))
                                                                        .bg(rgba(t.surface_muted)),
                                                                ),
                                                        ),
                                                ),
                                            DynamicIslandStyle::Floating => div()
                                                .w(px(34.0))
                                                .h(px(18.0))
                                                .rounded(px(4.0))
                                                .bg(rgba(t.surface_muted))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    div()
                                                        .w(px(20.0))
                                                        .h(px(9.0))
                                                        .rounded(px(5.0))
                                                        .bg(rgba(if active {
                                                            t.accent
                                                        } else {
                                                            t.text_secondary
                                                        })),
                                                ),
                                            DynamicIslandStyle::Notch => div()
                                                .w(px(34.0))
                                                .h(px(18.0))
                                                .rounded(px(4.0))
                                                .bg(rgba(t.surface_muted))
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .justify_start()
                                                .child(div().w_full().h(px(3.0)).bg(rgba(t.border)))
                                                .child(
                                                    div()
                                                        .w(px(20.0))
                                                        .h(px(9.0))
                                                        .rounded_b(px(5.0))
                                                        .bg(rgba(if active {
                                                            t.accent
                                                        } else {
                                                            t.text_secondary
                                                        })),
                                                ),
                                        };
                                        row = row.child(
                                            div()
                                                .id(SharedString::from(id))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.0))
                                                .px(px(8.0))
                                                .py(px(5.0))
                                                .rounded(px(6.0))
                                                .border_1()
                                                .border_color(rgba(if active {
                                                    t.accent
                                                } else {
                                                    t.border
                                                }))
                                                .bg(rgba(if active {
                                                    t.accent_soft
                                                } else {
                                                    t.surface
                                                }))
                                                .when(enabled, gpui::Styled::cursor_pointer)
                                                .when(!enabled, |el| el.opacity(0.5))
                                                .when(enabled, |el| {
                                                    el.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.settings
                                                                .set_dynamic_island_style(value);
                                                            this.auto_save(cx);
                                                            cx.notify();
                                                        },
                                                    ))
                                                })
                                                .child(preview)
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(if active {
                                                            gpui::FontWeight::SEMIBOLD
                                                        } else {
                                                            gpui::FontWeight::MEDIUM
                                                        })
                                                        .text_color(rgba(t.text_primary))
                                                        .child(label),
                                                ),
                                        );
                                    }
                                    row.into_any_element()
                                },
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-8"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandLayoutLabel"),
                                t,
                                Some("\u{E80A}"),
                                loc::t(loc::Key::DynamicIslandLayoutLabel),
                                None,
                                self.enum_dropdown_with_state(
                                    "di-layout",
                                    t,
                                    enabled,
                                    vec![
                                        (
                                            loc::t(loc::Key::DynamicIslandLayoutPaged),
                                            DynamicIslandLayout::Paged,
                                        ),
                                        (
                                            loc::t(loc::Key::DynamicIslandLayoutStrip),
                                            DynamicIslandLayout::Strip,
                                        ),
                                    ],
                                    self.settings.dynamic_island_layout(),
                                    |this, value, cx| {
                                        this.settings.set_dynamic_island_layout(value);
                                        this.auto_save(cx);
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-9"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandShowFocusWidgets"),
                                t,
                                Some("\u{E7C8}"),
                                loc::t(loc::Key::DynamicIslandShowFocusWidgets),
                                None,
                                self.bool_switch_with_state(
                                    "di-show-focus-widgets",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.dynamic_island_show_focus_widgets(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next =
                                                !this.settings.dynamic_island_show_focus_widgets();
                                            this.settings
                                                .set_dynamic_island_show_focus_widgets(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-10"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandVisibility"),
                                t,
                                Some("\u{E7B3}"),
                                loc::t(loc::Key::DynamicIslandVisibility),
                                Some(loc::t(loc::Key::DynamicIslandVisibilityDescription).into()),
                                self.enum_dropdown_with_state(
                                    "di-vis",
                                    t,
                                    enabled,
                                    vec![
                                        (
                                            loc::t(loc::Key::DynamicIslandVisibilityAlways),
                                            DynamicIslandVisibilityMode::Always,
                                        ),
                                        (
                                            loc::t(loc::Key::DynamicIslandVisibilityDesktopOnly),
                                            DynamicIslandVisibilityMode::DesktopOnly,
                                        ),
                                    ],
                                    self.settings.dynamic_island_visibility,
                                    |this, mode, cx| {
                                        this.settings.dynamic_island_visibility = mode;
                                        this.auto_save(cx);
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-11"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandHideFullscreen"),
                                t,
                                Some("\u{E740}"),
                                loc::t(loc::Key::DynamicIslandHideFullscreen),
                                Some(
                                    loc::t(loc::Key::DynamicIslandHideFullscreenDescription).into(),
                                ),
                                self.bool_switch_with_state(
                                    "di-hide-fs",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Field {
                                        checked: self.settings.dynamic_island_hide_in_fullscreen,
                                        field: |s| &mut s.dynamic_island_hide_in_fullscreen,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-12"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandAutoHide"),
                                t,
                                Some("\u{ED1A}"),
                                loc::t(loc::Key::DynamicIslandAutoHide),
                                Some(loc::t(loc::Key::DynamicIslandAutoHideDescription).into()),
                                self.bool_switch_with_state(
                                    "di-auto-hide",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Field {
                                        checked: self.settings.dynamic_island_auto_hide,
                                        field: |s| &mut s.dynamic_island_auto_hide,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-click-through"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandClickThrough"),
                                t,
                                Some("\u{E962}"),
                                loc::t(loc::Key::DynamicIslandClickThrough),
                                Some(loc::t(loc::Key::DynamicIslandClickThroughDescription).into()),
                                self.bool_switch_with_state(
                                    "di-click-through",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Field {
                                        checked: self.settings.dynamic_island_click_through,
                                        field: |s| &mut s.dynamic_island_click_through,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                ],
            ),
            setting_section(loc::t(loc::Key::Appearance), appearance_rows),
            setting_section(
                loc::t(loc::Key::SectionIslandHuds),
                vec![
                    disabled_hint_with_state(
                        SharedString::from("hint-island-13"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("HudVolumeEnabled"),
                                t,
                                Some("\u{E995}"),
                                loc::t(loc::Key::HudVolumeEnabled),
                                None,
                                self.bool_switch_with_state(
                                    "sw-hud-volume",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.hud_volume_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.hud_volume_enabled();
                                            this.settings.set_hud_volume_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    // Windows draws its own square volume OSD; with this ON the island's smooth
                    // HUD owns the hardware volume keys instead, so both never appear at once.
                    disabled_hint_with_state(
                        SharedString::from("hint-island-14"),
                        t,
                        di_disabled || !self.settings.hud_volume_enabled(),
                        DisabledReasons::from_reasons(
                            [
                                di_disabled.then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::DynamicIslandEnable)),
                                    )
                                }),
                                (!self.settings.hud_volume_enabled()).then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::HudVolumeEnabled)),
                                    )
                                }),
                            ]
                            .into_iter()
                            .flatten(),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("DynamicIslandReplaceVolumeOsd"),
                                t,
                                Some("\u{E74F}"),
                                loc::t(loc::Key::DynamicIslandReplaceVolumeOsd),
                                Some(
                                    loc::t(loc::Key::SettingDescDynamicIslandReplaceVolumeOsd)
                                        .into(),
                                ),
                                self.bool_switch_with_state(
                                    "sw-island-replace-volume-osd",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Extra {
                                        key: "DynamicIslandReplaceVolumeOsd".into(),
                                        default: true,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-15"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("HudBrightnessEnabled"),
                                t,
                                Some("\u{E706}"),
                                loc::t(loc::Key::HudBrightnessEnabled),
                                None,
                                self.bool_switch_with_state(
                                    "sw-hud-brightness",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.hud_brightness_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.hud_brightness_enabled();
                                            this.settings.set_hud_brightness_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-16"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("HudCapsLockEnabled"),
                                t,
                                Some("\u{E765}"),
                                loc::t(loc::Key::HudCapsLockEnabled),
                                None,
                                self.bool_switch_with_state(
                                    "sw-hud-capslock",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.hud_capslock_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.hud_capslock_enabled();
                                            this.settings.set_hud_capslock_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-17"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("HudKeyboardLangEnabled"),
                                t,
                                Some("\u{E774}"),
                                loc::t(loc::Key::HudKeyboardLangEnabled),
                                None,
                                self.bool_switch_with_state(
                                    "sw-hud-kbd-lang",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.hud_keyboard_lang_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.hud_keyboard_lang_enabled();
                                            this.settings.set_hud_keyboard_lang_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-18"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("HudPowerEnabled"),
                                t,
                                Some("\u{E850}"),
                                loc::t(loc::Key::HudPowerEnabled),
                                None,
                                self.bool_switch_with_state(
                                    "sw-hud-power",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.hud_power_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.hud_power_enabled();
                                            this.settings.set_hud_power_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-19"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("HudNetworkEnabled"),
                                t,
                                Some("\u{E701}"),
                                loc::t(loc::Key::HudNetworkEnabled),
                                None,
                                self.bool_switch_with_state(
                                    "sw-hud-network",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.hud_network_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.hud_network_enabled();
                                            this.settings.set_hud_network_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-20"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("HudBluetoothEnabled"),
                                t,
                                Some("\u{E702}"),
                                loc::t(loc::Key::HudBluetoothEnabled),
                                None,
                                self.bool_switch_with_state(
                                    "sw-hud-bluetooth",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.hud_bluetooth_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next = !this.settings.hud_bluetooth_enabled();
                                            this.settings.set_hud_bluetooth_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-21"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("HudDurationMs"),
                                t,
                                Some("\u{E916}"),
                                loc::t(loc::Key::HudDurationMs),
                                None,
                                self.number_stepper_with_suffix_with_state(
                                    "hud-duration-ms",
                                    t,
                                    enabled,
                                    self.settings.hud_duration_ms() as i32,
                                    loc::t(loc::Key::MillisecondsSuffix),
                                    600,
                                    6000,
                                    200,
                                    |s| s.hud_duration_ms() as i32,
                                    |s, value| s.set_hud_duration_ms(value.clamp(600, 6000) as u32),
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-22"),
                        t,
                        di_disabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove
                                .arg(loc::t(loc::Key::DynamicIslandEnable)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("IslandNotificationsEnabled"),
                                t,
                                Some("\u{EA8F}"),
                                loc::t(loc::Key::IslandNotificationsEnabled),
                                Some(loc::t(loc::Key::IslandNotificationsDesc).into()),
                                self.bool_switch_with_state(
                                    "sw-island-notifications",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.island_notifications_enabled(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next =
                                                !this.settings.island_notifications_enabled();
                                            this.settings.set_island_notifications_enabled(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-23"),
                        t,
                        di_disabled || !self.settings.island_notifications_enabled(),
                        DisabledReasons::from_reasons(
                            [
                                di_disabled.then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::DynamicIslandEnable)),
                                    )
                                }),
                                (!self.settings.island_notifications_enabled()).then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::IslandNotificationsEnabled)),
                                    )
                                }),
                            ]
                            .into_iter()
                            .flatten(),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("IslandNotificationsDuration"),
                                t,
                                Some("\u{E916}"),
                                loc::t(loc::Key::IslandNotificationsDuration),
                                None,
                                self.number_stepper_with_suffix_with_state(
                                    "island-notif-duration",
                                    t,
                                    enabled,
                                    self.settings.island_notifications_duration_ms() as i32,
                                    loc::t(loc::Key::MillisecondsSuffix),
                                    1500,
                                    12_000,
                                    500,
                                    |s| s.island_notifications_duration_ms() as i32,
                                    |s, value| {
                                        s.set_island_notifications_duration_ms(
                                            value.clamp(1500, 12_000) as u32,
                                        );
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                    disabled_hint_with_state(
                        SharedString::from("hint-island-24"),
                        t,
                        di_disabled || !self.settings.island_notifications_enabled(),
                        DisabledReasons::from_reasons(
                            [
                                di_disabled.then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::DynamicIslandEnable)),
                                    )
                                }),
                                (!self.settings.island_notifications_enabled()).then(|| {
                                    loc::t(
                                        loc::Key::DisabledReasonEnableAbove
                                            .arg(loc::t(loc::Key::IslandNotificationsEnabled)),
                                    )
                                }),
                            ]
                            .into_iter()
                            .flatten(),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("IslandNotificationsRespectFocus"),
                                t,
                                Some("\u{E7C8}"),
                                loc::t(loc::Key::IslandNotificationsRespectFocus),
                                None,
                                self.bool_switch_with_state(
                                    "sw-island-notif-focus",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Custom {
                                        checked: self.settings.island_notifications_respect_focus(),
                                        on_toggle: std::rc::Rc::new(|this, _win, cx| {
                                            let next =
                                                !this.settings.island_notifications_respect_focus();
                                            this.settings
                                                .set_island_notifications_respect_focus(next);
                                            this.auto_save(cx);
                                        }),
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element(),
                ],
            ),
        ]
    }
}
