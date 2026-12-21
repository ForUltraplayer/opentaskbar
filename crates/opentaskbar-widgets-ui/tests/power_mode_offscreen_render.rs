//! Offscreen Direct2D render and screenshot verification for the Power Mode flyout.
//!
//! Always verifies crisp rasterization and dark/light + battery/desktop parity using
//! mocked snapshots (never touches OS power settings). When `OPENTASKBAR_DUMP_POWER_MODE`
//! is set to a directory path, also writes PNG files for visual inspection.

use std::path::PathBuf;

use opentaskbar_core::i18n as loc;
use opentaskbar_platform::power_mode::{
    GUID_PLAN_BALANCED, GUID_PLAN_HIGH_PERFORMANCE, GUID_PLAN_POWER_SAVER,
    GUID_PLAN_ULTIMATE_PERFORMANCE, PowerMode, PowerModeSnapshot, PowerPlan, PowerSource,
};
use opentaskbar_ui::flyout::{FlyoutSpec, render_spec_to_bgra};
use opentaskbar_widgets_ui::power_mode::{PowerModeFlyoutSession, build_power_mode_flyout};

fn bgra_to_rgba_image(width: u32, height: u32, bgra: &[u8]) -> Result<image::RgbaImage, String> {
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.as_chunks::<4>().0 {
        rgba.extend_from_slice(&[px[2], px[1], px[0], 0xff]);
    }
    image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| format!("invalid RGBA dimensions {width}x{height}"))
}

fn battery_laptop_snapshot(active_mode: PowerMode) -> PowerModeSnapshot {
    PowerModeSnapshot {
        has_battery: true,
        source: PowerSource::OnBattery,
        battery_mode: active_mode,
        plugged_in_mode: PowerMode::BestPerformance,
        effective_mode: active_mode,
        overlay_supported: true,
        plans: vec![
            PowerPlan {
                id: opentaskbar_platform::power_mode::Guid128::from_parts(17, 7, 11, [42; 8]),
                name: "Studio Quiet".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_POWER_SAVER,
                name: "Power saver".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_BALANCED,
                name: "Balanced".into(),
                is_active: true,
            },
            PowerPlan {
                id: GUID_PLAN_HIGH_PERFORMANCE,
                name: "High performance".into(),
                is_active: false,
            },
        ],
        active_plan: Some(GUID_PLAN_BALANCED),
        available: true,
    }
}

fn desktop_no_battery_snapshot(active_mode: PowerMode) -> PowerModeSnapshot {
    PowerModeSnapshot {
        has_battery: false,
        source: PowerSource::PluggedIn,
        battery_mode: PowerMode::Balanced,
        plugged_in_mode: active_mode,
        effective_mode: active_mode,
        overlay_supported: true,
        plans: vec![
            PowerPlan {
                id: opentaskbar_platform::power_mode::Guid128::from_parts(17, 7, 11, [42; 8]),
                name: "Studio Quiet".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_BALANCED,
                name: "Balanced".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_HIGH_PERFORMANCE,
                name: "High performance".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_ULTIMATE_PERFORMANCE,
                name: "Ultimate Performance".into(),
                is_active: true,
            },
        ],
        active_plan: Some(GUID_PLAN_ULTIMATE_PERFORMANCE),
        available: true,
    }
}

fn render_and_maybe_dump(
    name: &str,
    spec: &FlyoutSpec,
    is_dark: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    let dump_dir = std::env::var("OPENTASKBAR_DUMP_POWER_MODE")
        .ok()
        .filter(|dir| !dir.trim().is_empty());
    let dpi = 2.0_f32;
    let Some((w, h, bgra)) = render_spec_to_bgra(spec, is_dark, dpi, Some((550.0, 715.0)), None)
    else {
        return Err(format!("offscreen D2D render failed for {name}"));
    };
    assert_ne!(w, 0);
    assert_ne!(h, 0);
    assert_eq!(bgra.len(), (w * h * 4) as usize);
    assert!(bgra.iter().any(|&b| b != 0), "blank surface for {name}");

    if let Some(dir) = dump_dir {
        let out_dir = PathBuf::from(dir);
        std::fs::create_dir_all(&out_dir)
            .map_err(|err| format!("failed to create power-mode dump dir: {err}"))?;
        let img = bgra_to_rgba_image(w, h, &bgra)?;
        img.save(out_dir.join(format!("{name}.png")))
            .map_err(|err| format!("failed to save power-mode flyout png {name}: {err}"))?;
    }
    Ok((w, h, bgra))
}

#[test]
fn power_mode_flyout_renders_battery_and_desktop_in_dark_and_light() -> Result<(), String> {
    loc::set_language("en-US");
    assert_eq!(loc::t("WidgetPowerMode"), "Power mode");
    let mut session = PowerModeFlyoutSession::default();
    session.settings.pins = vec![GUID_PLAN_BALANCED, GUID_PLAN_HIGH_PERFORMANCE];

    let battery_dark_spec =
        build_power_mode_flyout(&battery_laptop_snapshot(PowerMode::Balanced), &session);
    let battery_light_spec = build_power_mode_flyout(
        &battery_laptop_snapshot(PowerMode::BestEfficiency),
        &session,
    );
    let desktop_dark_spec = build_power_mode_flyout(
        &desktop_no_battery_snapshot(PowerMode::BestPerformance),
        &session,
    );
    let desktop_light_spec =
        build_power_mode_flyout(&desktop_no_battery_snapshot(PowerMode::Balanced), &session);

    let (_, _, bat_dark) = render_and_maybe_dump("flyout-battery-dark", &battery_dark_spec, true)?;
    let (_, _, bat_light) =
        render_and_maybe_dump("flyout-battery-light", &battery_light_spec, false)?;
    let (_, _, desk_dark) = render_and_maybe_dump("flyout-desktop-dark", &desktop_dark_spec, true)?;
    let (_, _, desk_light) =
        render_and_maybe_dump("flyout-desktop-light", &desktop_light_spec, false)?;

    let mut long = battery_laptop_snapshot(PowerMode::Balanced);
    for i in 1..=4 {
        long.plans.push(PowerPlan {
            id: opentaskbar_platform::power_mode::Guid128::from_parts(i, 0, 0, [1; 8]),
            name: format!("Workspace {i}"),
            is_active: false,
        });
    }
    let compact = build_power_mode_flyout(&long, &session);
    session.expanded = true;
    let expanded = build_power_mode_flyout(&long, &session);
    let (_, small_h, _) = render_and_maybe_dump("flyout-collapsed-dark", &compact, true)?;
    let (_, full_h, _) = render_and_maybe_dump("flyout-expanded-light", &expanded, false)?;
    assert!(full_h > small_h);

    // Dark and light surfaces must render distinctly different luminances.
    let avg_luma = |buf: &[u8]| -> f64 {
        let mut sum = 0u64;
        for px in buf.as_chunks::<4>().0 {
            sum += u64::from(px[0]) + u64::from(px[1]) + u64::from(px[2]);
        }
        sum as f64 / ((buf.len() / 4) as f64 * 3.0)
    };
    assert!(avg_luma(&bat_dark) < 90.0, "dark flyout should stay dark");
    assert!(
        avg_luma(&bat_light) > 180.0,
        "light flyout should stay light"
    );
    assert!(
        avg_luma(&desk_dark) < 90.0,
        "dark desktop flyout should stay dark"
    );
    assert!(
        avg_luma(&desk_light) > 180.0,
        "light desktop flyout should stay light"
    );
    assert_ne!(
        bat_dark, desk_dark,
        "battery and desktop flyouts must differ"
    );
    Ok(())
}
