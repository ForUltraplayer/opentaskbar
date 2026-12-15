//! Window-only capture. Never fall back to sampling the desktop behind a protected window.
use std::mem::ManuallyDrop;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use super::cache::{self, PreviewKey};
use crate::design::{d2d::d2d_rect as rect, spatial_glass};
use crate::dock::dcomp::{DcompEngine, bgra_upload_pitch, color_rgba};
use opentaskbar_shell::tracker::RunningWindow;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HWND, POINT, S_OK};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectComposition::IDCompositionSurface;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::System::WinRT::{
    Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
    Graphics::Capture::IGraphicsCaptureItemInterop,
};
use windows::core::{IInspectable, Interface, Result, factory};
use windows_numerics::{Matrix3x2, Vector2};
use windows_sys::Win32::{
    Foundation::{HWND as RawHwnd, RECT as RawRect, SIZE},
    Graphics::Dwm::{
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
        DWMWA_CLOAKED, DwmGetWindowAttribute, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail,
        DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    },
    Graphics::Gdi::{COLOR_DESKTOP, GetSysColor},
    System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, FindWindowExW, FindWindowW, GetClassNameW,
        GetSystemMetrics, GetWindowDisplayAffinity, GetWindowRect, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETDESKWALLPAPER,
        SW_SHOWNOACTIVATE, ShowWindow, SystemParametersInfoW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_EX_TRANSPARENT, WS_POPUP,
    },
};

fn live_key(hwnd: usize, expected_pid: u32) -> bool {
    if hwnd == 0 {
        return false;
    }
    let mut pid = 0;
    // SAFETY: read-only Win32 queries with caller-owned output storage.
    unsafe {
        GetWindowThreadProcessId(hwnd as RawHwnd, &raw mut pid) != 0
            && pid == expected_pid
            && IsWindowVisible(hwnd as RawHwnd) != 0
    }
}

fn is_cloaked(hwnd: RawHwnd) -> bool {
    let mut cloaked: u32 = 0;
    // SAFETY: read-only DWM attribute query into caller-owned u32.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            std::ptr::from_mut(&mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    hr == 0 && cloaked != 0
}

pub(super) fn live(window: &RunningWindow) -> bool {
    live_key(window.hwnd, window.pid)
}

pub(super) fn available_key(key: PreviewKey) -> bool {
    let mut affinity = 0;
    // SAFETY: read-only queries. Minimized (`IsIconic`) windows are supported via
    // an offscreen DWM thumbnail host in `Capture::start`, while cloaked windows
    // cannot produce live frames and are excluded. On systems that cannot report
    // affinity WGC still enforces exclusion and we reject empty frames before display.
    unsafe {
        live_key(key.hwnd, key.pid)
            && !is_cloaked(key.hwnd as RawHwnd)
            && (GetWindowDisplayAffinity(key.hwnd as RawHwnd, &raw mut affinity) == 0
                || affinity == 0)
    }
}

pub(super) fn available(window: &RunningWindow) -> bool {
    available_key(PreviewKey::new(window.hwnd, window.pid))
}

/// Returns the non-minimized outer dimensions of a live window for cache validation.
pub(super) fn window_source_size(hwnd: RawHwnd) -> Option<(u32, u32)> {
    if hwnd.is_null() {
        return None;
    }
    // SAFETY: read-only Win32 geometry queries on a caller-supplied handle.
    unsafe {
        if IsIconic(hwnd) != 0 {
            return None;
        }
        let mut r = RawRect::default();
        if GetWindowRect(hwnd, &raw mut r) == 0 {
            return None;
        }
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        (w > 0 && h > 0).then_some((w as u32, h as u32))
    }
}

/// Queries `(memory_load_pct, avail_phys_bytes)` for cache pressure release.
pub(super) fn system_memory_status() -> Option<(u32, u64)> {
    // SAFETY: `MEMORYSTATUSEX` is a plain-data C struct and `dwLength` is initialized
    // before passing it to `GlobalMemoryStatusEx`.
    let (ok, status) = unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&raw mut status) != 0, status)
    };
    ok.then_some((status.dwMemoryLoad, status.ullAvailPhys))
}

