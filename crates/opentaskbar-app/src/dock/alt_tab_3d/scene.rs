use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::design::{self, d2d::d2d_rect as rect};
use crate::dock::dcomp::{DcompEngine, VisualNode, color_rgba, rrect};
use crate::platform::icon_cache::{self, RawIcon};
use opentaskbar_shell::tracker::RunningWindow;
use windows::Win32::Graphics::Direct2D::{Common::D2D1_GRADIENT_STOP, *};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionMatrixTransform3D, IDCompositionSurface, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_METRICS};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::core::Result;
use windows_numerics::Vector2;

use super::capture::{self, Capture};
use super::layout::{Layout, Pose};

fn child(
    engine: &DcompEngine,
    parent: &IDCompositionVisual,
    content: Option<&IDCompositionSurface>,
) -> Result<VisualNode> {
    let node = engine.create_node()?;
    node.try_set_content(content)?;
    // SAFETY: both visuals belong to the same device. New children go on top.
    unsafe {
        parent.AddVisual(&node.visual, true, None)?;
    }
    Ok(node)
}

fn place_icon(node: &VisualNode, x: f32, y: f32, side: f32) {
    let scale = side / icon_cache::ICON_PX as f32;
    node.set_transform(
        scale,
        scale,
        (x - side * 0.5).round(),
        (y - side * 0.5).round(),
    );
}

fn icon(engine: &DcompEngine, window: &RunningWindow) -> Result<IDCompositionSurface> {
    let px = icon_cache::ICON_PX;
    let cached = icon_cache::lookup_memory_cached(&window.exe_path, px)
        .map(|(width, height, pixels)| RawIcon {
            width,
            height,
            pixels: pixels.into(),
        })
        .or_else(|| icon_cache::extract_process_icon_cached(&window.exe_path));
    if let Some(raw) = cached {
        engine.create_scaled_icon_surface(&raw, px, px)
    } else {
        engine.create_fallback_tile_surface(&window.title.chars().take(1).collect::<String>(), px)
    }
}

fn backdrop(engine: &DcompEngine, w: f32, h: f32) -> Result<()> {
    // A low-resolution gradient scales smoothly and avoids a full monitor-sized allocation.
    let surface = engine.draw_surface(256, 256, |dc, _, _| {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: color_rgba(28, 35, 52, 0.52),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: color_rgba(5, 7, 14, 0.86),
            },
        ];
        // SAFETY: all brushes are local to this active D2D drawing context.
        unsafe {
            let stops = dc.CreateGradientStopCollection(
                &stops,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_BUFFER_PRECISION_8BPC_UNORM,
                D2D1_EXTEND_MODE_CLAMP,
                D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
            )?;
            let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2 { X: 128.0, Y: 115.0 },
                gradientOriginOffset: Vector2::default(),
                radiusX: 165.0,
                radiusY: 165.0,
            };
            let brush = dc.CreateRadialGradientBrush(&raw const props, None, &stops)?;
            dc.FillRectangle(std::ptr::from_ref(&rect(0.0, 0.0, 256.0, 256.0)), &brush);
        }
        Ok(())
    })?;
    child(engine, &engine.root, Some(&surface))?.set_transform(w / 256.0, h / 256.0, 0.0, 0.0);
    Ok(())
}

fn panel(
    engine: &DcompEngine,
    width: f32,
    height: f32,
    radius: f32,
    alpha: f32,
    outline: f32,
) -> Result<IDCompositionSurface> {
    engine.draw_surface(width.ceil() as u32, height.ceil() as u32, |dc, w, h| {
        let shape = rrect(1.0, 1.0, w - 1.0, h - 1.0, radius);
        // SAFETY: the surface owns the drawing context through this callback.
        unsafe {
            let fill =
                dc.CreateSolidColorBrush(std::ptr::from_ref(&color_rgba(29, 35, 48, alpha)), None)?;
            let edge = dc.CreateSolidColorBrush(
                std::ptr::from_ref(&color_rgba(255, 255, 255, outline)),
                None,
            )?;
            dc.FillRoundedRectangle(&raw const shape, &fill);
            dc.DrawRoundedRectangle(
                &raw const shape,
                &edge,
                if outline > 0.9 { 2.0 } else { 1.0 },
                None,
            );
        }
        Ok(())
    })
}

