use std::path::PathBuf;

use opentaskbar_ui::flyout::render_flyout_spec_bgra;
use opentaskbar_widgets_ui::wireless_battery_flyout::*;

type RenderResult = Result<(), Box<dyn std::error::Error>>;

fn render(name: &str, spec: opentaskbar_ui::flyout::FlyoutSpec, is_dark: bool) -> RenderResult {
    let dump_dir = std::env::var("OPENTASKBAR_DUMP_WIRELESS")
        .ok()
        .filter(|dir| !dir.trim().is_empty());
    // Crisp 2x frames when dumping for review; 1.5x otherwise to keep the check light.
    let dpi = if dump_dir.is_some() { 2.0 } else { 1.5 };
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
fn wireless_flyout_states() -> RenderResult {
    for dark in [true, false] {
        let theme = if dark { "dark" } else { "light" };
        for count in [1, 4, 8] {
            render(
                &format!("grid-{count}-{theme}"),
                sample_wireless_flyout_grid(count),
                dark,
            )?;
        }
        for (name, spec) in [
            ("detail", sample_wireless_flyout_detail_hover()),
            ("insufficient", sample_wireless_flyout_detail_no_history()),
            ("earbuds", sample_wireless_flyout_detail_earbuds(0)),
            ("empty", sample_wireless_flyout_empty(false)),
            ("hidden", sample_wireless_flyout_empty(true)),
        ] {
            render(&format!("{name}-{theme}"), spec, dark)?;
        }
    }
    Ok(())
}