/// Vertical falloff for a mirrored card, in card-local space. The reflection is
/// flipped, so the strong end is at the bottom edge (`y = height`).
///
/// # Safety
/// `dc` must be inside an active draw.
pub(super) unsafe fn reflection_fade(
    dc: &ID2D1DeviceContext,
    height: f32,
    rgb: (u8, u8, u8),
) -> Result<ID2D1LinearGradientBrush> {
    let stop = |position, alpha| D2D1_GRADIENT_STOP {
        position,
        color: color_rgba(rgb.0, rgb.1, rgb.2, alpha),
    };
    let stops = [stop(0.0, 1.0), stop(0.45, 0.38), stop(1.0, 0.0)];
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: Vector2 { X: 0.0, Y: height },
        endPoint: Vector2 {
            X: 0.0,
            Y: height * 0.2,
        },
    };
    // SAFETY: the caller guarantees an active drawing context.
    unsafe {
        let stops = dc.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )?;
        dc.CreateLinearGradientBrush(&raw const props, None, &stops)
    }
}

/// Starts drawing on a cleared surface.
///
/// # Safety
/// The caller must call `EndDraw` on the same surface.
unsafe fn begin(surface: &IDCompositionSurface) -> Result<ID2D1DeviceContext> {
    let mut origin = POINT::default();
    // SAFETY: BeginDraw's offset addresses the atlas region of this surface.
    unsafe {
        let dc: ID2D1DeviceContext = surface.BeginDraw(None, &raw mut origin)?;
        dc.SetDpi(96.0, 96.0);
        dc.SetTransform(&Matrix3x2::translation(origin.x as f32, origin.y as f32));
        dc.Clear(None);
        Ok(dc)
    }
}

/// Runs `draw` through a layer whose alpha follows [`reflection_fade`].
///
/// # Safety
/// `dc` must be inside an active draw.
unsafe fn draw_faded(
    dc: &ID2D1DeviceContext,
    width: f32,
    height: f32,
    draw: impl FnOnce() -> Result<()>,
) -> Result<()> {
    // SAFETY: the layer is popped and its brush released before returning.
    unsafe {
        let fade: ID2D1Brush = reflection_fade(dc, height, (255, 255, 255))?.cast()?;
        let mut params = D2D1_LAYER_PARAMETERS1 {
            contentBounds: rect(0.0, 0.0, width, height),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: ManuallyDrop::new(Some(fade)),
            ..Default::default()
        };
        dc.PushLayer(&raw const params, None);
        let result = draw();
        dc.PopLayer();
        ManuallyDrop::drop(&mut params.opacityBrush);
        result
    }
}

/// Offscreen DWM thumbnail host used to capture minimized (`IsIconic`) windows
/// whose last-rendered surface is still held by DWM even when the user is on the desktop.
struct ThumbnailHost {
    hwnd: RawHwnd,
    thumb: isize,
}

