use super::DockEdge;
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
use windows::Win32::Foundation::{HMODULE, HWND, RECT};
#[cfg(not(genie_precompiled))]
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_WARP, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::{Common::*, *};
use windows::Win32::System::WinRT::{
    Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
    Graphics::Capture::IGraphicsCaptureItemInterop,
};
use windows::core::{BOOL, Error, IInspectable, Interface, Result, factory, w};
#[cfg(not(genie_precompiled))]
use windows::core::{PCSTR, s};
use windows_sys::Win32::{
    Foundation::{RECT as RawRect, SIZE},
    Graphics::Dwm::{
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE,
        DwmFlush, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties,
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetSystemMetrics, HWND_TOPMOST, LWA_ALPHA,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes,
        SetWindowPos, ShowWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    },
};

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
#[cfg(not(genie_precompiled))]
const SHADER: &str = include_str!("../genie.hlsl");
#[cfg(genie_precompiled)]
const GENIE_VS_CSO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/genie_vs.cso"));
#[cfg(genie_precompiled)]
const GENIE_PS_CSO: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/genie_ps.cso"));

fn smoothstep_cpu(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn target_axis(target: (i32, i32), edge: DockEdge) -> i32 {
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => target.1,
        DockEdge::Left => target.0,
        DockEdge::Right => target.0,
    }
}

/// Scissor rectangle (overlay-local pixels) for one genie frame. Mirrors the
/// shader's surviving band: axially between the mouth and the far end of the
/// span, and across the full union of the window bounds and the dock mouth
/// margin so snapped or off-center windows never get neck-clipped.
#[allow(clippy::too_many_arguments)]
pub(super) fn genie_scissor(
    rect: RECT,
    target: (i32, i32),
    edge: DockEdge,
    progress: f32,
    dpi: f32,
    bounds: RECT,
    width: i32,
    height: i32,
) -> RECT {
    let local = |value: i32, origin: i32| (value - origin).clamp(0, i32::MAX);
    let p = progress.clamp(0.0, 0.999);
    let reach = smoothstep_cpu(0.0, 0.43, p);
    let draw_in = smoothstep_cpu(0.23, 1.0, p);
    let (far, near) = match edge {
        DockEdge::Bottom | DockEdge::Unknown => (rect.top, rect.bottom),
        DockEdge::Left => (rect.right, rect.left),
        DockEdge::Right => (rect.left, rect.right),
    };
    let mouth = (near as f32) + (target_axis(target, edge) as f32 - near as f32) * reach;
    let direction = if edge == DockEdge::Left { -1.0 } else { 1.0 };
    let full_span = (direction * (mouth - far as f32)).max(1.0);
    let span = (full_span * (1.0 - draw_in)).max(0.5);
    // Surviving axial interval in screen coords: from the mouth back along
    // the span toward the far edge, plus a DPI-scaled margin for the neck
    // curve and for the final fade frame at progress ~1.
    let end = mouth - direction * span;
    // Same 0.5 DPI floor as the rest of the dock geometry: a 50% dock scale
    // must shrink the morph padding proportionally, not keep it at 100%.
    let axial_pad = (8.0 * dpi.max(0.5)).ceil();
    let lo = (mouth.min(end) - axial_pad).floor();
    let hi = (mouth.max(end) + axial_pad).ceil();
    let mouth_margin = super::mouth_margin(dpi);
    match edge {
        DockEdge::Bottom | DockEdge::Unknown => {
            let across_lo = rect.left.min(target.0 - mouth_margin);
            let across_hi = rect.right.max(target.0 + mouth_margin + 1);
            RECT {
                left: local(across_lo, bounds.left).min(width),
                top: local(lo as i32, bounds.top).min(height),
                right: local(across_hi, bounds.left).min(width),
                bottom: local(hi as i32, bounds.top).min(height),
            }
        }
        DockEdge::Left | DockEdge::Right => {
            let across_lo = rect.top.min(target.1 - mouth_margin);
            let across_hi = rect.bottom.max(target.1 + mouth_margin + 1);
            RECT {
                left: local(lo as i32, bounds.left).min(width),
                top: local(across_lo, bounds.top).min(height),
                right: local(hi as i32, bounds.left).min(width),
                bottom: local(across_hi, bounds.top).min(height),
            }
        }
    }
}

fn missing<T>(value: Option<T>) -> Result<T> {
    value.ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_POINTER))
}

#[cfg(not(genie_precompiled))]
fn compile(entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    type D3DCompileFn = unsafe extern "system" fn(
        src_data: *const core::ffi::c_void,
        src_data_size: usize,
        source_name: *const u8,
        defines: *const core::ffi::c_void,
        include: *const core::ffi::c_void,
        entrypoint: *const u8,
        target: *const u8,
        flags1: u32,
        flags2: u32,
        code: *mut *mut core::ffi::c_void,
        error_msgs: *mut *mut core::ffi::c_void,
    ) -> i32;

    static D3D_COMPILE: std::sync::OnceLock<Option<D3DCompileFn>> = std::sync::OnceLock::new();
    let d3d_compile = (*D3D_COMPILE.get_or_init(|| {
        let name: Vec<u16> = "d3dcompiler_47.dll\0".encode_utf16().collect();
        // SAFETY: System32-only search avoids DLL hijacking; the loaded module stays
        // resident for the process lifetime so the function pointer remains valid.
        unsafe {
            let module = LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return None;
            }
            let proc = GetProcAddress(module, c"D3DCompile".as_ptr().cast())?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                D3DCompileFn,
            >(proc))
        }
    }))
    .ok_or_else(|| Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;

    let mut blob: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut diagnostic: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: source is a static UTF-8 buffer, names are NUL-terminated, and out slots are live.
    let hr = unsafe {
        d3d_compile(
            SHADER.as_ptr().cast(),
            SHADER.len(),
            s!("genie.hlsl").as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            entry.as_ptr(),
            target.as_ptr(),
            0,
            0,
            &raw mut blob,
            &raw mut diagnostic,
        )
    };
    if hr < 0 {
        let message = if !diagnostic.is_null() {
            // SAFETY: returned COM blob pointer is owned here and released via `from_raw`.
            let err_blob = unsafe { ID3DBlob::from_raw(diagnostic) };
            String::from_utf8_lossy(bytecode(&err_blob))
                .trim_end_matches('\0')
                .to_owned()
        } else {
            String::new()
        };
        return Err(Error::new(windows::core::HRESULT(hr), message));
    }
    if !diagnostic.is_null() {
        // SAFETY: release unused warning blob.
        let _ = unsafe { ID3DBlob::from_raw(diagnostic) };
    }
    if blob.is_null() {
        return Err(Error::from_hresult(windows::Win32::Foundation::E_POINTER));
    }
    // SAFETY: ownership transfers from `D3DCompile` to `ID3DBlob`.
    Ok(unsafe { ID3DBlob::from_raw(blob) })
}

