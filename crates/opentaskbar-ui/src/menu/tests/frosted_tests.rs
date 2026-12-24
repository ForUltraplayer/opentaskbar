//! Frosted menus: ink contrast, high contrast colours and off-screen pixels of the real
//! row painter over a computed glass body. No window is created.

use super::super::paint::{MenuInks, draw_menu_entries_rt};
use super::super::{BorderStyle, MenuEntry, MenuIcon, create_menu_formats, measure_entries};
use opentaskbar_core::settings::{DockGlassMaterial, DockSettings, SurfaceBackground};
use opentaskbar_design::spatial_glass::{FrostedBody, FrostedSurface, SpatialGlassConfig};
use opentaskbar_design::tokens::Rgba;
use windows::Win32::Foundation::{HANDLE, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GdiFlush, SelectObject,
};

const DPI: f32 = 1.5;
const WIDTH_DIPS: f32 = 300.0;
const HOVERED: usize = 1;

fn frosted_border(dark: bool, live: bool) -> BorderStyle {
    let settings = DockSettings {
        menu_background: SurfaceBackground::Glass,
        menu_opacity: 0.9,
        dock_background: SurfaceBackground::Glass,
        dock_glass_material: DockGlassMaterial::ThinClear,
        ..DockSettings::default()
    };
    let mut border = BorderStyle::from_menu_settings(dark, &settings);
    // The result must not depend on the accessibility settings of the machine.
    border.system_colors = None;
    border.glass_config = SpatialGlassConfig::default_glass(dark, 0.9).with_frosted_body(
        FrostedSurface::Menu,
        0.9,
        live,
    );
    border
}

fn to_rgba(color: D2D1_COLOR_F) -> Rgba {
    let byte = |v: f32| (v * 255.0).round() as u8;
    Rgba::new(byte(color.r), byte(color.g), byte(color.b), byte(color.a))
}

#[test]
fn frosted_menu_text_is_readable_over_the_hardest_backdrop() {
    for dark in [true, false] {
        for live in [true, false] {
            let border = frosted_border(dark, live);
            let body = border.glass_config.frosted.expect("frosted body");
            let (r, g, b) = body.hardest_body(dark);
            let base = Rgba::from_rgb(r, g, b);
            let inks = MenuInks::resolve(dark, border, false, true);
            let hovered = to_rgba(inks.hover).composite_over(base);
            let danger = to_rgba(inks.danger_hover).composite_over(base);
            for (name, ink, under) in [
                ("label", inks.text, base),
                ("icon", inks.icon, base),
                ("shortcut", inks.hint, base),
                ("destructive", inks.danger_idle, base),
                ("hovered label", inks.text_active, hovered),
                ("hovered shortcut", inks.hint_active, hovered),
                ("open chevron", inks.chevron_open, hovered),
                ("hovered destructive", inks.danger, danger),
            ] {
                let ratio = to_rgba(ink).composite_over(under).contrast_ratio(under);
                assert!(ratio >= 4.5, "{name} dark={dark} live={live}: {ratio:.2}");
            }
            assert!(hovered.r.abs_diff(base.r) >= 12, "hover stays visible");
        }
    }
}

#[test]
fn menus_follow_only_a_clear_dock() {
    let frosted = |dock_background, dock_glass_material| {
        let settings = DockSettings {
            menu_background: SurfaceBackground::Glass,
            menu_opacity: 0.9,
            dock_background,
            dock_glass_material,
            ..DockSettings::default()
        };
        let border = BorderStyle::from_menu_settings(true, &settings);
        border.glass_config.frosted.is_some() || border.system_colors.is_some()
    };
    let _guard = opentaskbar_design::theme::theme_test_guard();
    assert!(frosted(
        SurfaceBackground::Glass,
        DockGlassMaterial::LensEdge
    ));
    assert!(!frosted(
        SurfaceBackground::Solid,
        DockGlassMaterial::LensEdge
    ));
    for material in [DockGlassMaterial::Original, DockGlassMaterial::Unknown] {
        assert!(!frosted(SurfaceBackground::Glass, material));
    }
}