impl ThumbnailHost {
    fn new(target_hwnd: RawHwnd) -> Result<Self> {
        // SAFETY: read-only virtual screen metrics and an offscreen tool window
        // owned by this thread, destroyed on drop.
        unsafe {
            let vleft = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vtop = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let raw_host = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                windows::core::w!("STATIC").as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                vleft.saturating_sub(4096),
                vtop.saturating_sub(4096),
                64,
                64,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if raw_host.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            let mut thumb: isize = 0;
            let reg_hr = DwmRegisterThumbnail(raw_host, target_hwnd, &raw mut thumb);
            if reg_hr < 0 || thumb == 0 {
                DestroyWindow(raw_host);
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    reg_hr,
                )));
            }
            let host = Self {
                hwnd: raw_host,
                thumb,
            };
            let mut src_size = SIZE { cx: 0, cy: 0 };
            let query_hr = DwmQueryThumbnailSourceSize(thumb, &raw mut src_size);
            if query_hr < 0 || src_size.cx <= 0 || src_size.cy <= 0 {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    if query_hr < 0 { query_hr } else { -1 },
                )));
            }
            // Cap the offscreen host to a high-detail preview size to avoid double downscaling.
            let max_dim = 1280.0_f32;
            let scale = (max_dim / src_size.cx as f32)
                .min(max_dim / src_size.cy as f32)
                .min(1.0);
            let width = ((src_size.cx as f32 * scale).round() as i32).clamp(16, 1920);
            let height = ((src_size.cy as f32 * scale).round() as i32).clamp(16, 1080);
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowPos(
                raw_host,
                std::ptr::null_mut(),
                vleft.saturating_sub(width).saturating_sub(256),
                vtop.saturating_sub(height).saturating_sub(256),
                width,
                height,
                windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE
                    | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOZORDER
                    | windows_sys::Win32::UI::WindowsAndMessaging::SWP_NOOWNERZORDER,
            );
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY,
                rcDestination: RawRect {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                },
                rcSource: RawRect::default(),
                opacity: 255,
                fVisible: 1,
                fSourceClientAreaOnly: 0,
            };
            let upd_hr = DwmUpdateThumbnailProperties(thumb, &raw const props);
            if upd_hr < 0 {
                return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                    upd_hr,
                )));
            }
            ShowWindow(raw_host, SW_SHOWNOACTIVATE);
            Ok(host)
        }
    }
}

impl Drop for ThumbnailHost {
    fn drop(&mut self) {
        // SAFETY: both handles were created by `ThumbnailHost::new` on this thread.
        unsafe {
            if self.thumb != 0 {
                let _: i32 = DwmUnregisterThumbnail(self.thumb);
            }
            if !self.hwnd.is_null() {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

/// Downscaled premultiplied BGRA8 snapshot produced on the first verified frame
/// for the in-memory warm preview cache.
pub(super) struct CapturedSnapshot {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub source_size: Option<(u32, u32)>,
}

/// Outcome of polling a capture session for its latest frame.
pub(super) enum PaintOutcome {
    /// No frame has been delivered yet.
    NoFrame,
    /// A blank or capture-excluded frame arrived; keep waiting.
    Blank,
    /// A non-empty frame was painted onto the target composition surface.
    Painted(Option<CapturedSnapshot>),
}

pub(super) struct Capture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    frame_token: Option<i64>,
    /// Armed until the first verified frame is painted so `FrameArrived` wakes the
    /// UI thread immediately during initial capture without spamming live video frames.
    notify_armed: Arc<AtomicBool>,
    source_hwnd: RawHwnd,
    /// Kept alive for minimized windows so DWM continues compositing into it
    /// while WGC captures the offscreen thumbnail host.
    _host: Option<ThumbnailHost>,
    /// Set once a non-empty frame has been verified; avoids per-frame GPU->CPU
    /// readback stalls on subsequent live frames of the same window.
    verified: bool,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.notify_armed.store(false, Ordering::Release);
        if let Some(token) = self.frame_token.take() {
            drop(self.pool.RemoveFrameArrived(token));
        }
        drop(self.session.Close());
        drop(self.pool.Close());
    }
}

impl Capture {
    pub fn start(window: &RunningWindow) -> Result<Self> {
        Self::start_hwnd(window.hwnd as RawHwnd, 2)
    }

    pub fn start_snapshot(window: &RunningWindow) -> Result<Self> {
        Self::start_hwnd(window.hwnd as RawHwnd, 1)
    }

    pub fn start_hwnd(raw_hwnd: RawHwnd, buffer_count: i32) -> Result<Self> {
        let dxgi: IDXGIDevice = spatial_glass::shared_d3d11_device()?.cast()?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: read-only Win32 query on a live window handle.
        let is_iconic = unsafe { IsIconic(raw_hwnd) != 0 };
        let host = if is_iconic {
            Some(ThumbnailHost::new(raw_hwnd)?)
        } else {
            None
        };
        let capture_hwnd = host.as_ref().map_or(HWND(raw_hwnd), |h| HWND(h.hwnd));
        // SAFETY: the caller checks window identity and capture eligibility,
        // and the DXGI device is held until WinRT acquires its own reference.
        let (item, device) = unsafe {
            let item: GraphicsCaptureItem = interop.CreateForWindow(capture_hwnd)?;
            (
                item,
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?
                    .cast::<windows::Graphics::DirectX::Direct3D11::IDirect3DDevice>()?,
            )
        };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            buffer_count.max(1),
            item.Size()?,
        )?;
        let notify_armed = Arc::new(AtomicBool::new(true));
        let armed_cb = Arc::clone(&notify_armed);
        let frame_token = pool
            .FrameArrived(
                &TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                    if armed_cb.load(Ordering::Acquire) {
                        super::notify_frame_ready();
                    }
                    Ok(())
                }),
            )
            .ok();
        let session = pool.CreateCaptureSession(&item)?;
        let capture = Self {
            session,
            pool,
            frame_token,
            notify_armed,
            source_hwnd: raw_hwnd,
            _host: host,
            verified: false,
        };
        drop(capture.session.SetIsCursorCaptureEnabled(false));
        drop(capture.session.SetIsBorderRequired(false));
        capture.session.StartCapture()?;
        Ok(capture)
    }

    pub fn update(
        &mut self,
        engine: &DcompEngine,
        surface: &IDCompositionSurface,
        mirror: Option<&IDCompositionSurface>,
        surface_w: f32,
        surface_h: f32,
        capture_snapshot: bool,
    ) -> Result<PaintOutcome> {
        // Drain any queued older frames so we always paint the most recent one.
        let mut latest: Option<Direct3D11CaptureFrame> = None;
        loop {
            match self.pool.TryGetNextFrame() {
                Ok(frame) => {
                    if let Some(prev) = latest.replace(frame) {
                        drop(prev.Close());
                    }
                }
                Err(e) if e.code() == S_OK => break,
                Err(e) => {
                    if let Some(prev) = latest {
                        drop(prev.Close());
                    }
                    return Err(e);
                }
            }
        }
        let Some(frame) = latest else {
            return Ok(PaintOutcome::NoFrame);
        };
        let needs_probe = !self.verified;
        let want_snapshot = capture_snapshot && !self.verified;
        let result = paint(
            &frame,
            engine,
            surface,
            mirror,
            surface_w,
            surface_h,
            needs_probe,
            want_snapshot,
            self.source_hwnd,
        );
        frame.Close()?;
        match result {
            Ok(PaintOutcome::Painted(snapshot)) => {
                self.verified = true;
                self.notify_armed.store(false, Ordering::Release);
                Ok(PaintOutcome::Painted(snapshot))
            }
            Ok(other) => Ok(other),
            Err(e) => Err(e),
        }
    }
}

