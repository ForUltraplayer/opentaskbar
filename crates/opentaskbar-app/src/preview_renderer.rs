//! Dock-backed chip preview renderer for the GPUI settings window.
//!
//! The settings crate owns the preview UI but not the DComp engine; this
//! adapter (in the app binary crate, next to the dock) bridges the two so
//! widget-card previews paint with the same engine as the live dock.

use std::cell::{OnceCell, RefCell};

use opentaskbar_core::settings::DockSettings;
use opentaskbar_settings::{ChipPreviewRenderer, PreviewStudioRenderer};
use opentaskbar_ui::chip_spec::{ChipChrome, ChipPaintData, WidgetChipSpec, WidgetInteraction};
use windows::core::Result;

use crate::dock::dcomp::DcompEngine;

pub struct DockChipPreviewRenderer {
    engine: OnceCell<Result<DcompEngine>>,
    /// UI family, its loaded files and the size (in bits) the engine's cached text
    /// was laid out with.
    font: RefCell<(String, u64, u32)>,
}

/// Installs the dock-backed renderer into the settings crate. The renderer
/// is thread-local there (settings UI thread only), hence the allow.
#[allow(clippy::arc_with_non_send_sync)]
pub fn install() {
    opentaskbar_settings::install_chip_preview_renderer(std::sync::Arc::new(
        DockChipPreviewRenderer::new(),
    ));
}

/// Installs the dock-backed Dynamic Island renderer into Preview Studio,
/// sharing one `DcompEngine` with [`ChipPreviewRenderer`].
#[allow(clippy::arc_with_non_send_sync)]
pub fn install_studio() {
    let renderer = std::sync::Arc::new(DockChipPreviewRenderer::new());
    opentaskbar_settings::install_chip_preview_renderer(renderer.clone());
    opentaskbar_settings::install_preview_studio_renderer(renderer);
}

impl DockChipPreviewRenderer {
    pub fn new() -> Self {
        Self {
            engine: OnceCell::new(),
            font: RefCell::default(),
        }
    }

    /// The engine, with its cached text dropped when the user picked another font
    /// or size since the last preview.
    fn engine(&self) -> &Result<DcompEngine> {
        let engine = self.engine.get_or_init(DcompEngine::for_previews);
        let font = (
            opentaskbar_design::fonts::dwrite_ui_family(),
            opentaskbar_design::fonts::font_revision(),
            opentaskbar_design::fonts::font_size().to_bits(),
        );
        if self.font.replace_with(|_| font.clone()) != font
            && let Ok(engine) = engine
        {
            engine.clear_text_format_cache();
        }
        engine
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
        self.paint_widget_chip_with_state(
            spec,
            data,
            width,
            height,
            scale,
            is_dark,
            WidgetInteraction::Idle,
            border_color,
            border_thickness,
            chrome,
        )
    }