#[cfg(not(genie_precompiled))]
fn bytecode(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: a successful compiler result owns the bytecode for the lifetime of the blob.
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

fn query_allow_tearing(device: &ID3D11Device) -> bool {
    let Ok(dxgi) = device.cast::<IDXGIDevice>() else {
        return false;
    };
    // SAFETY: read-only DXGI adapter/factory feature support query on a live device.
    unsafe {
        let Ok(adapter) = dxgi.GetAdapter() else {
            return false;
        };
        let Ok(factory) = adapter.GetParent::<IDXGIFactory5>() else {
            return false;
        };
        let mut allow = BOOL(0);
        factory
            .CheckFeatureSupport(
                DXGI_FEATURE_PRESENT_ALLOW_TEARING,
                (&raw mut allow).cast(),
                std::mem::size_of::<BOOL>() as u32,
            )
            .is_ok()
            && allow.as_bool()
    }
}

pub(super) struct Gpu {
    device: ID3D11Device,
    context: Mutex<ID3D11DeviceContext>,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    /// Scissor-enabled rasterizer state. `RSSetScissorRects` is ignored
    /// under the default state (`ScissorEnable = FALSE`), so the band
    /// computed by `genie_scissor` only takes effect with this bound.
    scissor_state: ID3D11RasterizerState,
    /// Whether `IDXGIFactory5` reports `DXGI_FEATURE_PRESENT_ALLOW_TEARING`.
    allow_tearing: bool,
}

impl Gpu {
    pub(super) fn new() -> Result<Self> {
        // Reuse the process-wide D3D11 device so Genie does not spin up a
        // second GPU driver context and dozens of duplicate worker threads.
        let (device, context) =
            if let Ok(shared) = opentaskbar_design::spatial_glass::shared_d3d11_device() {
                // SAFETY: `shared` is a live D3D11 device owned by the process pool.
                let ctx = unsafe { shared.GetImmediateContext()? };
                (shared, ctx)
            } else {
                let mut device = None;
                let mut context = None;
                // SAFETY: both out slots are live; software WARP device fallback.
                unsafe {
                    D3D11CreateDevice(
                        None,
                        D3D_DRIVER_TYPE_WARP,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&raw mut device),
                        None,
                        Some(&raw mut context),
                    )?;
                }
                (missing(device)?, missing(context)?)
            };
        // WGC's `CreateFreeThreaded` accesses the underlying DXGI/D3D11 device
        // from WinRT threadpool workers concurrently with our own context calls.
        // `ID3D11Multithread` must be queried from the immediate device context.
        match context.cast::<ID3D11Multithread>() {
            Ok(multithread) => {
                // SAFETY: `context` is the live immediate D3D11 context and multithread
                // protection is enabled before any concurrent capture or rendering starts.
                unsafe {
                    let _: BOOL = multithread.SetMultithreadProtected(true);
                }
            }
            Err(error) => {
                opentaskbar_core::log::warn(format!(
                    "Genie: ID3D11Multithread unavailable on immediate D3D11 context ({error}); disabling GPU genie renderer"
                ));
                return Err(error);
            }
        }
        let allow_tearing = query_allow_tearing(&device);
        let mut vertex = None;
        let mut pixel = None;
        #[cfg(genie_precompiled)]
        let (vs_bytes, ps_bytes) = (GENIE_VS_CSO, GENIE_PS_CSO);
        #[cfg(not(genie_precompiled))]
        let (vs, ps) = (
            compile(s!("vertex"), s!("vs_4_0"))?,
            compile(s!("pixel"), s!("ps_4_0"))?,
        );
        #[cfg(not(genie_precompiled))]
        let (vs_bytes, ps_bytes) = (bytecode(&vs), bytecode(&ps));
        // SAFETY: both bytecode slices and output slots live for the duration of these calls.
        unsafe {
            device.CreateVertexShader(vs_bytes, None, Some(&raw mut vertex))?;
            device.CreatePixelShader(ps_bytes, None, Some(&raw mut pixel))?;
        }
        let mut scissor_state = None;
        // SAFETY: the descriptor is plain data; the state is used only to
        // enable scissor clipping for the genie draw.
        unsafe {
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_NONE,
                    FrontCounterClockwise: BOOL(0),
                    DepthBias: 0,
                    DepthBiasClamp: 0.0,
                    SlopeScaledDepthBias: 0.0,
                    DepthClipEnable: BOOL(1),
                    ScissorEnable: BOOL(1),
                    MultisampleEnable: BOOL(0),
                    AntialiasedLineEnable: BOOL(0),
                },
                Some(&raw mut scissor_state),
            )?;
        }
        Ok(Self {
            device,
            context: Mutex::new(context),
            vertex: missing(vertex)?,
            pixel: missing(pixel)?,
            scissor_state: missing(scissor_state)?,
            allow_tearing,
        })
    }

    pub(super) fn warm_capture() {
        let _ = GraphicsCaptureSession::IsSupported();
        let _ = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>();
    }

    fn context(&self) -> Result<MutexGuard<'_, ID3D11DeviceContext>> {
        // Capture and drawing use the same immediate context from different
        // threads. A poisoned lock only means a previous holder panicked; the
        // device is still usable, so recover instead of disabling Genie forever.
        Ok(self
            .context
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

type FrameSignal = Arc<(Mutex<bool>, Condvar)>;

pub(super) struct Capture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
    frame_ready: FrameSignal,
    frame_token: i64,
    /// Kept so the pool can be recreated when the captured item outgrows it.
    device: IDirect3DDevice,
    /// Sub-rectangle of the captured surface to copy into the snapshot, or
    /// `None` to copy the whole item (window capture, which may be resized).
    crop: Option<RECT>,
}

