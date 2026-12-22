//! The animations section of the customization page: one card per dock icon
//! animation, showing only the controls that the chosen effect actually uses.

use crate::components::setting_section;
use crate::*;
use opentaskbar_core::settings::{
    AppearEffect, EventAnimation, FisheyeIntensity, IconAnimationSettings, IconEffect,
    VanishEffect, animation_limits as limits,
};

type EventAccessor = fn(&mut IconAnimationSettings) -> &mut EventAnimation;

/// Row and element ids of one event card. They are `'static` because search
/// highlighting and element state key off them.
struct EventCard {
    title_key: &'static str,
    effect_row: &'static str,
    strength_row: &'static str,
    duration_row: &'static str,
    repeat_row: &'static str,
    effect_dropdown: &'static str,
    strength_slider: &'static str,
    duration_slider: &'static str,
    repeat_stepper: &'static str,
    event: EventAccessor,
}

const EVENT_CARDS: [EventCard; 4] = [
    EventCard {
        title_key: "AnimMouseoverSection",
        effect_row: "AnimMouseoverEffect",
        strength_row: "AnimMouseoverStrength",
        duration_row: "AnimMouseoverDuration",
        repeat_row: "AnimMouseoverRepeat",
        effect_dropdown: "anim-hover-effect",
        strength_slider: "anim-hover-strength",
        duration_slider: "anim-hover-duration",
        repeat_stepper: "anim-hover-repeat",
        event: |a| &mut a.mouseover,
    },
    EventCard {
        title_key: "AnimLaunchSection",
        effect_row: "AnimLaunchEffect",
        strength_row: "AnimLaunchStrength",
        duration_row: "AnimLaunchDuration",
        repeat_row: "AnimLaunchRepeat",
        effect_dropdown: "anim-launch-effect",
        strength_slider: "anim-launch-strength",
        duration_slider: "anim-launch-duration",
        repeat_stepper: "anim-launch-repeat",
        event: |a| &mut a.launch,
    },
    EventCard {
        title_key: "AnimRestoreSection",
        effect_row: "AnimRestoreEffect",
        strength_row: "AnimRestoreStrength",
        duration_row: "AnimRestoreDuration",
        repeat_row: "AnimRestoreRepeat",
        effect_dropdown: "anim-restore-effect",
        strength_slider: "anim-restore-strength",
        duration_slider: "anim-restore-duration",
        repeat_stepper: "anim-restore-repeat",
        event: |a| &mut a.restore,
    },
    EventCard {
        title_key: "AnimAttentionSection",
        effect_row: "AnimAttentionEffect",
        strength_row: "AnimAttentionStrength",
        duration_row: "AnimAttentionDuration",
        repeat_row: "AnimAttentionRepeat",
        effect_dropdown: "anim-attention-effect",
        strength_slider: "anim-attention-strength",
        duration_slider: "anim-attention-duration",
        repeat_stepper: "anim-attention-repeat",
        event: |a| &mut a.attention,
    },
];

/// Label of an effect in the pickers.
pub fn icon_effect_label_key(effect: IconEffect) -> &'static str {
    match effect {
        IconEffect::None | IconEffect::Unknown => "AnimEffectNone",
        IconEffect::Hop => "AnimEffectHop",
        IconEffect::Bounce => "AnimEffectBounce",
        IconEffect::Pulse => "AnimEffectPulse",
        IconEffect::Swing => "AnimEffectSwing",
        IconEffect::Spin => "AnimEffectSpin",
        IconEffect::Jelly => "AnimEffectJelly",
        IconEffect::Shake => "AnimEffectShake",
        IconEffect::Blink => "AnimEffectBlink",
    }
}

/// What the strength slider changes for `effect`.
pub fn strength_label_key(effect: IconEffect) -> &'static str {
    match effect {
        IconEffect::Hop | IconEffect::Bounce => "AnimHeight",
        IconEffect::Pulse => "AnimGrowAmount",
        IconEffect::Swing => "AnimSwingAngle",
        IconEffect::Spin => "AnimTurns",
        IconEffect::Jelly => "AnimStretch",
        IconEffect::Shake => "AnimDistance",
        IconEffect::Blink => "AnimBlinkDepth",
        IconEffect::None | IconEffect::Unknown => "AnimStrength",
    }
}

