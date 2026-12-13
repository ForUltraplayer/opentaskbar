//! Window-only capture. Never fall back to sampling the desktop behind a protected window.
use super::layout::Layout;
use crate::design::{d2d::d2d_rect as rect, spatial_glass};
use crate::dock::dcomp::DcompEngine;
use opentaskbar_shell::tracker::RunningWindow;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HWND, POINT, S_OK};
use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_LINEAR, ID2D1DeviceContext};
use windows::Win32::Graphics::DirectComposition::IDCompositionSurface;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::System::WinRT::{
    Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
    Graphics::Capture::IGraphicsCaptureItemInterop,
};
use windows::core::{Interface, Result, factory};
use windows_numerics::Matrix3x2;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

pub(super) fn live(window: &RunningWindow) -> bool {
    let mut pid = 0;
    // SAFETY: read-only Win32 queries with caller-owned output storage.
    unsafe {
        GetWindowThreadProcessId(window.hwnd as _, &raw mut pid) != 0
            && pid == window.pid
            && IsWindowVisible(window.hwnd as _) != 0
    }
}

pub(super) fn available(window: &RunningWindow) -> bool {
    let mut affinity = 0;
    // SAFETY: read-only queries. On systems that cannot report affinity WGC
    // still enforces exclusion and we reject empty frames before display.
    unsafe {
        live(window)
            && IsIconic(window.hwnd as _) == 0
            && (GetWindowDisplayAffinity(window.hwnd as _, &raw mut affinity) == 0 || affinity == 0)
    }
}

pub(super) struct Capture {
    session: GraphicsCaptureSession,
    pool: Direct3D11CaptureFramePool,
}

impl Drop for Capture {
    fn drop(&mut self) {
        drop(self.session.Close());
        drop(self.pool.Close());
    }
}

impl Capture {
    pub fn start(window: &RunningWindow) -> Result<Self> {
        let dxgi: IDXGIDevice = spatial_glass::shared_d3d11_device()?.cast()?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        // SAFETY: the caller checks window identity and capture eligibility,
        // and the DXGI device is held until WinRT acquires its own reference.
        let (item, device) = unsafe {
            let item: GraphicsCaptureItem = interop.CreateForWindow(HWND(window.hwnd as _))?;
            (
                item,
                CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?
                    .cast::<windows::Graphics::DirectX::Direct3D11::IDirect3DDevice>()?,
            )
        };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            item.Size()?,
        )?;
        let session = pool.CreateCaptureSession(&item)?;
        let capture = Self { session, pool };
        drop(capture.session.SetIsCursorCaptureEnabled(false));
        drop(capture.session.SetIsBorderRequired(false));
        capture.session.StartCapture()?;
        Ok(capture)
    }

    pub fn update(
        &self,
        engine: &DcompEngine,
        surface: &IDCompositionSurface,
        layout: Layout,
    ) -> Result<Option<bool>> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(e) if e.code() == S_OK => return Ok(None),
            Err(e) => return Err(e),
        };
        let result = paint(&frame, engine, surface, layout);
        frame.Close()?;
        result.map(Some)
    }
}

fn paint(
    frame: &Direct3D11CaptureFrame,
    engine: &DcompEngine,
    surface: &IDCompositionSurface,
    l: Layout,
) -> Result<bool> {
    let size = frame.ContentSize()?;
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    // SAFETY: the WGC frame remains checked out until both draws complete.
    // BeginDraw's offset addresses the atlas region assigned to this surface.
    unsafe {
        let texture: IDXGISurface = access.GetInterface()?;
        let desc = texture.GetDesc()?;
        let (w, h) = (size.Width as f32, size.Height as f32);
        if w <= 0.0 || h <= 0.0 || w > desc.Width as f32 || h > desc.Height as f32 {
            return Ok(false);
        }
        let src = rect(0.0, 0.0, w, h);
        let draw = |dc: &ID2D1DeviceContext, dest| -> Result<()> {
            let bitmap = dc.CreateBitmapFromDxgiSurface(&texture, None)?;
            dc.DrawBitmap(
                &bitmap,
                Some(&raw const dest),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                Some(&raw const src),
                None,
            );
            Ok(())
        };
        // Only a tiny GPU-downsampled probe crosses to the CPU, never a window-sized bitmap.
        let probe = engine.preview_pixels(12, 8, &mut |dc| draw(dc, rect(0.0, 0.0, 12.0, 8.0)))?;
        if !probe
            .pixels()
            .any(|p| p[3] > 0 && p.0[..3].iter().any(|&c| c > 8))
        {
            return Ok(false);
        }
        let scale = (l.width / w).min(l.height / h);
        let x = (l.width - w * scale) * 0.5;
        let y = (l.height - h * scale) * 0.5;
        let mut origin = POINT::default();
        let dc: ID2D1DeviceContext = surface.BeginDraw(None, &raw mut origin)?;
        dc.SetDpi(96.0, 96.0);
        dc.SetTransform(&Matrix3x2::translation(origin.x as f32, origin.y as f32));
        dc.Clear(None);
        let result = draw(&dc, rect(x, y, l.width - x, l.height - y));
        surface.EndDraw()?;
        result?;
    }
    Ok(true)
}