const FRAME_POOL_BUFFERS: i32 = 2;

/// A capture frame that must be closed to return its buffer to the frame pool.
trait PoolFrame {
    fn close_frame(&self);
}

impl PoolFrame for Direct3D11CaptureFrame {
    fn close_frame(&self) {
        drop(self.Close());
    }
}

/// Closes the frame on every exit path. The pool only has `FRAME_POOL_BUFFERS`
/// buffers, so each frame left open starves the capture further.
struct FrameGuard<F: PoolFrame>(F);

impl<F: PoolFrame> std::ops::Deref for FrameGuard<F> {
    type Target = F;

    fn deref(&self) -> &F {
        &self.0
    }
}

impl<F: PoolFrame> Drop for FrameGuard<F> {
    fn drop(&mut self) {
        self.0.close_frame();
    }
}

/// How a frame's content size relates to the pool surface that carries it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameFit {
    Usable,
    /// Empty content: there is nothing to copy.
    Empty,
    /// The item grew past the pool buffers, which have to be recreated.
    Outgrown,
}

fn frame_fit(content: (i32, i32), surface: (u32, u32)) -> FrameFit {
    if content.0 <= 0 || content.1 <= 0 {
        FrameFit::Empty
    } else if content.0 as u32 > surface.0 || content.1 as u32 > surface.1 {
        FrameFit::Outgrown
    } else {
        FrameFit::Usable
    }
}

/// Clamps the requested crop (the whole item when `None`) to a non-empty
/// rectangle inside `content`, which must be positive on both axes.
fn content_crop(crop: Option<RECT>, content: (i32, i32)) -> RECT {
    let crop = crop.unwrap_or(RECT {
        left: 0,
        top: 0,
        right: content.0,
        bottom: content.1,
    });
    let left = crop.left.clamp(0, content.0.saturating_sub(1));
    let top = crop.top.clamp(0, content.1.saturating_sub(1));
    RECT {
        left,
        top,
        right: crop.right.clamp(left + 1, content.0),
        bottom: crop.bottom.clamp(top + 1, content.1),
    }
}

impl Capture {
    fn attach_frame_signal(pool: &Direct3D11CaptureFramePool) -> Result<(FrameSignal, i64)> {
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let signal_cb = Arc::clone(&signal);
        let token = pool.FrameArrived(&TypedEventHandler::<
            Direct3D11CaptureFramePool,
            IInspectable,
        >::new(move |_, _| {
            let (lock, cvar) = &*signal_cb;
            if let Ok(mut ready) = lock.lock() {
                *ready = true;
                cvar.notify_one();
            }
            Ok(())
        }))?;
        Ok((signal, token))
    }

