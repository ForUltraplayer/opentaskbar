use super::*;
use std::cell::RefCell;

#[test]
fn end_draw_runs_even_when_draw_fails() {
    let ended = RefCell::new(0);
    let result: Result<(), &str> = with_surface_draw(
        || Err("brush creation failed"),
        || {
            *ended.borrow_mut() += 1;
            Ok(())
        },
    );
    assert_eq!(result, Err("brush creation failed"));
    assert_eq!(*ended.borrow(), 1, "EndDraw must run on the error path");
}

#[test]
fn end_draw_error_is_reported_when_draw_succeeds() {
    let result: Result<u8, &str> = with_surface_draw(|| Ok(7), || Err("EndDraw failed"));
    assert_eq!(result, Err("EndDraw failed"));
}

#[test]
fn successful_draw_returns_its_value() {
    let result: Result<u8, &str> = with_surface_draw(|| Ok(42), || Ok(()));
    assert_eq!(result, Ok(42));
}

#[test]
fn transform_is_restored_when_a_brush_fails() {
    // Models `SetTransform(&combined)` followed by a failing
    // `CreateSolidColorBrush(...)?`: the guard must put `previous` back.
    let current = RefCell::new(99.0_f32);
    let previous = 1.0_f32;
    *current.borrow_mut() = 2.0;
    let restore_fails = || -> Result<(), &str> {
        let _guard = TransformGuard::new(&previous, |value| *current.borrow_mut() = *value);
        // Simulated brush-creation failure.
        Err("brush failed")?;
        Ok(())
    };
    assert_eq!(restore_fails(), Err("brush failed"));
    assert_eq!(
        *current.borrow(),
        previous,
        "transform must be restored on the error path"
    );
}

#[test]
fn d2d_bitmap_cache_budget_accepts_only_fitting_entries() {
    const MIB: usize = 1024 * 1024;
    // The reduced 8 MiB ceiling (historic icon-cache limit was 16 MiB) bounds the
    // per-flyout icon cache; covers keep their own larger budget.
    assert_eq!(D2D_BITMAP_CACHE_LIMIT, 8 * MIB);
    // A fresh cache always accepts a budget-sized entry.
    assert!(d2d_bitmap_cache_entry_fits(
        0,
        D2D_BITMAP_CACHE_LIMIT,
        D2D_BITMAP_CACHE_LIMIT
    ));
    // An entry larger than the whole budget is drawn but never cached.
    assert!(!d2d_bitmap_cache_entry_fits(
        0,
        9 * MIB,
        D2D_BITMAP_CACHE_LIMIT
    ));
    // An entry that no longer fits forces an LRU eviction instead.
    assert!(!d2d_bitmap_cache_entry_fits(
        7 * MIB,
        2 * MIB,
        D2D_BITMAP_CACHE_LIMIT
    ));
    assert!(d2d_bitmap_cache_entry_fits(
        7 * MIB,
        MIB,
        D2D_BITMAP_CACHE_LIMIT
    ));
    // Overflow-safe: a corrupted cached size never reports a fit.
    assert!(!d2d_bitmap_cache_entry_fits(
        usize::MAX,
        1,
        D2D_BITMAP_CACHE_LIMIT
    ));
}

#[cfg(windows)]
#[test]
fn release_thread_resources_clears_dc_d2d_before_com_uninitialize() {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

    std::thread::spawn(|| {
        // SAFETY: dedicated STA thread tests real DcD2d/WARP teardown before CoUninitialize.
        let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        assert!(com_ok, "fresh STA thread must initialize COM");
        assert!(!dc_renderer::has_thread_resources_for_test());
        assert!(
            dc_renderer::ensure_thread_resources_for_test(),
            "DcD2d must initialize on STA thread"
        );
        assert!(dc_renderer::has_thread_resources_for_test());

        release_thread_resources();
        assert!(
            !dc_renderer::has_thread_resources_for_test(),
            "release_thread_resources must drop DC_D2D before CoUninitialize/LdrShutdownProcess"
        );
        // Repeated release is an idempotent no-op.
        release_thread_resources();

        // SAFETY: paired with the successful CoInitializeEx above.
        unsafe {
            CoUninitialize();
        }
    })
    .join()
    .expect("DcD2d thread teardown must complete cleanly");
}