#[test]
fn high_contrast_menus_use_only_the_system_pair() {
    let (ink, base) = ((255, 255, 0), (0, 0, 0));
    let border = BorderStyle {
        system_colors: Some((ink, base)),
        ..frosted_border(true, true)
    };
    let inks = MenuInks::resolve(true, border, false, false);
    let pair = [Rgba::from_rgb(255, 255, 0), Rgba::from_rgb(0, 0, 0)];
    assert_eq!(to_rgba(inks.clear), pair[1]);
    for (text, under) in [
        (inks.text, inks.clear),
        (inks.icon, inks.clear),
        (inks.hint, inks.clear),
        (inks.danger_idle, inks.clear),
        (inks.text_active, inks.hover),
        (inks.hint_active, inks.hover),
        (inks.danger, inks.danger_hover),
    ] {
        let (text, under) = (to_rgba(text), to_rgba(under));
        assert!(pair.contains(&text) && pair.contains(&under) && text != under);
    }
}

/// Three box passes per axis are close to the Gaussian of the compositor effect.
fn blur(image: &mut Vec<[f32; 3]>, width: usize, height: usize, sigma: f32) {
    let radius = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round() as isize;
    for pass in 0..6 {
        let (len, lines, step, stride) = if pass % 2 == 0 {
            (width, height, 1, width)
        } else {
            (height, width, width, 1)
        };
        let mut out = image.clone();
        for line in 0..lines {
            let at = |i: isize| image[line * stride + i.clamp(0, len as isize - 1) as usize * step];
            let mut sum = [0.0_f32; 3];
            for i in -radius..=radius {
                let next = at(i);
                sum = std::array::from_fn(|c| sum[c] + next[c]);
            }
            for i in 0..len {
                out[line * stride + i * step] = sum.map(|v| v / (2 * radius + 1) as f32);
                let (next, last) = (at(i as isize + radius + 1), at(i as isize - radius));
                sum = std::array::from_fn(|c| sum[c] + next[c] - last[c]);
            }
        }
        *image = out;
    }
}

/// Dark left half and bright right half with saturated bars and fine text-like lines.
fn busy_backdrop(width: usize, height: usize) -> Vec<[f32; 3]> {
    (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let bright = x * 2 > width;
            if (y / 40) % 3 == 1 && (x / 60) % 2 == 0 {
                if bright {
                    [0.95, 0.3, 0.1]
                } else {
                    [0.1, 0.4, 0.95]
                }
            } else if y % 14 < 3 && x % 9 < 6 {
                if bright { [0.1; 3] } else { [0.9; 3] }
            } else if bright {
                [1.0; 3]
            } else {
                [0.04; 3]
            }
        })
        .collect()
}

fn glass_body(border: BorderStyle, dark: bool, width: usize, height: usize) -> Vec<u8> {
    let body = border.glass_config.frosted.expect("frosted body");
    let layer = FrostedBody::layer_rgb(dark);
    let layer = [layer.0, layer.1, layer.2].map(|v| f32::from(v) / 255.0);
    let mut image = busy_backdrop(width, height);
    let weight = if body.live {
        let bare = FrostedBody { scrim: 0.0, ..body };
        for pixel in &mut image {
            *pixel = pixel.map(|v| bare.channel_over(v, 0.0, dark));
        }
        blur(
            &mut image,
            width,
            height,
            border.glass_config.blur_sigma * DPI,
        );
        body.scrim
    } else {
        body.plain
    };
    image
        .iter()
        .flat_map(|pixel| {
            let mix = |c: usize| {
                ((pixel[c] + (layer[c] - pixel[c]) * weight).clamp(0.0, 1.0) * 255.0).round() as u8
            };
            [mix(2), mix(1), mix(0), 255]
        })
        .collect()
}

/// Draws the rows with the production painter on top of `body` and returns BGRA pixels.
fn paint_menu(
    entries: &[MenuEntry],
    rows: &[Option<windows_sys::Win32::Foundation::RECT>],
    border: BorderStyle,
    dark: bool,
    (width, height): (i32, i32),
    body: &[u8],
) -> Vec<u8> {
    let formats = create_menu_formats().expect("text formats");
    // SAFETY: every GDI and Direct2D object is created, used and released on this thread;
    // the DIB outlives the render target that draws into it.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(
            Some(dc),
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            Some(HANDLE::default()),
            0,
        )
        .expect("dib");
        let old = SelectObject(dc, dib.into());
        let factory: ID2D1Factory =
            D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).expect("factory");
        let pixel_format = D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        };
        let target = factory
            .CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: pixel_format,
                dpiX: 96.0 * DPI,
                dpiY: 96.0 * DPI,
                ..Default::default()
            })
            .expect("target");
        let bounds = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        target.BindDC(dc, &bounds).expect("bind");
        target.BeginDraw();
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let bitmap = target
            .CreateBitmap(
                D2D_SIZE_U {
                    width: width as u32,
                    height: height as u32,
                },
                Some(body.as_ptr().cast()),
                width as u32 * 4,
                &D2D1_BITMAP_PROPERTIES {
                    pixelFormat: pixel_format,
                    dpiX: 96.0 * DPI,
                    dpiY: 96.0 * DPI,
                },
            )
            .expect("body bitmap");
        target.DrawBitmap(
            &bitmap,
            None,
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
        draw_menu_entries_rt(
            &target,
            &formats,
            entries,
            rows,
            entries.len(),
            height,
            height,
            None,
            dark,
            false,
            true,
            DPI,
            WIDTH_DIPS,
            height as f32 / DPI,
            border,
            Some(HOVERED),
            None,
            None,
            0,
            height,
        )
        .expect("menu rows");
        target.EndDraw(None, None).expect("end draw");
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), body.len()).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
        pixels
    }
}