    pub(super) fn start(gpu: &Gpu, hwnd: HWND) -> Result<Self> {
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        // SAFETY: hwnd is revalidated by the caller, and dxgi is a live device on this thread.
        let (item, device): (GraphicsCaptureItem, IDirect3DDevice) = unsafe {
            (
                interop.CreateForWindow(hwnd)?,
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?,
            )
        };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            FRAME_POOL_BUFFERS,
            item.Size()?,
        )?;
        let (frame_ready, frame_token) = Self::attach_frame_signal(&pool)?;
        let session = pool.CreateCaptureSession(&item)?;
        let capture = Self {
            session,
            pool,
            frame_ready,
            frame_token,
            device,
            crop: None,
        };
        capture.session.SetIsCursorCaptureEnabled(false)?;
        // Suppress the yellow WGC capture border on Windows 10 21H1+ / Windows 11.
        drop(capture.session.SetIsBorderRequired(false));
        capture.session.StartCapture()?;
        Ok(capture)
    }

    /// Monitor capture fallback used for windows that `CreateForWindow` cannot
    /// capture reliably (UWP `ApplicationFrameWindow`, elevated or custom-hosted
    /// windows). Uses `MonitorFromRect` on the already-clamped `rect` so windows
    /// straddling monitors always crop from the exact monitor `rect` belongs to.
    pub(super) fn start_monitor(gpu: &Gpu, hwnd: HWND, rect: RECT) -> Result<Self> {
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
            MonitorFromWindow,
        };
        // SAFETY: read-only monitor queries; the input rect and output struct are initialised.
        let hmon = unsafe {
            let by_rect = MonitorFromRect(&raw const rect, MONITOR_DEFAULTTONEAREST);
            if !by_rect.is_invalid() {
                by_rect
            } else {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            }
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` is a correctly sized MONITORINFO.
        let monitor_ok = unsafe { GetMonitorInfoW(hmon, &raw mut info) }.as_bool();
        if !monitor_ok {
            return Err(Error::from_thread());
        }
        let monitor = info.rcMonitor;
        let crop = RECT {
            left: (rect.left - monitor.left).max(0),
            top: (rect.top - monitor.top).max(0),
            right: (rect.right - monitor.left).min(monitor.right - monitor.left),
            bottom: (rect.bottom - monitor.top).min(monitor.bottom - monitor.top),
        };
        if crop.right <= crop.left || crop.bottom <= crop.top {
            return Err(Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let dxgi: IDXGIDevice = gpu.device.cast()?;
        // SAFETY: the monitor handle is live and the DXGI device belongs to `gpu`.
        let (item, device): (GraphicsCaptureItem, IDirect3DDevice) = unsafe {
            (
                interop.CreateForMonitor(hmon)?,
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?,
            )
        };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            FRAME_POOL_BUFFERS,
            item.Size()?,
        )?;
        let (frame_ready, frame_token) = Self::attach_frame_signal(&pool)?;
        let session = pool.CreateCaptureSession(&item)?;
        let capture = Self {
            session,
            pool,
            frame_ready,
            frame_token,
            device,
            crop: Some(crop),
        };
        capture.session.SetIsCursorCaptureEnabled(false)?;
        // Suppress the yellow WGC capture border on Windows 10 21H1+ / Windows 11.
        drop(capture.session.SetIsBorderRequired(false));
        capture.session.StartCapture()?;
        Ok(capture)
    }

    /// Blocks until WGC signals `FrameArrived`, `cancel` flips, or `until` elapses.
    pub(super) fn wait_frame(&self, cancel: &AtomicBool, until: Instant) {
        let now = Instant::now();
        if now >= until || cancel.load(Ordering::Acquire) {
            return;
        }
        let slice = until
            .saturating_duration_since(now)
            .min(Duration::from_millis(15));
        let (lock, cvar) = &*self.frame_ready;
        let mut ready = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !*ready {
            ready = cvar
                .wait_timeout(ready, slice)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        *ready = false;
        drop(ready);
    }

    pub(super) fn snapshot(&self, gpu: &Gpu) -> Result<Option<Snapshot>> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => FrameGuard(frame),
            // A successful null ABI result becomes Error::empty() (S_OK) in windows-core.
            Err(error) if error.code() == windows::Win32::Foundation::S_OK => return Ok(None),
            Err(error) => return Err(error),
        };
        let size = frame.ContentSize()?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: the frame remains checked out throughout the GPU copy, and both textures
        // belong to the same device. The copy box is checked against the source description.
        unsafe {
            let source: ID3D11Texture2D = access.GetInterface()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&raw mut desc);
            match frame_fit((size.Width, size.Height), (desc.Width, desc.Height)) {
                FrameFit::Usable => {}
                FrameFit::Empty => return Ok(None),
                FrameFit::Outgrown => {
                    opentaskbar_core::log::warn(format!(
                        "Genie: captured content {}x{} outgrew the {}x{} frame pool; recreating it",
                        size.Width, size.Height, desc.Width, desc.Height
                    ));
                    drop(source);
                    drop(frame);
                    if let Err(error) = self.pool.Recreate(
                        &self.device,
                        DirectXPixelFormat::B8G8R8A8UIntNormalized,
                        FRAME_POOL_BUFFERS,
                        size,
                    ) {
                        super::log_error("recreating capture frame pool", &error);
                    }
                    return Ok(None);
                }
            }
            // Crop the captured surface down to the window rectangle. For a
            // monitor capture this is the window sub-rect; for a window capture
            // it is the whole item.
            let RECT {
                left,
                top,
                right,
                bottom,
            } = content_crop(self.crop, (size.Width, size.Height));
            let width = (right - left) as u32;
            let height = (bottom - top) as u32;
            let copy_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            // Prefer a full mip chain: as the window pinches toward the
            // dock mouth the surviving pixels minify hard, and sampling
            // mip 0 every frame is the wide-window cache cost. Mips are
            // generated once after the copy; formats that cannot be
            // render targets fall back to the single-level texture.
            let mip_desc = D3D11_TEXTURE2D_DESC {
                MipLevels: 0,
                BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
                MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                ..copy_desc
            };
            let mut texture = None;
            let generate_mips = gpu
                .device
                .CreateTexture2D(&raw const mip_desc, None, Some(&raw mut texture))
                .is_ok()
                && texture.is_some();
            if !generate_mips {
                texture = None;
                gpu.device
                    .CreateTexture2D(&raw const copy_desc, None, Some(&raw mut texture))?;
            }
            let texture = missing(texture)?;
            let crop = D3D11_BOX {
                left: left as u32,
                top: top as u32,
                right: left as u32 + width,
                bottom: top as u32 + height,
                front: 0,
                back: 1,
            };
            gpu.context()?.CopySubresourceRegion(
                &texture,
                0,
                0,
                0,
                0,
                &source,
                0,
                Some(&raw const crop),
            );
            drop(source);
            // Return the buffer to the pool before building the view and mips.
            drop(frame);
            let mut view = None;
            gpu.device
                .CreateShaderResourceView(&texture, None, Some(&raw mut view))?;
            let view = missing(view)?;
            if generate_mips {
                gpu.context()?.GenerateMips(&view);
            }
            let base_bytes = (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4);
            let vram_bytes = if generate_mips {
                base_bytes.saturating_add(base_bytes / 3)
            } else {
                base_bytes
            };
            Ok(Some(Snapshot {
                view,
                size: (width as i32, height as i32),
                vram_bytes,
            }))
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        drop(self.pool.RemoveFrameArrived(self.frame_token));
        if let Err(error) = self.session.Close() {
            super::log_error("closing capture session", &error);
        }
        if let Err(error) = self.pool.Close() {
            super::log_error("closing capture frame pool", &error);
        }
    }
}

/// Reusable CPU readback probe for blank-frame checks on offscreen DWM
/// thumbnail captures.
///
/// Keeps one 1x1 staging texture per source format and reads back a single
/// pixel: a full mip chain ends at 1x1 (a box-filtered average of the whole
/// frame), so copying the last mip covers the frame; a texture without a usable
/// last mip probes its center pixel. Previously every candidate frame allocated
/// a staging texture and mapped up to four sample points, and each map
/// synchronizes with the GPU.
pub(super) struct PixelProbe {
    staging: Option<(ID3D11Texture2D, DXGI_FORMAT)>,
}

impl PixelProbe {
    pub(super) fn new() -> Self {
        Self { staging: None }
    }

    /// Whether `snapshot` has at least one non-zero pixel.
    pub(super) fn has_visible_pixels(&mut self, gpu: &Gpu, snapshot: &Snapshot) -> bool {
        let (w, h) = snapshot.size;
        if w <= 0 || h <= 0 {
            return false;
        }
        // SAFETY: reads the backing resource of `snapshot.view`, copies one
        // pixel-sized region into our own staging texture, and maps it for a
        // single CPU read.
        unsafe {
            let Ok(resource) = snapshot.view.GetResource() else {
                return false;
            };
            let Ok(src_tex) = resource.cast::<ID3D11Texture2D>() else {
                return false;
            };
            let mut src_desc = D3D11_TEXTURE2D_DESC::default();
            src_tex.GetDesc(&raw mut src_desc);
            if self
                .staging
                .as_ref()
                .is_none_or(|(_, format)| *format != src_desc.Format)
            {
                let staging_desc = D3D11_TEXTURE2D_DESC {
                    Width: 1,
                    Height: 1,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: src_desc.Format,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut staging = None;
                if gpu
                    .device
                    .CreateTexture2D(&raw const staging_desc, None, Some(&raw mut staging))
                    .is_err()
                {
                    return false;
                }
                let Some(staging) = staging else {
                    return false;
                };
                self.staging = Some((staging, src_desc.Format));
            }
            let Some((staging, _)) = &self.staging else {
                return false;
            };
            let Ok(context) = gpu.context() else {
                return false;
            };
            let last_mip = src_desc.MipLevels.saturating_sub(1);
            let last_w = (w as u32).checked_shr(last_mip).unwrap_or(0).max(1);
            let last_h = (h as u32).checked_shr(last_mip).unwrap_or(0).max(1);
            let downsample = last_mip > 0 && last_w == 1 && last_h == 1;
            let center = D3D11_BOX {
                left: (w as u32) / 2,
                top: (h as u32) / 2,
                right: (w as u32) / 2 + 1,
                bottom: (h as u32) / 2 + 1,
                front: 0,
                back: 1,
            };
            let (mip, region) = if downsample {
                (last_mip, None)
            } else {
                (0, Some(&raw const center))
            };
            context.CopySubresourceRegion(staging, 0, 0, 0, 0, &src_tex, mip, region);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))
                .is_err()
            {
                return false;
            }
            let pixel = if mapped.pData.is_null() {
                0u32
            } else {
                std::ptr::read_unaligned(mapped.pData.cast::<u32>())
            };
            context.Unmap(staging, 0);
            pixel != 0
        }
    }
}

/// Captures a single frame of a background or minimized window via DWM's live
/// thumbnail surface hosted inside a temporary offscreen window. Never activates
/// or mutates the target window; returns `Ok(None)` if DWM has no thumbnail.
pub(super) fn capture_window_thumbnail(
    gpu: &Gpu,
    target_hwnd: HWND,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Option<Snapshot>> {
    struct ThumbnailGuard(isize);
    impl Drop for ThumbnailGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                // SAFETY: `self.0` was returned by `DwmRegisterThumbnail`.
                unsafe {
                    let _: i32 = DwmUnregisterThumbnail(self.0);
                }
            }
        }
    }
    if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
        return Ok(None);
    }
    // SAFETY: virtual screen bounds are read-only system metrics.
    let (vleft, vtop) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    };
    // Place the temporary thumbnail host strictly off all monitors.
    // SAFETY: `STATIC` is a system class; all pointer arguments are null or static.
    let raw_host = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            w!("STATIC").as_ptr(),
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
        )
    };
    if raw_host.is_null() {
        return Ok(None);
    }
    let host = OverlayWindow(HWND(raw_host));
    let mut thumb: isize = 0;
    // SAFETY: `raw_host` is a live top-level window on this thread and `target_hwnd` is checked by DWM.
    let reg_hr = unsafe { DwmRegisterThumbnail(raw_host, target_hwnd.0, &raw mut thumb) };
    if reg_hr < 0 || thumb == 0 {
        return Ok(None);
    }
    let _thumb_guard = ThumbnailGuard(thumb);
    let mut src_size = SIZE { cx: 0, cy: 0 };
    // SAFETY: `thumb` is a valid DWM thumbnail handle.
    if unsafe { DwmQueryThumbnailSourceSize(thumb, &raw mut src_size) } < 0
        || src_size.cx <= 0
        || src_size.cy <= 0
    {
        return Ok(None);
    }
    let width = src_size.cx.clamp(1, 7680);
    let height = src_size.cy.clamp(1, 4320);
    // SAFETY: resizing and showing our own offscreen host window without activation.
    unsafe {
        let _ = SetWindowPos(
            raw_host,
            std::ptr::null_mut(),
            vleft.saturating_sub(width).saturating_sub(256),
            vtop.saturating_sub(height).saturating_sub(256),
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
        );
        ShowWindow(raw_host, SW_SHOWNOACTIVATE);
    }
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
    // SAFETY: `thumb` is live and `props` is fully initialized.
    if unsafe { DwmUpdateThumbnailProperties(thumb, &raw const props) } < 0 {
        return Ok(None);
    }
    // SAFETY: wait one compositor tick so DWM binds the thumbnail to `host`.
    unsafe {
        let _: i32 = DwmFlush();
    }
    if cancel.load(Ordering::Acquire) || Instant::now() >= deadline {
        return Ok(None);
    }
    let capture = Capture::start(gpu, host.0)?;
    let mut probe = PixelProbe::new();
    while Instant::now() < deadline && !cancel.load(Ordering::Acquire) {
        if let Some(snapshot) = capture.snapshot(gpu)?
            && probe.has_visible_pixels(gpu, &snapshot)
        {
            return Ok(Some(snapshot));
        }
        capture.wait_frame(cancel, deadline);
    }
    Ok(None)
}

#[derive(Clone)]
pub(super) struct Snapshot {
    view: ID3D11ShaderResourceView,
    pub(super) size: (i32, i32),
    pub(super) vram_bytes: usize,
}

struct OverlayWindow(HWND);

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        // SAFETY: this window was created by and is destroyed on the dock thread.
        unsafe {
            DestroyWindow(self.0.0);
        }
    }
}

pub(super) struct Overlay {
    target: IDCompositionTarget,
    visual: IDCompositionVisual,
    composition: IDCompositionDevice,
    window: OverlayWindow,
    swap_chain: IDXGISwapChain1,
    target_view: Option<ID3D11RenderTargetView>,
    sampler: ID3D11SamplerState,
    constants: ID3D11Buffer,
    bounds: RECT,
    width: u32,
    height: u32,
    allow_tearing: bool,
    swap_chain_flags: u32,
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // Detach and commit before `OverlayWindow` runs `DestroyWindow` so rapid
        // back-to-back transitions never leave stale DWM composition targets queued.
        // SAFETY: all COM objects live on this owning UI thread until `drop` ends.
        unsafe {
            drop(self.visual.SetContent(None));
            drop(self.target.SetRoot(None));
            drop(self.composition.Commit());
        }
    }
}

impl Overlay {
    pub(super) fn new(gpu: &Gpu, bounds: RECT) -> Result<Self> {
        if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
            return Err(Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }
        let width = (bounds.right - bounds.left) as u32;
        let height = (bounds.bottom - bounds.top) as u32;
        // SAFETY: this method owns the window and all graphics objects on the dock thread.
        // Descriptors and COM output variables remain live for each call.
        unsafe {
            let mut sampler = None;
            let mut constants = None;
            gpu.device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxAnisotropy: 1,
                    ComparisonFunc: D3D11_COMPARISON_NEVER,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&raw mut sampler),
            )?;
            gpu.device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: 48,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&raw mut constants),
            )?;
            let dxgi: IDXGIDevice = gpu.device.cast()?;
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let mut allow_tearing = gpu.allow_tearing;
            let mut swap_chain_flags = if allow_tearing {
                DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32
            } else {
                0
            };
            let make_desc = |flags: u32| DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: FORMAT,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 3,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: flags,
                ..Default::default()
            };
            let swap_chain = match factory.CreateSwapChainForComposition(
                &gpu.device,
                &make_desc(swap_chain_flags),
                None,
            ) {
                Ok(sc) => sc,
                Err(_) if allow_tearing => {
                    allow_tearing = false;
                    swap_chain_flags = 0;
                    factory.CreateSwapChainForComposition(&gpu.device, &make_desc(0), None)?
                }
                Err(err) => return Err(err),
            };
            let buffer: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
            let mut target_view = None;
            gpu.device
                .CreateRenderTargetView(&buffer, None, Some(&raw mut target_view))?;
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT,
                w!("STATIC").as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                bounds.left,
                bounds.top,
                width as i32,
                height as i32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return Err(Error::from_thread());
            }
            let window = OverlayWindow(HWND(hwnd));
            if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
                return Err(Error::from_thread());
            }
            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = composition.CreateTargetForHwnd(window.0, true)?;
            let visual = composition.CreateVisual()?;
            visual.SetContent(&swap_chain)?;
            target.SetRoot(&visual)?;
            composition.Commit()?;
            Ok(Self {
                window,
                swap_chain,
                bounds,
                width,
                height,
                allow_tearing,
                swap_chain_flags,
                target,
                visual,
                composition,
                target_view: Some(missing(target_view)?),
                sampler: missing(sampler)?,
                constants: missing(constants)?,
            })
        }
    }

    /// Reuses an existing pooled overlay by moving its HWND and resizing its
    /// swap chain buffers when dimensions changed.
    pub(super) fn reconfigure(&mut self, gpu: &Gpu, bounds: RECT) -> Result<()> {
        if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
            return Err(Error::from_hresult(
                windows::Win32::Foundation::E_INVALIDARG,
            ));
        }
        let width = (bounds.right - bounds.left) as u32;
        let height = (bounds.bottom - bounds.top) as u32;
        // SAFETY: `self.window` is owned by this dock UI thread and stays hidden
        // while reconfiguring; `target_view` is dropped before `ResizeBuffers`.
        unsafe {
            if width != self.width || height != self.height {
                {
                    let context = gpu.context()?;
                    context.OMSetRenderTargets(None, None);
                    context.Flush();
                }
                self.target_view = None;
                self.swap_chain.ResizeBuffers(
                    0,
                    width,
                    height,
                    FORMAT,
                    DXGI_SWAP_CHAIN_FLAG(self.swap_chain_flags as i32),
                )?;
                let buffer: ID3D11Texture2D = self.swap_chain.GetBuffer(0)?;
                let mut new_view = None;
                gpu.device
                    .CreateRenderTargetView(&buffer, None, Some(&raw mut new_view))?;
                self.target_view = Some(missing(new_view)?);
                self.width = width;
                self.height = height;
            }
            if SetWindowPos(
                self.window.0.0,
                std::ptr::null_mut(),
                bounds.left,
                bounds.top,
                width as i32,
                height as i32,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            ) == 0
            {
                return Err(Error::from_thread());
            }
            self.bounds = bounds;
            self.composition.Commit()?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        gpu: &Gpu,
        snapshot: &Snapshot,
        rect: RECT,
        target: (i32, i32),
        edge: DockEdge,
        progress: f32,
        dpi: f32,
    ) -> Result<bool> {
        self.draw_impl(gpu, snapshot, rect, target, edge, progress, dpi, false)
    }

    /// First frame of a transition: present without vsync so the overlay is
    /// guaranteed ready before the window is minimized. A
    /// `DXGI_ERROR_WAS_STILL_DRAWING` here would otherwise skip the animation.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_first(
        &self,
        gpu: &Gpu,
        snapshot: &Snapshot,
        rect: RECT,
        target: (i32, i32),
        edge: DockEdge,
        progress: f32,
        dpi: f32,
    ) -> Result<bool> {
        self.draw_impl(gpu, snapshot, rect, target, edge, progress, dpi, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_impl(
        &self,
        gpu: &Gpu,
        snapshot: &Snapshot,
        rect: RECT,
        target: (i32, i32),
        edge: DockEdge,
        progress: f32,
        dpi: f32,
        first: bool,
    ) -> Result<bool> {
        let Some(target_view) = self.target_view.as_ref() else {
            return Err(Error::from_hresult(windows::Win32::Foundation::E_POINTER));
        };
        let x = |value: i32| (value - self.bounds.left) as f32;
        let y = |value: i32| (value - self.bounds.top) as f32;
        let edge_f = match edge {
            DockEdge::Bottom | DockEdge::Unknown => 0.0,
            DockEdge::Left => 1.0,
            DockEdge::Right => 2.0,
        };
        let constants = [
            x(rect.left),
            y(rect.top),
            x(rect.right),
            y(rect.bottom),
            x(target.0),
            y(target.1),
            progress.clamp(0.0, 0.999),
            edge_f,
            dpi.max(0.5),
            0.0,
            0.0,
            0.0,
        ];
        let context = gpu.context()?;
        // Rasterize only the band that can survive discard (see
        // `genie_scissor`). Outside it the shader discards everything, so
        // shading it every frame is the wide-window lag.
        let scissor = genie_scissor(
            rect,
            target,
            edge,
            progress,
            dpi,
            self.bounds,
            x(self.bounds.right) as i32,
            y(self.bounds.bottom) as i32,
        );
        // SAFETY: all bound resources share the same D3D11 device, the constant array exactly
        // matches the HLSL buffer, and all descriptor and slice lifetimes cover the calls.
        unsafe {
            context.UpdateSubresource(&self.constants, 0, None, constants.as_ptr().cast(), 0, 0);
            context.OMSetRenderTargets(Some(&[Some(target_view.clone())]), None);
            // `ClearRenderTargetView` always clears the whole surface
            // (scissor/viewport do not apply to it), so the clear stays
            // full-surface for correctness with cycling buffers. The
            // scissor-enabled rasterizer state limits *rasterization* of
            // the fullscreen triangle to the surviving band computed
            // above, which is where the wide-window per-frame cost was.
            context.RSSetState(Some(&gpu.scissor_state));
            context.RSSetScissorRects(Some(&[scissor]));
            context.ClearRenderTargetView(target_view, &[0.0; 4]);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: x(self.bounds.right),
                Height: y(self.bounds.bottom),
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&gpu.vertex, None);
            context.PSSetShader(&gpu.pixel, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            context.PSSetShaderResources(0, Some(&[Some(snapshot.view.clone())]));
            context.Draw(3, 0);
            context.PSSetShaderResources(0, Some(&[None]));
            context.PSSetConstantBuffers(0, Some(&[None]));
            context.PSSetSamplers(0, Some(&[None]));
            context.OMSetRenderTargets(None, None);
        }
        drop(context);
        // SAFETY: all commands for this buffer were submitted and the overlay owns the swap chain.
        // Composition swap chains are already presented tear-free on DWM VSync, and our
        // dock tick loop is VSync-paced (`DwmFlush`). SyncInterval=0 avoids beat-frequency
        // `DXGI_ERROR_WAS_STILL_DRAWING` drops when ticks arrive slightly ahead of VSync.
        let status = unsafe {
            if first {
                self.swap_chain.Present(0, DXGI_PRESENT(0))
            } else if self.allow_tearing {
                // ALLOW_TEARING + 3 buffers: a wide window's frame can
                // present without waiting on the previous flip, instead of
                // dropping to WAS_STILL_DRAWING and stuttering.
                self.swap_chain
                    .Present(0, DXGI_PRESENT_ALLOW_TEARING | DXGI_PRESENT_DO_NOT_WAIT)
            } else {
                self.swap_chain.Present(0, DXGI_PRESENT_DO_NOT_WAIT)
            }
        };
        if status == DXGI_ERROR_WAS_STILL_DRAWING {
            return Ok(false);
        }
        status.ok()?;
        Ok(true)
    }

    #[cfg(test)]
    pub(super) fn show(&self) {
        // SAFETY: the overlay belongs to the current dock thread and never takes focus.
        unsafe {
            ShowWindow(self.window.0.0, SW_SHOWNOACTIVATE);
        }
    }

    /// Shows the overlay positioned immediately behind `dock_hwnd` in the topmost
    /// Z-order band so the window animates cleanly behind the dock glass without
    /// a mid-animation Z-order pop when the dock re-asserts topmost.
    pub(super) fn show_below(&self, dock_hwnd: usize) {
        // SAFETY: `self.window` belongs to the current dock thread; `SetWindowPos`
        // only updates Z-order without activating, moving, or resizing.
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
            let placed = dock_hwnd != 0
                && SetWindowPos(self.window.0.0, dock_hwnd as _, 0, 0, 0, 0, flags) != 0;
            if !placed {
                let _ = SetWindowPos(self.window.0.0, HWND_TOPMOST, 0, 0, 0, 0, flags);
            }
            ShowWindow(self.window.0.0, SW_SHOWNOACTIVATE);
        }
    }

    pub(super) fn hide(&self) {
        // SAFETY: the overlay belongs to the current dock thread.
        unsafe {
            ShowWindow(self.window.0.0, SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{GetDC, GetPixel, ReleaseDC, UpdateWindow},
        },
        UI::WindowsAndMessaging::{SW_HIDE, WindowFromPoint},
    };

    fn painted_window(bounds: RECT, style: u32) -> Result<OverlayWindow> {
        // SAFETY: STATIC is a system class, and all arguments are immediate values.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("STATIC").as_ptr(),
                std::ptr::null(),
                WS_POPUP | style,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(Error::from_thread());
        }
        // SAFETY: this test owns the HWND, and explicitly paints the fixture before capture.
        unsafe {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            UpdateWindow(hwnd);
        }
        Ok(OverlayWindow(HWND(hwnd)))
    }

    fn desktop_pixel(point: POINT) -> u32 {
        // SAFETY: this samples a pixel within our test fixtures and releases the borrowed DC.
        unsafe {
            let desktop = std::ptr::null_mut();
            let dc = GetDC(desktop);
            let color = GetPixel(dc, point.x, point.y);
            ReleaseDC(desktop, dc);
            color
        }
    }

    struct FakeFrame<'a>(&'a std::cell::Cell<u32>);

    impl PoolFrame for FakeFrame<'_> {
        fn close_frame(&self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn capture_frame_guard_closes_on_every_exit_path() {
        let closed = std::cell::Cell::new(0);
        let exit = |content: (i32, i32), fail: bool| -> std::result::Result<bool, ()> {
            let _frame = FrameGuard(FakeFrame(&closed));
            if frame_fit(content, (800, 600)) != FrameFit::Usable {
                return Ok(false);
            }
            if fail {
                Err(())?;
            }
            Ok(true)
        };
        assert_eq!(exit((801, 600), false), Ok(false), "outgrown frame");
        assert_eq!(closed.get(), 1);
        assert_eq!(exit((0, 600), false), Ok(false), "empty frame");
        assert_eq!(closed.get(), 2);
        assert_eq!(exit((800, 600), true), Err(()), "`?` before the copy");
        assert_eq!(closed.get(), 3);
        assert_eq!(exit((800, 600), false), Ok(true));
        assert_eq!(closed.get(), 4, "exactly one close per frame");
    }

    #[test]
    fn capture_content_larger_than_the_pool_surface_is_outgrown() {
        assert_eq!(frame_fit((800, 600), (800, 600)), FrameFit::Usable);
        assert_eq!(frame_fit((640, 480), (800, 600)), FrameFit::Usable);
        assert_eq!(frame_fit((801, 600), (800, 600)), FrameFit::Outgrown);
        assert_eq!(frame_fit((800, 601), (800, 600)), FrameFit::Outgrown);
        assert_eq!(frame_fit((0, 600), (800, 600)), FrameFit::Empty);
        assert_eq!(frame_fit((800, -1), (800, 600)), FrameFit::Empty);
    }

    #[test]
    fn capture_crop_follows_a_resized_window_but_stays_inside_the_content() {
        // Window capture copies the whole item, at whatever size it is now.
        let whole = content_crop(None, (1024, 768));
        assert_eq!(
            (whole.left, whole.top, whole.right, whole.bottom),
            (0, 0, 1024, 768)
        );
        // Monitor capture keeps the window sub-rect, clamped to the monitor.
        let part = content_crop(
            Some(RECT {
                left: 100,
                top: 50,
                right: 2000,
                bottom: 500,
            }),
            (1024, 768),
        );
        assert_eq!(
            (part.left, part.top, part.right, part.bottom),
            (100, 50, 1024, 500)
        );
    }

    #[test]
    fn genie_shaders_compile() -> Result<()> {
        #[cfg(genie_precompiled)]
        {
            assert!(GENIE_VS_CSO.starts_with(b"DXBC"));
            assert!(GENIE_PS_CSO.starts_with(b"DXBC"));
        }
        #[cfg(not(genie_precompiled))]
        {
            compile(s!("vertex"), s!("vs_4_0"))?;
            compile(s!("pixel"), s!("ps_4_0"))?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop with a hardware graphics device"]
    fn genie_captures_and_renders_on_windows() -> std::result::Result<(), Box<dyn std::error::Error>>
    {
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: this balances a successful CoInitializeEx on this thread.
                unsafe { CoUninitialize() };
            }
        }
        // SAFETY: this test initializes and tears down COM on the test thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let _apartment = Apartment;
        const SS_BLACKRECT: u32 = 4;
        const SS_WHITERECT: u32 = 6;
        let rect = RECT {
            left: 80,
            top: 80,
            right: 500,
            bottom: 380,
        };
        let surface = RECT {
            left: 40,
            top: 40,
            right: 540,
            bottom: 420,
        };
        let _background = painted_window(surface, SS_BLACKRECT)?;
        let source = painted_window(rect, SS_WHITERECT)?;
        let setup_start = Instant::now();
        let gpu = Gpu::new()?;
        eprintln!("GPU and shader setup: {:?}", setup_start.elapsed());
        let capture_start = Instant::now();
        let capture = Capture::start(&gpu, source.0)?;
        let snapshot = loop {
            if let Some(frame) = capture.snapshot(&gpu)? {
                break frame;
            }
            assert!(
                capture_start.elapsed() < Duration::from_secs(2),
                "capture took too long"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        drop(capture);
        eprintln!(
            "Capture setup and first frame: {:?}; dimensions: {:?}",
            capture_start.elapsed(),
            snapshot.size
        );
        assert_eq!(
            snapshot.size,
            (rect.right - rect.left, rect.bottom - rect.top)
        );
        let build_start = Instant::now();
        let overlay = Overlay::new(&gpu, surface)?;
        assert!(overlay.draw(
            &gpu,
            &snapshot,
            rect,
            (200, surface.bottom - 1),
            DockEdge::Bottom,
            0.0,
            1.0
        )?);
        eprintln!(
            "Overlay setup and first Present: {:?}",
            build_start.elapsed()
        );
        let point = POINT { x: 120, y: 120 };
        let warped_point = POINT { x: 76, y: 180 };
        let background_color = desktop_pixel(warped_point);
        let source_color = desktop_pixel(point);
        assert_ne!(
            source_color, background_color,
            "test windows must use contrasting colors"
        );
        assert!(source_color <= 0x00FF_FFFF && background_color <= 0x00FF_FFFF);
        // SAFETY: this queries the interactive desktop at a point inside both windows.
        let underneath = unsafe { WindowFromPoint(point) };
        assert!(!underneath.is_null());
        overlay.show();
        // SAFETY: WindowFromPoint returns a borrowed HWND for the same screen position.
        assert_eq!(unsafe { WindowFromPoint(point) }, underneath);
        assert_eq!(desktop_pixel(warped_point), background_color);
        let deadline = Instant::now() + Duration::from_secs(1);
        while desktop_pixel(warped_point) != source_color {
            assert!(
                Instant::now() < deadline,
                "the warped image was not composed on the desktop"
            );
            overlay.draw(
                &gpu,
                &snapshot,
                rect,
                (surface.left, warped_point.y),
                DockEdge::Left,
                0.25,
                1.0,
            )?;
            // SAFETY: this waits for the compositor to present the test frame.
            windows::core::HRESULT(unsafe { DwmFlush() }).ok()?;
        }
        // SAFETY: the capture is finished and the test owns this source window.
        unsafe {
            ShowWindow(source.0.0, SW_HIDE);
        }
        let mouth = POINT {
            x: surface.left + 6,
            y: warped_point.y,
        };
        let beside_mouth = POINT { x: mouth.x, y: 115 };
        let far_corner = POINT { x: 415, y: 108 };
        let target = (surface.left, mouth.y);
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            overlay.draw(&gpu, &snapshot, rect, target, DockEdge::Left, 0.4, 1.0)?;
            // SAFETY: wait for the test draw before reading pixels from the compositor.
            windows::core::HRESULT(unsafe { DwmFlush() }).ok()?;
            if desktop_pixel(mouth) == source_color
                && desktop_pixel(beside_mouth) == background_color
                && desktop_pixel(far_corner) == source_color
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the window must reach the narrow mouth while its far side remains wide"
            );
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            overlay.draw(&gpu, &snapshot, rect, target, DockEdge::Left, 0.8, 1.0)?;
            // SAFETY: wait for the test draw before reading pixels from the compositor.
            windows::core::HRESULT(unsafe { DwmFlush() }).ok()?;
            if desktop_pixel(mouth) == source_color && desktop_pixel(far_corner) == background_color
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the far side must follow the window into the stationary mouth"
            );
        }
        for (edge, point) in [
            (DockEdge::Bottom, (200, surface.bottom - 1)),
            (DockEdge::Left, (surface.left, 180)),
            (DockEdge::Right, (surface.right - 1, 180)),
        ] {
            let deadline = Instant::now() + Duration::from_secs(1);
            while !overlay.draw(&gpu, &snapshot, rect, point, edge, 0.5, 1.0)? {
                assert!(Instant::now() < deadline, "could not present {edge:?}");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(())
    }
}
