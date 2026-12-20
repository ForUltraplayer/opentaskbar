//! Offscreen Direct2D render checks for the Screen Time flyout (today and a
//! switched-to past day, light and dark). When `OPENTASKBAR_DUMP_SCREEN_TIME`
//! names a directory, the rendered frames are also written there as PNGs.

use std::path::PathBuf;

use opentaskbar_ui::flyout::render_flyout_spec_bgra;
use opentaskbar_widgets_ui::screen_time::sample_screen_time_flyout_spec;

type RenderResult = Result<(), Box<dyn std::error::Error>>;

fn render(name: &str, selected_day: usize, is_dark: bool) -> RenderResult {
    let dump_dir = std::env::var("OPENTASKBAR_DUMP_SCREEN_TIME")
        .ok()
        .filter(|dir| !dir.trim().is_empty());
    // Crisp 2x frames when dumping for review; 1.5x otherwise to keep the check light.
    let dpi = if dump_dir.is_some() { 2.0 } else { 1.5 };
    let spec = sample_screen_time_flyout_spec(selected_day);
    let (w, h, bgra) = render_flyout_spec_bgra(&spec, is_dark, dpi)
        .ok_or_else(|| format!("offscreen render failed for {name}"))?;
    assert!(w > 0 && h > 0);
    assert_eq!(bgra.len(), (w * h * 4) as usize);
    assert!(bgra.iter().any(|&b| b != 0), "blank surface for {name}");

    if let Some(dir) = dump_dir {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir)?;
        let mut rgba = Vec::with_capacity(bgra.len());
        for px in bgra.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 0xff]);
        }
        image::RgbaImage::from_raw(w, h, rgba)
            .ok_or("rgba dimensions")?
            .save(dir.join(format!("{name}.png")))?;
    }
    Ok(())
}

#[test]
fn screen_time_flyout_renders_today_and_switched_day_in_both_themes() -> RenderResult {
    opentaskbar_widgets_ui::screen_time::warm_sample_icons();
    render("flyout-dark-today", 6, true)?;
    render("flyout-light-today", 6, false)?;
    render("flyout-dark-day-switched", 4, true)?;
    render("flyout-light-day-switched", 4, false)
}