/// Renders a downscaled premultiplied BGRA8 bitmap on the GPU and copies it to a small
/// CPU staging buffer in a single pass.
fn readback_premultiplied_bgra(
    engine: &DcompEngine,
    width: u32,
    height: u32,
    draw: impl FnOnce(&ID2D1DeviceContext) -> Result<()>,
) -> Result<Vec<u8>> {
    let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U { width, height };
    let mut props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: windows::Win32::Graphics::Direct2D::Common::D2D1_PIXEL_FORMAT {
            format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        ..Default::default()
    };
    // SAFETY: target and staging bitmaps belong to `dc`; `SetTarget(None)`, `EndDraw`,
    // and `Unmap` always balance before returning, and pixels are copied out before `Unmap`.
    unsafe {
        let dc = engine
            ._d2d_device
            .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let target = dc.CreateBitmap(size, None, 0, &raw const props)?;
        dc.SetTarget(&target);
        dc.SetDpi(96.0, 96.0);
        dc.BeginDraw();
        dc.Clear(None);
        let draw_res = draw(&dc);
        let end_res = dc.EndDraw(None, None);
        dc.SetTarget(None);
        draw_res?;
        end_res?;

        props.bitmapOptions = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
        let staging = dc.CreateBitmap(size, None, 0, &raw const props)?;
        staging.CopyFromBitmap(None, &target, None)?;
        let row_bytes = (width as usize).saturating_mul(4);
        let mut bgra = vec![0u8; row_bytes.saturating_mul(height as usize)];
        let mapped = staging.Map(D2D1_MAP_OPTIONS_READ)?;
        for (y, dst_row) in bgra.chunks_exact_mut(row_bytes).enumerate() {
            let src = mapped.bits.add(y * mapped.pitch as usize);
            dst_row.copy_from_slice(std::slice::from_raw_parts(src, row_bytes));
        }
        staging.Unmap()?;
        Ok(bgra)
    }
}

