// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
use plainui::components::{Button, ButtonSize, ButtonVariant as PlainButtonVariant};

use crate::components::setting_section;
use crate::*;
use opentaskbar_core::settings::{MAX_ICON_PADDING, MIN_ICON_PADDING, dock_metrics};
use opentaskbar_ui::layout;

/// Configured end padding, clamped to `0..=CONTENT_EDGE_PAD_MAX_DIPS`;
/// [`CONTENT_EDGE_PAD_DIPS`] when unset (mirrors the dock layout helper).
fn configured_edge_pad(settings: &DockSettings) -> i64 {
    opentaskbar_widgets_ui::setting_i64(
        settings,
        opentaskbar_ui::layout::CONTENT_EDGE_PAD_SETTING,
        opentaskbar_ui::layout::CONTENT_EDGE_PAD_DIPS as i64,
    )
    .clamp(0, opentaskbar_ui::layout::CONTENT_EDGE_PAD_MAX_DIPS)
}

/// `(first percent, step count)` of a one-percent-per-step slider over a ratio range.
pub(super) fn percent_slider_range(min: f64, max: f64) -> (i32, usize) {
    let first = (min * 100.0).round() as i32;
    let last = (max * 100.0).round() as i32;
    (first, (last - first) as usize + 1)
}

impl SettingsView {
    pub(crate) fn render_dock(&self, t: &UiTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let align_dd = self.enum_dropdown(
            "dock-align",
            t,
            vec![
                (loc::t(loc::Key::Left), DockPosition::Left),
                (loc::t(loc::Key::Center), DockPosition::Center),
                (loc::t(loc::Key::Right), DockPosition::Right),
            ],
            self.settings.position,
            |this, pos, cx| {
                this.settings.position = pos;
                this.settings.clear_all_display_dock_horizontal_ratios();
                this.auto_save(cx);
            },
            cx,
        );
        let size_dd = self.enum_dropdown(
            "dock-size",
            t,
            vec![
                (loc::t(loc::Key::SizeExtraSmall), DockSize::ExtraSmall),
                (loc::t(loc::Key::SizeSmall), DockSize::Small),
                (loc::t(loc::Key::SizeCompact), DockSize::Compact),
                (loc::t(loc::Key::SizeMedium), DockSize::Medium),
                (loc::t(loc::Key::SizeLarge), DockSize::Large),
                (loc::t(loc::Key::SizeExtraLarge), DockSize::ExtraLarge),
            ],
            self.settings.size,
            |this, sz, cx| {
                this.settings.size = sz;
                let_size_controls_set_height(&mut this.settings);
                this.auto_save(cx);
            },
            cx,
        );
        let autohide_dd = self.enum_dropdown(
            "dock-autohide",
            t,
            vec![
                (loc::t(loc::Key::HotkeyDisabled), AutoHideMode::Disabled),
                (loc::t(loc::Key::AutoHideSmart), AutoHideMode::Smart),
                (loc::t(loc::Key::AutoHideAlways), AutoHideMode::Always),
            ],
            self.settings.auto_hide,
            |this, mode, cx| {
                this.settings.auto_hide = mode;
                this.auto_save(cx);
            },
            cx,
        );
        let start_placement_dd = self.enum_dropdown(
            "start-placement",
            t,
            vec![
                (
                    loc::t(loc::Key::PlacementStart),
                    StartButtonPlacement::Start,
                ),
                (loc::t(loc::Key::PlacementEnd), StartButtonPlacement::End),
                (
                    loc::t(loc::Key::PlacementHidden),
                    StartButtonPlacement::Hidden,
                ),
                (
                    loc::t(loc::Key::PlacementInWidgets),
                    StartButtonPlacement::InWidgets,
                ),
            ],
            self.settings.start_placement,
            |this, placement, cx| {
                this.settings.start_placement = placement;
                this.auto_save(cx);
            },
            cx,
        );

        let scale_pct = (self.settings.dock_scale * 100.0).round() as i32;
        let icon_scale_pct = (self.settings.dock_icon_scale * 100.0).round() as i32;
        // Percent sliders with one step per percent.
        let (scale_min, scale_steps) =
            percent_slider_range(dock_metrics::MIN_DOCK_SCALE, dock_metrics::MAX_DOCK_SCALE);
        let (icon_min, icon_steps) =
            percent_slider_range(dock_metrics::MIN_ICON_SCALE, dock_metrics::MAX_ICON_SCALE);
        let width_label = self.settings.dock_custom_width_dips.map_or_else(
            || loc::t(loc::Key::DockWidthAuto).to_owned(),
            |w| {
                loc::t(
                    loc::Key::DockWidthPixelsValue
                        .args(&[loc::t(loc::Key::DockWidthPixels), &format!("{w:.0}")]),
                )
            },
        );

        // Runtime layout modes (fields). These feed `dock::apply_runtime_settings`
        // through the saved `DockSettings`, so no dock restart is needed.
        let content_align = self.enum_dropdown(
            "dock-content-align",
            t,
            vec![
                (
                    loc::t(loc::Key::ContentAlignStart),
                    DockContentAlignment::Left,
                ),
                (
                    loc::t(loc::Key::ContentAlignCenter),
                    DockContentAlignment::Center,
                ),
                (
                    loc::t(loc::Key::ContentAlignEnd),
                    DockContentAlignment::Right,
                ),
                (
                    loc::t(loc::Key::ContentAlignSplit),
                    DockContentAlignment::Split,
                ),
            ],
            self.settings.content_alignment,
            |this, value, cx| {
                this.settings.content_alignment = value;
                this.auto_save(cx);
            },
            cx,
        );
        let width_mode = self.enum_dropdown(
            "dock-width-mode",
            t,
            vec![
                (loc::t(loc::Key::UnitAuto), DockWidthMode::Auto),
                (loc::t(loc::Key::UnitPixels), DockWidthMode::Pixels),
                (loc::t(loc::Key::UnitPercent), DockWidthMode::Percent),
                (loc::t(loc::Key::DockWidthFill), DockWidthMode::Fill),
            ],
            self.settings.dock_width_mode,
            |this, value, cx| {
                this.settings.dock_width_mode = value;
                this.auto_save(cx);
            },
            cx,
        );
        let height_mode = self.enum_dropdown(
            "dock-height-mode",
            t,
            vec![
                (loc::t(loc::Key::UnitAuto), DockHeightMode::Auto),
                (loc::t(loc::Key::UnitPixels), DockHeightMode::Pixels),
                (loc::t(loc::Key::UnitPercent), DockHeightMode::Percent),
                (loc::t(loc::Key::DockHeightFill), DockHeightMode::Fill),
            ],
            self.settings.dock_height_mode,
            |this, value, cx| {
                this.settings.dock_height_mode = value;
                this.auto_save(cx);
            },
            cx,
        );
        let top_gap_unit = self.enum_dropdown(
            "dock-top-gap-unit",
            t,
            vec![
                (loc::t(loc::Key::UnitPixels), DockGapUnit::Pixels),
                (loc::t(loc::Key::UnitPercent), DockGapUnit::Percent),
            ],
            self.settings.dock_top_gap_unit,
            |this, value, cx| {
                this.settings.dock_top_gap_unit = value;
                this.auto_save(cx);
            },
            cx,
        );
        let width_value_label = match self.settings.dock_width_mode {
            DockWidthMode::Pixels => loc::t(loc::Key::DockWidthPixels),
            DockWidthMode::Percent => loc::t(loc::Key::DockWidthPercent),
            _ => loc::t(loc::Key::DockWidthMode),
        };
        let (width_min, width_max, width_step) =
            dock_width_stepper_bounds(self.settings.dock_width_mode);
        let width_value = self.number_stepper_with_suffix(
            "dock-width-value",
            t,
            match self.settings.dock_width_mode {
                DockWidthMode::Percent => self.settings.dock_width_percent,
                _ => self.settings.dock_width_pixels,
            },
            unit_suffix(self.settings.dock_width_mode == DockWidthMode::Percent),
            width_min,
            width_max,
            width_step,
            |s| {
                if s.dock_width_mode == DockWidthMode::Percent {
                    s.dock_width_percent
                } else {
                    s.dock_width_pixels
                }
            },
            |s, value| {
                if s.dock_width_mode == DockWidthMode::Percent {
                    s.dock_width_percent = value;
                } else {
                    s.dock_width_pixels = value;
                }
            },
            cx,
        );
        let height_value_label = match self.settings.dock_height_mode {
            DockHeightMode::Pixels => loc::t(loc::Key::DockHeightPixels),
            DockHeightMode::Percent => loc::t(loc::Key::DockHeightPercent),
            _ => loc::t(loc::Key::DockHeightMode),
        };
        let (height_min, height_max, height_step) =
            dock_height_stepper_bounds(self.settings.dock_height_mode);
        let height_value = self.number_stepper_with_suffix(
            "dock-height-value",
            t,
            match self.settings.dock_height_mode {
                DockHeightMode::Percent => self.settings.dock_height_percent,
                _ => self.settings.dock_height_pixels,
            },
            unit_suffix(self.settings.dock_height_mode == DockHeightMode::Percent),
            height_min,
            height_max,
            height_step,
            |s| {
                if s.dock_height_mode == DockHeightMode::Percent {
                    s.dock_height_percent
                } else {
                    s.dock_height_pixels
                }
            },
            |s, value| {
                if s.dock_height_mode == DockHeightMode::Percent {
                    s.dock_height_percent = value;
                } else {
                    s.dock_height_pixels = value;
                }
            },
            cx,
        );
        let (top_gap_min, top_gap_max, top_gap_step) =
            dock_top_gap_stepper_bounds(self.settings.dock_top_gap_unit);
        // Top gap is a slider like the bottom gap: both are the same "space
        // from the screen edge" concept, so they share one control; only the
        // unit dropdown above switches pixel/percent interpretation.
        let top_gap_steps = ((top_gap_max - top_gap_min) / top_gap_step + 1) as usize;
        let top_gap_current = match self.settings.dock_top_gap_unit {
            DockGapUnit::Percent => self.settings.dock_top_gap_percent,
            DockGapUnit::Pixels | DockGapUnit::Unknown => self.settings.dock_top_gap_pixels,
        };
        let top_gap_label = if self.settings.dock_top_gap_unit == DockGapUnit::Percent {
            loc::t(loc::Key::Percent.arg(&top_gap_current.to_string()))
        } else {
            loc::t(loc::Key::PixelsValue.arg(&top_gap_current.to_string()))
        };
        let top_gap_value = self.setting_slider(
            "dock-top-gap-value",
            t,
            (top_gap_current - top_gap_min) as f32 / (top_gap_max - top_gap_min) as f32,
            top_gap_steps,
            top_gap_label,
            move |this, i, _, cx| {
                let next = top_gap_min + i as i32 * top_gap_step;
                let changed = match this.settings.dock_top_gap_unit {
                    DockGapUnit::Percent => this.settings.dock_top_gap_percent != next,
                    DockGapUnit::Pixels | DockGapUnit::Unknown => {
                        this.settings.dock_top_gap_pixels != next
                    }
                };
                if changed {
                    match this.settings.dock_top_gap_unit {
                        DockGapUnit::Percent => this.settings.dock_top_gap_percent = next,
                        DockGapUnit::Pixels | DockGapUnit::Unknown => {
                            this.settings.dock_top_gap_pixels = next;
                        }
                    }
                    this.live_save(cx);
                }
            },
            cx,
        );

        // Auto/Fill sizes are computed by the dock, so their numeric steppers are hidden.
        let mut size_rows: Vec<AnyElement> = Vec::new();
        let mut spacing_rows: Vec<AnyElement> = Vec::new();
        let mut position_rows = vec![
            self.setting_row(
                Some("DockAlignment"),
                t,
                Some("\u{E8E3}"),
                loc::t(loc::Key::DockAlignment),
                None,
                align_dd,
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("ContentAlignment"),
                t,
                Some("\u{E8E3}"),
                loc::t(loc::Key::ContentAlignment),
                None,
                content_align,
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("DockWidthMode"),
                t,
                Some(DOCK_WIDTH_GLYPH),
                loc::t(loc::Key::DockWidthMode),
                None,
                width_mode,
                SettingRowLayout::Inline,
            ),
        ];
        if dock_width_has_value(self.settings.dock_width_mode) {
            position_rows.push(self.setting_row(
                Some("DockWidthValue"),
                t,
                Some(DOCK_WIDTH_GLYPH),
                width_value_label,
                None,
                width_value,
                SettingRowLayout::Inline,
            ));
        }
        position_rows.push(self.setting_row(
            Some("DockHeightMode"),
            t,
            Some(DOCK_HEIGHT_GLYPH),
            loc::t(loc::Key::DockHeightMode),
            None,
            height_mode,
            SettingRowLayout::Inline,
        ));
        if dock_height_has_value(self.settings.dock_height_mode) {
            position_rows.push(self.setting_row(
                Some("DockHeightValue"),
                t,
                Some(DOCK_HEIGHT_GLYPH),
                height_value_label,
                None,
                height_value,
                SettingRowLayout::Inline,
            ));
        }
        // Top spacing only applies to side docks that are not in Fill height mode;
        // hiding it elsewhere avoids showing an inert control on bottom docks.
        if self.settings.edge != opentaskbar_core::settings::DockEdge::Bottom
            && self.settings.dock_height_mode != DockHeightMode::Fill
        {
            spacing_rows.extend([
                self.setting_row(
                    Some("DockTopGap"),
                    t,
                    Some(DOCK_GAP_GLYPH),
                    loc::t(loc::Key::DockTopGapUnit),
                    None,
                    top_gap_unit,
                    SettingRowLayout::Inline,
                ),
                self.setting_row(
                    Some("DockTopGapValue"),
                    t,
                    Some(DOCK_GAP_GLYPH),
                    loc::t(loc::Key::DockTopGap),
                    None,
                    top_gap_value,
                    SettingRowLayout::Inline,
                ),
            ]);
        }
        size_rows.extend([self.setting_row(
            Some("DockSize"),
            t,
            Some("\u{E9A6}"),
            loc::t(loc::Key::DockSize),
            None,
            size_dd,
            SettingRowLayout::Inline,
        )]);
        size_rows.extend([
            self.setting_row(
                Some("DockScale"),
                t,
                Some("\u{E8A3}"),
                loc::t(loc::Key::DockScale),
                None,
                self.setting_slider(
                    "sc",
                    t,
                    (scale_pct - scale_min) as f32 / (scale_steps - 1) as f32,
                    scale_steps,
                    loc::t(loc::Key::Percent.arg(&scale_pct.to_string())),
                    move |this, i, _, cx| {
                        let next = f64::from(scale_min + i as i32) / 100.0;
                        if (this.settings.dock_scale - next).abs() > 0.001 {
                            this.settings.dock_scale = next;
                            let_size_controls_set_height(&mut this.settings);
                            this.live_save(cx);
                        }
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("DockIconScale"),
                t,
                Some("\u{E8A3}"),
                loc::t(loc::Key::DockIconScale),
                None,
                self.setting_slider(
                    "isc",
                    t,
                    (icon_scale_pct - icon_min) as f32 / (icon_steps - 1) as f32,
                    icon_steps,
                    loc::t(loc::Key::Percent.arg(&icon_scale_pct.to_string())),
                    move |this, i, _, cx| {
                        let next = f64::from(icon_min + i as i32) / 100.0;
                        if (this.settings.dock_icon_scale - next).abs() > 0.001 {
                            this.settings.dock_icon_scale = next;
                            this.live_save(cx);
                        }
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
        ]);
        spacing_rows.extend([
            self.setting_row(
                Some("DockBottomGap"),
                t,
                Some(DOCK_GAP_GLYPH),
                loc::t(loc::Key::DockBottomGap),
                None,
                self.setting_slider(
                    "gap",
                    t,
                    self.settings.dock_bottom_gap_pixels as f32 / 32.0,
                    17,
                    loc::t(
                        loc::Key::PixelsValue
                            .arg(&self.settings.dock_bottom_gap_pixels.to_string()),
                    ),
                    |this, i, _, cx| {
                        let next = ((i as i32) * 2).clamp(0, 32);
                        if this.settings.dock_bottom_gap_pixels != next {
                            this.settings.dock_bottom_gap_pixels = next;
                            this.live_save(cx);
                        }
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("DockContentEdgePad"),
                t,
                Some(DOCK_GAP_GLYPH),
                loc::t(loc::Key::DockContentEdgePad),
                None,
                self.setting_slider(
                    "edge-pad",
                    t,
                    configured_edge_pad(&self.settings) as f32
                        / layout::CONTENT_EDGE_PAD_MAX_DIPS as f32,
                    (layout::CONTENT_EDGE_PAD_MAX_DIPS / 2 + 1) as usize,
                    loc::t(
                        loc::Key::PixelsValue.arg(&configured_edge_pad(&self.settings).to_string()),
                    ),
                    |this, i, _, cx| {
                        let next = (i as i64 * 2).clamp(0, layout::CONTENT_EDGE_PAD_MAX_DIPS);
                        if configured_edge_pad(&this.settings) != next {
                            widgets::set_setting(
                                &mut this.settings,
                                layout::CONTENT_EDGE_PAD_SETTING,
                                serde_json::json!(next),
                            );
                            this.live_save(cx);
                        }
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
            self.setting_row(
                Some("DockIconPadding"),
                t,
                Some("\u{E96E}"),
                loc::t(loc::Key::DockIconPadding),
                None,
                self.setting_slider(
                    "pad",
                    t,
                    (self.settings.dock_icon_padding - MIN_ICON_PADDING) as f32
                        / (MAX_ICON_PADDING - MIN_ICON_PADDING) as f32,
                    (MAX_ICON_PADDING - MIN_ICON_PADDING) as usize + 1,
                    loc::t(loc::Key::PixelsValue.arg(&self.settings.dock_icon_padding.to_string())),
                    |this, i, _, cx| {
                        let next =
                            (MIN_ICON_PADDING + i as i32).clamp(MIN_ICON_PADDING, MAX_ICON_PADDING);
                        if this.settings.dock_icon_padding != next {
                            this.settings.dock_icon_padding = next;
                            this.live_save(cx);
                        }
                    },
                    cx,
                ),
                SettingRowLayout::Inline,
            ),
        ]);
        let reset_width_entity = cx.entity().downgrade();
        size_rows.extend([self
            .setting_row(
                None,
                t,
                Some("\u{E72C}"),
                width_label,
                Some(loc::t(loc::Key::SettingDescResetDockWidth).into()),
                Button::with_id("btn-reset-width", loc::t(loc::Key::Reset))
                    .variant(PlainButtonVariant::Secondary)
                    .size(ButtonSize::Md)
                    .style_override(crate::plainui_theme::secondary_button_override(t))
                    .on_click(move |_, _, app| {
                        let _ = reset_width_entity.update(app, |this, cx| {
                            this.settings.dock_custom_width_dips = None;
                            this.auto_save(cx);
                        });
                    }),
                SettingRowLayout::Inline,
            )
            .into_any_element()]);

        vec![
            setting_section(loc::t(loc::Key::SectionDockPosition), position_rows),
            setting_section(loc::t(loc::Key::SectionDockSizeScale), size_rows),
            setting_section(loc::t(loc::Key::SectionDockSpacing), spacing_rows),
            setting_section(
                loc::t(loc::Key::SectionBehavior),
                vec![
                    self.setting_row(
                        Some("AutoHide"),
                        t,
                        Some("\u{ED1A}"),
                        loc::t(loc::Key::AutoHide),
                        None,
                        autohide_dd,
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("PreviewsEnabled"),
                        t,
                        Some("\u{E7C4}"),
                        loc::t(loc::Key::PreviewsEnabled),
                        Some(loc::t(loc::Key::SettingDescPreviewsEnabled).into()),
                        self.bool_switch(
                            "sw-previews",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.previews_enabled,
                                field: |s| &mut s.previews_enabled,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("FocusMode"),
                        t,
                        Some("\u{E708}"),
                        loc::t(loc::Key::FocusMode),
                        None,
                        self.bool_switch(
                            "sw-focus",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.focus_mode,
                                field: |s| &mut s.focus_mode,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("RevealDockOnWinKey"),
                        t,
                        Some("\u{E765}"),
                        loc::t(loc::Key::RevealDockOnWinKey),
                        None,
                        self.bool_switch(
                            "sw-winkey",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.reveal_dock_on_win_key,
                                field: |s| &mut s.reveal_dock_on_win_key,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("RevealDockOnAttention"),
                        t,
                        Some("\u{EA8F}"),
                        loc::t(loc::Key::RevealDockOnAttention),
                        None,
                        self.bool_switch(
                            "sw-attention-reveal",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.reveal_dock_on_attention,
                                field: |s| &mut s.reveal_dock_on_attention,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                ],
            ),
            setting_section(loc::t(loc::Key::SectionInteractions), {
                let mut interactions_rows: Vec<AnyElement> = vec![
                    self.setting_row(
                        Some("ShowStartButton"),
                        t,
                        Some("\u{E8A9}"),
                        loc::t(loc::Key::ShowStartButton),
                        None,
                        self.bool_switch(
                            "sw-start-btn",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.show_start_button,
                                field: |s| &mut s.show_start_button,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("StartPlacement"),
                        t,
                        Some("\u{E7C5}"),
                        loc::t(loc::Key::StartButtonPlacement),
                        None,
                        start_placement_dd,
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("ShowSearchButton"),
                        t,
                        Some("\u{E721}"),
                        loc::t(loc::Key::ShowSearchButton),
                        None,
                        self.bool_switch(
                            "sw-search-btn",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.show_search_button,
                                field: |s| &mut s.show_search_button,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("ShowTaskViewButton"),
                        t,
                        Some("\u{E7C4}"),
                        loc::t(loc::Key::ShowTaskViewButton),
                        None,
                        self.bool_switch(
                            "sw-taskview-btn",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.show_task_view_button,
                                field: |s| &mut s.show_task_view_button,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("ShowNotificationCenterButton"),
                        t,
                        Some("\u{EA8F}"),
                        loc::t(loc::Key::ShowNotificationCenterButton),
                        None,
                        self.bool_switch(
                            "sw-notification-center-btn",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.show_notification_center_button,
                                field: |s| &mut s.show_notification_center_button,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("TrayApps"),
                        t,
                        Some("\u{E70E}"),
                        loc::t(loc::Key::TrayApps),
                        None,
                        self.bool_switch(
                            "sw-tray",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.show_tray_button,
                                field: |s| &mut s.show_tray_button,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    // Pinned background apps: icons beside the tray button (OFF)
                    // or only at the top of the tray flyout (ON).
                    self.setting_row(
                        Some("TrayPinsInFlyoutOnly"),
                        t,
                        Some("\u{E718}"),
                        loc::t(loc::Key::TrayPinsInFlyoutOnly),
                        Some(loc::t(loc::Key::SettingDescTrayPinsInFlyoutOnly).into()),
                        self.bool_switch(
                            "sw-tray-pins-flyout-only",
                            t,
                            BoolSwitchBinding::Extra {
                                key: "TrayPinsInFlyoutOnly".into(),
                                default: false,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("RecycleBin"),
                        t,
                        Some("\u{E74D}"),
                        loc::t(loc::Key::RecycleBin),
                        None,
                        self.bool_switch(
                            "sw-bin",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.show_recycle_bin,
                                field: |s| &mut s.show_recycle_bin,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("WidgetShowDesktop"),
                        t,
                        Some("\u{E7F8}"),
                        loc::t(loc::Key::WidgetShowDesktop),
                        None,
                        self.bool_switch(
                            "sw-sd",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.show_desktop_button,
                                field: |s| &mut s.show_desktop_button,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("SettingShowDesktopAllMonitors"),
                        t,
                        Some("\u{E7F4}"),
                        loc::t(loc::Key::SettingShowDesktopAllMonitors),
                        None,
                        self.bool_switch(
                            "sw-sd-all-monitors",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.show_desktop_all_monitors,
                                field: |s| &mut s.show_desktop_all_monitors,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("AppVolumeControl"),
                        t,
                        Some("\u{E767}"),
                        loc::t(loc::Key::AppVolumeControl),
                        None,
                        self.bool_switch(
                            "sw-app-volume",
                            t,
                            BoolSwitchBinding::Field {
                                checked: self.settings.app_volume_control,
                                field: |s| &mut s.app_volume_control,
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                    self.setting_row(
                        Some("MiddleClickAction"),
                        t,
                        Some("\u{E962}"),
                        loc::t(loc::Key::MiddleClickAction),
                        None,
                        self.enum_dropdown(
                            "dock-mclick",
                            t,
                            vec![
                                (
                                    loc::t(loc::Key::MiddleClickNewWindow),
                                    MiddleClickAction::NewWindow,
                                ),
                                (
                                    loc::t(loc::Key::MiddleClickClose),
                                    MiddleClickAction::CloseWindow,
                                ),
                                (
                                    loc::t(loc::Key::MiddleClickNothing),
                                    MiddleClickAction::Nothing,
                                ),
                            ],
                            self.settings.middle_click_action,
                            |this, act, cx| {
                                this.settings.middle_click_action = act;
                                this.auto_save(cx);
                            },
                            cx,
                        ),
                        SettingRowLayout::Inline,
                    ),
                ];
                // The widget-order slot only exists for an in-widgets start button:
                // hiding the row everywhere else removes a control with no visible
                // effect. Kept with the other start-button controls above.
                if self.settings.start_placement == StartButtonPlacement::InWidgets {
                    // Index 2 sits directly below StartPlacement (index 1).
                    interactions_rows.insert(
                        2,
                        self.setting_row(
                            Some("StartWidgetIndex"),
                            t,
                            Some("\u{E9A6}"),
                            loc::t(loc::Key::StartWidgetIndex),
                            None,
                            self.number_stepper(
                                "start-widget-index",
                                t,
                                self.settings.start_widget_index,
                                0,
                                32,
                                |s| s.start_widget_index,
                                |s, v| s.start_widget_index = v,
                                cx,
                            ),
                            SettingRowLayout::Inline,
                        ),
                    );
                }
                interactions_rows
            }),
        ]
    }
}
