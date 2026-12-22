//! Run alone with `cargo test -p opentaskbar-ui --features flyout-perf --lib
//! flyout_cycles -- --ignored --nocapture --test-threads=1`.
use super::*;
use opentaskbar_design::d2d::{release_thread_resources, release_transient_covers};
use std::alloc::{GlobalAlloc, Layout, System};
use windows_sys::Win32::Foundation::WAIT_TIMEOUT;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;
struct CountingAllocator;
static CALLS: AtomicUsize = AtomicUsize::new(0);
static REQUESTED: AtomicUsize = AtomicUsize::new(0);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn record(size: usize) {
    CALLS.fetch_add(1, Ordering::Relaxed);
    REQUESTED.fetch_add(size, Ordering::Relaxed);
    let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

// SAFETY: all operations use System and preserve the caller's layout and alignment.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller supplies a valid layout.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: ptr was allocated by System with this layout.
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the original layout and requested size come from the caller.
        let next = unsafe { System.realloc(ptr, layout, size) };
        if !next.is_null() {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            record(size);
        }
        next
    }
}

fn fixture(path: String) -> FlyoutSpec {
    let mut blocks = vec![FlyoutBlock::Image {
        glyph: 0,
        path: Some(path),
        pixels: None,
        size_dips: 96.0,
        centered: true,
    }];
    for row in 0..8 {
        blocks.push(FlyoutBlock::GlyphStatRow {
            glyph: 0,
            glyph_color: (0, 0, 0),
            icon: Some(FlyoutIcon {
                width: 32,
                height: 32,
                bgra: [32, 80, 160, 220].repeat(32 * 32).into(),
            }),
            label: format!("Row {row}"),
            detail: None,
            value: "50%".into(),
        });
    }
    FlyoutSpec {
        title: "Performance".into(),
        subtitle: None,
        atmosphere: None,
        width_dips: 360.0,
        blocks,
    }
}

// No desktop visibility or input. The same buffered paint path runs against a
// hidden popup. Count queue wakes and paints, excluding the final timeout.
fn idle_minute(hwnd: HWND) {
    let before = D2dIconBitmapCache::presentation_attempts();
    let deadline = Instant::now() + Duration::from_secs(60);
    let (mut wakes, mut paints) = (0, 0);
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        // SAFETY: no kernel handles. Only pump this test thread's queue.
        unsafe {
            let result = MsgWaitForMultipleObjectsEx(
                0,
                std::ptr::null(),
                left.as_millis() as u32 + 1,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if result == WAIT_TIMEOUT {
                break;
            }
            assert_eq!(result, 0);
            wakes += 1;
            let mut msg = MSG::default();
            while PeekMessageW(&raw mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                paints += usize::from(msg.hwnd == hwnd && msg.message == WM_PAINT);
                DispatchMessageW(&raw const msg);
            }
        }
    }
    let presents = D2dIconBitmapCache::presentation_attempts() - before;
    println!("idle_minute queue_wakes={wakes} paint_requests={paints} presents={presents}");
    assert_eq!((paints, presents), (0, 0));
}

#[test]
#[ignore = "manual hidden-window benchmark with a 60 second idle observation"]
fn flyout_cycles() -> Result<(), String> {
    const RUNS: usize = 51;
    let observe_idle = std::env::var_os("OPENTASKBAR_PERF_TIMING_ONLY").is_none();
    let path = std::env::temp_dir().join(format!("otb-cover-{}.png", std::process::id()));
    image::RgbaImage::from_pixel(256, 256, image::Rgba([64, 32, 128, 192]))
        .save(&path)
        .map_err(|e| e.to_string())?;
    let spec = fixture(path.to_string_lossy().into_owned());
    let class = wide("OpenTaskbarFlyoutPerf");
    // SAFETY: this process owns the class, callback and module for the entire test.
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(flyout_wnd_proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        ..WNDCLASSEXW::default()
    };
    // SAFETY: class name stays alive through registration and all cycles.
    assert_ne!(unsafe { RegisterClassExW(&raw const wc) }, 0);
    let mut times = [Duration::ZERO; RUNS];
    for i in 0..=RUNS {
        let base = LIVE.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let calls = CALLS.load(Ordering::Relaxed);
        let requested = REQUESTED.load(Ordering::Relaxed);
        let (_, before) = D2dIconBitmapCache::default().bitmap_stats();
        let start = Instant::now();
        let mut state = Box::new(offscreen_state(&spec, true, 1.0, None, None));
        // SAFETY: the hidden window is created and destroyed on this thread.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                state.width_px,
                state.height_px,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        state.hwnd = hwnd;
        state.stays_open = true;
        state.sync_dismiss_timer();
        set_window_long_ptr(hwnd, GWLP_USERDATA, (&raw mut *state) as isize);
        // SAFETY: the window owns the update region until BeginPaint.
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
        state.paint();
        let elapsed = start.elapsed();
        let first_calls = CALLS.load(Ordering::Relaxed) - calls;
        let allocated = REQUESTED.load(Ordering::Relaxed) - requested;
        let peak = PEAK.load(Ordering::Relaxed).saturating_sub(base);
        let held = LIVE.load(Ordering::Relaxed).wrapping_sub(base) as isize;
        let dib = state
            .buffer
            .as_ref()
            .ok_or("hidden paint failed")?
            .byte_len();
        let (retained, first) = state.icon_bitmaps.bitmap_stats();
        assert!(first.0 > before.0);
        if i == 0
            && let Some(out) = std::env::var_os("OPENTASKBAR_PERF_BGRA")
        {
            let buffer = state.buffer.as_ref().ok_or("no drawing buffer")?;
            // SAFETY: EndDraw completed and this thread still owns the DIB.
            let pixels = unsafe { std::slice::from_raw_parts(buffer.bits().cast::<u8>(), dib) };
            std::fs::write(out, pixels).map_err(|e| e.to_string())?;
        }
        // Force a second draw to measure reuse independently of idle activity.
        state.paint();
        let (_, second) = state.icon_bitmaps.bitmap_stats();
        if i == RUNS && observe_idle {
            idle_minute(hwnd);
        }
        set_window_long_ptr(hwnd, GWLP_USERDATA, 0);
        drop(state);
        release_transient_covers();
        // SAFETY: the state pointer has been detached from this thread's window.
        assert_ne!(unsafe { DestroyWindow(hwnd) }, 0);
        let (closed, _) = D2dIconBitmapCache::default().bitmap_stats();
        assert_eq!(closed, (0, 0));
        let after = LIVE.load(Ordering::Relaxed).wrapping_sub(base) as isize;
        if i == 0 {
            println!("cold_us={}", elapsed.as_micros());
        } else {
            times[i - 1] = elapsed;
        }
        if i == RUNS {
            if observe_idle {
                println!("closed");
                idle_minute(hwnd);
            }
            println!(
                "first_allocs={first_calls} allocated={allocated} peak_delta={peak} open_delta={held} closed_delta={after} dib={dib} retained={retained:?} closed={closed:?} first_uploads=({}, {}) redraw_uploads=({}, {})",
                first.0 - before.0,
                first.1 - before.1,
                second.0 - first.0,
                second.1 - first.1
            );
        }
    }
    times.sort_unstable();
    println!(
        "warm_us p50={} p95={}",
        times[RUNS / 2].as_micros(),
        times[RUNS * 95 / 100].as_micros()
    );
    release_thread_resources();
    std::fs::remove_file(path).map_err(|e| e.to_string())
}