#[allow(clippy::too_many_arguments)]
fn paint(
    frame: &Direct3D11CaptureFrame,
    engine: &DcompEngine,
    surface: &IDCompositionSurface,
    mirror: Option<&IDCompositionSurface>,
    surface_w: f32,
    surface_h: f32,
    needs_probe: bool,
    want_snapshot: bool,
    source_hwnd: RawHwnd,
) -> Result<PaintOutcome> {
    let size = frame.ContentSize()?;
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    // SAFETY: the WGC frame remains checked out until both draws complete.
    // BeginDraw's offset addresses the atlas region assigned to this surface.
    unsafe {
        let texture: IDXGISurface = access.GetInterface()?;
        let desc = texture.GetDesc()?;
        let (w, h) = (size.Width as f32, size.Height as f32);
        if w <= 0.0 || h <= 0.0 || w > desc.Width as f32 || h > desc.Height as f32 {
            return Ok(PaintOutcome::Blank);
        }
        let full_src = rect(0.0, 0.0, w, h);
        let draw = |dc: &ID2D1DeviceContext,
                    src_rect: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F,
                    dest,
                    mode: D2D1_INTERPOLATION_MODE|
         -> Result<()> {
            let bitmap = dc.CreateBitmapFromDxgiSurface(&texture, None)?;
            dc.DrawBitmap(
                &bitmap,
                Some(&raw const dest),
                1.0,
                mode,
                Some(&raw const src_rect),
                None,
            );
            Ok(())
        };
        let mut snapshot = None;
        if needs_probe || want_snapshot {
            // One GPU-downsampled readback serves both the non-blank verification probe
            // and the in-memory warm preview cache on the first frame only.
            let (rw, rh, keep_snapshot) =
                if want_snapshot && let Some((cw, ch)) = cache::cache_dimensions(w, h) {
                    (cw, ch, true)
                } else {
                    (12, 8, false)
                };
            let bgra = readback_premultiplied_bgra(engine, rw, rh, |dc| {
                draw(
                    dc,
                    full_src,
                    rect(0.0, 0.0, rw as f32, rh as f32),
                    D2D1_INTERPOLATION_MODE_LINEAR,
                )
            })?;
            if !cache::has_non_blank_content(rw, rh, &bgra) {
                return Ok(PaintOutcome::Blank);
            }
            if keep_snapshot {
                snapshot = Some(CapturedSnapshot {
                    width: rw,
                    height: rh,
                    bgra,
                    source_size: window_source_size(source_hwnd),
                });
            }
        }
        // Center-crop (`cover`) via `src` so the preview fills the entire card edge-to-edge
        // without stretching and without drawing outside the DComp surface atlas bounds.
        let scale = (surface_w / w).max(surface_h / h);
        let src_w = (surface_w / scale).min(w);
        let src_h = (surface_h / scale).min(h);
        let src_x = (w - src_w) * 0.5;
        let src_y = (h - src_h) * 0.5;
        let cover_src = rect(src_x, src_y, src_x + src_w, src_y + src_h);
        let dest = rect(0.0, 0.0, surface_w, surface_h);
        let dc = begin(surface)?;
        let result = draw(
            &dc,
            cover_src,
            dest,
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        );
        surface.EndDraw()?;
        result?;
        if let Some(mirror) = mirror {
            let dc = begin(mirror)?;
            let result = draw_faded(&dc, surface_w, surface_h, || {
                draw(&dc, cover_src, dest, D2D1_INTERPOLATION_MODE_LINEAR)
            });
            mirror.EndDraw()?;
            result?;
        }
        Ok(PaintOutcome::Painted(snapshot))
    }
}

fn window_class_name(hwnd: RawHwnd) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: read-only class name query into caller-owned buffer.
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