/// `(position 0..=1, step count)` of a slider over `min..=max` in `step`s.
pub fn range_slider_position(value: i32, (min, max): (i32, i32), step: i32) -> (f32, usize) {
    let step = step.max(1);
    let steps = ((max - min) / step) as usize + 1;
    let ratio = (value.clamp(min, max) - min) as f32 / (max - min).max(1) as f32;
    (ratio, steps)
}

fn percent_label(value: i32) -> String {
    loc::t(loc::Key::Percent.arg(&value.to_string()))
}

fn millis_label(value: i32) -> String {
    format!("{value}{}", loc::t(loc::Key::MillisecondsSuffix))
}

opentaskbar_core::translation_bundle! {
    struct AltTabAnimStrings {
        enable_3d_alt_tab: loc::Key::Settings3dAltTab,
        enable_3d_alt_tab_desc: loc::Key::SettingDescEnable3dAltTab,
        alt_tab_style: loc::Key::SettingsAltTabStyle,
        alt_tab_style_desc: loc::Key::SettingDescAltTabStyle,
        alt_tab_scope: loc::Key::SettingsAltTabScope,
        alt_tab_scope_desc: loc::Key::SettingDescAltTabScope,
    }
}

impl SettingsView {
    /// A live slider over one number of the animation settings.
    #[allow(clippy::too_many_arguments)]
    fn animation_slider(
        &self,
        ids: (&'static str, &'static str),
        t: &UiTheme,
        enabled: bool,
        title: String,
        value: i32,
        range: (i32, i32),
        step: i32,
        label: String,
        write: impl Fn(&mut IconAnimationSettings, i32) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (row, slider) = ids;
        let (ratio, steps) = range_slider_position(value, range, step);
        let control = self.setting_slider_with_state(
            slider,
            t,
            enabled,
            ratio,
            steps,
            label,
            move |this, index, _, cx| {
                let next = (range.0 + index as i32 * step.max(1)).min(range.1);
                let before = this.settings.icon_animations;
                write(&mut this.settings.icon_animations, next);
                if this.settings.icon_animations != before {
                    this.live_save(cx);
                }
            },
            cx,
        );
        self.setting_row(
            Some(row),
            t,
            Some("\u{E945}"),
            title,
            None,
            control,
            SettingRowLayout::Inline,
        )
    }