struct Card {
    root: VisualNode,
    transform: IDCompositionMatrixTransform3D,
    icon: VisualNode,
    image: VisualNode,
    surface: Option<IDCompositionSurface>,
    border: VisualNode,
    sampled: bool,
}

impl Card {
    fn preview(&mut self, engine: &DcompEngine, capture: &Capture, l: Layout) -> Result<bool> {
        if self.surface.is_none() {
            // SAFETY: dimensions are positive physical pixels bounded by the monitor.
            self.surface = Some(unsafe {
                engine.dcomp_device.CreateSurface(
                    l.width as u32,
                    l.height as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )?
            });
        }
        let Some(surface) = self.surface.as_ref() else {
            return Ok(false);
        };
        let Some(valid) = capture.update(engine, surface, l)? else {
            return Ok(false);
        };
        self.image.try_set_content(valid.then_some(surface))?;
        self.icon.set_opacity(if valid { 0.0 } else { 1.0 });
        self.sampled = true;
        Ok(true)
    }

    fn fallback(&mut self) -> Result<()> {
        self.image.try_set_content(None)?;
        self.icon.set_opacity(1.0);
        self.surface = None;
        self.sampled = true;
        Ok(())
    }
}

pub(super) struct Scene {
    engine: DcompEngine,
    group: VisualNode,
    base: IDCompositionSurface,
    outline: IDCompositionSurface,
    icons: Vec<IDCompositionSurface>,
    title: VisualNode,
    title_icon: VisualNode,
    highlight: VisualNode,
    cards: HashMap<usize, Card>,
    pub stack: Vec<(usize, Pose)>,
    pub layout: Layout,
    stream: Option<Capture>,
    snapshot: Option<(usize, Capture, Instant)>,
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.engine.detach_target();
    }
}

impl Scene {
    pub fn new(hwnd: usize, width: f32, height: f32, windows: &[RunningWindow]) -> Result<Self> {
        let engine = DcompEngine::new(hwnd)?;
        let dpi = crate::platform::win32::dpi_scale(hwnd);
        let l = Layout::new(width, height, dpi, windows.len());
        backdrop(&engine, width, height)?;
        let group = child(&engine, &engine.root, None)?;
        let base = panel(&engine, l.width, l.height, 14.0 * l.dpi, 1.0, 0.25)?;
        let outline = panel(&engine, l.width, l.height, 14.0 * l.dpi, 0.0, 1.0)?;
        let title = child(&engine, &engine.root, None)?;
        let title_icon = child(&engine, &engine.root, None)?;
        let pad = 6.0 * l.dpi;
        let total = l.slot * windows.len() as f32;
        let glass = panel(
            &engine,
            total + pad * 2.0,
            l.slot + pad * 2.0,
            l.slot * 0.5 + pad,
            0.82,
            0.25,
        )?;
        child(&engine, &engine.root, Some(&glass))?.set_transform(
            1.0,
            1.0,
            l.strip_left - pad,
            l.strip_y - l.slot * 0.5 - pad,
        );
        let accent = design::active_palette(true).accent;
        let active =
            engine.draw_surface(l.slot.ceil() as u32, l.slot.ceil() as u32, |dc, w, h| {
                // SAFETY: this brush and rounded rectangle are used only during the current draw.
                unsafe {
                    let brush = dc.CreateSolidColorBrush(
                        std::ptr::from_ref(&color_rgba(accent.0, accent.1, accent.2, 0.68)),
                        None,
                    )?;
                    dc.FillRoundedRectangle(
                        std::ptr::from_ref(&rrect(0.0, 0.0, w, h, w * 0.33)),
                        &brush,
                    );
                }
                Ok(())
            })?;
        let highlight = child(&engine, &engine.root, Some(&active))?;
        let mut icons = Vec::with_capacity(windows.len());
        for (i, window) in windows.iter().enumerate() {
            let surface = icon(&engine, window)?;
            let node = child(&engine, &engine.root, Some(&surface))?;
            place_icon(
                &node,
                l.strip_left + (i as f32 + 0.5) * l.slot,
                l.strip_y,
                l.slot * 0.68,
            );
            icons.push(surface);
        }
        Ok(Self {
            engine,
            group,
            base,
            outline,
            icons,
            title,
            title_icon,
            highlight,
            cards: HashMap::new(),
            stack: Vec::new(),
            layout: l,
            stream: None,
            snapshot: None,
        })
    }