fn find_live_wallpaper_child(parent: RawHwnd, depth: u8) -> Option<RawHwnd> {
    if parent.is_null() || depth > 2 {
        return None;
    }
    let mut child = std::ptr::null_mut();
    loop {
        // SAFETY: read-only child enumeration on a live Win32 window.
        child = unsafe { FindWindowExW(parent, child, std::ptr::null(), std::ptr::null()) };
        if child.is_null() {
            return None;
        }
        // SAFETY: read-only visibility and rect queries.
        if unsafe { IsWindowVisible(child) } == 0 {
            continue;
        }
        let class = window_class_name(child);
        if class == "SHELLDLL_DefView" {
            continue;
        }
        if class == "WorkerW" {
            if let Some(found) = find_live_wallpaper_child(child, depth + 1) {
                return Some(found);
            }
            continue;
        }
        let mut r = RawRect::default();
        // SAFETY: initialized output RECT for read-only bounds query.
        if unsafe { GetWindowRect(child, &raw mut r) } != 0
            && (r.right - r.left) > 64
            && (r.bottom - r.top) > 64
        {
            return Some(child);
        }
    }
}

/// Locates the top-level desktop host (`Progman` on Win11 24H2+ or a sibling `WorkerW`
/// on Win10/11) that contains a live wallpaper renderer child (e.g. Wallpaper Engine, Lively).
/// WGC `CreateForWindow` requires a top-level HWND, so we return the host rather than the child.
pub(super) fn find_live_wallpaper_hwnd() -> Option<RawHwnd> {
    // SAFETY: read-only Win32 window hierarchy queries.
    unsafe {
        let progman = FindWindowW(windows::core::w!("Progman").as_ptr(), std::ptr::null());
        if find_live_wallpaper_child(progman, 0).is_some() {
            return Some(progman);
        }
        let mut workerw = std::ptr::null_mut();
        loop {
            workerw = FindWindowExW(
                std::ptr::null_mut(),
                workerw,
                windows::core::w!("WorkerW").as_ptr(),
                std::ptr::null(),
            );
            if workerw.is_null() {
                return None;
            }
            let has_defview = !FindWindowExW(
                workerw,
                std::ptr::null_mut(),
                windows::core::w!("SHELLDLL_DefView").as_ptr(),
                std::ptr::null(),
            )
            .is_null();
            if !has_defview && find_live_wallpaper_child(workerw, 0).is_some() {
                return Some(workerw);
            }
        }
    }
}

struct CachedWallpaper {
    path: String,
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

static WALLPAPER_CACHE: Mutex<Option<CachedWallpaper>> = Mutex::new(None);

fn current_wallpaper_path() -> Option<String> {
    let mut buf = [0u16; 520];
    // SAFETY: `buf` is a caller-owned UTF-16 buffer for `SPI_GETDESKWALLPAPER`.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            buf.as_mut_ptr().cast(),
            0,
        ) != 0
    };
    if !ok {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..len]);
    (!path.is_empty()).then_some(path)
}

