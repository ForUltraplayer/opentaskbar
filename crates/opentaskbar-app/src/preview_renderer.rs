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