    fn paint_widget_chip_with_state(
        &self,
        spec: &WidgetChipSpec,
        data: &ChipPaintData,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
        interaction: WidgetInteraction,
        border_color: Option<opentaskbar_design::Rgb>,
        border_thickness: f32,
        chrome: ChipChrome,
    ) -> Result<image::RgbaImage> {
        let engine = self.engine();
        engine.as_ref().map_err(Clone::clone).and_then(|engine| {
            engine.paint_widget_chip_surface(
                spec,
                width,
                height,
                scale,
                is_dark,
                interaction,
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

    fn widget_chip_width(&self, spec: &WidgetChipSpec, width: f32, height: f32) -> f32 {
        match self.engine() {
            Ok(engine) => engine.preview_chip_width(spec, width, height),
            Err(_) => width,
        }
    }
}

impl PreviewStudioRenderer for DockChipPreviewRenderer {
    fn paint_island_pill(
        &self,
        id: &str,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
    ) -> Result<image::RgbaImage> {
        self.paint_island_pill_with_battery(
            id,
            settings,
            width,
            height,
            scale,
            is_dark,
            crate::widgets::BatteryPreviewState::Normal75,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_island_pill_with_battery(
        &self,
        id: &str,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
        battery: crate::widgets::BatteryPreviewState,
    ) -> Result<image::RgbaImage> {
        let engine = self.engine().as_ref().map_err(Clone::clone)?;
        let preview_settings = crate::widgets::preview_fixtures::preview_studio_settings(settings);
        let mut runtime = crate::widgets::WidgetRuntime::for_preview(&preview_settings);
        crate::widgets::preview_fixtures::seed_preview_studio_runtime(
            &mut runtime,
            &preview_settings,
        );
        runtime.set_preview_battery(Some(battery.to_battery_info()));
        let spec = runtime.island_chip_spec(id, &preview_settings, is_dark);
        engine.paint_widget_chip_surface(
            &spec,
            width,
            height,
            scale,
            is_dark,
            WidgetInteraction::Idle,
            None,
            1.0,
            ChipChrome::Bare,
            &ChipPaintData::Live,
            |engine, width, height, paint| {
                engine.preview_pixels(width, height, &mut |dc| paint(dc))
            },
        )
    }

    fn paint_island_card(
        &self,
        id: &str,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
    ) -> Result<image::RgbaImage> {
        self.paint_island_card_with_battery(
            id,
            settings,
            width,
            height,
            scale,
            is_dark,
            crate::widgets::BatteryPreviewState::Normal75,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_island_card_with_battery(
        &self,
        id: &str,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
        battery: crate::widgets::BatteryPreviewState,
    ) -> Result<image::RgbaImage> {
        use crate::dock::dynamic_island::{ClockDetailInputs, DetailInputs, build_detail_model};

        let engine = self.engine().as_ref().map_err(Clone::clone)?;
        let preview_settings = crate::widgets::preview_fixtures::preview_studio_settings(settings);
        let mut runtime = crate::widgets::WidgetRuntime::for_preview(&preview_settings);
        crate::widgets::preview_fixtures::seed_preview_studio_runtime(
            &mut runtime,
            &preview_settings,
        );
        runtime.set_preview_battery(Some(battery.to_battery_info()));
        let inputs = DetailInputs {
            settings: &preview_settings,
            is_dark,
            width_dips: width,
            height_dips: height,
            maximized_progress: 0.0,
            header_height_dips: 34.0,
            bottom_inset: 16.0,
            scroll_offset: 0.0,
            notch_stats: false,
            allow_open_full: false,
            copied_clip: None,
            media_scrub_ratio: None,
            hovered_media_bar: false,
            clock: ClockDetailInputs::default(),
        };
        let model = build_detail_model(&mut runtime, id, &inputs);
        let spec = model.shown_spec();
        let render = model.render(&spec, "", scale, is_dark, None, None, None);
        engine.with_island_detail_paint(&render, |w, h, paint| engine.preview_pixels(w, h, paint))
    }

    fn paint_island_style_frame(
        &self,
        style: opentaskbar_core::settings::DynamicIslandStyle,
        settings: &DockSettings,
        width: f32,
        height: f32,
        scale: f32,
        is_dark: bool,
    ) -> Option<Result<image::RgbaImage>> {
        use opentaskbar_core::settings::DynamicIslandStyle;
        use opentaskbar_design::attached_island::{AttachedEdge, AttachedIslandShape};
        let engine = match self.engine() {
            Ok(engine) => engine,
            Err(err) => return Some(Err(err.clone())),
        };
        let preview_settings = crate::widgets::preview_fixtures::preview_studio_settings(settings);
        let pal = crate::design::active_palette(is_dark);
        let header = crate::dock::dynamic_island::island_header_layout(width, height, 3, 1, false);
        let attached = (style == DynamicIslandStyle::Attached).then(|| {
            let expand_t = ((height - 38.0) / (208.0 - 38.0)).clamp(0.0, 1.0);
            AttachedIslandShape::interpolated(AttachedEdge::Top, width, height, expand_t)
        });
        let top_flush = matches!(
            style,
            DynamicIslandStyle::Notch | DynamicIslandStyle::Attached
        );
        let radius_dips = if let Some(shape) = attached {
            shape.outer_radius_dips
        } else if style == DynamicIslandStyle::Notch {
            18.0
        } else {
            (height * 0.5).min(22.0)
        };
        let render = crate::dock::dcomp::IslandChromeRender {
            width_dips: width,
            height_dips: height,
            dpi: scale.max(0.5),
            is_dark,
            system_colors: None,
            opacity: preview_settings.dynamic_island_opacity.clamp(0.75, 1.0) as f32,
            background: opentaskbar_core::settings::SurfaceBackground::Solid,
            fill_rgb: pal.surface,
            top_flush,
            attached,
            radius_dips,
            layout: &header,
            current_page: 1,
            expanded: height > 60.0,
            maximized: false,
            hovered_btn: None,
            pressed_btn: None,
            controls_visible: true,
            border_rgb: pal.border_rgb,
            border_width_dips: 1.0,
            glass_host_active: false,
            dividers_dips: &[],
            show_pin: false,
            pinned: false,
            waveform_active: false,
            minimal: false,
            lyric_pill: None,
            bare: false,
        };
        Some(
            engine.with_island_chrome_paint(&render, |w, h, paint| {
                engine.preview_pixels(w, h, paint)
            }),
        )
    }

    fn open_live_island(&self, id: &str, settings: &DockSettings, is_dark: bool) -> Result<()> {
        close_live_island_window();
        let selected_id = id.to_owned();
        let mut preview_settings =
            crate::widgets::preview_fixtures::preview_studio_settings(settings);
        preview_settings.dynamic_island_enable = true;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_worker = stop.clone();
        let (tid_tx, tid_rx) = std::sync::mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name("otb-preview-island".to_owned())
            .spawn(move || {
                use windows_sys::Win32::System::Threading::GetCurrentThreadId;
                use windows_sys::Win32::UI::WindowsAndMessaging::{
                    DispatchMessageW, GetMessageW, MSG, TranslateMessage,
                };

                // SAFETY: returns the calling OS thread id.
                let tid = unsafe { GetCurrentThreadId() };
                let _ = tid_tx.send(tid);
                crate::dock::dynamic_island::register_island_class();
                let monitors = opentaskbar_platform::monitors::enumerate_display_monitors();
                let Some(monitor) = monitors
                    .iter()
                    .find(|m| m.is_primary)
                    .or_else(|| monitors.first())
                    .cloned()
                else {
                    opentaskbar_core::log::warn(
                        "PreviewStudio: no display monitor for live island",
                    );
                    return;
                };
                let mut page_ids = vec![selected_id.clone()];
                for neighbor in ["clock", "media", "weather", "quicksettings", "stats"] {
                    if neighbor != selected_id {
                        page_ids.push(neighbor.to_owned());
                    }
                }
                let mut runtime_box = Box::new(crate::widgets::WidgetRuntime::for_preview(
                    &preview_settings,
                ));
                crate::widgets::preview_fixtures::seed_preview_studio_runtime(
                    &mut runtime_box,
                    &preview_settings,
                );
                // SAFETY: `runtime_box` is heap-allocated so its address never changes,
                // stays exclusively on this UI thread, and outlives `island.destroy()`.
                let runtime =
                    unsafe { crate::dock::dynamic_island::SharedRuntime::new(&mut runtime_box) };
                let Some(mut island) = crate::dock::dynamic_island::DynamicIslandWindow::create(
                    monitor,
                    page_ids,
                    &preview_settings,
                    &monitors,
                    is_dark,
                    0,
                    runtime,
                    "preview-studio",
                ) else {
                    opentaskbar_core::log::error(
                        "PreviewStudio: failed to create live DynamicIslandWindow",
                    );
                    return;
                };
                island.set_revealed(true);
                let mut msg: MSG = unsafe { std::mem::zeroed() };
                while !stop_worker.load(std::sync::atomic::Ordering::Acquire) {
                    // SAFETY: `msg` is initialized and owned by this loop; `WM_NULL` wakes us on stop.
                    let status = unsafe { GetMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0) };
                    if status <= 0 {
                        break;
                    }
                    if stop_worker.load(std::sync::atomic::Ordering::Acquire) {
                        break;
                    }
                    // SAFETY: dispatches the retrieved message on this thread.
                    unsafe {
                        TranslateMessage(&raw const msg);
                        DispatchMessageW(&raw const msg);
                    }
                }
                island.destroy();
                drop(runtime_box);
                crate::dock::dcomp::release_thread_resources();
            });
        if let Err(err) = spawn {
            opentaskbar_core::log::error(format!(
                "PreviewStudio: failed to spawn live island thread: {err}"
            ));
            return Err(windows::Win32::Foundation::E_FAIL.into());
        }
        if let Ok(tid) = tid_rx.recv_timeout(std::time::Duration::from_secs(2))
            && let Ok(mut slot) = LIVE_ISLAND_STATE.lock()
        {
            *slot = Some((tid, stop));
        }
        Ok(())
    }

    fn close_live_island(&self) {
        close_live_island_window();
    }
}

static LIVE_ISLAND_STATE: std::sync::Mutex<
    Option<(u32, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
> = std::sync::Mutex::new(None);

fn close_live_island_window() {
    let previous = LIVE_ISLAND_STATE
        .lock()
        .ok()
        .and_then(|mut slot| slot.take());
    if let Some((tid, stop)) = previous {
        stop.store(true, std::sync::atomic::Ordering::Release);
        // SAFETY: wakes `GetMessageW` on the live island preview thread.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                tid,
                windows_sys::Win32::UI::WindowsAndMessaging::WM_NULL,
                0,
                0,
            );
        }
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

    use opentaskbar_core::settings::DockSettings;
    use opentaskbar_settings::{AppearanceSample, ChipSample, appearance_samples};

    // The island render matrix changes the process-wide language under this
    // same lock. Keep each comparison in one locale, including both paints.
    struct PreviewLocale {
        _guard: std::sync::MutexGuard<'static, ()>,
        previous: &'static str,
    }

    impl PreviewLocale {
        fn new(language: &str) -> Self {
            let guard = opentaskbar_design::theme::theme_test_guard();
            let previous = opentaskbar_core::i18n::language();
            opentaskbar_core::i18n::set_language(language);
            Self {
                _guard: guard,
                previous,
            }
        }
    }

    impl Drop for PreviewLocale {
        fn drop(&mut self) {
            opentaskbar_core::i18n::set_language(self.previous);
        }
    }

    /// Smallest size the dock gives a chip while its widgets overflow by default.
    const NARROW: f32 = 0.84;

    fn paint(
        renderer: &DockChipPreviewRenderer,
        chip: &ChipSample,
        width: f32,
        scale: f32,
        dark: bool,
    ) -> image::RgbaImage {
        let mut pixels = renderer
            .paint_widget_chip(
                &chip.spec,
                &chip.data,
                width,
                chip.height,
                scale,
                dark,
                None,
                1.0,
                ChipChrome::FrostedPill,
            )
            .expect("paint chip");
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        pixels
    }

    /// The preview box of a picker card with `chip` on it, as Settings lays it out.
    fn on_card(chip: &image::RgbaImage, width: f32, scale: f32, dark: bool) -> image::RgbaImage {
        let (box_w, box_h) = (241.0 * scale, 46.0 * scale);
        let ground = if dark {
            [32, 32, 34, 255]
        } else {
            [243, 243, 245, 255]
        };
        let mut card =
            image::RgbaImage::from_pixel(box_w as u32, box_h as u32, image::Rgba(ground));
        let fit = ((box_w - 14.0 * scale) / width).min(1.0);
        let resized;
        let chip = if fit < 1.0 {
            resized = image::imageops::resize(
                chip,
                (chip.width() as f32 * fit) as u32,
                (chip.height() as f32 * fit) as u32,
                image::imageops::FilterType::Triangle,
            );
            &resized
        } else {
            chip
        };
        let x = (i64::from(card.width()) - i64::from(chip.width())) / 2;
        let y = (i64::from(card.height()) - i64::from(chip.height())) / 2;
        image::imageops::overlay(&mut card, chip, x, y);
        card
    }

    /// Outlines of what a chip shows, without its colours: a pixel counts when its
    /// brightness steps against the next one. Rows are packed to compare them quickly.
    struct Outline {
        rows: Vec<u128>,
        width: u32,
    }

    impl Outline {
        /// Rows kept per chip, few enough that the widest one fits its columns in a word.
        const ROWS: u32 = 16;

        fn of(chip: &image::RgbaImage) -> Self {
            let columns = chip.width() * Self::ROWS / chip.height();
            assert!(columns < u128::BITS, "chip of {columns} columns");
            let (w, h) = (columns, Self::ROWS);
            let mut cells = vec![(0_i32, 0_i32); (w * h) as usize];
            for (row, line) in chip
                .as_raw()
                .chunks_exact(chip.width() as usize * 4)
                .enumerate()
            {
                let row = row as u32 * h / chip.height() * w;
                for (column, pixel) in line.as_chunks::<4>().0.iter().enumerate() {
                    let cell = &mut cells[(row + column as u32 * w / chip.width()) as usize];
                    let light = i32::from(pixel[0]) * 3 + i32::from(pixel[1]) * 6;
                    cell.0 += (light + i32::from(pixel[2])) / 10;
                    cell.1 += 1;
                }
            }
            let light = |x: u32, y: u32| {
                let (sum, count) = cells[(y * w + x) as usize];
                sum / count.max(1)
            };
            let rows = (1..h - 1)
                .map(|y| {
                    (1..w - 1)
                        .filter(|&x| {
                            let here = light(x, y);
                            [
                                light(x + 1, y),
                                light(x - 1, y),
                                light(x, y + 1),
                                light(x, y - 1),
                            ]
                            .iter()
                            .any(|side| (here - side).abs() > 24)
                        })
                        .fold(0_u128, |row, x| row | 1 << x)
                })
                .collect();
            Self { rows, width: w }
        }

        /// Share of the outlines that has no counterpart in `other`, at the best of a few
        /// horizontal positions.
        fn distance(&self, other: &Self) -> f32 {
            let centred = (self.width as i32 - other.width as i32) / 2;
            [0, centred, self.width as i32 - other.width as i32]
                .iter()
                .flat_map(|at| at - 2..=at + 2)
                .map(|at| {
                    let (mut both, mut any) = (0, 0);
                    for (left, right) in self.rows.iter().zip(&other.rows) {
                        let right = if at >= 0 { right << at } else { right >> -at };
                        both += (left & right).count_ones();
                        any += (left | right).count_ones();
                    }
                    1.0 - both as f32 / any.max(1) as f32
                })
                .fold(1.0, f32::min)
        }
    }

    struct LanguageGuard(&'static str);

    impl LanguageGuard {
        fn set(culture: &str) -> Self {
            let prev = opentaskbar_core::i18n::language();
            let _ = opentaskbar_core::i18n::set_language(culture);
            Self(prev)
        }
    }

    impl Drop for LanguageGuard {
        fn drop(&mut self) {
            let _ = opentaskbar_core::i18n::set_language(self.0);
        }
    }

    /// Looks of one widget must differ in shape, not only in colour, on their cards and on a
    /// roomy or crowded dock, and every card must show its whole design.
    #[test]
    fn every_look_keeps_a_design_of_its_own_at_every_size() {
        let _locale = PreviewLocale::new("en-US");
        let _font_guard = opentaskbar_design::fonts::lock_font_size();
        install();
        let renderer = DockChipPreviewRenderer::new();
        let settings = DockSettings::default();
        let mut nearest = Vec::new();
        for (dark, scale) in [(true, 1.0), (false, 1.5)] {
            let samples = appearance_samples(&settings, dark);
            for looks in samples.chunk_by(|a, b| a.widget == b.widget) {
                let looks: Vec<_> = looks.iter().collect();
                let outlines = looks
                    .iter()
                    .map(|look| {
                        let name = format!("{} {}", look.widget, look.look);
                        let (card, live) = (&look.card, &look.live);
                        let needed =
                            renderer.widget_chip_width(&card.spec, card.width, card.height);
                        assert!(
                            needed <= card.width + 0.5,
                            "{name}: the card gives {} of {needed}",
                            card.width
                        );
                        // The card scales a wider chip down as a whole, within reading size.
                        assert!(
                            card.width * look.card_fit <= 227.0 / 0.8,
                            "{name}: too wide for its card"
                        );
                        let dock = renderer.widget_chip_width(&live.spec, live.width, live.height);
                        [
                            (card, card.width, look.card_fit * scale),
                            (live, dock, scale),
                            (live, (dock * NARROW).floor(), scale),
                        ]
                        .map(|(chip, width, zoom)| {
                            Outline::of(&paint(&renderer, chip, width, zoom, dark))
                        })
                    })
                    .collect::<Vec<_>>();
                for (size, tier) in ["card", "dock", "narrow"].iter().enumerate() {
                    for (at, first) in outlines.iter().enumerate() {
                        for (offset, second) in outlines[at + 1..].iter().enumerate() {
                            let distance = first[size].distance(&second[size]);
                            nearest.push((
                                distance,
                                format!(
                                    "{} {tier} dark={dark}: {} / {}",
                                    looks[at].widget,
                                    looks[at].look,
                                    looks[at + 1 + offset].look
                                ),
                            ));
                        }
                    }
                }
            }
        }
        nearest.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (distance, pair) in nearest.iter().take(12) {
            eprintln!("{distance:.2} {pair}");
        }
        let (distance, pair) = &nearest[0];
        assert!(*distance >= 0.15, "{pair} look alike: {distance:.2}");
    }

    /// A crowded dock paints a fixed design smaller as a whole: names, times and counts
    /// used to lose their ends there.
    #[test]
    fn a_crowded_dock_scales_fixed_designs_instead_of_cutting_them() {
        let _locale = PreviewLocale::new("en-US");
        let _font_guard = opentaskbar_design::fonts::lock_font_size();
        install();
        let renderer = DockChipPreviewRenderer::new();
        // Original looks of the others keep the shorter readouts they always had.
        let every_look = ["powermode", "aiusage_opencode", "screentime"];
        let restyled = [
            "netspeed",
            "stats",
            "storage",
            "weather",
            "bluetoothbattery",
        ];
        let mut checked = 0;
        for look in appearance_samples(&DockSettings::default(), true) {
            let original = look.look.ends_with("Original") || look.look.ends_with("Classic");
            let widget = look.widget.as_str();
            if !every_look.contains(&widget) && (original || !restyled.contains(&widget)) {
                continue;
            }
            let live = &look.live;
            let dock = renderer.widget_chip_width(&live.spec, live.width, live.height);
            let crowded = paint(&renderer, live, dock * NARROW, 2.0, true);
            let taller = ChipSample {
                spec: live.spec.clone(),
                data: ChipPaintData::Live,
                width: dock,
                height: live.height / NARROW,
            };
            let scaled = paint(&renderer, &taller, dock, 2.0 * NARROW, true);
            let distance = Outline::of(&crowded).distance(&Outline::of(&scaled));
            eprintln!("{distance:.2} {widget} {}", look.look);
            assert!(distance < 0.2, "{widget} {}: {distance:.2}", look.look);
            checked += 1;
        }
        assert!(checked > 30, "only {checked} looks checked");
    }

    /// Writes every look of every picker as PNGs for a visual review.
    #[test]
    fn dump_appearance_gallery() {
        use std::fmt::Write as _;
        let Some(dir) = std::env::var_os("OPENTASKBAR_DUMP_APPEARANCES") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("create directory");
        let language = std::env::var("OPENTASKBAR_DUMP_LANGUAGE").unwrap_or("tr-TR".into());
        let _locale = PreviewLocale::new(&language);
        let _font_guard = opentaskbar_design::fonts::lock_font_size();
        let dark = std::env::var_os("OPENTASKBAR_DUMP_LIGHT").is_none();
        let scale = std::env::var("OPENTASKBAR_DUMP_SCALE")
            .ok()
            .and_then(|scale| scale.parse().ok())
            .unwrap_or(1.0_f32);
        let settings = DockSettings::default();
        let renderer = DockChipPreviewRenderer::new();
        let estimated = appearance_samples(&settings, dark);
        install();
        let measured = appearance_samples(&settings, dark);
        let mut manifest = String::new();
        for (index, (before, after)) in estimated.iter().zip(&measured).enumerate() {
            let save = |kind: &str, image: &image::RgbaImage| {
                image
                    .save(dir.join(format!("{index:03}-{kind}.png")))
                    .expect("save image");
            };
            let card = |sample: &AppearanceSample| {
                let (chip, zoom) = (&sample.card, sample.card_fit * scale);
                let pixels = paint(&renderer, chip, chip.width, zoom, dark);
                on_card(&pixels, chip.width * zoom, scale, dark)
            };
            save("before", &card(before));
            save("after", &card(after));
            let live = |sample: &AppearanceSample| {
                paint(&renderer, &sample.live, sample.live.width, scale, dark)
            };
            save("live-before", &live(before));
            save("live", &live(after));
            let dock =
                renderer.widget_chip_width(&after.live.spec, after.live.width, after.live.height);
            save("dock", &paint(&renderer, &after.live, dock, scale, dark));
            let narrow = (dock * NARROW).floor();
            save(
                "narrow",
                &paint(&renderer, &after.live, narrow, scale, dark),
            );
            let _ = writeln!(
                manifest,
                "{index:03}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{dock}",
                after.widget,
                after.look,
                opentaskbar_core::i18n::t(after.look),
                before.card.width,
                after.card.width,
                before.live.width,
                after.live.width,
            );
        }
        std::fs::write(dir.join("manifest.tsv"), manifest).expect("write manifest");
    }

    /// Proves that `paint_island_card` and `paint_island_pill` ignore personal
    /// fields in the supplied `DockSettings` and render deterministic RGBA pixels
    /// across all built-in catalog Dynamic Island IDs in both Dark and Light themes.
    #[test]
    fn island_preview_is_isolated_and_deterministic() {
        let _theme_guard = crate::design::theme::theme_test_guard();
        let _font_guard = opentaskbar_design::fonts::lock_font_size();
        let _lang_guard = LanguageGuard::set("en-US");
        let all_island_ids: Vec<&'static str> =
            crate::widgets::registry::builtin_catalog_ids().collect();
        assert_eq!(
            all_island_ids.len(),
            62,
            "builtin catalog count changed; review Dynamic Island determinism coverage"
        );
        let renderer = DockChipPreviewRenderer::new();
        let clean = DockSettings::default();
        let mut poisoned = DockSettings::default();
        "SecretCity".clone_into(&mut poisoned.weather_city);
        "ZZ".clone_into(&mut poisoned.prayer_country);
        "SecretPrayerCity".clone_into(&mut poisoned.prayer_city);
        poisoned.extra.insert(
            "ClipboardHistoryEnabled".to_owned(),
            serde_json::json!(true),
        );
        poisoned.extra.insert(
            "AiLocalCredentialConsent".to_owned(),
            serde_json::json!(true),
        );
        poisoned.extra.insert(
            "GitStatusRepoPath".to_owned(),
            serde_json::json!("C:\\Users\\sentinel\\private-repo"),
        );

        for is_dark in [true, false] {
            for &id in &all_island_ids {
                let card_clean = renderer
                    .paint_island_card(id, &clean, 420.0, 320.0, 1.0, is_dark)
                    .expect("clean card render");
                let card_poisoned = renderer
                    .paint_island_card(id, &poisoned, 420.0, 320.0, 1.0, is_dark)
                    .expect("poisoned card render");
                assert_eq!(
                    card_clean.as_raw(),
                    card_poisoned.as_raw(),
                    "island card pixels drifted or leaked settings for {id} (dark={is_dark})"
                );

                let pill_clean = renderer
                    .paint_island_pill(id, &clean, 180.0, 38.0, 1.0, is_dark)
                    .expect("clean pill render");
                let pill_poisoned = renderer
                    .paint_island_pill(id, &poisoned, 180.0, 38.0, 1.0, is_dark)
                    .expect("poisoned pill render");
                assert_eq!(
                    pill_clean.as_raw(),
                    pill_poisoned.as_raw(),
                    "island pill pixels drifted or leaked settings for {id} (dark={is_dark})"
                );
            }
        }
    }
}