fn load_wallpaper_bgra(path: &str) -> Option<(u32, u32, Vec<u8>)> {
    if let Ok(guard) = WALLPAPER_CACHE.lock()
        && let Some(cached) = guard.as_ref()
        && cached.path == path
    {
        return Some((cached.width, cached.height, cached.bgra.clone()));
    }
    let img = image::open(path).ok()?;
    // Downscale huge 4K/8K wallpapers once on load so subsequent opens are instant.
    let img = if img.width() > 1280 || img.height() > 1280 {
        img.resize(1280, 1280, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for px in rgba.as_chunks::<4>().0 {
        let a = u16::from(px[3]);
        let r = ((u16::from(px[0]) * a) / 255) as u8;
        let g = ((u16::from(px[1]) * a) / 255) as u8;
        let b = ((u16::from(px[2]) * a) / 255) as u8;
        bgra.extend_from_slice(&[b, g, r, px[3]]);
    }
    if let Ok(mut guard) = WALLPAPER_CACHE.lock() {
        *guard = Some(CachedWallpaper {
            path: path.to_owned(),
            width,
            height,
            bgra: bgra.clone(),
        });
    }
    Some((width, height, bgra))
}

/// Paints a premultiplied BGRA8 buffer edge-to-edge (`cover` crop) into a card surface
/// and optional reflection mirror.
pub(super) fn paint_bgra(
    surface: &IDCompositionSurface,
    mirror: Option<&IDCompositionSurface>,
    surface_w: f32,
    surface_h: f32,
    iw: u32,
    ih: u32,
    bgra: &[u8],
) -> Result<bool> {
    let Some(pitch) = bgra_upload_pitch(iw, ih, bgra.len()) else {
        return Ok(false);
    };
    let dest = rect(0.0, 0.0, surface_w, surface_h);
    let (w, h) = (iw as f32, ih as f32);
    let scale = (surface_w / w).max(surface_h / h);
    let src_w = (surface_w / scale).min(w);
    let src_h = (surface_h / scale).min(h);
    let src_x = (w - src_w) * 0.5;
    let src_y = (h - src_h) * 0.5;
    let cover_src = rect(src_x, src_y, src_x + src_w, src_y + src_h);
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: windows::Win32::Graphics::Direct2D::Common::D2D1_PIXEL_FORMAT {
            format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
        ..Default::default()
    };
    // SAFETY: `pitch` and `bgra.len()` were validated by `bgra_upload_pitch`; `surface` and
    // `mirror` are valid composition surfaces drawn within balanced BeginDraw/EndDraw pairs.
    unsafe {
        let draw_bmp = |dc: &ID2D1DeviceContext, mode: D2D1_INTERPOLATION_MODE| -> Result<()> {
            let bmp = dc.CreateBitmap(
                windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: iw,
                    height: ih,
                },
                Some(bgra.as_ptr().cast()),
                pitch,
                &raw const props,
            )?;
            dc.DrawBitmap(
                &bmp,
                Some(&raw const dest),
                1.0,
                mode,
                Some(&raw const cover_src),
                None,
            );
            Ok(())
        };
        let dc = begin(surface)?;
        let res = draw_bmp(&dc, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC);
        surface.EndDraw()?;
        res?;
        if let Some(mirror) = mirror {
            let dc = begin(mirror)?;
            let res = draw_faded(&dc, surface_w, surface_h, || {
                draw_bmp(&dc, D2D1_INTERPOLATION_MODE_LINEAR)
            });
            mirror.EndDraw()?;
            res?;
        }
    }
    Ok(true)
}

/// Paints the current desktop wallpaper (or solid desktop color) edge-to-edge into the
/// Desktop card surface.
pub(super) fn paint_desktop(
    surface: &IDCompositionSurface,
    mirror: Option<&IDCompositionSurface>,
    surface_w: f32,
    surface_h: f32,
) -> Result<bool> {
    let wallpaper = current_wallpaper_path().and_then(|p| load_wallpaper_bgra(&p));
    if let Some((iw, ih, bgra)) = wallpaper {
        return paint_bgra(surface, mirror, surface_w, surface_h, iw, ih, &bgra);
    }
    let dest = rect(0.0, 0.0, surface_w, surface_h);
    // SAFETY: `surface` and `mirror` are valid DComp surfaces drawn within BeginDraw/EndDraw.
    unsafe {
        let rgb = GetSysColor(COLOR_DESKTOP);
        let color = color_rgba(
            (rgb & 0xFF) as u8,
            ((rgb >> 8) & 0xFF) as u8,
            ((rgb >> 16) & 0xFF) as u8,
            1.0,
        );
        let dc = begin(surface)?;
        let brush = dc.CreateSolidColorBrush(&raw const color, None)?;
        dc.FillRectangle(&raw const dest, &brush);
        surface.EndDraw()?;
        if let Some(mirror) = mirror {
            let dc = begin(mirror)?;
            let res = draw_faded(&dc, surface_w, surface_h, || {
                let brush = dc.CreateSolidColorBrush(&raw const color, None)?;
                dc.FillRectangle(&raw const dest, &brush);
                Ok(())
            });
            mirror.EndDraw()?;
            res?;
        }
    }
    Ok(true)
}