    fn magnification_card(
        &self,
        t: &UiTheme,
        animations_enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let animations = self.settings.icon_animations.sanitized();
        // Without a custom size the preset's peak is what the dock shows.
        let size = animations.magnify_size.unwrap_or_else(|| {
            100 + (self.settings.fisheye_intensity.peak().min(0.5) * 100.0).round() as i32
        });
        let off = !self.settings.magnification_enabled;
        let controls_enabled = animations_enabled && !off;
        let tuning = vec![
            self.animation_slider(
                ("AnimMagnifySize", "anim-mag-size"),
                t,
                controls_enabled,
                loc::t(loc::Key::AnimMagnifySize).to_owned(),
                size,
                limits::MAGNIFY_SIZE,
                1,
                percent_label(size),
                |a, v| a.magnify_size = Some(v),
                cx,
            ),
            self.animation_slider(
                ("AnimMagnifyRange", "anim-mag-range"),
                t,
                controls_enabled,
                loc::t(loc::Key::AnimMagnifyRange).to_owned(),
                animations.magnify_range,
                limits::MAGNIFY_RANGE,
                5,
                percent_label(animations.magnify_range),
                |a, v| a.magnify_range = v,
                cx,
            ),
            self.animation_slider(
                ("AnimMagnifySpeed", "anim-mag-speed"),
                t,
                controls_enabled,
                loc::t(loc::Key::AnimMagnifySpeed).to_owned(),
                animations.magnify_speed,
                limits::MAGNIFY_SPEED,
                5,
                percent_label(animations.magnify_speed),
                |a, v| a.magnify_speed = v,
                cx,
            ),
            self.animation_slider(
                ("AnimMagnifyLift", "anim-mag-lift"),
                t,
                controls_enabled,
                loc::t(loc::Key::AnimMagnifyLift).to_owned(),
                animations.magnify_lift,
                limits::MAGNIFY_LIFT,
                1,
                loc::t(loc::Key::PixelsValue.arg(&animations.magnify_lift.to_string())),
                |a, v| a.magnify_lift = v,
                cx,
            ),
        ];
        let mut rows = vec![self.setting_row(
            Some("AnimMagnifySwitch"),
            t,
            Some("\u{E71E}"),
            loc::t(loc::Key::Magnification),
            None,
            self.bool_switch_with_state(
                "sw-anim-magnify",
                t,
                animations_enabled,
                BoolSwitchBinding::Field {
                    checked: self.settings.magnification_enabled,
                    field: |s| &mut s.magnification_enabled,
                },
                cx,
            ),
            SettingRowLayout::Inline,
        )];
        // Dock-growth and preset strength live with the switch they modify;
        // the fisheye preset also clears any custom magnify size below.
        rows.push(
            disabled_hint_with_state(
                SharedString::from("hint-animations-mag-expands"),
                t,
                off,
                loc::t(loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::Magnification))),
                |enabled, cx| {
                    self.setting_row(
                        Some("MagnificationExpandsDock"),
                        t,
                        Some("\u{E71E}"),
                        loc::t(loc::Key::MagnificationExpandsDock),
                        Some(loc::t(loc::Key::MagnificationExpandsDockDescription).into()),
                        self.bool_switch_with_state(
                            "sw-anim-mag-expands-dock",
                            t,
                            enabled && animations_enabled,
                            BoolSwitchBinding::Field {
                                checked: self.settings.magnification_expands_dock,
                                field: |s| &mut s.magnification_expands_dock,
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
        );
        rows.push(
            disabled_hint_with_state(
                SharedString::from("hint-animations-mag-fisheye"),
                t,
                off,
                loc::t(loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::Magnification))),
                |enabled, cx| {
                    self.setting_row(
                        Some("FisheyeIntensity"),
                        t,
                        Some("\u{E9E9}"),
                        loc::t(loc::Key::FisheyeIntensity),
                        None,
                        self.enum_dropdown_with_state(
                            "anim-fisheye",
                            t,
                            enabled && animations_enabled,
                            vec![
                                (loc::t(loc::Key::FisheyeLow), FisheyeIntensity::Low),
                                (loc::t(loc::Key::FisheyeNormal), FisheyeIntensity::Normal),
                                (loc::t(loc::Key::FisheyeStrong), FisheyeIntensity::Strong),
                            ],
                            self.settings.fisheye_intensity,
                            |this, level, cx| {
                                this.settings.fisheye_intensity = level;
                                this.settings.icon_animations.magnify_size = None;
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
        );
        rows.extend(tuning.into_iter().enumerate().map(|(index, row)| {
            disabled_hint_with_state(
                SharedString::from(format!("hint-animations-mag-{index}")),
                t,
                off,
                loc::t(loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::Magnification))),
                |_enabled, _cx| row,
                self.disabled_hint_state(),
                cx,
            )
            .into_any_element()
        }));
        setting_section(loc::t(loc::Key::AnimMagnifySection), rows)
    }

    fn press_card(
        &self,
        t: &UiTheme,
        animations_enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let depth = self.settings.icon_animations.sanitized().press_depth;
        let row = self.animation_slider(
            ("AnimPressDepth", "anim-press-depth"),
            t,
            animations_enabled,
            loc::t(loc::Key::AnimPressDepth).to_owned(),
            depth,
            limits::PRESS_DEPTH,
            1,
            percent_label(depth),
            |a, v| a.press_depth = v,
            cx,
        );
        setting_section(loc::t(loc::Key::AnimPressSection), vec![row])
    }

    fn event_card(
        &self,
        card: &EventCard,
        t: &UiTheme,
        animations_enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let event = card.event;
        let mut animations = self.settings.icon_animations.sanitized();
        let current = *event(&mut animations);
        let is_mouseover = card.title_key == "AnimMouseoverSection";
        let options = IconEffect::ALL
            .into_iter()
            .map(|effect| (loc::t(icon_effect_label_key(effect)), effect))
            .collect();
        let picker = self.enum_dropdown_with_state(
            card.effect_dropdown,
            t,
            animations_enabled,
            options,
            current.effect,
            move |this, effect, cx| {
                event(&mut this.settings.icon_animations).set_effect(effect);
                this.auto_save(cx);
            },
            cx,
        );
        let mut rows = vec![self.setting_row(
            Some(card.effect_row),
            t,
            Some("\u{E945}"),
            loc::t(loc::Key::AnimEffect),
            None,
            picker,
            SettingRowLayout::Inline,
        )];
        if current.effect != IconEffect::None {
            let spin = current.effect == IconEffect::Spin;
            rows.push(self.animation_slider(
                (card.strength_row, card.strength_slider),
                t,
                animations_enabled,
                loc::t(strength_label_key(current.effect)).to_owned(),
                current.strength,
                current.effect.strength_limits(),
                // Spin counts whole turns.
                if spin { 100 } else { 5 },
                if spin {
                    (current.strength / 100).to_string()
                } else {
                    percent_label(current.strength)
                },
                move |a, v| event(a).strength = v,
                cx,
            ));
            rows.push(self.animation_slider(
                (card.duration_row, card.duration_slider),
                t,
                animations_enabled,
                loc::t(loc::Key::AnimDuration).to_owned(),
                current.duration_ms,
                limits::EVENT_DURATION_MS,
                20,
                millis_label(current.duration_ms),
                move |a, v| event(a).duration_ms = v,
                cx,
            ));
            let loops = is_mouseover && animations.mouseover_loops;
            if is_mouseover {
                let switch = self.bool_switch_with_state(
                    "sw-anim-hover-loop",
                    t,
                    animations_enabled,
                    BoolSwitchBinding::Field {
                        checked: loops,
                        field: |s| &mut s.icon_animations.mouseover_loops,
                    },
                    cx,
                );
                rows.push(self.setting_row(
                    Some("AnimMouseoverLoop"),
                    t,
                    Some("\u{E8EE}"),
                    loc::t(loc::Key::AnimLoop),
                    None,
                    switch,
                    SettingRowLayout::Inline,
                ));
            }
            // A looping effect has no repeat count.
            if !loops {
                let (min, max) = limits::REPEAT;
                let stepper = self.number_stepper_with_state(
                    card.repeat_stepper,
                    t,
                    animations_enabled,
                    current.repeat,
                    min,
                    max,
                    move |s| {
                        let mut animations = s.icon_animations;
                        event(&mut animations).repeat
                    },
                    move |s, v| event(&mut s.icon_animations).repeat = v,
                    cx,
                );
                rows.push(self.setting_row(
                    Some(card.repeat_row),
                    t,
                    Some("\u{E8EE}"),
                    loc::t(loc::Key::AnimRepeat),
                    None,
                    stepper,
                    SettingRowLayout::Inline,
                ));
            }
        }
        setting_section(loc::t(card.title_key), rows)
    }

    fn appear_card(
        &self,
        t: &UiTheme,
        animations_enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.settings.icon_animations.sanitized().appear;
        let picker = self.enum_dropdown_with_state(
            "anim-appear-effect",
            t,
            animations_enabled,
            vec![
                (loc::t(loc::Key::AnimEffectGrowRise), AppearEffect::GrowRise),
                (loc::t(loc::Key::AnimEffectFade), AppearEffect::Fade),
                (loc::t(loc::Key::AnimEffectPop), AppearEffect::Pop),
                (loc::t(loc::Key::AnimEffectSpin), AppearEffect::Spin),
                (loc::t(loc::Key::AnimEffectNone), AppearEffect::None),
            ],
            current.effect,
            |this, effect, cx| {
                this.settings.icon_animations.appear.effect = effect;
                this.auto_save(cx);
            },
            cx,
        );
        let mut rows = vec![self.setting_row(
            Some("AnimAppearEffect"),
            t,
            Some("\u{E945}"),
            loc::t(loc::Key::AnimEffect),
            None,
            picker,
            SettingRowLayout::Inline,
        )];
        // A plain fade has no strength to adjust.
        if !matches!(current.effect, AppearEffect::None | AppearEffect::Fade) {
            rows.push(self.animation_slider(
                ("AnimAppearStrength", "anim-appear-strength"),
                t,
                animations_enabled,
                loc::t(loc::Key::AnimStrength).to_owned(),
                current.strength,
                limits::STRENGTH,
                5,
                percent_label(current.strength),
                |a, v| a.appear.strength = v,
                cx,
            ));
        }
        if current.effect != AppearEffect::None {
            rows.push(self.animation_slider(
                ("AnimAppearDuration", "anim-appear-duration"),
                t,
                animations_enabled,
                loc::t(loc::Key::AnimDuration).to_owned(),
                current.duration_ms,
                limits::TRANSITION_DURATION_MS,
                20,
                millis_label(current.duration_ms),
                |a, v| a.appear.duration_ms = v,
                cx,
            ));
        }
        setting_section(loc::t(loc::Key::AnimAppearSection), rows)
    }

    fn vanish_card(
        &self,
        t: &UiTheme,
        animations_enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.settings.icon_animations.sanitized().vanish;
        let picker = self.enum_dropdown_with_state(
            "anim-vanish-effect",
            t,
            animations_enabled,
            vec![
                (
                    loc::t(loc::Key::AnimEffectShrinkFade),
                    VanishEffect::ShrinkFade,
                ),
                (loc::t(loc::Key::AnimEffectFade), VanishEffect::Fade),
                (loc::t(loc::Key::AnimEffectDrop), VanishEffect::Drop),
                (loc::t(loc::Key::AnimEffectSpin), VanishEffect::Spin),
                (loc::t(loc::Key::AnimEffectNone), VanishEffect::None),
            ],
            current.effect,
            |this, effect, cx| {
                this.settings.icon_animations.vanish.effect = effect;
                this.auto_save(cx);
            },
            cx,
        );
        let mut rows = vec![self.setting_row(
            Some("AnimVanishEffect"),
            t,
            Some("\u{E945}"),
            loc::t(loc::Key::AnimEffect),
            None,
            picker,
            SettingRowLayout::Inline,
        )];
        // Fade and Spin have nothing that strength would change.
        if matches!(
            current.effect,
            VanishEffect::ShrinkFade | VanishEffect::Drop
        ) {
            rows.push(self.animation_slider(
                ("AnimVanishStrength", "anim-vanish-strength"),
                t,
                animations_enabled,
                loc::t(loc::Key::AnimDistance).to_owned(),
                current.strength,
                limits::STRENGTH,
                5,
                percent_label(current.strength),
                |a, v| a.vanish.strength = v,
                cx,
            ));
        }
        if current.effect != VanishEffect::None {
            rows.push(self.animation_slider(
                ("AnimVanishDuration", "anim-vanish-duration"),
                t,
                animations_enabled,
                loc::t(loc::Key::AnimDuration).to_owned(),
                current.duration_ms,
                limits::TRANSITION_DURATION_MS,
                20,
                millis_label(current.duration_ms),
                |a, v| a.vanish.duration_ms = v,
                cx,
            ));
        }
        setting_section(loc::t(loc::Key::AnimVanishSection), rows)
    }

    /// The Alt+Tab switcher rows: the opt-in toggle, style picker, and window scope.
    fn alt_tab_rows(&self, t: &UiTheme, cx: &mut Context<Self>) -> [AnyElement; 3] {
        let s = loc::t(AltTabAnimStrings::BUNDLE);
        let active = self.settings.alt_tab_style;
        let options: Vec<DropdownOption> = AltTabStyle::ALL
            .into_iter()
            .map(|style| {
                let entity = cx.entity().downgrade();
                DropdownOption {
                    label: SharedString::from(loc::t(style.locale_key())),
                    flag_path: None,
                    glyph: None,
                    selected: active == style,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.settings.alt_tab_style = style;
                            this.auto_save(cx);
                        });
                    }),
                }
            })
            .collect();
        let active_scope = self.settings.alt_tab_window_scope;
        let scope_options: Vec<DropdownOption> = AltTabWindowScope::ALL
            .into_iter()
            .map(|scope| {
                let entity = cx.entity().downgrade();
                DropdownOption {
                    label: SharedString::from(loc::t(scope.locale_key())),
                    flag_path: None,
                    glyph: None,
                    selected: active_scope == scope,
                    on_select: std::rc::Rc::new(move |_win, app| {
                        let _ = entity.update(app, |this, cx| {
                            this.open_dropdown = None;
                            this.settings.alt_tab_window_scope = scope;
                            this.auto_save(cx);
                        });
                    }),
                }
            })
            .collect();
        [
            self.setting_row(
                Some("Settings3dAltTab"),
                t,
                Some("\u{E7C4}"),
                s.enable_3d_alt_tab,
                Some(s.enable_3d_alt_tab_desc.into()),
                self.bool_switch(
                    "sw-3d-alt-tab",
                    t,
                    BoolSwitchBinding::Field {
                        checked: self.settings.enable_3d_alt_tab,
                        field: |s| &mut s.enable_3d_alt_tab,
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("SettingsAltTabStyle"),
                t,
                Some("\u{E8A9}"),
                s.alt_tab_style,
                Some(s.alt_tab_style_desc.into()),
                self.make_dropdown("prefs-alt-tab-style", t, options, cx),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("SettingsAltTabScope"),
                t,
                Some("\u{E8A9}"),
                s.alt_tab_scope,
                Some(s.alt_tab_scope_desc.into()),
                self.make_dropdown("prefs-alt-tab-scope", t, scope_options, cx),
                SettingRowLayout::Inline,
            ),
        ]
    }

    pub(crate) fn render_animations(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let enabled = self.settings.animations_enabled;
        let [alt_tab_switch, alt_tab_style, alt_tab_scope] = self.alt_tab_rows(t, cx);
        let master = setting_section(
            loc::t(loc::Key::Animations),
            vec![
                self.setting_row(
                    Some("AnimMasterSwitch"),
                    t,
                    Some("\u{E945}"),
                    loc::t(loc::Key::Animations),
                    None,
                    self.bool_switch(
                        "sw-anim-master",
                        t,
                        BoolSwitchBinding::Field {
                            checked: enabled,
                            field: |s| &mut s.animations_enabled,
                        },
                        cx,
                    ),
                    SettingRowLayout::Inline,
                ),
                {
                    let os_animations = win32::client_area_animations_enabled();
                    let genie_disabled = !enabled || !os_animations;
                    let genie_reason = if !enabled {
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::Animations)),
                        )
                    } else {
                        loc::t(loc::Key::DisabledReasonWindowsAnimationsOff).to_owned()
                    };
                    disabled_hint_with_state(
                        SharedString::from("hint-animations-1"),
                        t,
                        genie_disabled,
                        genie_reason,
                        |enabled, cx| {
                            self.setting_row(
                                Some("AnimGenieEffect"),
                                t,
                                Some("\u{E945}"),
                                loc::t(loc::Key::AnimGenieEffect),
                                None,
                                self.bool_switch_with_state(
                                    "sw-anim-genie",
                                    t,
                                    enabled,
                                    BoolSwitchBinding::Field {
                                        checked: self.settings.genie_effect,
                                        field: |s| &mut s.genie_effect,
                                    },
                                    cx,
                                ),
                                SettingRowLayout::Inline,
                            )
                        },
                        self.disabled_hint_state(),
                        cx,
                    )
                    .into_any_element()
                },
                {
                    let max_hz = win32::max_connected_refresh_hz().max(15);
                    let max_step = (max_hz - 15 + 1) as usize;
                    // Single FPS authority: `animation_fps`. A legacy
                    // `animation_fps_cap` folds into the displayed effective
                    // rate (the lower of the two) until the first edit, which
                    // clears the cap so no hidden clamp survives.
                    let effective_fps =
                        match (self.settings.animation_fps, self.settings.animation_fps_cap) {
                            (Some(fps), cap) if cap > 0 => Some(fps.min(cap as u32)),
                            (Some(fps), _) => Some(fps),
                            (None, cap) if cap > 0 => Some(cap as u32),
                            (None, _) => None,
                        };
                    let current_step = match effective_fps {
                        Some(fps) => (fps.clamp(15, max_hz) - 15) as usize,
                        None => max_step,
                    };
                    let fps_label = match effective_fps {
                        Some(fps) => loc::t(
                            loc::Key::AnimationFpsValue.arg(&fps.clamp(15, max_hz).to_string()),
                        ),
                        None => loc::t(
                            loc::Key::AnimationFpsAutoWithCap
                                .args(&[loc::t(loc::Key::AnimationFpsAuto), &max_hz.to_string()]),
                        ),
                    };
                    disabled_hint_with_state(
                        SharedString::from("hint-animations-fps"),
                        t,
                        !enabled,
                        loc::t(
                            loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::Animations)),
                        ),
                        |enabled, cx| {
                            self.setting_row(
                                Some("AnimationFps"),
                                t,
                                Some("\u{EC4A}"),
                                loc::t(loc::Key::AnimationFps),
                                None,
                                self.setting_slider_with_state(
                                    "anim-fps",
                                    t,
                                    enabled,
                                    current_step as f32 / max_step.max(1) as f32,
                                    max_step + 1,
                                    fps_label,
                                    move |this, i, _, cx| {
                                        let next = if i >= max_step {
                                            None
                                        } else {
                                            Some((15 + i as u32).min(max_hz))
                                        };
                                        if this.settings.animation_fps != next
                                            || this.settings.animation_fps_cap != 0
                                        {
                                            this.settings.animation_fps = next;
                                            this.settings.animation_fps_cap = 0;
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
                    .into_any_element()
                },
                self.setting_row(
                    Some("AnimResetAll"),
                    t,
                    Some("\u{E72C}"),
                    loc::t(loc::Key::AnimResetAll),
                    None,
                    button(
                        "btn-reset-animations",
                        t,
                        loc::t(loc::Key::Reset),
                        ButtonVariant::Secondary,
                        cx.listener(|this, _, _, cx| {
                            this.settings.icon_animations = IconAnimationSettings::default();
                            this.settings.genie_effect = false;
                            this.auto_save(cx);
                        }),
                    ),
                    SettingRowLayout::Inline,
                ),
                alt_tab_switch,
                alt_tab_style,
                alt_tab_scope,
            ],
        );

        let mut cards = vec![
            self.magnification_card(t, enabled, cx),
            self.press_card(t, enabled, cx),
        ];
        for card in &EVENT_CARDS {
            cards.push(self.event_card(card, t, enabled, cx));
        }
        cards.push(self.appear_card(t, enabled, cx));
        cards.push(self.vanish_card(t, enabled, cx));

        std::iter::once(master)
            .chain(cards.into_iter().enumerate().map(|(index, card)| {
                disabled_hint_with_state(
                    SharedString::from(format!("hint-animations-card-{index}")),
                    t,
                    !enabled,
                    loc::t(loc::Key::DisabledReasonEnableAbove.arg(loc::t(loc::Key::Animations))),
                    |_enabled, _cx| card,
                    self.disabled_hint_state(),
                    cx,
                )
                .into_any_element()
            }))
            .collect()
    }
}
