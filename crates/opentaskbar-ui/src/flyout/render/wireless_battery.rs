//! Direct2D renderer for the Layout B Wireless & Bluetooth Batteries flyout panel.
//!
//! Renders the pinned header (plus transient refreshing sweep rail), balanced
//! 2-column card grid (with single-device feature and odd-span layouts), inline
//! detail view with 74 DIP hero ring, 3-part earbuds switcher, interactive 24 h
//! history + forecast chart with hover readout, empty state, and undo toast.
//!
//! Color rules:
//! - Emerald green is strictly reserved for `Charging`.
//! - `Normal` devices use the active theme accent (`pal.accent`).
//! - `Low` and `Critical` are always distinguishable without colour (`△` + dashed
//!   warning border vs solid red circle `!` + solid 3 DIP red left bar).

use std::f32::consts::{FRAC_PI_2, TAU};

use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::chip_spec::WirelessChipState;
use crate::flyout::layout::{
    wireless_battery_detail_rects, wireless_battery_grid_layout, wireless_battery_header_rects,
};
use crate::flyout::model::{
    WIRELESS_BATTERY_BACK_ID, WIRELESS_BATTERY_BT_SETTINGS_ID, WIRELESS_BATTERY_BUD_TAB_BASE,
    WIRELESS_BATTERY_CARD_BASE, WIRELESS_BATTERY_DETAIL_HIDE_ID, WIRELESS_BATTERY_EMPTY_ACTION_ID,
    WIRELESS_BATTERY_EMPTY_BT_SETTINGS_ID, WIRELESS_BATTERY_HIDE_BASE, WIRELESS_BATTERY_REFRESH_ID,
    WIRELESS_BATTERY_SETTINGS_ID, WIRELESS_BATTERY_UNDO_HIDE_ID, WirelessBatteryPanelSpec,
    WirelessChartLabels, WirelessFlyoutDevice, WirelessFlyoutEarbudPart, WirelessFlyoutToast,
    WirelessFlyoutView,
};
use crate::flyout::wireless_battery_anim::WirelessBatteryMotion;
use opentaskbar_design::Rgb;
use opentaskbar_design::d2d::{DcD2d, TextAlign, d2d_color as d2d_rgba, d2d_rect};
use opentaskbar_widgets::telemetry::BluetoothDeviceKind;

// 24x24 outline SVG icon paths (rendered crisply with rounded caps/joins).
const PATH_BLUETOOTH: &str = "M7 7 17 17 12 22 12 2 17 7 7 17";
const PATH_MOUSE: &str = "M12 6v4 M12 2a7 7 0 0 1 7 7v6a7 7 0 0 1-14 0V9a7 7 0 0 1 7-7z";
const PATH_KEYBOARD: &str = "M10 8h.01 M12 12h.01 M14 8h.01 M16 12h.01 M18 8h.01 M6 8h.01 M7 16h10 M8 12h.01 M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z";
const PATH_HEADPHONES: &str = "M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3";
const PATH_EARBUDS: &str = "M6 8.5a2.8 2.8 0 1 1 2.8 2.8H7.2v7.2a1.2 1.2 0 0 1-2.4 0v-7.5 M18 8.5a2.8 2.8 0 1 0-2.8 2.8h1.6v7.2a1.2 1.2 0 0 0 2.4 0v-7.5";
const PATH_GAMEPAD: &str = "M6 11h4 M8 9v4 M15 12h.01 M18 10h.01 M17.32 5H6.68a4 4 0 0 0-3.978 3.59c-.006.052-.01.101-.017.152C2.604 9.416 2 14.456 2 16a3 3 0 0 0 3 3c1 0 1.5-.5 2-1l1.414-1.414A2 2 0 0 1 9.828 16h4.344a2 2 0 0 1 1.414.586L17 18c.5.5 1 1 2 1a3 3 0 0 0 3-3c0-1.545-.604-6.584-.685-7.258-.007-.05-.011-.1-.017-.151A4 4 0 0 0 17.32 5z";
const PATH_SPEAKER: &str = "M6 2h12a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z M12 6h.01 M12 10a4 4 0 1 1 0 8 4 4 0 0 1 0-8z";
const PATH_PHONE: &str =
    "M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z M12 18h.01";
const PATH_WATCH: &str =
    "M12 6a6 6 0 1 1 0 12 6 6 0 0 1 0-12z M12 10v2l1 1 M9 6l.5-3.5h5L15 6 M9 18l.5 3.5h5L15 18";
const PATH_REFRESH: &str = "M21 12a9 9 0 1 1-2.64-6.36L21 8 M21 3v5h-5";
const PATH_SETTINGS: &str = "M12 8.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7z M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z";
const PATH_EYE_OFF: &str = "M10.73 5.08A10.4 10.4 0 0 1 12 5c7 0 10 7 10 7a13.1 13.1 0 0 1-1.67 2.68 M6.61 6.61A13.5 13.5 0 0 0 2 12s3 7 10 7a9.7 9.7 0 0 0 5.39-1.61 M2 2l20 20";
const PATH_CHEVRON_LEFT: &str = "M15 18 9 12 15 6";
const PATH_LOW_TRI: &str = "M12 4 21 19.5H3Z M12 10v4.2 M12 16.8h.01";
const PATH_MOON: &str = "M20 14.5A8 8 0 0 1 9.5 4a7.5 7.5 0 1 0 10.5 10.5z";
const PATH_CROSS: &str = "M18 6 6 18 M6 6l12 12";
const PATH_STEPS: &str = "M4 18h3v-4H4z M10.5 18h3v-8h-3z M17 18h3V6h-3z";
const PATH_BOLT_FILL_12: &str = "M7.1 0.8L2.4 6.6h3.2L4.8 11.2l4.8-5.8H6.4l.7-4.6Z";

const fn device_svg_path(kind: BluetoothDeviceKind, is_earbuds: bool) -> &'static str {
    if is_earbuds {
        return PATH_EARBUDS;
    }
    match kind {
        BluetoothDeviceKind::Mouse => PATH_MOUSE,
        BluetoothDeviceKind::Keyboard => PATH_KEYBOARD,
        BluetoothDeviceKind::Headphones => PATH_HEADPHONES,
        BluetoothDeviceKind::Gamepad => PATH_GAMEPAD,
        BluetoothDeviceKind::Speaker => PATH_SPEAKER,
        BluetoothDeviceKind::Phone => PATH_PHONE,
        BluetoothDeviceKind::Watch => PATH_WATCH,
        BluetoothDeviceKind::Generic => PATH_BLUETOOTH,
    }
}

/// Emerald charging color, used STRICTLY for `WirelessChipState::Charging`.
#[inline]
const fn charging_rgb(is_dark: bool) -> Rgb {
    if is_dark {
        (0x34, 0xD3, 0x99)
    } else {
        (0x05, 0x96, 0x69)
    }
}

#[inline]
const fn charging_text_rgb(is_dark: bool) -> Rgb {
    if is_dark {
        (0x4A, 0xDE, 0x80)
    } else {
        (0x04, 0x78, 0x57)
    }
}

#[inline]
const fn danger_solid_bg(is_dark: bool) -> Rgb {
    if is_dark {
        (0xDC, 0x26, 0x26)
    } else {
        (0xB9, 0x1C, 0x1C)
    }
}

#[inline]
fn state_stroke_rgb(
    state: WirelessChipState,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) -> Rgb {
    match state {
        WirelessChipState::Critical => pal.danger,
        WirelessChipState::Low => pal.warning,
        WirelessChipState::Charging => charging_rgb(is_dark),
        WirelessChipState::Normal => pal.accent,
        WirelessChipState::Sleeping | WirelessChipState::Disconnected => pal.text_secondary,
    }
}

#[inline]
fn state_text_rgb(
    state: WirelessChipState,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) -> Rgb {
    match state {
        WirelessChipState::Critical => {
            if is_dark {
                (0xFB, 0x71, 0x85)
            } else {
                (0xB9, 0x1C, 0x1C)
            }
        }
        WirelessChipState::Low => {
            if is_dark {
                (0xFB, 0xBF, 0x24)
            } else {
                (0xB4, 0x53, 0x09)
            }
        }
        WirelessChipState::Charging => charging_text_rgb(is_dark),
        WirelessChipState::Normal => pal.text_primary,
        WirelessChipState::Sleeping | WirelessChipState::Disconnected => pal.text_secondary,
    }
}