    pub fn focus(&mut self, i: usize, window: &RunningWindow) -> Result<()> {
        self.stream = None;
        self.snapshot = None;
        if let Some(card) = self.cards.get_mut(&i) {
            card.sampled = false;
        }
        let l = self.layout;
        let y = l.center.1 + l.height * 0.5 + 32.0 * l.dpi;
        let text: Vec<u16> = window.title.encode_utf16().collect();
        let font =
            self.engine
                .cached_text_format(design::fonts::scaled_size(18.0) * l.dpi, true, 0)?;
        let height = 36.0 * l.dpi;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: text and font outlive the synchronous DirectWrite measurement.
        unsafe {
            self.engine
                .dwrite_factory
                .CreateTextLayout(&text, &font, l.width, height)?
                .GetMetrics(&raw mut metrics)?;
        }
        let width = (metrics.width + 4.0).min(l.width).ceil();
        let caption =
            self.engine
                .draw_surface(width as u32, height.ceil() as u32, |dc, w, h| {
                    // SAFETY: all drawing uses the engine's active surface and matching font.
                    unsafe {
                        let ink = dc.CreateSolidColorBrush(
                            std::ptr::from_ref(&color_rgba(255, 255, 255, 1.0)),
                            None,
                        )?;
                        dc.DrawText(
                            &text,
                            &font,
                            std::ptr::from_ref(&rect(0.0, 0.0, w, h)),
                            &ink,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                            DWRITE_MEASURING_MODE_NATURAL,
                        );
                    }
                    Ok(())
                })?;
        self.title.try_set_content(Some(&caption))?;
        let left = l.center.0 - width * 0.5 + 18.0 * l.dpi;
        self.title
            .set_transform(1.0, 1.0, left.round(), (y - height * 0.5).round());
        self.title_icon.try_set_content(Some(&self.icons[i]))?;
        place_icon(&self.title_icon, left - 22.0 * l.dpi, y, 26.0 * l.dpi);
        self.highlight.set_transform(
            1.0,
            1.0,
            l.strip_left + i as f32 * l.slot,
            l.strip_y - l.slot * 0.5,
        );
        Ok(())
    }

    fn card(&self, i: usize) -> Result<Card> {
        let engine = &self.engine;
        let l = self.layout;
        let root = engine.create_node()?;
        root.try_set_content(Some(&self.base))?;
        // SAFETY: transform and visual share the same composition device.
        let transform = unsafe {
            let matrix = engine.dcomp_device.CreateMatrixTransform3D()?;
            root.visual.SetEffect(&matrix)?;
            matrix
        };
        let icon = child(engine, &root.visual, Some(&self.icons[i]))?;
        place_icon(
            &icon,
            l.width * 0.5,
            l.height * 0.5,
            (l.height * 0.32).min(112.0 * l.dpi),
        );
        let image = child(engine, &root.visual, None)?;
        let clip = engine.create_rect_clip()?;
        DcompEngine::update_rounded_clip_rect(
            &clip,
            1.0,
            1.0,
            l.width - 1.0,
            l.height - 1.0,
            14.0 * l.dpi,
            14.0 * l.dpi,
        );
        image.set_clip(&clip);
        let border = child(engine, &root.visual, Some(&self.outline))?;
        Ok(Card {
            root,
            transform,
            icon,
            image,
            surface: None,
            border,
            sampled: false,
        })
    }

    pub fn arrange(&mut self, selected: usize, offset: f32) -> Result<()> {
        let stack = self.layout.cards(self.icons.len(), selected, offset);
        let reorder = stack.iter().map(|p| p.0).ne(self.stack.iter().map(|p| p.0));
        if reorder {
            self.group.remove_all_children();
            self.cards.retain(|i, _| stack.iter().any(|p| p.0 == *i));
        }
        for &(index, pose) in &stack {
            if !self.cards.contains_key(&index) {
                let card = self.card(index)?;
                self.cards.insert(index, card);
            }
            let card = &self.cards[&index];
            let matrix = pose.matrix(self.layout);
            // SAFETY: each card belongs to this visual tree, ordered back to front.
            unsafe {
                if reorder {
                    self.group.visual.AddVisual(&card.root.visual, true, None)?;
                }
                card.transform.SetMatrix(&raw const matrix)?;
            }
            card.root.set_opacity(pose.alpha);
            card.border
                .set_opacity(if index == selected { 1.0 } else { 0.0 });
        }
        self.stack = stack;
        self.commit()
    }

