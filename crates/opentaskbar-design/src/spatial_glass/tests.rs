use super::*;

#[test]
fn glass_radius_preserves_square_corners_and_fits_surface() {
    for dpi in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
        let width = (120.0_f32 * dpi).round();
        let height = (40.0_f32 * dpi).round();
        assert_eq!(glass_radius_px(0.0, width, height), 0.0);
        assert_eq!(glass_radius_px(dpi, width, height), dpi.round());
        assert_eq!(glass_radius_px(500.0, width, height), height * 0.5);
    }
}

#[test]
fn spatial_glass_is_enabled_only_in_glass_mode() {
    let s = DockSettings::default();
    assert!(
        SpatialGlassConfig::from_settings(&s, SurfaceBackground::Glass, 0.9, true, false).enabled
    );
    assert!(
        !SpatialGlassConfig::from_settings(&s, SurfaceBackground::Solid, 0.9, true, false).enabled
    );
    assert!(
        !SpatialGlassConfig::from_settings(&s, SurfaceBackground::None, 0.9, true, false).enabled
    );
    assert!(
        !SpatialGlassConfig::from_settings(&s, SurfaceBackground::TrueBlack, 0.9, true, false)
            .enabled
    );
    // The host decision follows the effective background: Glass at full (or
    // zero / non-finite) opacity is Solid / None, so the host must stay off.
    assert!(glass_host_enabled(SurfaceBackground::Glass, 0.5));
    assert!(!glass_host_enabled(SurfaceBackground::Glass, 1.0));
    assert!(!glass_host_enabled(SurfaceBackground::Glass, 2.0));
    assert!(!glass_host_enabled(SurfaceBackground::Glass, 0.0));
    assert!(!glass_host_enabled(SurfaceBackground::Glass, f64::NAN));
    assert!(
        !SpatialGlassConfig::from_settings(&s, SurfaceBackground::Glass, 1.0, true, false).enabled
    );
    assert!(
        !SpatialGlassConfig::default_glass(true, 1.0).enabled,
        "default glass must follow the same effective-background decision"
    );
}

#[test]
fn oled_glow_reduction_disables_rim_and_pointer_light() {
    let s = DockSettings {
        oled_reduce_glow_enabled: true,
        ..DockSettings::default()
    };
    let cfg = SpatialGlassConfig::from_settings(&s, SurfaceBackground::Glass, 0.9, true, false);
    assert!(cfg.enabled, "glow reduction must not turn glass off");
    assert_eq!(cfg.edge_glow, 0.0);
    assert!(!cfg.pointer_light);
    assert!(cfg.tint_alpha > 0.0, "the glass body tint stays intact");
}

#[test]
fn clear_crystal_defaults_and_clamping_match_verified_lab_values() {
    let s = DockSettings::default();
    let dark = SpatialGlassConfig::from_settings(&s, SurfaceBackground::Glass, 0.9, true, false);
    assert!((dark.blur_sigma - 9.0).abs() < 0.01);
    assert!((dark.saturation - 1.32).abs() < 0.01);
    assert!((dark.edge_glow - 0.88).abs() < 0.01);
    assert!((dark.tint_alpha - 0.1215).abs() < 0.01);
    assert!(dark.pointer_light);

    let light = SpatialGlassConfig::from_settings(&s, SurfaceBackground::Glass, 0.9, false, true);
    assert!((light.tint_alpha - 0.18).abs() < 0.01);
    assert!(light.top_flush);

    let extreme = DockSettings {
        glass_blur_sigma: 999.0,
        glass_saturation: -5.0,
        glass_edge_glow: f64::NAN,
        ..DockSettings::default()
    };
    let clamped =
        SpatialGlassConfig::from_settings(&extreme, SurfaceBackground::Glass, 2.0, true, false);
    assert_eq!(clamped.blur_sigma, 36.0);
    assert_eq!(clamped.saturation, 0.8);
    assert_eq!(clamped.edge_glow, 0.88);
}