/// Paints the pinned header of [`FlyoutBlock::WirelessBatteryPanel`] outside the scroll clip.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_wireless_battery_header(
    d2d: &mut DcD2d,
    panel: &WirelessBatteryPanelSpec,
    motion: Option<&WirelessBatteryMotion>,
    hovered_id: Option<u32>,
    w: i32,
    pad: i32,
    content_w: i32,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) {
    let sf = |v: f32| v * dpi;
    let hdr = wireless_battery_header_rects(panel, pad, content_w, dpi);
    let text_fg = d2d_rgba(pal.text_primary, 1.0);
    let sub_fg = d2d_rgba(pal.text_secondary, 1.0);
    let accent_rgb = pal.accent;

    // 1. Top 2 px refreshing sweep rail (strictly visible only while refreshing).
    if panel.refreshing {
        let wf = w as f32;
        let rail_h = sf(2.0).max(2.0);
        let phase = motion.map_or(0.35, |m| m.refresh_phase);
        let bar_w = wf * 0.42;
        let start_x = -bar_w + (wf + bar_w * 2.0) * phase;
        let factory_target = d2d.target();
        // SAFETY: linear gradient brush created and used on the active render target.
        unsafe {
            if let Ok(stops) = factory_target.CreateGradientStopCollection(
                &[
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: d2d_rgba(accent_rgb, 0.0),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.5,
                        color: d2d_rgba(accent_rgb, 0.95),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: d2d_rgba(accent_rgb, 0.0),
                    },
                ],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            ) && let Ok(brush) = factory_target.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: start_x, Y: 0.0 },
                    endPoint: Vector2 {
                        X: start_x + bar_w,
                        Y: 0.0,
                    },
                },
                None,
                &stops,
            ) {
                let rc = d2d_rect(0.0, 0.0, wf, rail_h);
                factory_target.FillRectangle(&rc, &brush);
            }
        }
    }

    // 2. Left header area: Grid (Bluetooth button + title + pill) vs Detail (Back button).
    match panel.view {
        WirelessFlyoutView::Grid => {
            let bt_hot = motion.map_or(
                f32::from(hovered_id == Some(WIRELESS_BATTERY_BT_SETTINGS_ID)),
                |m| m.hdr_hover[0].value,
            );
            if bt_hot > 0.01 {
                d2d.fill_rrect(
                    hdr.bt_settings_btn.left as f32,
                    hdr.bt_settings_btn.top as f32,
                    hdr.bt_settings_btn.right as f32,
                    hdr.bt_settings_btn.bottom as f32,
                    sf(7.0),
                    d2d_rgba(pal.hover, bt_hot.clamp(0.0, 1.0)),
                );
            }
            let ico_sz = sf(15.0);
            let ico_cx = (hdr.bt_settings_btn.left + hdr.bt_settings_btn.right) as f32 * 0.5;
            let ico_cy = (hdr.bt_settings_btn.top + hdr.bt_settings_btn.bottom) as f32 * 0.5;
            d2d.draw_svg_stroke_24(
                PATH_BLUETOOTH,
                d2d_rect(
                    ico_cx - ico_sz * 0.5,
                    ico_cy - ico_sz * 0.5,
                    ico_cx + ico_sz * 0.5,
                    ico_cy + ico_sz * 0.5,
                ),
                accent_rgb,
                1.0,
                2.0,
            );

            let pill_text = if panel.refreshing {
                panel.refreshing_label.as_str()
            } else {
                panel.header_pill.as_str()
            };
            let pill_w = if pill_text.is_empty() {
                0.0
            } else {
                (d2d.measure_text_width(pill_text, sf(10.5), DWRITE_FONT_WEIGHT_SEMI_BOLD, false)
                    + sf(14.0))
                .min((hdr.actions_left - hdr.title_left) as f32 * 0.52)
            };
            let title_w_raw = d2d.measure_text_width(
                &panel.header_title,
                sf(13.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                false,
            );
            let max_title_w = ((hdr.actions_left - hdr.title_left) as f32
                - if pill_w > 0.0 {
                    pill_w + sf(12.0)
                } else {
                    sf(6.0)
                })
            .max(sf(40.0));
            let title_w = (title_w_raw.ceil() + sf(2.0)).min(max_title_w);
            d2d.draw_text(
                &panel.header_title,
                d2d_rect(
                    hdr.title_left as f32,
                    hdr.header_rect.top as f32,
                    hdr.title_left as f32 + title_w,
                    hdr.header_rect.bottom as f32,
                ),
                sf(13.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Left,
                text_fg,
                false,
            );
            if pill_w > 0.0 {
                let pill_l = hdr.title_left as f32 + title_w + sf(7.0);
                let pill_r = (pill_l + pill_w).min(hdr.actions_left as f32 - sf(4.0));
                let pill_h = sf(19.0);
                let pill_t = hdr.header_rect.top as f32
                    + ((hdr.header_rect.bottom - hdr.header_rect.top) as f32 - pill_h) * 0.5;
                if pill_r > pill_l + sf(16.0) {
                    let (bg, border, fg) = if panel.refreshing {
                        (
                            d2d_rgba(accent_rgb, if is_dark { 0.16 } else { 0.11 }),
                            d2d_rgba(accent_rgb, if is_dark { 0.40 } else { 0.32 }),
                            d2d_rgba(accent_rgb, 1.0),
                        )
                    } else {
                        (
                            d2d_rgba(pal.text_primary, if is_dark { 0.045 } else { 0.035 }),
                            d2d_rgba(pal.text_primary, if is_dark { 0.08 } else { 0.085 }),
                            sub_fg,
                        )
                    };
                    d2d.fill_rrect_bordered(
                        pill_l,
                        pill_t,
                        pill_r,
                        pill_t + pill_h,
                        pill_h * 0.5,
                        bg,
                        border,
                        1.0,
                    );
                    d2d.draw_text(
                        pill_text,
                        d2d_rect(pill_l, pill_t, pill_r, pill_t + pill_h),
                        sf(10.5),
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        TextAlign::Center,
                        fg,
                        false,
                    );
                }
            }
        }
        WirelessFlyoutView::Detail(_) => {
            let back_hot = motion.map_or(
                f32::from(hovered_id == Some(WIRELESS_BATTERY_BACK_ID)),
                |m| m.hdr_hover[0].value,
            );
            if back_hot > 0.01 {
                d2d.fill_rrect(
                    hdr.back_btn.left as f32,
                    hdr.back_btn.top as f32,
                    hdr.back_btn.right as f32,
                    hdr.back_btn.bottom as f32,
                    sf(7.0),
                    d2d_rgba(pal.hover, back_hot.clamp(0.0, 1.0)),
                );
            }
            let chev_sz = sf(14.0);
            let chev_l = hdr.back_btn.left as f32 + sf(4.0);
            let chev_cy = (hdr.back_btn.top + hdr.back_btn.bottom) as f32 * 0.5;
            d2d.draw_svg_stroke_24(
                PATH_CHEVRON_LEFT,
                d2d_rect(
                    chev_l,
                    chev_cy - chev_sz * 0.5,
                    chev_l + chev_sz,
                    chev_cy + chev_sz * 0.5,
                ),
                pal.text_primary,
                1.0,
                2.1,
            );
            d2d.draw_text(
                &panel.back_label,
                d2d_rect(
                    chev_l + chev_sz + sf(4.0),
                    hdr.back_btn.top as f32,
                    hdr.back_btn.right as f32 - sf(4.0),
                    hdr.back_btn.bottom as f32,
                ),
                sf(13.0),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                TextAlign::Left,
                text_fg,
                false,
            );

            // Detail Hide icon button.
            let hide_hot = motion.map_or(
                f32::from(hovered_id == Some(WIRELESS_BATTERY_DETAIL_HIDE_ID)),
                |m| m.hdr_hover[1].value,
            );
            draw_header_icon_button(
                d2d,
                hdr.detail_hide_btn,
                PATH_EYE_OFF,
                hide_hot,
                0.0,
                false,
                dpi,
                pal,
            );
        }
    }

    // 3. Right action icon buttons: Refresh & Widget Settings.
    let refresh_hot = motion.map_or(
        f32::from(hovered_id == Some(WIRELESS_BATTERY_REFRESH_ID)),
        |m| m.hdr_hover[2].value,
    );
    let refresh_angle = if panel.refreshing {
        motion.map_or(0.0, |m| m.refresh_phase * 360.0)
    } else {
        0.0
    };
    draw_header_icon_button(
        d2d,
        hdr.refresh_btn,
        PATH_REFRESH,
        refresh_hot,
        refresh_angle,
        panel.refreshing,
        dpi,
        pal,
    );

    let settings_hot = motion.map_or(
        f32::from(hovered_id == Some(WIRELESS_BATTERY_SETTINGS_ID)),
        |m| m.hdr_hover[3].value,
    );
    draw_header_icon_button(
        d2d,
        hdr.settings_btn,
        PATH_SETTINGS,
        settings_hot,
        0.0,
        false,
        dpi,
        pal,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_header_icon_button(
    d2d: &DcD2d,
    rect: windows_sys::Win32::Foundation::RECT,
    path: &str,
    hot: f32,
    rotate_deg: f32,
    accent_active: bool,
    dpi: f32,
    pal: &opentaskbar_design::Palette,
) {
    let sf = |v: f32| v * dpi;
    let l = rect.left as f32;
    let t = rect.top as f32;
    let r = rect.right as f32;
    let b = rect.bottom as f32;
    if hot > 0.01 {
        d2d.fill_rrect(
            l,
            t,
            r,
            b,
            sf(7.0),
            d2d_rgba(pal.hover, hot.clamp(0.0, 1.0)),
        );
    }
    let ico = sf(15.0);
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;
    let color = if accent_active {
        pal.accent
    } else if hot > 0.4 {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    let icon_rect = d2d_rect(
        cx - ico * 0.5,
        cy - ico * 0.5,
        cx + ico * 0.5,
        cy + ico * 0.5,
    );
    if rotate_deg.abs() > 0.1 {
        let rad = rotate_deg.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let m = Matrix3x2 {
            M11: cos_a,
            M12: sin_a,
            M21: -sin_a,
            M22: cos_a,
            M31: cx - cx * cos_a + cy * sin_a,
            M32: cy - cx * sin_a - cy * cos_a,
        };
        // SAFETY: transform is restored immediately after drawing the icon.
        unsafe {
            let mut prev = Matrix3x2::identity();
            d2d.target().GetTransform(&raw mut prev);
            d2d.target().SetTransform(&m);
            d2d.draw_svg_stroke_24(path, icon_rect, color, 1.0, 1.85);
            d2d.target().SetTransform(&prev);
        }
    } else {
        d2d.draw_svg_stroke_24(path, icon_rect, color, 1.0, 1.85);
    }
}

/// Paints the scrollable body of [`FlyoutBlock::WirelessBatteryPanel`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_wireless_battery_panel(
    d2d: &mut DcD2d,
    panel: &WirelessBatteryPanelSpec,
    motion: Option<&WirelessBatteryMotion>,
    hovered_id: Option<u32>,
    focused_id: Option<u32>,
    y: i32,
    pad: i32,
    content_w: i32,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) -> i32 {
    let view_t = motion.map_or(1.0, |m| m.view_enter.value.clamp(0.0, 1.0));
    let entering_detail = motion.is_some_and(|m| m.entering_detail);
    let view_slide_y = if view_t < 0.999 {
        let dir = if entering_detail { 8.0 } else { -6.0 };
        dir * dpi * (1.0 - view_t)
    } else {
        0.0
    };
    let refresh_dim = if panel.refreshing { 0.74 } else { 1.0 };
    let body_alpha = (view_t * refresh_dim).clamp(0.0, 1.0);

    match panel.view {
        WirelessFlyoutView::Grid => paint_grid_view(
            d2d,
            panel,
            motion,
            hovered_id,
            focused_id,
            y,
            view_slide_y,
            body_alpha,
            pad,
            content_w,
            dpi,
            is_dark,
            pal,
        ),
        WirelessFlyoutView::Detail(idx) => paint_detail_view(
            d2d,
            panel,
            idx,
            motion,
            hovered_id,
            y,
            view_slide_y,
            body_alpha,
            pad,
            content_w,
            dpi,
            is_dark,
            pal,
        ),
    }
}

/// Paints a gentle 18 DIP bottom scroll fade when 7+ cards extend below the viewport.
pub(crate) fn paint_wireless_scroll_fade(
    d2d: &DcD2d,
    clip_bottom: i32,
    w: i32,
    dpi: f32,
    pal: &opentaskbar_design::Palette,
) {
    let fade_h = 18.0 * dpi;
    let top = clip_bottom as f32 - fade_h;
    let bot = clip_bottom as f32;
    let wf = w as f32;
    let target = d2d.target();
    // SAFETY: linear gradient brush created and drawn on the live render target.
    unsafe {
        if let Ok(stops) = target.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: d2d_rgba(pal.surface, 0.0),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: d2d_rgba(pal.surface, 0.96),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) && let Ok(brush) = target.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: top },
                endPoint: Vector2 { X: 0.0, Y: bot },
            },
            None,
            &stops,
        ) {
            let rc = d2d_rect(0.0, top, wf, bot);
            target.FillRectangle(&rc, &brush);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_grid_view(
    d2d: &mut DcD2d,
    panel: &WirelessBatteryPanelSpec,
    motion: Option<&WirelessBatteryMotion>,
    hovered_id: Option<u32>,
    focused_id: Option<u32>,
    body_top: i32,
    view_slide_y: f32,
    body_alpha: f32,
    pad: i32,
    content_w: i32,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) -> i32 {
    let sf = |v: f32| v * dpi;
    let (cards, empty_btns, toast, total_h) =
        wireless_battery_grid_layout(panel, body_top, pad, content_w, dpi);

    if let Some((primary_rc, bt_rc)) = empty_btns {
        let cx = pad as f32 + content_w as f32 * 0.5;
        let top_f = body_top as f32 + view_slide_y;
        let well_sz = sf(36.0);
        let well_l = cx - well_sz * 0.5;
        let well_t = top_f + sf(18.0);
        d2d.fill_rrect_bordered(
            well_l,
            well_t,
            well_l + well_sz,
            well_t + well_sz,
            sf(10.0),
            d2d_rgba(
                pal.text_primary,
                (if is_dark { 0.045 } else { 0.035 }) * body_alpha,
            ),
            d2d_rgba(
                pal.text_primary,
                (if is_dark { 0.085 } else { 0.09 }) * body_alpha,
            ),
            1.0,
        );
        let ico = sf(18.0);
        d2d.draw_svg_stroke_24(
            PATH_BLUETOOTH,
            d2d_rect(
                cx - ico * 0.5,
                well_t + (well_sz - ico) * 0.5,
                cx + ico * 0.5,
                well_t + (well_sz + ico) * 0.5,
            ),
            pal.text_secondary,
            body_alpha,
            1.9,
        );
        d2d.draw_text(
            &panel.empty_title,
            d2d_rect(
                pad as f32 + sf(8.0),
                top_f + sf(63.0),
                (pad + content_w) as f32 - sf(8.0),
                top_f + sf(84.0),
            ),
            sf(12.5),
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Center,
            d2d_rgba(pal.text_secondary, body_alpha),
            false,
        );

        // Primary action button (Refresh or Restore).
        let p_hot = hovered_id == Some(WIRELESS_BATTERY_EMPTY_ACTION_ID);
        let p_bg = d2d_rgba(
            pal.accent,
            (if p_hot {
                if is_dark { 0.24 } else { 0.16 }
            } else if is_dark {
                0.14
            } else {
                0.10
            }) * body_alpha,
        );
        let p_stroke = d2d_rgba(pal.accent, (if is_dark { 0.42 } else { 0.34 }) * body_alpha);
        let pl = primary_rc.left as f32;
        let pt = primary_rc.top as f32 + view_slide_y;
        let pr = primary_rc.right as f32;
        let pb = primary_rc.bottom as f32 + view_slide_y;
        d2d.fill_rrect_bordered(pl, pt, pr, pb, sf(7.0), p_bg, p_stroke, 1.0);
        let btn_ico = sf(13.0);
        let text_w = d2d.measure_text_width(
            &panel.empty_action_label,
            sf(12.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            false,
        );
        let group_w = btn_ico + sf(6.0) + text_w;
        let gx = (pl + pr - group_w) * 0.5;
        let gy = (pt + pb) * 0.5;
        d2d.draw_svg_stroke_24(
            PATH_REFRESH,
            d2d_rect(gx, gy - btn_ico * 0.5, gx + btn_ico, gy + btn_ico * 0.5),
            pal.accent,
            body_alpha,
            2.0,
        );
        d2d.draw_text(
            &panel.empty_action_label,
            d2d_rect(gx + btn_ico + sf(6.0), pt, pr - sf(6.0), pb),
            sf(12.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Left,
            d2d_rgba(pal.accent, body_alpha),
            false,
        );

        // Secondary subtle button: Windows Bluetooth settings.
        let b_hot = hovered_id == Some(WIRELESS_BATTERY_EMPTY_BT_SETTINGS_ID);
        let bl = bt_rc.left as f32;
        let bt = bt_rc.top as f32 + view_slide_y;
        let br = bt_rc.right as f32;
        let bb = bt_rc.bottom as f32 + view_slide_y;
        d2d.fill_rrect_bordered(
            bl,
            bt,
            br,
            bb,
            sf(7.0),
            d2d_rgba(if b_hot { pal.hover } else { pal.elevated }, body_alpha),
            d2d_rgba(
                pal.border_rgb,
                (if is_dark { 0.85 } else { 1.0 }) * body_alpha,
            ),
            1.0,
        );
        d2d.draw_text(
            &panel.empty_bt_settings_label,
            d2d_rect(bl + sf(6.0), bt, br - sf(6.0), bb),
            sf(11.5),
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Center,
            d2d_rgba(pal.text_secondary, body_alpha),
            false,
        );
    } else {
        for (idx, (dev, layout)) in panel.devices.iter().zip(cards.iter()).enumerate() {
            let reveal = motion.map_or(1.0, |m| m.card_reveal[idx].value.clamp(0.0, 1.0));
            let card_slide = (1.0 - reveal) * sf(6.0) + view_slide_y;
            let state_op = match dev.state {
                WirelessChipState::Sleeping => 0.82,
                WirelessChipState::Disconnected => 0.68,
                _ => 1.0,
            };
            let alpha = (reveal * body_alpha * state_op).clamp(0.0, 1.0);
            if alpha <= 0.01 {
                continue;
            }
            let hover_v = motion.map_or(
                f32::from(
                    hovered_id == Some(WIRELESS_BATTERY_CARD_BASE + idx as u32)
                        || hovered_id == Some(WIRELESS_BATTERY_HIDE_BASE + idx as u32),
                ),
                |m| m.card_hover[idx].value.clamp(0.0, 1.0),
            );
            let press_v = motion.map_or(0.0, |m| m.card_press[idx].value.clamp(0.0, 1.0));
            let hide_vis = motion.map_or(
                f32::from(
                    hovered_id == Some(WIRELESS_BATTERY_CARD_BASE + idx as u32)
                        || hovered_id == Some(WIRELESS_BATTERY_HIDE_BASE + idx as u32)
                        || focused_id == Some(WIRELESS_BATTERY_CARD_BASE + idx as u32)
                        || focused_id == Some(WIRELESS_BATTERY_HIDE_BASE + idx as u32),
                ),
                |m| m.card_hide_hover[idx].value.clamp(0.0, 1.0),
            );
            let hide_hot = hovered_id == Some(WIRELESS_BATTERY_HIDE_BASE + idx as u32);
            let fill_ratio = motion.map_or_else(
                || device_ratio_fallback(dev),
                |m| m.card_fill[idx].value.clamp(0.0, 1.0),
            );
            let sheen = motion.and_then(WirelessBatteryMotion::charging_sheen_progress);

            paint_device_card(
                d2d, dev, layout, card_slide, alpha, hover_v, press_v, hide_vis, hide_hot,
                fill_ratio, motion, sheen, dpi, is_dark, pal,
            );
        }
    }

    if let (Some(toast_spec), Some((toast_rc, undo_rc))) = (&panel.toast, toast) {
        paint_undo_toast(
            d2d,
            toast_spec,
            toast_rc,
            undo_rc,
            view_slide_y,
            body_alpha,
            hovered_id == Some(WIRELESS_BATTERY_UNDO_HIDE_ID),
            dpi,
            is_dark,
            pal,
        );
    }

    total_h
}

#[inline]
fn device_ratio_fallback(dev: &WirelessFlyoutDevice) -> f32 {
    if dev.state == WirelessChipState::Disconnected {
        return 0.0;
    }
    dev.percent
        .map_or(0.0, |p| (f32::from(p.min(100)) / 100.0).max(0.03))
}

#[allow(clippy::too_many_arguments)]
fn paint_device_card(
    d2d: &mut DcD2d,
    dev: &WirelessFlyoutDevice,
    layout: &crate::flyout::layout::WirelessCardLayout,
    slide_y: f32,
    alpha: f32,
    hover_v: f32,
    press_v: f32,
    hide_vis: f32,
    hide_hot: bool,
    fill_ratio: f32,
    motion: Option<&WirelessBatteryMotion>,
    sheen: Option<f32>,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) {
    let sf = |v: f32| v * dpi;
    let inset = press_v * sf(0.8);
    let cl = layout.card.left as f32 + inset;
    let ct = layout.card.top as f32 + slide_y + inset;
    let cr = layout.card.right as f32 - inset;
    let cb = layout.card.bottom as f32 + slide_y - inset;
    let rad = sf(10.0);

    // Card surface + hover wash.
    d2d.fill_rrect(cl, ct, cr, cb, rad, d2d_rgba(pal.elevated, alpha));
    if hover_v > 0.01 {
        d2d.fill_rrect(
            cl,
            ct,
            cr,
            cb,
            rad,
            d2d_rgba(pal.hover, (hover_v * 0.72 * alpha).clamp(0.0, 0.95)),
        );
    }

    // Subtle semantic card border without noisy dashed outlines or heavy left accent bars.
    let card_border = match dev.state {
        WirelessChipState::Critical => {
            d2d_rgba(pal.danger, (if is_dark { 0.48 } else { 0.54 }) * alpha)
        }
        WirelessChipState::Low => {
            d2d_rgba(pal.warning, (if is_dark { 0.48 } else { 0.56 }) * alpha)
        }
        WirelessChipState::Disconnected => d2d_rgba(pal.border_rgb, 0.70 * alpha),
        _ => d2d_rgba(pal.border_rgb, (if is_dark { 0.85 } else { 1.0 }) * alpha),
    };
    d2d.stroke_rrect(cl, ct, cr, cb, rad, card_border, 1.0);

    let pad_l = cl
        + sf(if dev.state == WirelessChipState::Critical {
            12.0
        } else {
            10.0
        });
    let pad_r = cr - sf(10.0);
    let pad_t = ct + sf(10.0);
    let pad_b = cb - sf(9.0);
    let stroke_rgb = state_stroke_rgb(dev.state, is_dark, pal);
    let text_rgb = state_text_rgb(dev.state, is_dark, pal);
    let ico_rgb = match dev.state {
        WirelessChipState::Normal => pal.text_primary,
        _ => text_rgb,
    };

    let active_earbuds = dev.earbuds.as_deref().filter(|_| {
        !matches!(
            dev.state,
            WirelessChipState::Disconnected | WirelessChipState::Sleeping
        )
    });

    if let Some(parts) = active_earbuds {
        // Earbuds card: 3-part top zone (38 DIP) + 31 DIP footer matching single-battery height.
        let (buds_l, buds_r, buds_t, foot_l, foot_r, foot_t) = if layout.is_span {
            let split = pad_l + (pad_r - pad_l) * 0.56;
            (
                pad_l,
                split - sf(8.0),
                ct + ((cb - ct) - sf(38.0)) * 0.5,
                split,
                pad_r,
                ct + ((cb - ct) - sf(32.0)) * 0.5,
            )
        } else {
            (pad_l, pad_r, pad_t, pad_l, pad_r, pad_b - sf(31.0))
        };
        let col_gap = sf(6.0);
        let n = parts.len().clamp(1, 3);
        let col_w = ((buds_r - buds_l - col_gap * (n as f32 - 1.0)) / n as f32).max(sf(24.0));
        for (p_idx, part) in parts.iter().take(3).enumerate() {
            let x0 = buds_l + p_idx as f32 * (col_w + col_gap);
            let x1 = x0 + col_w;
            let lbl_w =
                d2d.measure_text_width(&part.label, sf(9.5), DWRITE_FONT_WEIGHT_MEDIUM, false);
            d2d.draw_text(
                &part.label,
                d2d_rect(x0, buds_t, x1, buds_t + sf(12.0)),
                sf(9.5),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Left,
                d2d_rgba(pal.text_secondary, alpha),
                false,
            );
            if part.state == WirelessChipState::Charging {
                let bx = (x0 + lbl_w + sf(2.5)).min(x1 - sf(8.0));
                d2d.draw_svg_fill(
                    PATH_BOLT_FILL_12,
                    12.0,
                    d2d_rect(bx, buds_t + sf(1.5), bx + sf(8.5), buds_t + sf(10.0)),
                    charging_rgb(is_dark),
                    alpha,
                );
            }
            let p_val_rgb = if part.state == WirelessChipState::Charging {
                charging_text_rgb(is_dark)
            } else {
                state_text_rgb(part.state, is_dark, pal)
            };
            d2d.draw_text(
                &part.percent_text,
                d2d_rect(x0, buds_t + sf(13.0), x1, buds_t + sf(27.0)),
                sf(11.5),
                DWRITE_FONT_WEIGHT_BOLD,
                TextAlign::Left,
                d2d_rgba(p_val_rgb, alpha),
                true,
            );
            let bar_ratio = motion.map_or_else(
                || {
                    if part.state == WirelessChipState::Disconnected {
                        0.0
                    } else {
                        part.percent
                            .map_or(0.0, |p| (f32::from(p.min(100)) / 100.0).max(0.03))
                    }
                },
                |m| m.bud_fill[p_idx].value.clamp(0.0, 1.0),
            );
            draw_linear_bar(
                d2d,
                x0,
                buds_t + sf(31.0),
                x1,
                sf(4.0),
                bar_ratio,
                part.state,
                false,
                alpha,
                sheen.filter(|_| part.state == WirelessChipState::Charging),
                dpi,
                is_dark,
                pal,
            );
        }

        // Earbuds footer with inline earbuds icon.
        let ico_sz = sf(13.0);
        d2d.draw_svg_stroke_24(
            PATH_EARBUDS,
            d2d_rect(
                foot_l,
                foot_t + sf(1.5),
                foot_l + ico_sz,
                foot_t + sf(1.5) + ico_sz,
            ),
            pal.text_secondary,
            alpha,
            1.9,
        );
        d2d.draw_text(
            &dev.name,
            d2d_rect(foot_l + ico_sz + sf(5.0), foot_t, foot_r, foot_t + sf(16.0)),
            sf(12.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Left,
            d2d_rgba(pal.text_primary, alpha),
            false,
        );
        let conn_r = if hide_vis > 0.05 {
            layout.hide_btn.left as f32 - sf(4.0)
        } else {
            foot_r
        };
        d2d.draw_text(
            &dev.conn_short,
            d2d_rect(foot_l, foot_t + sf(17.0), conn_r, foot_t + sf(31.0)),
            sf(10.5),
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Left,
            d2d_rgba(pal.text_secondary, alpha),
            false,
        );
    } else if layout.is_feature {
        // Single-device featured horizontal card using the v0.3.8 BatteryLiquid silhouette.
        let bat_w = sf(52.0);
        let bat_h = sf(26.0);
        let bat_l = pad_l + sf(2.0);
        let bat_t = (ct + cb - bat_h) * 0.5;
        draw_battery_liquid_silhouette(
            d2d,
            bat_l,
            bat_t,
            bat_w,
            bat_h,
            fill_ratio,
            dev.state,
            dev.coarse,
            alpha,
            sheen.filter(|_| dev.state == WirelessChipState::Charging),
            dpi,
            is_dark,
            pal,
        );
        let info_l = bat_l + bat_w + sf(16.0);
        let info_r = pad_r - sf(2.0);
        let pct_w =
            d2d.measure_text_width(&dev.percent_text, sf(22.0), DWRITE_FONT_WEIGHT_BOLD, true)
                + sf(4.0);
        let ico = sf(14.0);
        d2d.draw_svg_stroke_24(
            device_svg_path(dev.kind, dev.earbuds.is_some()),
            d2d_rect(info_l, ct + sf(17.0), info_l + ico, ct + sf(17.0) + ico),
            ico_rgb,
            alpha,
            1.8,
        );
        d2d.draw_text(
            &dev.name,
            d2d_rect(
                info_l + ico + sf(6.0),
                ct + sf(13.0),
                (info_r - pct_w - sf(6.0)).max(info_l + sf(40.0)),
                ct + sf(35.0),
            ),
            sf(13.5),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Left,
            d2d_rgba(pal.text_primary, alpha),
            false,
        );
        d2d.draw_text(
            &dev.percent_text,
            d2d_rect(info_r - pct_w, ct + sf(10.0), info_r, ct + sf(38.0)),
            sf(22.0),
            DWRITE_FONT_WEIGHT_BOLD,
            TextAlign::Right,
            d2d_rgba(text_rgb, alpha),
            true,
        );
        let mut badge_l = info_r;
        if let Some(badge) = dev.state_badge_short.as_deref() {
            let bw = measure_state_tag(d2d, badge, dpi);
            badge_l = info_r - bw;
            draw_state_tag(
                d2d,
                badge_l,
                ct + sf(41.0),
                bw,
                dev.state,
                dev.coarse,
                badge,
                alpha,
                dpi,
                is_dark,
                pal,
            );
        }
        d2d.draw_text(
            &dev.detail_subtitle,
            d2d_rect(
                info_l,
                ct + sf(40.0),
                (badge_l - sf(6.0)).max(info_l + sf(40.0)),
                ct + sf(57.0),
            ),
            sf(11.0),
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Left,
            d2d_rgba(pal.text_secondary, alpha),
            false,
        );
        let conn_r = if hide_vis > 0.05 {
            layout.hide_btn.left as f32 - sf(4.0)
        } else {
            info_r
        };
        d2d.draw_text(
            &dev.conn_full,
            d2d_rect(info_l, ct + sf(61.0), conn_r, ct + sf(77.0)),
            sf(10.5),
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Left,
            d2d_rgba(pal.text_secondary, alpha),
            false,
        );
    } else if layout.is_span {
        // Odd trailing card spanning both columns using the v0.3.8 BatteryLiquid silhouette.
        let bat_w = sf(46.0);
        let bat_h = sf(22.0);
        let bat_l = pad_l;
        let bat_t = (ct + cb - bat_h) * 0.5;
        draw_battery_liquid_silhouette(
            d2d,
            bat_l,
            bat_t,
            bat_w,
            bat_h,
            fill_ratio,
            dev.state,
            dev.coarse,
            alpha,
            sheen.filter(|_| dev.state == WirelessChipState::Charging),
            dpi,
            is_dark,
            pal,
        );
        let info_l = bat_l + bat_w + sf(14.0);
        let info_r = pad_r;
        let pct_w =
            d2d.measure_text_width(&dev.percent_text, sf(17.0), DWRITE_FONT_WEIGHT_BOLD, true)
                + sf(4.0);
        let ico = sf(13.0);
        d2d.draw_svg_stroke_24(
            device_svg_path(dev.kind, dev.earbuds.is_some()),
            d2d_rect(info_l, ct + sf(18.0), info_l + ico, ct + sf(18.0) + ico),
            ico_rgb,
            alpha,
            1.8,
        );
        d2d.draw_text(
            &dev.name,
            d2d_rect(
                info_l + ico + sf(5.0),
                ct + sf(15.0),
                (info_r - pct_w - sf(6.0)).max(info_l + sf(40.0)),
                ct + sf(34.0),
            ),
            sf(12.5),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Left,
            d2d_rgba(pal.text_primary, alpha),
            false,
        );
        d2d.draw_text(
            &dev.percent_text,
            d2d_rect(info_r - pct_w, ct + sf(13.0), info_r, ct + sf(35.0)),
            sf(17.0),
            DWRITE_FONT_WEIGHT_BOLD,
            TextAlign::Right,
            d2d_rgba(text_rgb, alpha),
            true,
        );
        let mut right_edge = if hide_vis > 0.05 {
            layout.hide_btn.left as f32 - sf(4.0)
        } else {
            info_r
        };
        if let Some(badge) = dev.state_badge_short.as_deref() {
            let bw = measure_state_tag(d2d, badge, dpi);
            right_edge -= bw;
            draw_state_tag(
                d2d,
                right_edge,
                ct + sf(42.0),
                bw,
                dev.state,
                dev.coarse,
                badge,
                alpha,
                dpi,
                is_dark,
                pal,
            );
            right_edge -= sf(6.0);
        }
        let sub_text = if dev.estimate_mini.is_empty() {
            dev.conn_full.as_str()
        } else {
            // Render conn_full + dot + estimate_mini without heap allocation in steady state?
            // Use stack formatting only when needed (odd trailing card is at most 1).
            ""
        };
        if sub_text.is_empty() {
            let combined = format!("{} · {}", dev.conn_full, dev.estimate_mini);
            d2d.draw_text(
                &combined,
                d2d_rect(
                    info_l,
                    ct + sf(41.0),
                    right_edge.max(info_l + sf(32.0)),
                    ct + sf(58.0),
                ),
                sf(10.5),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Left,
                d2d_rgba(pal.text_secondary, alpha),
                false,
            );
        } else {
            d2d.draw_text(
                sub_text,
                d2d_rect(
                    info_l,
                    ct + sf(41.0),
                    right_edge.max(info_l + sf(32.0)),
                    ct + sf(58.0),
                ),
                sf(10.5),
                DWRITE_FONT_WEIGHT_NORMAL,
                TextAlign::Left,
                d2d_rgba(pal.text_secondary, alpha),
                false,
            );
        }
    } else {
        // Standard 2-column single-battery card using the v0.3.8 BatteryLiquid silhouette.
        let bat_w = sf(40.0);
        let bat_h = sf(20.0);
        let bat_t = pad_t + sf(9.0);
        draw_battery_liquid_silhouette(
            d2d,
            pad_l,
            bat_t,
            bat_w,
            bat_h,
            fill_ratio,
            dev.state,
            dev.coarse,
            alpha,
            sheen.filter(|_| dev.state == WirelessChipState::Charging),
            dpi,
            is_dark,
            pal,
        );
        let metric_l = pad_l + bat_w + sf(8.0);
        let has_secondary = dev.state_badge_short.is_some() || !dev.estimate_mini.is_empty();
        let pct_t = if has_secondary {
            pad_t + sf(1.0)
        } else {
            pad_t + sf(9.0)
        };
        d2d.draw_text(
            &dev.percent_text,
            d2d_rect(metric_l, pct_t, pad_r, pct_t + sf(20.0)),
            sf(17.0),
            DWRITE_FONT_WEIGHT_BOLD,
            TextAlign::Right,
            d2d_rgba(text_rgb, alpha),
            true,
        );
        if let Some(badge) = dev.state_badge_short.as_deref() {
            let bw = measure_state_tag(d2d, badge, dpi).min((pad_r - metric_l).max(sf(28.0)));
            draw_state_tag(
                d2d,
                pad_r - bw,
                pad_t + sf(22.5),
                bw,
                dev.state,
                dev.coarse,
                badge,
                alpha,
                dpi,
                is_dark,
                pal,
            );
        } else if !dev.estimate_mini.is_empty() {
            d2d.draw_text(
                &dev.estimate_mini,
                d2d_rect(metric_l, pad_t + sf(23.0), pad_r, pad_t + sf(37.0)),
                sf(10.0),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Right,
                d2d_rgba(pal.text_secondary, alpha),
                true,
            );
        }

        // Footer (31 DIP) with inline device glyph beside name.
        let foot_t = pad_b - sf(31.0);
        let ico_sz = sf(12.5);
        d2d.draw_svg_stroke_24(
            device_svg_path(dev.kind, dev.earbuds.is_some()),
            d2d_rect(
                pad_l,
                foot_t + sf(1.5),
                pad_l + ico_sz,
                foot_t + sf(1.5) + ico_sz,
            ),
            pal.text_secondary,
            alpha,
            1.85,
        );
        d2d.draw_text(
            &dev.name,
            d2d_rect(pad_l + ico_sz + sf(5.0), foot_t, pad_r, foot_t + sf(16.0)),
            sf(12.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Left,
            d2d_rgba(pal.text_primary, alpha),
            false,
        );
        let conn_r = if hide_vis > 0.05 {
            layout.hide_btn.left as f32 - sf(4.0)
        } else {
            pad_r
        };
        d2d.draw_text(
            &dev.conn_short,
            d2d_rect(pad_l, foot_t + sf(17.0), conn_r, foot_t + sf(31.0)),
            sf(10.5),
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Left,
            d2d_rgba(pal.text_secondary, alpha),
            false,
        );
    }

    // Per-card subtle hide button (revealed on card hover or keyboard focus).
    if hide_vis > 0.02 {
        let hl = layout.hide_btn.left as f32;
        let ht = layout.hide_btn.top as f32 + slide_y;
        let hr = layout.hide_btn.right as f32;
        let hb = layout.hide_btn.bottom as f32 + slide_y;
        if hide_hot {
            d2d.fill_rrect(
                hl,
                ht,
                hr,
                hb,
                sf(4.0),
                d2d_rgba(pal.surface, (0.9 * alpha).clamp(0.0, 1.0)),
            );
        }
        let h_ico = sf(11.0);
        let hcx = (hl + hr) * 0.5;
        let hcy = (ht + hb) * 0.5;
        d2d.draw_svg_stroke_24(
            PATH_EYE_OFF,
            d2d_rect(
                hcx - h_ico * 0.5,
                hcy - h_ico * 0.5,
                hcx + h_ico * 0.5,
                hcy + h_ico * 0.5,
            ),
            if hide_hot {
                pal.text_primary
            } else {
                pal.text_secondary
            },
            (hide_vis * (if hide_hot { 1.0 } else { 0.85 }) * alpha).clamp(0.0, 1.0),
            2.0,
        );
    }
    let _ = stroke_rgb;
}

#[allow(clippy::too_many_arguments)]
fn paint_detail_view(
    d2d: &mut DcD2d,
    panel: &WirelessBatteryPanelSpec,
    dev_idx: usize,
    motion: Option<&WirelessBatteryMotion>,
    hovered_id: Option<u32>,
    body_top: i32,
    view_slide_y: f32,
    body_alpha: f32,
    pad: i32,
    content_w: i32,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) -> i32 {
    let sf = |v: f32| v * dpi;
    let rects = wireless_battery_detail_rects(panel, body_top, pad, content_w, dpi);
    let Some(dev) = panel.devices.get(dev_idx) else {
        return rects.total_h;
    };
    let active_part: Option<&WirelessFlyoutEarbudPart> = dev.earbuds.as_ref().and_then(|parts| {
        parts
            .get(panel.selected_earbud_part)
            .or_else(|| parts.first())
    });

    let active_state = active_part.map_or(dev.state, |p| p.state);
    let active_pct_text =
        active_part.map_or(dev.percent_text.as_str(), |p| p.percent_text.as_str());
    let active_subtitle =
        active_part.map_or(dev.detail_subtitle.as_str(), |p| p.detail_subtitle.as_str());
    let active_badge = active_part
        .and_then(|p| p.state_badge_full.as_deref())
        .or(dev.state_badge_full.as_deref());
    let active_ring_sub = active_part.map_or(
        if dev.coarse {
            panel.chart_labels.ring_sub_coarse.as_str()
        } else {
            panel.chart_labels.ring_sub_battery.as_str()
        },
        |p| p.label.as_str(),
    );
    let active_history = active_part.map_or(&dev.history, |p| &p.history);
    let active_forecast = active_part.map_or(dev.forecast.as_ref(), |p| p.forecast.as_ref());
    let active_no_forecast = active_part.map_or(dev.no_forecast_reason.as_str(), |p| {
        p.no_forecast_reason.as_str()
    });
    let sheen = motion.and_then(WirelessBatteryMotion::charging_sheen_progress);

    // ------------------------------------------------------------------
    // 1. Detail Hero Card (74 DIP ring + name + subtitle + connection & state chips)
    // ------------------------------------------------------------------
    let hl = rects.hero.left as f32;
    let ht = rects.hero.top as f32 + view_slide_y;
    let hr = rects.hero.right as f32;
    let hb = rects.hero.bottom as f32 + view_slide_y;
    let h_rad = sf(10.0);
    d2d.fill_rrect(hl, ht, hr, hb, h_rad, d2d_rgba(pal.elevated, body_alpha));
    let hero_border = match active_state {
        WirelessChipState::Critical => {
            d2d_rgba(pal.danger, (if is_dark { 0.48 } else { 0.54 }) * body_alpha)
        }
        WirelessChipState::Low => d2d_rgba(
            pal.warning,
            (if is_dark { 0.48 } else { 0.56 }) * body_alpha,
        ),
        _ => d2d_rgba(
            pal.border_rgb,
            (if is_dark { 0.85 } else { 1.0 }) * body_alpha,
        ),
    };
    d2d.stroke_rrect(hl, ht, hr, hb, h_rad, hero_border, 1.0);

    let hero_pad_l = hl + sf(14.0);
    let bat_w = sf(68.0);
    let bat_h = sf(32.0);
    let bat_t = (ht + hb - bat_h) * 0.5 - sf(8.0);
    let hero_ratio = motion.map_or_else(
        || {
            if active_state == WirelessChipState::Disconnected {
                0.0
            } else {
                active_part
                    .map_or(dev.percent, |p| p.percent)
                    .map_or(0.0, |p| (f32::from(p.min(100)) / 100.0).max(0.03))
            }
        },
        |m| m.hero_fill.value.clamp(0.0, 1.0),
    );
    draw_battery_liquid_silhouette(
        d2d,
        hero_pad_l,
        bat_t,
        bat_w,
        bat_h,
        hero_ratio,
        active_state,
        dev.coarse,
        body_alpha,
        sheen.filter(|_| active_state == WirelessChipState::Charging),
        dpi,
        is_dark,
        pal,
    );
    let pct_sz = if dev.coarse { sf(15.0) } else { sf(18.0) };
    d2d.draw_text(
        active_pct_text,
        d2d_rect(
            hero_pad_l,
            bat_t + bat_h + sf(4.0),
            hero_pad_l + bat_w + sf(4.0),
            bat_t + bat_h + sf(24.0),
        ),
        pct_sz,
        DWRITE_FONT_WEIGHT_BOLD,
        TextAlign::Center,
        d2d_rgba(state_text_rgb(active_state, is_dark, pal), body_alpha),
        true,
    );
    let _ = active_ring_sub;

    let info_l = hero_pad_l + bat_w + sf(18.0);
    let info_r = hr - sf(12.0);
    let mut info_y = ht + sf(15.0);
    d2d.draw_text(
        &dev.name,
        d2d_rect(info_l, info_y, info_r, info_y + sf(19.0)),
        sf(14.0),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Left,
        d2d_rgba(pal.text_primary, body_alpha),
        false,
    );
    info_y += sf(22.0);
    if !active_subtitle.is_empty() {
        d2d.draw_text(
            active_subtitle,
            d2d_rect(info_l, info_y, info_r, info_y + sf(17.0)),
            sf(12.0),
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Left,
            d2d_rgba(pal.text_secondary, body_alpha),
            false,
        );
        info_y += sf(22.0);
    } else {
        info_y += sf(6.0);
    }

    // Connection pill + optional state badge.
    let conn_w =
        (d2d.measure_text_width(&dev.conn_full, sf(10.5), DWRITE_FONT_WEIGHT_MEDIUM, false)
            + sf(12.0))
        .min((info_r - info_l) * 0.62);
    let chip_h = sf(19.0);
    d2d.fill_rrect_bordered(
        info_l,
        info_y,
        info_l + conn_w,
        info_y + chip_h,
        sf(5.0),
        d2d_rgba(pal.surface, body_alpha),
        d2d_rgba(
            pal.border_rgb,
            (if is_dark { 0.85 } else { 1.0 }) * body_alpha,
        ),
        1.0,
    );
    d2d.draw_text(
        &dev.conn_full,
        d2d_rect(info_l, info_y, info_l + conn_w, info_y + chip_h),
        sf(10.5),
        DWRITE_FONT_WEIGHT_MEDIUM,
        TextAlign::Center,
        d2d_rgba(pal.text_secondary, body_alpha),
        false,
    );
    if let Some(badge) = active_badge {
        let bx = info_l + conn_w + sf(5.0);
        let avail = (info_r - bx).max(0.0);
        if avail >= sf(32.0) {
            let bw = measure_state_tag(d2d, badge, dpi).min(avail);
            draw_state_tag(
                d2d,
                bx,
                info_y + sf(1.0),
                bw,
                active_state,
                dev.coarse,
                badge,
                body_alpha,
                dpi,
                is_dark,
                pal,
            );
        }
    }

    if let Some(spare) = dev.secondary_level {
        let spare = spare.min(100);
        let spare_state = if spare <= 10 {
            WirelessChipState::Critical
        } else if spare <= 20 {
            WirelessChipState::Low
        } else {
            WirelessChipState::Normal
        };
        let spare_y = info_y + chip_h + sf(8.0);
        let spare_cy = spare_y + sf(7.0);
        let ico_l = info_l;
        let ico_t = spare_cy - sf(4.0);
        let ico_w = sf(13.0);
        let ico_h = sf(8.0);
        let ico_col = d2d_rgba(pal.text_secondary, 0.85 * body_alpha);
        d2d.stroke_rrect(
            ico_l,
            ico_t,
            ico_l + ico_w,
            ico_t + ico_h,
            sf(2.0),
            ico_col,
            1.0,
        );
        d2d.fill_rrect(
            ico_l + ico_w + sf(1.0),
            spare_cy - sf(2.0),
            ico_l + ico_w + sf(2.5),
            spare_cy + sf(2.0),
            sf(0.75),
            ico_col,
        );
        let pct_text = crate::chip_spec::format_percent(u32::from(spare));
        let pct_w =
            (d2d.measure_text_width(&pct_text, sf(11.0), DWRITE_FONT_WEIGHT_SEMI_BOLD, true)
                + sf(2.0))
            .min((info_r - info_l) * 0.35);
        let bar_l = ico_l + ico_w + sf(8.0);
        let bar_r = (info_r - pct_w - sf(6.0)).max(bar_l + sf(24.0));
        draw_linear_bar(
            d2d,
            bar_l,
            spare_cy - sf(2.25),
            bar_r,
            sf(4.5),
            f32::from(spare) / 100.0,
            spare_state,
            false,
            body_alpha,
            None,
            dpi,
            is_dark,
            pal,
        );
        d2d.draw_text(
            &pct_text,
            d2d_rect(bar_r + sf(6.0), spare_y, info_r, spare_y + sf(14.0)),
            sf(11.0),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Right,
            d2d_rgba(state_text_rgb(spare_state, is_dark, pal), body_alpha),
            true,
        );
    }

    // ------------------------------------------------------------------
    // 2. Earbuds 3-part Switcher (Left / Right / Case)
    // ------------------------------------------------------------------
    if let Some(parts) = dev.earbuds.as_deref()
        && rects.bud_count > 0
    {
        let selected_idx = panel.selected_earbud_part.min(rects.bud_count - 1);
        for (i, part) in parts.iter().take(rects.bud_count).enumerate() {
            let rc = rects.bud_tabs[i];
            let tl = rc.left as f32;
            let tt = rc.top as f32 + view_slide_y;
            let tr = rc.right as f32;
            let tb = rc.bottom as f32 + view_slide_y;
            let selected = i == selected_idx;
            let hot = motion.map_or(
                f32::from(hovered_id == Some(WIRELESS_BATTERY_BUD_TAB_BASE + i as u32)),
                |m| m.bud_hover[i].value,
            );
            let (bg, border) = if selected {
                (
                    d2d_rgba(pal.accent, (if is_dark { 0.14 } else { 0.10 }) * body_alpha),
                    d2d_rgba(pal.accent, (if is_dark { 0.48 } else { 0.42 }) * body_alpha),
                )
            } else if hot > 0.05 {
                (
                    d2d_rgba(pal.hover, (0.75 * hot + 0.25) * body_alpha),
                    d2d_rgba(pal.text_primary, 0.10 * body_alpha),
                )
            } else {
                (
                    d2d_rgba(
                        pal.text_primary,
                        (if is_dark { 0.04 } else { 0.032 }) * body_alpha,
                    ),
                    d2d_rgba(
                        pal.text_primary,
                        (if is_dark { 0.08 } else { 0.085 }) * body_alpha,
                    ),
                )
            };
            d2d.fill_rrect_bordered(tl, tt, tr, tb, sf(8.0), bg, border, 1.0);
            let pad_x = sf(8.0);
            d2d.draw_text(
                &part.label,
                d2d_rect(tl + pad_x, tt + sf(6.0), tr - pad_x, tt + sf(22.0)),
                sf(11.0),
                if selected {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_MEDIUM
                },
                TextAlign::Left,
                d2d_rgba(
                    if selected {
                        pal.accent
                    } else {
                        pal.text_secondary
                    },
                    body_alpha,
                ),
                false,
            );
            d2d.draw_text(
                &part.percent_text,
                d2d_rect(tl + pad_x, tt + sf(6.0), tr - pad_x, tt + sf(22.0)),
                sf(11.0),
                DWRITE_FONT_WEIGHT_BOLD,
                TextAlign::Right,
                d2d_rgba(pal.text_primary, body_alpha),
                true,
            );
            let ratio = motion.map_or_else(
                || {
                    if part.state == WirelessChipState::Disconnected {
                        0.0
                    } else {
                        part.percent
                            .map_or(0.0, |p| (f32::from(p.min(100)) / 100.0).max(0.03))
                    }
                },
                |m| m.bud_fill[i].value.clamp(0.0, 1.0),
            );
            draw_linear_bar(
                d2d,
                tl + pad_x,
                tb - sf(12.0),
                tr - pad_x,
                sf(4.0),
                ratio,
                part.state,
                false,
                body_alpha,
                sheen.filter(|_| part.state == WirelessChipState::Charging),
                dpi,
                is_dark,
                pal,
            );
        }
    }

    // ------------------------------------------------------------------
    // 3. 24-Hour History + Forecast Chart Card
    // ------------------------------------------------------------------
    paint_chart_card(
        d2d,
        &rects,
        active_history,
        active_forecast,
        active_no_forecast,
        active_state,
        dev.coarse,
        &panel.chart_labels,
        motion,
        panel.initial_hover_index,
        view_slide_y,
        body_alpha,
        dpi,
        is_dark,
        pal,
    );

    if let (Some(toast_spec), Some((toast_rc, undo_rc))) = (&panel.toast, rects.toast) {
        paint_undo_toast(
            d2d,
            toast_spec,
            toast_rc,
            undo_rc,
            view_slide_y,
            body_alpha,
            hovered_id == Some(WIRELESS_BATTERY_UNDO_HIDE_ID),
            dpi,
            is_dark,
            pal,
        );
    }

    rects.total_h
}

#[allow(clippy::too_many_arguments)]
fn paint_chart_card(
    d2d: &mut DcD2d,
    rects: &crate::flyout::layout::WirelessDetailRects,
    history: &[Option<u8>; 25],
    forecast: Option<&[Option<u8>; 25]>,
    no_forecast_reason: &str,
    state: WirelessChipState,
    coarse: bool,
    labels: &WirelessChartLabels,
    motion: Option<&WirelessBatteryMotion>,
    initial_hover_index: Option<u8>,
    slide_y: f32,
    alpha: f32,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) {
    let sf = |v: f32| v * dpi;
    let cl = rects.chart_card.left as f32;
    let ct = rects.chart_card.top as f32 + slide_y;
    let cr = rects.chart_card.right as f32;
    let cb = rects.chart_card.bottom as f32 + slide_y;
    d2d.fill_rrect_bordered(
        cl,
        ct,
        cr,
        cb,
        sf(10.0),
        d2d_rgba(pal.elevated, alpha),
        d2d_rgba(pal.border_rgb, (if is_dark { 0.85 } else { 1.0 }) * alpha),
        1.0,
    );

    let series_rgb = state_stroke_rgb(state, is_dark, pal);
    let hover_idx = motion
        .map_or(initial_hover_index, |m| m.chart_hover_idx)
        .map(|i| i.min(48));

    // Meta row: readout on left, Measured + optional Forecast legend on right.
    let ml = rects.chart_meta.left as f32;
    let mt = rects.chart_meta.top as f32 + slide_y;
    let mr = rects.chart_meta.right as f32;
    let mb = rects.chart_meta.bottom as f32 + slide_y;
    let meta_cy = (mt + mb) * 0.5;

    let mut legend_x = mr;
    if forecast.is_some() {
        let fw = d2d.measure_text_width(
            &labels.legend_forecast,
            sf(10.5),
            DWRITE_FONT_WEIGHT_NORMAL,
            false,
        );
        legend_x -= fw;
        d2d.draw_text(
            &labels.legend_forecast,
            d2d_rect(legend_x, mt, mr, mb),
            sf(10.5),
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Left,
            d2d_rgba(pal.text_secondary, alpha),
            false,
        );
        let swatch_r = legend_x - sf(4.0);
        let swatch_l = swatch_r - sf(14.0);
        d2d.draw_dashed_line(
            swatch_l,
            meta_cy,
            swatch_r,
            meta_cy,
            d2d_rgba(series_rgb, 0.88 * alpha),
            sf(2.0),
            &[2.0, 1.5],
        );
        legend_x = swatch_l - sf(9.0);
    }
    let mw = d2d.measure_text_width(
        &labels.legend_measured,
        sf(10.5),
        DWRITE_FONT_WEIGHT_NORMAL,
        false,
    );
    legend_x -= mw;
    d2d.draw_text(
        &labels.legend_measured,
        d2d_rect(legend_x, mt, legend_x + mw + sf(2.0), mb),
        sf(10.5),
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Left,
        d2d_rgba(pal.text_secondary, alpha),
        false,
    );
    let m_swatch_r = legend_x - sf(4.0);
    let m_swatch_l = m_swatch_r - sf(12.0);
    d2d.draw_line(
        m_swatch_l,
        meta_cy,
        m_swatch_r,
        meta_cy,
        d2d_rgba(series_rgb, alpha),
        sf(2.0),
    );
    let readout_max_r = (m_swatch_l - sf(8.0)).max(ml + sf(60.0));

    if let Some(idx) = hover_idx {
        let (bold_part, sub_part) = format_hover_readout(idx, history, forecast, coarse, labels);
        let bw = d2d.measure_text_width(&bold_part, sf(11.5), DWRITE_FONT_WEIGHT_SEMI_BOLD, true);
        d2d.draw_text(
            &bold_part,
            d2d_rect(ml, mt, (ml + bw + sf(4.0)).min(readout_max_r), mb),
            sf(11.5),
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextAlign::Left,
            d2d_rgba(pal.text_primary, alpha),
            true,
        );
        let sub_l = ml + bw + sf(6.0);
        if sub_l + sf(16.0) < readout_max_r {
            d2d.draw_text(
                &sub_part,
                d2d_rect(sub_l, mt, readout_max_r, mb),
                sf(11.5),
                DWRITE_FONT_WEIGHT_MEDIUM,
                TextAlign::Left,
                d2d_rgba(pal.text_secondary, alpha),
                false,
            );
        }
    } else {
        let default_label = if forecast.is_some() {
            &labels.default_with_forecast
        } else {
            &labels.default_measured_only
        };
        d2d.draw_text(
            default_label,
            d2d_rect(ml, mt, readout_max_r, mb),
            sf(11.5),
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Left,
            d2d_rgba(pal.text_secondary, alpha),
            false,
        );
    }

    // Chart well container.
    let wl = rects.chart_well.left as f32;
    let wt = rects.chart_well.top as f32 + slide_y;
    let wr = rects.chart_well.right as f32;
    let wb = rects.chart_well.bottom as f32 + slide_y;
    d2d.fill_rrect_bordered(
        wl,
        wt,
        wr,
        wb,
        sf(8.0),
        d2d_rgba(pal.surface, alpha),
        d2d_rgba(pal.sep_rgb, (if is_dark { 0.85 } else { 1.0 }) * alpha),
        1.0,
    );

    let (plot_l, plot_t_raw, plot_r, plot_b_raw) = rects.chart_plot;
    let plot_t = plot_t_raw + slide_y;
    let plot_b = plot_b_raw + slide_y;
    let plot_w = (plot_r - plot_l).max(1.0);
    let plot_h = (plot_b - plot_t).max(1.0);
    let x_of = |idx: f32| plot_l + (idx / 48.0) * plot_w;
    let y_of = |pct: f32| plot_t + ((100.0 - pct.clamp(0.0, 100.0)) / 100.0) * plot_h;
    let now_x = x_of(24.0);

    // Subtle diagonal hatch across the right (+12h forecast) region.
    let hatch_col = d2d_rgba(
        pal.text_primary,
        (if is_dark { 0.042 } else { 0.048 }) * alpha,
    );
    let hatch_clip = d2d_rect(now_x, plot_t, plot_r, plot_b);
    // SAFETY: balanced with PopAxisAlignedClip immediately below.
    unsafe {
        d2d.target()
            .PushAxisAlignedClip(&hatch_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    let step = sf(8.0).max(5.0);
    let span = (plot_r - now_x) + plot_h;
    let mut hx = now_x - plot_h;
    while hx < now_x + span {
        d2d.draw_line(hx, plot_b, hx + plot_h, plot_t, hatch_col, sf(1.4));
        hx += step;
    }
    unsafe {
        d2d.target().PopAxisAlignedClip();
    }

    // Horizontal grid lines (100, 50 dashed; 0 solid) + Y axis labels.
    let grid_col = d2d_rgba(
        pal.text_primary,
        (if is_dark { 0.09 } else { 0.11 }) * alpha,
    );
    let y100 = y_of(100.0);
    let y50 = y_of(50.0);
    let y0 = y_of(0.0);
    d2d.draw_dashed_line(plot_l, y100, plot_r, y100, grid_col, 1.0, &[2.0, 3.0]);
    d2d.draw_dashed_line(plot_l, y50, plot_r, y50, grid_col, 1.0, &[2.0, 3.0]);
    d2d.draw_line(plot_l, y0, plot_r, y0, grid_col, 1.0);

    let y_lbl_col = d2d_rgba(pal.text_secondary, 0.72 * alpha);
    for (lbl, yy) in [("100", y100), ("50", y50), ("0", y0)] {
        d2d.draw_text(
            lbl,
            d2d_rect(wl + sf(2.0), yy - sf(6.0), plot_l - sf(4.5), yy + sf(6.0)),
            sf(9.0),
            DWRITE_FONT_WEIGHT_NORMAL,
            TextAlign::Right,
            y_lbl_col,
            true,
        );
    }

    // Vertical dashed "Now" marker line.
    d2d.draw_dashed_line(
        now_x,
        plot_t - sf(2.0),
        now_x,
        plot_b,
        d2d_rgba(
            pal.text_primary,
            (if is_dark { 0.24 } else { 0.26 }) * alpha,
        ),
        1.0,
        &[2.5, 2.5],
    );

    // Split measured history into contiguous runs + off-gap spans.
    let mut runs: Vec<Vec<(usize, u8)>> = Vec::new();
    let mut gaps: Vec<(usize, usize)> = Vec::new();
    let mut cur_run: Vec<(usize, u8)> = Vec::new();
    let mut gap_start: Option<usize> = None;
    let mut seen_any = false;
    for (i, slot) in history.iter().enumerate() {
        if let Some(val) = *slot {
            if let Some(gs) = gap_start.take()
                && seen_any
            {
                gaps.push((gs, i - 1));
            }
            seen_any = true;
            cur_run.push((i, val));
        } else {
            if !cur_run.is_empty() {
                runs.push(std::mem::take(&mut cur_run));
            }
            if gap_start.is_none() && seen_any {
                gap_start = Some(i);
            }
        }
    }
    if !cur_run.is_empty() {
        runs.push(cur_run);
    }
    if let Some(gs) = gap_start
        && seen_any
    {
        gaps.push((gs, 24));
    }

    // Off-gap floor bars along baseline.
    let gap_col = d2d_rgba(
        pal.text_secondary,
        (if is_dark { 0.32 } else { 0.28 }) * alpha,
    );
    for (g0, g1) in &gaps {
        let gx1 = x_of((*g0 as f32 - 0.3).max(0.0));
        let gx2 = x_of((*g1 as f32 + 0.3).min(24.0));
        if gx2 - gx1 >= sf(4.0) {
            d2d.fill_rrect(gx1, plot_b - sf(4.0), gx2, plot_b, sf(1.5), gap_col);
            d2d.draw_line(gx1, plot_b - sf(7.0), gx1, plot_b, gap_col, 1.0);
            d2d.draw_line(gx2, plot_b - sf(7.0), gx2, plot_b, gap_col, 1.0);
        }
    }

    // Measured curves + vertical gradient area fill (animated draw-in via horizontal clip).
    let measured_prog = motion.map_or(1.0, WirelessBatteryMotion::chart_measured_progress);
    let area_alpha = motion.map_or(1.0, WirelessBatteryMotion::chart_area_alpha) * alpha;
    if measured_prog > 0.005 {
        let reveal_r = plot_l + (now_x - plot_l) * measured_prog + sf(3.0);
        let m_clip = d2d_rect(
            plot_l - sf(2.0),
            plot_t - sf(4.0),
            reveal_r,
            plot_b + sf(2.0),
        );
        // SAFETY: balanced with PopAxisAlignedClip below.
        unsafe {
            d2d.target()
                .PushAxisAlignedClip(&m_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        for seg in &runs {
            if seg.len() == 1 {
                let (i, val) = seg[0];
                let px = x_of(i as f32);
                let py = y_of(f32::from(val));
                // Subtle narrow vertical gradient strip under single-sample point (matches 13-no-history).
                draw_measured_area_strip(
                    d2d,
                    px - sf(2.5),
                    px + sf(2.5),
                    py,
                    plot_b,
                    series_rgb,
                    area_alpha,
                );
                d2d.fill_circle(px, py, sf(2.8), d2d_rgba(series_rgb, alpha));
                continue;
            }
            let pts = expand_chart_points(seg, &x_of, &y_of, coarse);
            draw_polyline_area(
                d2d,
                &pts,
                plot_t,
                plot_b,
                series_rgb,
                0.22 * area_alpha,
                0.01 * area_alpha,
            );
            draw_polyline_stroke(d2d, &pts, d2d_rgba(series_rgb, alpha), sf(2.2), None);
        }
        unsafe {
            d2d.target().PopAxisAlignedClip();
        }
    }

    // Last measured point & sleep bridge.
    let last_measured = history
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, v)| v.map(|val| (i, val)));
    if let Some((li, lval)) = last_measured
        && li < 24
    {
        let lx = x_of(li as f32);
        let ly = y_of(f32::from(lval));
        d2d.draw_dashed_line(
            lx,
            ly,
            now_x,
            ly,
            d2d_rgba(pal.text_secondary, 0.70 * alpha),
            sf(1.3),
            &[2.5, 3.5],
        );
    }

    // Forecast curve OR "Not enough history yet" message in right half.
    if let Some(f_arr) = forecast {
        let f_pts_raw: Vec<(usize, u8)> = f_arr
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.map(|val| (24 + i, val)))
            .collect();
        let f_prog = motion.map_or(1.0, WirelessBatteryMotion::chart_forecast_progress);
        if f_pts_raw.len() >= 2 && f_prog > 0.005 {
            let reveal_r = now_x + (plot_r - now_x) * f_prog + sf(3.0);
            let f_clip = d2d_rect(
                now_x - sf(2.0),
                plot_t - sf(4.0),
                reveal_r,
                plot_b + sf(4.0),
            );
            // SAFETY: balanced with PopAxisAlignedClip below.
            unsafe {
                d2d.target()
                    .PushAxisAlignedClip(&f_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            let pts = expand_chart_points(&f_pts_raw, &x_of, &y_of, coarse);
            draw_polyline_stroke(
                d2d,
                &pts,
                d2d_rgba(series_rgb, 0.86 * alpha),
                sf(2.0),
                Some(&[2.4, 2.0]),
            );
            if let Some(&(end_i, end_v)) = f_pts_raw.last()
                && end_v == 0
            {
                let ex = x_of(end_i as f32);
                let ey = y_of(0.0);
                d2d.fill_circle(ex, ey, sf(3.0), d2d_rgba(pal.surface, alpha));
                d2d.stroke_circle(ex, ey, sf(3.0), d2d_rgba(series_rgb, alpha), sf(1.8));
            }
            unsafe {
                d2d.target().PopAxisAlignedClip();
            }
        }
    } else if !no_forecast_reason.is_empty() {
        let msg_alpha = area_alpha;
        let box_l = now_x + sf(8.0);
        let box_r = plot_r - sf(6.0);
        let mid_y = (plot_t + plot_b) * 0.5;
        d2d.draw_wrapped_text(
            no_forecast_reason,
            d2d_rect(box_l, mid_y - sf(16.0), box_r, mid_y + sf(22.0)),
            sf(10.0),
            DWRITE_FONT_WEIGHT_MEDIUM,
            TextAlign::Center,
            d2d_rgba(pal.text_secondary, 0.90 * msg_alpha),
        );
    }

    // Glowing "Now" dot at last measured point.
    if let Some((li, lval)) = last_measured {
        let dot_scale = motion.map_or(1.0, WirelessBatteryMotion::chart_dot_scale);
        let dx = x_of(li as f32);
        let dy = y_of(f32::from(lval));
        d2d.fill_circle(
            dx,
            dy,
            sf(6.0) * dot_scale,
            d2d_rgba(series_rgb, 0.22 * alpha),
        );
        d2d.fill_circle(dx, dy, sf(3.4) * dot_scale, d2d_rgba(series_rgb, alpha));
        d2d.stroke_circle(
            dx,
            dy,
            sf(3.4) * dot_scale,
            d2d_rgba(pal.surface, alpha),
            sf(1.5),
        );
    }

    // Hover vertical guide + readout marker ring.
    if let Some(idx) = hover_idx {
        let hx = x_of(f32::from(idx));
        let pt_info = sample_at_index(idx, history, forecast);
        if let Some((val, is_forecast)) = pt_info {
            let hy = y_of(f32::from(val));
            d2d.draw_line(
                hx,
                plot_t,
                hx,
                plot_b,
                d2d_rgba(pal.text_secondary, 0.55 * alpha),
                1.0,
            );
            d2d.fill_circle(hx, hy, sf(4.5), d2d_rgba(pal.surface, alpha));
            if is_forecast {
                d2d.draw_ring_arc(
                    hx,
                    hy,
                    sf(4.5),
                    -FRAC_PI_2,
                    TAU * 0.999,
                    d2d_rgba(series_rgb, alpha),
                    sf(2.2),
                    false,
                    Some(&[1.4, 1.1]),
                );
            } else {
                d2d.stroke_circle(hx, hy, sf(4.5), d2d_rgba(series_rgb, alpha), sf(2.2));
            }
        } else {
            d2d.draw_dashed_line(
                hx,
                plot_t,
                hx,
                plot_b,
                d2d_rgba(pal.text_secondary, 0.45 * alpha),
                1.0,
                &[2.0, 2.0],
            );
        }
    }

    // Bottom axis labels: -12h | Now | +12h.
    let al = rects.chart_axis.left as f32;
    let at = rects.chart_axis.top as f32 + slide_y;
    let ar = rects.chart_axis.right as f32;
    let ab = rects.chart_axis.bottom as f32 + slide_y;
    d2d.draw_text(
        &labels.axis_start,
        d2d_rect(al, at, al + sf(70.0), ab),
        sf(10.5),
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Left,
        d2d_rgba(pal.text_secondary, alpha),
        true,
    );
    d2d.draw_text(
        &labels.axis_now,
        d2d_rect(al, at, ar, ab),
        sf(10.5),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Center,
        d2d_rgba(pal.text_primary, alpha),
        false,
    );
    d2d.draw_text(
        &labels.axis_end,
        d2d_rect(ar - sf(70.0), at, ar, ab),
        sf(10.5),
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Right,
        d2d_rgba(pal.text_secondary, alpha),
        true,
    );
}

fn sample_at_index(
    idx: u8,
    history: &[Option<u8>; 25],
    forecast: Option<&[Option<u8>; 25]>,
) -> Option<(u8, bool)> {
    let i = usize::from(idx);
    if i <= 24 {
        history[i].map(|v| (v, false))
    } else {
        forecast.and_then(|f| f.get(i - 24).copied().flatten().map(|v| (v, true)))
    }
}

/// Formats the interactive chart hover readout (`("%81", "4h later")` or `("–", "3h ago · Off")`).
pub(crate) fn format_hover_readout(
    idx: u8,
    history: &[Option<u8>; 25],
    forecast: Option<&[Option<u8>; 25]>,
    coarse: bool,
    labels: &WirelessChartLabels,
) -> (String, String) {
    let half_hours = i32::from(idx) - 24;
    let time_label = if half_hours == 0 {
        labels.axis_now.clone()
    } else {
        let abs_min = half_hours.unsigned_abs() * 30;
        let h = abs_min / 60;
        let m = abs_min % 60;
        let dur = if h > 0 && m > 0 {
            replace_two(&labels.hours_mins_short, &h.to_string(), &m.to_string())
        } else if h > 0 {
            labels.hours_short.replace("{0}", &h.to_string())
        } else {
            labels.mins_short.replace("{0}", &m.to_string())
        };
        if half_hours < 0 {
            labels.ago_template.replace("{0}", &dur)
        } else {
            labels.later_template.replace("{0}", &dur)
        }
    };
    if let Some((val, _)) = sample_at_index(idx, history, forecast) {
        let pct = crate::chip_spec::format_percent(u32::from(val));
        let val_str = if coarse { format!("~{pct}") } else { pct };
        (val_str, time_label)
    } else if idx <= 24 {
        (
            "–".to_owned(),
            format!("{time_label} · {}", labels.off_label),
        )
    } else {
        ("–".to_owned(), time_label)
    }
}

fn replace_two(template: &str, v0: &str, v1: &str) -> String {
    template.replace("{0}", v0).replace("{1}", v1)
}

fn expand_chart_points(
    seg: &[(usize, u8)],
    x_of: &impl Fn(f32) -> f32,
    y_of: &impl Fn(f32) -> f32,
    stepped: bool,
) -> Vec<Vector2> {
    let mut out = Vec::with_capacity(if stepped { seg.len() * 2 } else { seg.len() });
    let mut prev_y = 0.0_f32;
    for (idx, &(i, val)) in seg.iter().enumerate() {
        let x = x_of(i as f32);
        let y = y_of(f32::from(val));
        if idx > 0 && stepped {
            out.push(Vector2 { X: x, Y: prev_y });
        }
        out.push(Vector2 { X: x, Y: y });
        prev_y = y;
    }
    out
}

fn draw_measured_area_strip(
    d2d: &DcD2d,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    accent: Rgb,
    alpha: f32,
) {
    if bottom <= top || right <= left {
        return;
    }
    let target = d2d.target();
    // SAFETY: brush created and drawn on the active render target.
    unsafe {
        if let Ok(stops) = target.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: d2d_rgba(accent, 0.24 * alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: d2d_rgba(accent, 0.02 * alpha),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) && let Ok(brush) = target.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 { X: 0.0, Y: top },
                endPoint: Vector2 { X: 0.0, Y: bottom },
            },
            None,
            &stops,
        ) {
            let rc = d2d_rect(left, top, right, bottom);
            target.FillRectangle(&rc, &brush);
        }
    }
}

fn draw_polyline_area(
    d2d: &DcD2d,
    pts: &[Vector2],
    grad_top: f32,
    base_y: f32,
    accent: Rgb,
    top_alpha: f32,
    bot_alpha: f32,
) {
    if pts.len() < 2 {
        return;
    }
    let factory = d2d.factory();
    let target = d2d.target();
    // SAFETY: path geometry and gradient brush live only for this frame.
    unsafe {
        let Ok(area) = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = area.Open() else {
            return;
        };
        sink.BeginFigure(
            Vector2 {
                X: pts[0].X,
                Y: base_y,
            },
            D2D1_FIGURE_BEGIN_FILLED,
        );
        for &p in pts {
            sink.AddLine(p);
        }
        sink.AddLine(Vector2 {
            X: pts[pts.len() - 1].X,
            Y: base_y,
        });
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sink.Close();

        let Ok(stops) = target.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: d2d_rgba(accent, top_alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: d2d_rgba(accent, bot_alpha),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) else {
            return;
        };
        let Ok(brush) = target.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    X: 0.0,
                    Y: grad_top,
                },
                endPoint: Vector2 { X: 0.0, Y: base_y },
            },
            None,
            &stops,
        ) else {
            return;
        };
        target.FillGeometry(&area, &brush, None);
    }
}

fn draw_polyline_stroke(
    d2d: &DcD2d,
    pts: &[Vector2],
    color: D2D1_COLOR_F,
    stroke_w: f32,
    dashes: Option<&[f32]>,
) {
    if pts.len() < 2 {
        return;
    }
    let factory = d2d.factory();
    let target = d2d.target();
    let style = d2d.create_stroke_style(true, dashes);
    // SAFETY: path geometry and brush live only for this frame.
    unsafe {
        let Ok(curve) = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = curve.Open() else {
            return;
        };
        sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
        for &p in pts.iter().skip(1) {
            sink.AddLine(p);
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sink.Close();
        let Ok(brush) = target.CreateSolidColorBrush(&color, None) else {
            return;
        };
        target.DrawGeometry(&curve, &brush, stroke_w, style.as_ref());
    }
}

/// Shared horizontal battery silhouette mirroring the restored v0.3.8 `BatteryLiquid`
/// dock primitive (chamber radius, right terminal nub, Aurora-aligned gradient ramp,
/// discrete 4-cell rendering for coarse-stepped devices, charging bolt & sheen).
#[allow(clippy::too_many_arguments)]
fn draw_battery_liquid_silhouette(
    d2d: &mut DcD2d,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    ratio: f32,
    state: WirelessChipState,
    coarse: bool,
    alpha: f32,
    sheen: Option<f32>,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pct = (clamped * 100.0).round() as u32;
    let body_w = (width - 4.0 * dpi).max(10.0 * dpi);
    let body_h = height.max(8.0 * dpi);
    let br = (body_h * 0.28).min(8.5 * dpi);
    let right = left + body_w;
    let bottom = top + body_h;

    let chamber_bg = if is_dark {
        d2d_rgba((0x00, 0x00, 0x00), 0.28 * alpha)
    } else {
        d2d_rgba((0x18, 0x18, 0x1b), 0.085 * alpha)
    };
    let border_col = match state {
        WirelessChipState::Critical => d2d_rgba((0xec, 0x5e, 0x6c), 0.72 * alpha),
        WirelessChipState::Low => d2d_rgba((0xf2, 0xb8, 0x4e), 0.65 * alpha),
        _ => d2d_rgba(pal.text_secondary, 0.42 * alpha),
    };
    d2d.fill_rrect_bordered(left, top, right, bottom, br, chamber_bg, border_col, 1.0);

    // Restored v0.3.8 BatteryLiquid palette stops.
    let (left_c, right_c) = if matches!(
        state,
        WirelessChipState::Sleeping | WirelessChipState::Disconnected
    ) {
        (pal.text_secondary, pal.text_secondary)
    } else if pct <= 25 || state == WirelessChipState::Critical {
        ((0xc2_u8, 0x30_u8, 0x42_u8), (0xec, 0x5e, 0x6c))
    } else if pct <= 50 || state == WirelessChipState::Low {
        ((0xc0_u8, 0x7e_u8, 0x22_u8), (0xf2, 0xb8, 0x4e))
    } else {
        ((0x1d_u8, 0x94_u8, 0x86_u8), (0x44, 0xd6, 0xb8))
    };

    // Subtle right-side terminal nub matching BatteryLiquid geometry.
    let nub_h = (body_h * 0.36).round().max(4.5 * dpi);
    let nub_w = 2.4 * dpi;
    let nub_x = right + 1.6 * dpi;
    let nub_y = top + (body_h - nub_h) * 0.5;
    let nub_col = if pct >= 98 && state != WirelessChipState::Disconnected {
        d2d_rgba(right_c, 0.95 * alpha)
    } else if is_dark {
        d2d_rgba((0xff, 0xff, 0xff), 0.24 * alpha)
    } else {
        d2d_rgba((0x18, 0x18, 0x1b), 0.22 * alpha)
    };
    d2d.fill_rrect(
        nub_x,
        nub_y,
        nub_x + nub_w,
        nub_y + nub_h,
        1.2 * dpi,
        nub_col,
    );

    if state == WirelessChipState::Disconnected || clamped <= 0.005 {
        return;
    }

    let pad = 2.0 * dpi;
    let inner_l = left + pad;
    let inner_t = top + pad;
    let inner_r = (right - pad).max(inner_l + 2.0);
    let inner_b = (bottom - pad).max(inner_t + 2.0);
    let inner_w = inner_r - inner_l;
    let inner_h = inner_b - inner_t;
    let inner_r_rad = (br - pad * 0.6).max(1.5 * dpi);
    let fill_alpha = if state == WirelessChipState::Sleeping {
        0.55 * alpha
    } else {
        alpha
    };

    if coarse {
        let gap = 2.0 * dpi;
        let seg_w = ((inner_w - gap * 3.0) / 4.0).max(2.0);
        let filled = ((clamped * 4.0).round() as usize).clamp(1, 4);
        for i in 0..4 {
            let x0 = inner_l + i as f32 * (seg_w + gap);
            let col = if i < filled {
                d2d_rgba(right_c, fill_alpha)
            } else {
                d2d_rgba(pal.text_primary, 0.10 * alpha)
            };
            d2d.fill_rrect(x0, inner_t, x0 + seg_w, inner_b, 1.5 * dpi, col);
        }
        return;
    }

    let fw = (inner_w * clamped)
        .max(inner_h.min(inner_w) * 0.35)
        .min(inner_w);
    let fill_right = inner_l + fw;
    let target = d2d.target();
    // SAFETY: brush created and drawn on the active render target.
    unsafe {
        if let Ok(stops) = target.CreateGradientStopCollection(
            &[
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: d2d_rgba(left_c, fill_alpha),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: d2d_rgba(right_c, fill_alpha),
                },
            ],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        ) && let Ok(brush) = target.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    X: inner_l,
                    Y: inner_t,
                },
                endPoint: Vector2 {
                    X: fill_right,
                    Y: inner_t,
                },
            },
            None,
            &stops,
        ) {
            let rr = windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
                rect: d2d_rect(inner_l, inner_t, fill_right, inner_b),
                radiusX: inner_r_rad.min(fw * 0.5),
                radiusY: inner_r_rad.min(inner_h * 0.5),
            };
            target.FillRoundedRectangle(&rr, &brush);
        }
    }

    // Optional bounded single-pass charging sheen + crisp lightning glyph (`\u{E945}`).
    if state == WirelessChipState::Charging {
        if let Some(p) = sheen {
            let band_w = (fw * 0.36).max(6.0 * dpi);
            let bx = inner_l + (fw - band_w) * p;
            let fade = (1.0 - (p * 2.0 - 1.0).abs()).clamp(0.0, 1.0);
            d2d.fill_rrect(
                bx.max(inner_l),
                inner_t,
                (bx + band_w).min(fill_right),
                inner_b,
                inner_r_rad.min(fw * 0.5),
                d2d_rgba((0xff, 0xff, 0xff), 0.34 * fade * alpha),
            );
        }
        let glyph_sz = (body_h * 0.58).max(9.0 * dpi);
        d2d.draw_glyph(
            '\u{E945}',
            d2d_rect(left, top, right, bottom),
            glyph_sz,
            d2d_rgba((0xff, 0xff, 0xff), 0.96 * alpha),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_linear_bar(
    d2d: &DcD2d,
    left: f32,
    top: f32,
    right: f32,
    height: f32,
    ratio: f32,
    state: WirelessChipState,
    coarse: bool,
    alpha: f32,
    sheen: Option<f32>,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) {
    let rad = height * 0.5;
    let track_col = d2d_rgba(
        pal.text_primary,
        (if is_dark { 0.14 } else { 0.12 }) * alpha,
    );
    let tone = state_stroke_rgb(state, is_dark, pal);
    if coarse && state != WirelessChipState::Disconnected {
        let gap = 3.0 * dpi;
        let seg_w = ((right - left - gap * 3.0) / 4.0).max(2.0);
        let filled = ((ratio * 4.0).round() as usize).clamp(1, 4);
        for i in 0..4 {
            let x0 = left + i as f32 * (seg_w + gap);
            let col = if i < filled {
                d2d_rgba(tone, alpha)
            } else {
                track_col
            };
            d2d.fill_rrect(x0, top, x0 + seg_w, top + height, 2.0 * dpi, col);
        }
        return;
    }
    d2d.fill_rrect(left, top, right, top + height, rad, track_col);
    if ratio > 0.005 && state != WirelessChipState::Disconnected {
        let fill_w = ((right - left) * ratio.clamp(0.0, 1.0)).max(height);
        let fill_r = (left + fill_w).min(right);
        let fill_alpha = if state == WirelessChipState::Sleeping {
            0.72 * alpha
        } else {
            alpha
        };
        d2d.fill_rrect(
            left,
            top,
            fill_r,
            top + height,
            rad,
            d2d_rgba(tone, fill_alpha),
        );
        if let Some(p) = sheen
            && state == WirelessChipState::Charging
        {
            let band_w = (fill_w * 0.38).max(8.0 * dpi);
            let bx = left + (fill_w - band_w) * p;
            let fade = (1.0 - (p * 2.0 - 1.0).abs()).clamp(0.0, 1.0);
            d2d.fill_rrect(
                bx.max(left),
                top,
                (bx + band_w).min(fill_r),
                top + height,
                rad,
                d2d_rgba((0xD1, 0xFA, 0xE5), 0.72 * fade * alpha),
            );
        }
    }
}

fn measure_state_tag(d2d: &mut DcD2d, label: &str, dpi: f32) -> f32 {
    let sf = |v: f32| v * dpi;
    let tw = d2d.measure_text_width(label, sf(10.0), DWRITE_FONT_WEIGHT_SEMI_BOLD, false);
    sf(5.5) + sf(9.5) + sf(3.5) + tw.ceil() + sf(6.0)
}

#[allow(clippy::too_many_arguments)]
fn draw_state_tag(
    d2d: &mut DcD2d,
    left: f32,
    top: f32,
    width: f32,
    state: WirelessChipState,
    coarse: bool,
    label: &str,
    alpha: f32,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) {
    let sf = |v: f32| v * dpi;
    let h = sf(16.5);
    let r = left + width;
    let b = top + h;
    let rad = sf(5.0);

    let fg_rgb = match state {
        WirelessChipState::Critical => (0xFF, 0xFF, 0xFF),
        WirelessChipState::Low => state_text_rgb(state, is_dark, pal),
        WirelessChipState::Charging => charging_text_rgb(is_dark),
        _ => pal.text_secondary,
    };
    match state {
        WirelessChipState::Critical => {
            d2d.fill_rrect(
                left,
                top,
                r,
                b,
                rad,
                d2d_rgba(danger_solid_bg(is_dark), alpha),
            );
        }
        WirelessChipState::Low => {
            d2d.fill_rrect(
                left,
                top,
                r,
                b,
                rad,
                d2d_rgba(pal.warning, (if is_dark { 0.14 } else { 0.12 }) * alpha),
            );
            d2d.stroke_dashed_rrect(
                left,
                top,
                r,
                b,
                rad,
                d2d_rgba(pal.warning, (if is_dark { 0.52 } else { 0.56 }) * alpha),
                1.0,
            );
        }
        WirelessChipState::Charging => {
            d2d.fill_rrect_bordered(
                left,
                top,
                r,
                b,
                rad,
                d2d_rgba(
                    charging_rgb(is_dark),
                    (if is_dark { 0.14 } else { 0.11 }) * alpha,
                ),
                d2d_rgba(
                    charging_rgb(is_dark),
                    (if is_dark { 0.32 } else { 0.28 }) * alpha,
                ),
                1.0,
            );
        }
        _ => {
            d2d.fill_rrect_bordered(
                left,
                top,
                r,
                b,
                rad,
                d2d_rgba(
                    pal.text_primary,
                    (if is_dark { 0.045 } else { 0.038 }) * alpha,
                ),
                d2d_rgba(
                    pal.text_primary,
                    (if is_dark { 0.085 } else { 0.09 }) * alpha,
                ),
                1.0,
            );
        }
    }

    let ico = sf(9.5);
    let ico_l = left + sf(5.0);
    let ico_t = top + (h - ico) * 0.5;
    let ico_rc = d2d_rect(ico_l, ico_t, ico_l + ico, ico_t + ico);
    match state {
        WirelessChipState::Critical => {
            let cx = ico_l + ico * 0.5;
            let cy = ico_t + ico * 0.5;
            d2d.stroke_circle(cx, cy, ico * 0.44, d2d_rgba(fg_rgb, alpha), sf(1.1));
            d2d.draw_line(
                cx,
                cy - ico * 0.22,
                cx,
                cy + ico * 0.06,
                d2d_rgba(fg_rgb, alpha),
                sf(1.2),
            );
            d2d.fill_circle(cx, cy + ico * 0.24, sf(0.75), d2d_rgba(fg_rgb, alpha));
        }
        WirelessChipState::Low => {
            d2d.draw_svg_stroke_24(PATH_LOW_TRI, ico_rc, fg_rgb, alpha, 2.2);
        }
        WirelessChipState::Charging => {
            d2d.draw_svg_fill(
                PATH_BOLT_FILL_12,
                12.0,
                ico_rc,
                charging_rgb(is_dark),
                alpha,
            );
        }
        WirelessChipState::Sleeping => {
            d2d.draw_svg_stroke_24(PATH_MOON, ico_rc, fg_rgb, alpha, 2.1);
        }
        WirelessChipState::Disconnected => {
            d2d.draw_svg_stroke_24(PATH_CROSS, ico_rc, fg_rgb, alpha, 2.2);
        }
        WirelessChipState::Normal if coarse => {
            d2d.draw_svg_stroke_24(PATH_STEPS, ico_rc, fg_rgb, alpha, 2.0);
        }
        WirelessChipState::Normal => {}
    }

    d2d.draw_text(
        label,
        d2d_rect(ico_l + ico + sf(3.0), top, r - sf(4.5), b),
        sf(10.0),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Left,
        d2d_rgba(fg_rgb, alpha),
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_undo_toast(
    d2d: &mut DcD2d,
    toast: &WirelessFlyoutToast,
    toast_rc: windows_sys::Win32::Foundation::RECT,
    undo_rc: windows_sys::Win32::Foundation::RECT,
    slide_y: f32,
    alpha: f32,
    undo_hot: bool,
    dpi: f32,
    is_dark: bool,
    pal: &opentaskbar_design::Palette,
) {
    let sf = |v: f32| v * dpi;
    let tl = toast_rc.left as f32;
    let tt = toast_rc.top as f32 + slide_y;
    let tr = toast_rc.right as f32;
    let tb = toast_rc.bottom as f32 + slide_y;
    d2d.fill_rrect_bordered(
        tl,
        tt,
        tr,
        tb,
        sf(8.0),
        d2d_rgba(pal.elevated, alpha),
        d2d_rgba(pal.border_rgb, (if is_dark { 0.95 } else { 1.0 }) * alpha),
        1.0,
    );
    let ul = undo_rc.left as f32;
    let ut = undo_rc.top as f32 + slide_y;
    let ur = undo_rc.right as f32;
    let ub = undo_rc.bottom as f32 + slide_y;
    d2d.draw_text(
        &toast.message,
        d2d_rect(tl + sf(10.0), tt, ul - sf(6.0), tb),
        sf(11.5),
        DWRITE_FONT_WEIGHT_NORMAL,
        TextAlign::Left,
        d2d_rgba(pal.text_primary, alpha),
        false,
    );
    if undo_hot {
        d2d.fill_rrect(
            ul,
            ut,
            ur,
            ub,
            sf(5.0),
            d2d_rgba(pal.accent, (if is_dark { 0.16 } else { 0.11 }) * alpha),
        );
    }
    d2d.draw_text(
        &toast.undo_label,
        d2d_rect(ul, ut, ur, ub),
        sf(11.5),
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        TextAlign::Center,
        d2d_rgba(pal.accent, alpha),
        false,
    );
}