/// Set `OPENTASKBAR_MENU_PREVIEW_DIR` to keep the rendered menus as images.
fn save_preview(name: &str, pixels: &[u8], width: i32, height: i32) {
    let Some(dir) = std::env::var_os("OPENTASKBAR_MENU_PREVIEW_DIR") else {
        return;
    };
    let rgb: Vec<u8> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    image::save_buffer(
        std::path::Path::new(&dir).join(name),
        &rgb,
        width as u32,
        height as u32,
        image::ExtendedColorType::Rgb8,
    )
    .expect("preview");
}

#[test]
fn frosted_menu_pixels_show_the_backdrop_and_sharp_readable_rows() {
    let entries = vec![
        MenuEntry::Submenu {
            icon: MenuIcon::Layers,
            label: "Uygulama grupları".into(),
            items: vec![MenuEntry::item(9, MenuIcon::Plus, "Yeni grup")],
        },
        MenuEntry::with_shortcut(1, MenuIcon::Plus, "Yeni pencere", "Ctrl+N"),
        MenuEntry::with_shortcut(
            2,
            MenuIcon::Shield,
            "Yönetici olarak çalıştır",
            "Ctrl+Shift",
        ),
        MenuEntry::Separator,
        MenuEntry::item(3, MenuIcon::Pin, "Sabitlemeyi kaldır"),
    ];
    let (width, height, rows) = measure_entries(&entries, WIDTH_DIPS, DPI);
    for dark in [true, false] {
        for live in [true, false] {
            let border = frosted_border(dark, live);
            let body = glass_body(border, dark, width as usize, height as usize);
            let drawn = paint_menu(&entries, &rows, border, dark, (width, height), &body);
            save_preview(
                &format!(
                    "menu-{}-{}.png",
                    if dark { "dark" } else { "light" },
                    if live { "live" } else { "plain" }
                ),
                &drawn,
                width,
                height,
            );
            let pixel = |image: &[u8], x: i32, y: i32| {
                let at = ((y * width + x) * 4) as usize;
                Rgba::from_rgb(image[at + 2], image[at + 1], image[at])
            };

            // The two halves of the desktop stay distinguishable through the glass.
            let mean = |from: i32, to: i32| {
                let mut sum = 0u64;
                for y in 0..height {
                    for x in from..to {
                        sum += u64::from(pixel(&drawn, x, y).g);
                    }
                }
                sum as f64 / f64::from((to - from) * height)
            };
            let shown = (mean(width - 20, width - 4) - mean(4, 20)).abs();
            assert!(
                shown >= if live { 20.0 } else { 14.0 },
                "dark={dark} live={live}: {shown:.1}"
            );

            for (idx, row) in rows.iter().enumerate() {
                let Some(row) = row else { continue };
                let label_left = row.left + (36.0 * DPI) as i32;
                let mut best = 0.0_f64;
                for y in row.top + 4..row.bottom - 4 {
                    for x in label_left..label_left + (90.0 * DPI) as i32 {
                        let under = pixel(&body, x, y);
                        best = best.max(pixel(&drawn, x, y).contrast_ratio(under));
                    }
                }
                assert!(best >= 4.5, "row {idx} dark={dark} live={live}: {best:.2}");

                // Between icon column and row edge there is only body, or the hover fill.
                let (x, y) = (row.left + 6, (row.top + row.bottom) / 2);
                let step = pixel(&drawn, x, y).g.abs_diff(pixel(&body, x, y).g);
                if idx == HOVERED {
                    assert!(step >= 10, "hover dark={dark} live={live}: {step}");
                } else {
                    assert!(step <= 1, "row {idx} adds no fill: {step}");
                }
            }
        }
    }
}