#[test]
fn with_theme_tint_applies_only_in_glass_mode() {
    let s = DockSettings::default();
    let tint = Some((0x1E, 0x1E, 0x2E));
    let rim = Some((0xCB, 0xA6, 0xF7));

    let glass = SpatialGlassConfig::from_settings(&s, SurfaceBackground::Glass, 0.9, true, false)
        .with_theme_tint(tint, rim);
    assert!(glass.enabled);
    assert_eq!(glass.tint_rgb, tint);
    assert_eq!(glass.rim_rgb, rim);

    // Glass at full opacity is effectively Solid: no host, no theme tint.
    let full = SpatialGlassConfig::from_settings(&s, SurfaceBackground::Glass, 1.0, true, false)
        .with_theme_tint(tint, rim);
    assert!(!full.enabled);
    assert_eq!(full.tint_rgb, None);
    assert_eq!(full.rim_rgb, None);

    for mode in [
        SurfaceBackground::TrueBlack,
        SurfaceBackground::Solid,
        SurfaceBackground::None,
    ] {
        let disabled = SpatialGlassConfig::from_settings(&s, mode, 0.9, true, false)
            .with_theme_tint(tint, rim);
        assert!(!disabled.enabled, "{mode:?}");
        assert_eq!(disabled.tint_rgb, None, "{mode:?}");
        assert_eq!(disabled.rim_rgb, None, "{mode:?}");
    }
}

#[cfg(windows)]
#[test]
fn generation_guard_bounds_refresh_attempts_without_ignoring_later_generations() {
    use imp::{GenerationGuard, SurfaceRetry};

    let mut guard = GenerationGuard::new(7);
    assert!(!guard.is_stale(7));
    assert!(!guard.needs_refresh(7), "same generation needs nothing");
    assert!(guard.needs_refresh(8), "a device replacement is detected");
    guard.mark_attempt(8);
    assert!(guard.is_stale(8));
    assert!(
        !guard.needs_refresh(8),
        "a failed refresh is not retried on every call"
    );
    guard.mark_recovered(8);
    assert!(!guard.is_stale(8));
    assert!(
        guard.needs_refresh(9),
        "a later generation is attempted again"
    );

    let mut retry = SurfaceRetry::new();
    assert!(retry.ready());
    retry.on_failure();
    for _ in 0..SurfaceRetry::BACKOFF_FRAMES {
        assert!(!retry.ready());
    }
    assert!(
        retry.ready(),
        "a failed rebuild is retried after the backoff, never permanently suppressed"
    );
    retry.on_failure();
    let mut waited = 0;
    while !retry.ready() && waited < 1000 {
        waited += 1;
    }
    assert!(
        waited > SurfaceRetry::BACKOFF_FRAMES as usize,
        "repeated failures back off further"
    );
    assert!(retry.ready());
    retry.on_success();
    assert!(retry.ready());
}

#[cfg(windows)]
#[test]
fn release_thread_resources_clears_dispatcher_queue_before_com_uninitialize() {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};

    std::thread::spawn(|| {
        // SAFETY: dedicated STA thread tests DispatcherQueueController teardown before CoUninitialize.
        let com_ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        assert!(com_ok, "fresh STA thread must initialize COM");
        assert!(!imp::has_thread_dispatcher_for_test());
        assert!(
            imp::ensure_dispatcher_queue_for_test(),
            "DispatcherQueueController must initialize on STA thread"
        );
        assert!(imp::has_thread_dispatcher_for_test());

        release_thread_resources();
        assert!(
            !imp::has_thread_dispatcher_for_test(),
            "release_thread_resources must drop THREAD_DISPATCHER before CoUninitialize"
        );
        release_thread_resources();

        // SAFETY: paired with the successful CoInitializeEx above.
        unsafe {
            CoUninitialize();
        }
    })
    .join()
    .expect("DispatcherQueueController teardown must complete cleanly");
}