    pub fn refresh(&mut self, windows: &[RunningWindow], selected: usize) -> Result<()> {
        let Some(card) = self.cards.get_mut(&selected) else {
            return Ok(());
        };
        let window = &windows[selected];
        if !capture::available(window) {
            self.stream = None;
            card.fallback()?;
        } else if let Some(stream) = &self.stream {
            if card.preview(&self.engine, stream, self.layout).is_err() {
                self.stream = None;
                card.fallback()?;
            }
        } else if !card.sampled {
            self.stream = Capture::start(window).ok();
            card.sampled = self.stream.is_none();
        }
        // Keep one live stream. Side cards get one snapshot at a time, nearest first.
        if let Some((i, stream, started)) = self.snapshot.take() {
            if let Some(card) = self.cards.get_mut(&i) {
                if !capture::available(&windows[i])
                    || started.elapsed() > Duration::from_millis(350)
                {
                    card.fallback()?;
                } else {
                    match card.preview(&self.engine, &stream, self.layout) {
                        Ok(false) => self.snapshot = Some((i, stream, started)),
                        Ok(true) => {}
                        Err(_) => card.fallback()?,
                    }
                }
            }
        } else if let Some(&(i, _)) = self
            .stack
            .iter()
            .rev()
            .find(|(i, _)| *i != selected && !self.cards[i].sampled)
        {
            if capture::available(&windows[i])
                && let Ok(stream) = Capture::start(&windows[i])
            {
                self.snapshot = Some((i, stream, Instant::now()));
            } else if let Some(card) = self.cards.get_mut(&i) {
                card.fallback()?;
            }
        }
        self.commit()
    }

    fn commit(&self) -> Result<()> {
        // SAFETY: called on the owning UI thread after all surface draws have ended.
        unsafe { self.engine.dcomp_device.Commit() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::{
        Foundation::HWND, Graphics::Gdi::UpdateWindow, UI::WindowsAndMessaging::*,
    };

    struct Fixture(HWND);

    impl Drop for Fixture {
        fn drop(&mut self) {
            // SAFETY: the test creates and destroys each fixture on the same thread.
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }

    fn fixture(style: u32, extended: u32) -> Result<Fixture> {
        // SAFETY: STATIC is a system class. No user data or custom callbacks.
        let hwnd = unsafe {
            CreateWindowExW(
                extended | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                windows::core::w!("STATIC").as_ptr(),
                std::ptr::null(),
                WS_POPUP | style,
                32,
                32,
                320,
                180,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(windows::core::Error::from_thread());
        }
        Ok(Fixture(hwnd))
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop with D3D11 and window capture"]
    fn composition_and_capture_smoke() -> Result<()> {
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: balances the successful initialization below.
                unsafe {
                    CoUninitialize();
                }
            }
        }
        // SAFETY: the test owns this thread and releases the scene before COM.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        let _apartment = Apartment;
        let target = fixture(0, WS_EX_NOREDIRECTIONBITMAP)?;
        const SS_WHITERECT: u32 = 6;
        let source = fixture(SS_WHITERECT, 0)?;
        // SAFETY: only the test's blank fixture is shown and captured.
        unsafe {
            ShowWindow(source.0, SW_SHOWNOACTIVATE);
            UpdateWindow(source.0);
        }
        let window = RunningWindow {
            hwnd: source.0 as usize,
            pid: std::process::id(),
            title: "Fixture".into(),
            exe_path: String::new(),
            aumid: String::new(),
            is_foreground: false,
        };
        let windows: [RunningWindow; 3] = std::array::from_fn(|_| window.clone());
        let mut scene = Scene::new(target.0 as usize, 320.0, 180.0, &windows)?;
        scene.focus(1, &window)?;
        scene.arrange(1, 0.5)?;
        scene.arrange(1, 0.0)?;
        let stream = Capture::start(&window)?;
        let start = Instant::now();
        let card = scene.cards.get_mut(&1).unwrap();
        while !card.preview(&scene.engine, &stream, scene.layout)? {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "WGC frame timed out"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(card.image.state.content.get().is_some_and(|id| id != 0));
        card.fallback()?;
        assert!(card.surface.is_none());
        scene.commit()
    }
}
