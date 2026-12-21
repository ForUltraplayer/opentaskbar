//! Dock-backed chip preview renderer for the GPUI settings window.
//!
//! The settings crate owns the preview UI but not the DComp engine; this
//! adapter (in the app binary crate, next to the dock) bridges the two so
//! widget-card previews paint with the same engine as the live dock.

use std::cell::OnceCell;

use opentaskbar_settings::ChipPreviewRenderer;
use opentaskbar_ui::chip_spec::{ChipChrome, ChipPaintData, WidgetChipSpec, WidgetInteraction};
use windows::core::Result;

use crate::dock::dcomp::DcompEngine;

pub struct DockChipPreviewRenderer {
    engine: OnceCell<Result<DcompEngine>>,
}

/// Installs the dock-backed renderer into the settings crate. The renderer
/// is thread-local there (settings UI thread only), hence the allow.
#[allow(clippy::arc_with_non_send_sync)]
pub fn install() {
    opentaskbar_settings::install_chip_preview_renderer(std::sync::Arc::new(
        DockChipPreviewRenderer::new(),
    ));
}

impl DockChipPreviewRenderer {
    pub fn new() -> Self {
        Self {
            engine: OnceCell::new(),
        }
    }
}

impl ChipPreviewRenderer for DockChipPreviewRenderer {
    fn paint_widget_chip(
        &self,
        spec: &WidgetChipSpec,
        data: &ChipPaintData,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
        border_color: Option<opentaskbar_design::Rgb>,
        border_thickness: f32,
        chrome: ChipChrome,
    ) -> Result<image::RgbaImage> {
        let engine = self.engine.get_or_init(DcompEngine::for_previews);
        engine.as_ref().map_err(Clone::clone).and_then(|engine| {
            engine.paint_widget_chip_surface(
                spec,
                width,
                height,
                scale,
                is_dark,
                WidgetInteraction::Idle,
                border_color,
                border_thickness,
                chrome,
                data,
                |engine, width, height, paint| {
                    engine.preview_pixels(width, height, &mut |dc| paint(dc))
                },
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::WirelessBatteryAppearance as Look;
    use opentaskbar_ui::chip_spec::{
        BluetoothChipDevice as Device, WirelessBatterySizeTier as Tier, WirelessChipState as State,
        bluetooth_chip_width_dips,
    };
    use opentaskbar_widgets::telemetry::BluetoothDeviceKind as Kind;

    #[test]
    fn wireless_appearance_surfaces() -> std::result::Result<(), Box<dyn std::error::Error>> {
        let renderer = DockChipPreviewRenderer::new();
        let dir = std::env::var_os("OPENTASKBAR_DUMP_WIRELESS").map(std::path::PathBuf::from);
        if let Some(path) = &dir {
            std::fs::create_dir_all(path)?;
        }
        for dark in [true, false] {
            let theme = if dark { "dark" } else { "light" };
            for look in [
                Look::Classic,
                Look::Ring,
                Look::RingPercent,
                Look::SingleFocus,
                Look::CompactColumns,
                Look::FilledCapsule,
            ] {
                for shelf in [32, 40, 48, 58] {
                    if shelf != 48 && look != Look::RingPercent {
                        continue;
                    }
                    let tier = Tier::from_shelf_dips(shelf as f32);
                    let devices = vec![
                        Device::simple("mouse", "Mouse", Kind::Mouse, 84, State::Normal),
                        Device::simple("keyboard", "Keyboard", Kind::Keyboard, 76, State::Charging),
                        Device::simple("headset", "Headset", Kind::Headphones, 16, State::Low),
                        Device::simple("pad", "Controller", Kind::Gamepad, 8, State::Critical),
                    ];
                    let width = bluetooth_chip_width_dips(look, tier, &devices);
                    let mut pixels = renderer.paint_widget_chip(
                        &WidgetChipSpec::Bluetooth {
                            appearance: look,
                            tier,
                            devices,
                        },
                        &ChipPaintData::Live,
                        width,
                        (shelf - 8) as f32,
                        2.0,
                        dark,
                        None,
                        0.0,
                        ChipChrome::Card,
                    )?;
                    assert!(pixels.pixels().any(|p| p[3] != 0));
                    if let Some(path) = &dir {
                        // GPUI expects straight-alpha BGRA. Composite over the shelf for PNG review.
                        let background = if dark { 24_u16 } else { 245 };
                        for pixel in pixels.pixels_mut() {
                            pixel.0.swap(0, 2);
                            let alpha = u16::from(pixel[3]);
                            for channel in &mut pixel.0[..3] {
                                *channel = ((u16::from(*channel) * alpha
                                    + background * (255 - alpha)
                                    + 127)
                                    / 255) as u8;
                            }
                            pixel[3] = 255;
                        }
                        pixels.save(path.join(format!("chip-{look:?}-{shelf}-{theme}.png")))?;
                    }
                }
            }
        }
        Ok(())
    }
}
