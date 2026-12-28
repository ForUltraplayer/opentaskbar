#![allow(clippy::borrow_as_ptr)]
use super::*;
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, CreateDIBSection};
use windows_sys::Win32::UI::WindowsAndMessaging::CreateIconIndirect;

#[test]
fn missing_pipes_do_not_leak_the_worker_process() {
    // `Stdio::null()` makes both `take()` calls fail, exercising the error
    // path that used to drop a live `Child` without killing or waiting.
    let child = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 30",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let Ok(child) = child else {
        return; // process creation is environment-dependent; nothing to assert
    };
    assert!(Worker::from_child(child).is_none());
}

#[test]
fn failed_spawn_cleanup_kills_and_reaps_the_child() {
    let Ok(mut child) = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Start-Sleep -Seconds 30",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    else {
        return;
    };
    assert!(child.try_wait().ok().flatten().is_none());
    cleanup_failed_child(&mut child);
    assert!(
        child.try_wait().ok().flatten().is_some(),
        "cleanup must terminate and reap the process"
    );
}

#[test]
fn visibility_gate_rejects_blank_and_malformed_buffers() {
    let blank = vec![0u8; 4 * 4 * 4];
    assert!(!has_visible_pixels(&blank, 4, 4));
    assert!(!has_visible_pixels(&[255, 0, 0, 255], 0, 1));
    assert!(!has_visible_pixels(&[255, 0, 0, 255], 2, 2));

    let mut visible = blank;
    visible[3] = 1;
    assert!(has_visible_pixels(&visible, 4, 4));
}

#[test]
fn glyph_tone_detects_only_single_colour_extreme_glyphs() {
    // 4x4 straight BGRA with only the center 2x2 painted (coverage 0.25).
    let glyph = |bgra: [u8; 4]| {
        let mut pixels = vec![0u8; 4 * 4 * 4];
        for y in 1..3u32 {
            for x in 1..3u32 {
                let i = ((y * 4 + x) * 4) as usize;
                pixels[i..i + 4].copy_from_slice(&bgra);
            }
        }
        pixels
    };
    // Pure white logo on transparency.
    assert_eq!(
        icon_glyph_tone(&glyph([255, 255, 255, 255]), 4, 4),
        GlyphTone::Light
    );
    // Semi-transparent white still counts by its straight-RGB luminance.
    assert_eq!(
        icon_glyph_tone(&glyph([255, 255, 255, 128]), 4, 4),
        GlyphTone::Light
    );
    // Pure black glyph on transparency.
    assert_eq!(
        icon_glyph_tone(&glyph([0, 0, 0, 255]), 4, 4),
        GlyphTone::Dark
    );
    // Mid-gray glyph is neither extreme cluster.
    assert_eq!(
        icon_glyph_tone(&glyph([160, 160, 160, 255]), 4, 4),
        GlyphTone::None
    );
    // Opaque art carries its own background and is never reframed.
    let opaque_white = vec![255u8; 4 * 4 * 4];
    assert_eq!(icon_glyph_tone(&opaque_white, 4, 4), GlyphTone::None);
    // Malformed or blank buffers get no tone.
    assert_eq!(icon_glyph_tone(&[255, 0, 0, 255], 4, 4), GlyphTone::None);
    assert_eq!(icon_glyph_tone(&[0u8; 64], 4, 4), GlyphTone::None);
    assert_eq!(icon_glyph_tone(&[], 0, 0), GlyphTone::None);
}

#[test]
fn glyph_tone_rejects_multicolour_pictorial_icons() {
    // Builds an 8x8 icon painting `paint(x, y)` inside the given rect only.
    let pictorial = |paint: fn(u32, u32) -> [u8; 4]| {
        let mut pixels = vec![0u8; 8 * 8 * 4];
        for y in 2..7u32 {
            for x in 1..7u32 {
                let i = ((y * 8 + x) * 4) as usize;
                pixels[i..i + 4].copy_from_slice(&paint(x, y));
            }
        }
        pixels
    };
    // Folder imitation: bright mean luminance, but weight is spread across
    // yellow, sky, white highlight and a brown edge (BGRA).
    let folder = pictorial(|x, y| {
        if y == 6 {
            [30, 60, 140, 255] // brown-ish edge (BGR)
        } else if x >= 5 && y == 2 {
            [255, 255, 255, 255] // white highlight
        } else if x < 4 {
            [0, 200, 255, 255] // yellow body
        } else {
            [230, 170, 60, 255] // sky-blue front
        }
    });
    assert_eq!(icon_glyph_tone(&folder, 8, 8), GlyphTone::None);
    // Recycle-bin imitation: semi-transparent blue/grey body, small bright
    // highlight, bright on average, but no extreme cluster dominates.
    let bin = pictorial(|x, y| {
        let shade = 120 + ((x * 7 + y * 13) % 5) as u8 * 18;
        if x == 6 && y == 2 {
            [235, 240, 245, 200]
        } else {
            [shade, shade, shade.wrapping_add(40), 190]
        }
    });
    assert_eq!(icon_glyph_tone(&bin, 8, 8), GlyphTone::None);
    // Page/image imitation: a mostly-white sheet (70% of the weight) plus a
    // coloured picture block. White-heavy, but below the glyph share bar.
    let page = pictorial(|x, y| {
        if x >= 3 && y >= 4 {
            [0, 0, 255, 255] // red picture block (BGRA)
        } else {
            [255, 255, 255, 255]
        }
    });
    assert_eq!(icon_glyph_tone(&page, 8, 8), GlyphTone::None);
    // Two-tone logo: half white, half black, neither cluster reaches 80%.
    let two_tone = pictorial(|x, _y| {
        if x < 4 {
            [255, 255, 255, 255]
        } else {
            [0, 0, 0, 255]
        }
    });
    assert_eq!(icon_glyph_tone(&two_tone, 8, 8), GlyphTone::None);
    // A contrasting symbol on its own dark or light background is artwork
    // even when most of its visible pixels are in one extreme cluster.
    for (background, symbol) in [
        ([0, 0, 0, 255], [255, 255, 255, 255]),
        ([255, 255, 255, 255], [0, 0, 0, 255]),
    ] {
        let mut icon = vec![0u8; 8 * 8 * 4];
        for y in 1..7 {
            for x in 1..7 {
                let color = if x == 3 && (2..6).contains(&y) {
                    symbol
                } else {
                    background
                };
                let offset = (y * 8 + x) * 4;
                icon[offset..offset + 4].copy_from_slice(&color);
            }
        }
        assert_eq!(icon_glyph_tone(&icon, 8, 8), GlyphTone::None);
    }
}

#[test]
fn dilated_alpha_silhouette_grows_the_alpha_shape() {
    // 5x5 with a single opaque centre pixel.
    let mut pixels = vec![0u8; 5 * 5 * 4];
    pixels[(2 * 5 + 2) * 4 + 3] = 255;
    let grown = dilated_alpha_silhouette(&pixels, 5, 5, 1);
    assert_eq!(grown.len(), 25);
    for y in 0..5u32 {
        for x in 0..5u32 {
            let expected = if (1..4).contains(&x) && (1..4).contains(&y) {
                255
            } else {
                0
            };
            assert_eq!(grown[(y * 5 + x) as usize], expected, "at ({x},{y})");
        }
    }
    // Radius zero is the identity; malformed buffers yield nothing.
    let flat = dilated_alpha_silhouette(&pixels, 5, 5, 0);
    assert_eq!(flat[(2 * 5 + 2) as usize], 255);
    assert_eq!(flat[0], 0);
    assert_eq!(dilated_alpha_silhouette(&pixels, 5, 4, 1), [] as [u8; 0]);
    assert_eq!(dilated_alpha_silhouette(&[], 0, 0, 1), [] as [u8; 0]);
}

#[test]
fn hbitmap_to_bgra_handles_top_down_and_bottom_up_dibsections() {
    for (bi_height, top_down) in [(-2i32, true), (2i32, false)] {
        // SAFETY: creates a 2x2 32bpp DIBSECTION, fills two rows with distinct colors,
        // reads them back via `hbitmap_to_bgra`, and deletes the GDI bitmap.
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 2,
                    biHeight: bi_height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                bmiColors: [std::mem::zeroed()],
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let hbm = CreateDIBSection(
                std::ptr::null_mut(),
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            assert!(!hbm.is_null());
            assert!(!bits.is_null());

            let slice = std::slice::from_raw_parts_mut(bits.cast::<u8>(), 2 * 2 * 4);
            // Memory row 0 = blue, memory row 1 = red.
            let row0 = [255u8, 0, 0, 255, 255, 0, 0, 255];
            let row1 = [0u8, 0, 255, 255, 0, 0, 255, 255];
            slice[..8].copy_from_slice(&row0);
            slice[8..16].copy_from_slice(&row1);

            let icon = hbitmap_to_bgra(hbm, false).expect("valid DIBSECTION");
            SysDeleteObject(hbm);

            assert_eq!((icon.width, icon.height), (2, 2));
            let expected_top = if top_down {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            let expected_bot = if top_down {
                [0, 0, 255, 255]
            } else {
                [255, 0, 0, 255]
            };
            assert_eq!(&icon.pixels[0..4], &expected_top);
            assert_eq!(&icon.pixels[8..12], &expected_bot);
        }
    }
}

#[test]
fn hbitmap_to_bgra_rejects_zero_alpha_dibsection() {
    // SAFETY: creates a 2x2 32bpp DIBSECTION initialized to zero alpha and verifies rejection.
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 2,
                biHeight: -2,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            bmiColors: [std::mem::zeroed()],
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm = CreateDIBSection(
            std::ptr::null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        assert!(!hbm.is_null());
        let slice = std::slice::from_raw_parts_mut(bits.cast::<u8>(), 16);
        slice.fill(0);
        let icon = hbitmap_to_bgra(hbm, true);
        SysDeleteObject(hbm);
        assert!(icon.is_none(), "all-transparent DIB must be rejected");
    }
}

#[test]
fn monochrome_hicon_decodes_and_xor_masks() {
    // 8x8 monochrome icon -> 8x16 1bpp mask bitmap (16-bit word-aligned rows = 2 bytes/row).
    // Upper 8 rows = AND mask: row 0 has leftmost 4 pixels opaque (0), rightmost 4 transparent (1).
    // Lower 8 rows = XOR mask: row 0 has bits 0..2 black (0), bits 2..4 white (1).
    let mut mask_bits = [0u8; 32];
    // Upper half (AND): all transparent (0xFF) except row 0 high nibble = 0x0F.
    for row in 0..8 {
        mask_bits[row * 2] = if row == 0 { 0x0F } else { 0xFF };
    }
    // Lower half (XOR): row 0 bits 2..4 = 1 -> 0b0011_0000 = 0x30.
    mask_bits[8 * 2] = 0x30;

    // SAFETY: builds a monochrome HICON with `hbmColor == null`, decodes it, and frees handles.
    unsafe {
        let hbm_mask = CreateBitmap(8, 16, 1, 1, mask_bits.as_ptr().cast());
        assert!(!hbm_mask.is_null());
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: std::ptr::null_mut(),
        };
        let hicon = CreateIconIndirect(&ii);
        SysDeleteObject(hbm_mask);
        assert!(!hicon.is_null());

        let icon = hicon_to_bgra(hicon).expect("monochrome HICON must decode");
        DestroyIcon(hicon);

        assert_eq!((icon.width, icon.height), (8, 8));
        // Pixel (0,0): AND=0, XOR=0 -> opaque black.
        assert_eq!(&icon.pixels[0..4], &[0, 0, 0, 255]);
        // Pixel (2,0): AND=0, XOR=1 -> opaque white.
        assert_eq!(&icon.pixels[8..12], &[255, 255, 255, 255]);
        // Pixel (4,0): AND=1, XOR=0 -> transparent.
        assert_eq!(&icon.pixels[16..20], &[0, 0, 0, 0]);
    }
}

#[test]
fn normalize_to_square_preserves_aspect_ratio_and_centers() {
    // 8x4 solid green bar -> scaled to 16x8, centered vertically at y=4..12 on 16x16 canvas.
    let mut pixels = Vec::with_capacity(8 * 4 * 4);
    for _ in 0..(8 * 4) {
        pixels.extend_from_slice(&[0, 255, 0, 255]);
    }
    let icon = RawIcon {
        width: 8,
        height: 4,
        pixels: Arc::from(pixels),
    };
    let norm = normalize_to_square(icon, 16).expect("normalized square");
    assert_eq!((norm.width, norm.height), (16, 16));
    // Top padding row (y=0) is transparent.
    assert_eq!(norm.pixels[3], 0);
    // Center row (y=8, x=8) is opaque green.
    let center = (8 * 16 + 8) * 4;
    assert_eq!(norm.pixels[center + 1], 255);
    assert_eq!(norm.pixels[center + 3], 255);
    // Bottom padding row (y=15) is transparent.
    let bottom = (15 * 16 + 8) * 4;
    assert_eq!(norm.pixels[bottom + 3], 0);
}

#[test]
fn normalize_pads_opaque_square_art_for_optical_consistency() {
    // A fully opaque square (plated tile / full-bleed art) would render at
    // far greater visual weight than the transparent glyphs beside it.
    // Normalization must inset it with transparent padding instead.
    let mut pixels = Vec::with_capacity(32 * 32 * 4);
    for _ in 0..(32 * 32) {
        pixels.extend_from_slice(&[180, 200, 220, 255]);
    }
    let icon = RawIcon {
        width: 32,
        height: 32,
        pixels: Arc::from(pixels),
    };
    let norm = normalize_to_square(icon, 32).expect("normalized square");
    assert_eq!((norm.width, norm.height), (32, 32));
    assert_eq!(norm.pixels[3], 0, "top-left corner must become padding");
    let corner = (31 * 32 + 31) * 4;
    assert_eq!(
        norm.pixels[corner + 3],
        0,
        "bottom-right corner must be padding"
    );
    let center = (16 * 32 + 16) * 4;
    assert_eq!(
        norm.pixels[center + 3],
        255,
        "artwork stays centered and opaque"
    );
    let visible = norm
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[3] != 0)
        .count();
    assert!(
        (visible as f64) < 0.90 * (32 * 32) as f64,
        "padded opaque art must no longer fill the whole canvas (visible={visible})"
    );

    // Non-opaque artwork is untouched: a glyph reaching the canvas edge
    // midpoints keeps its full optical size. (A solid *square* glyph would
    // measure as opaque tile art and be padded, a disc shape does not.)
    let mut glyph_pixels = vec![0u8; 32 * 32 * 4];
    for y in 8..24 {
        for x in 8..24 {
            let dx = x as i32 - 16;
            let dy = y as i32 - 16;
            if dx * dx + dy * dy <= 64 {
                let idx = (y * 32 + x) * 4;
                glyph_pixels[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
    }
    let glyph = RawIcon {
        width: 32,
        height: 32,
        pixels: Arc::from(glyph_pixels),
    };
    let norm_glyph = normalize_to_square(glyph, 32).expect("normalized glyph");
    let left_mid = (16 * 32) * 4;
    assert!(
        norm_glyph.pixels[left_mid + 3] > 0,
        "transparent-backed glyph must keep reaching the canvas edge"
    );
}

#[test]
fn plated_detection_catches_rounded_tiles_but_not_pictorial_art() {
    fn solid(w: u32, h: u32, bgra: [u8; 4]) -> RawIcon {
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..(w * h) {
            pixels.extend_from_slice(&bgra);
        }
        RawIcon {
            width: w,
            height: h,
            pixels: Arc::from(pixels),
        }
    }
    fn set(icon: &mut RawIcon, x: u32, y: u32, bgra: [u8; 4]) {
        let idx = ((y * icon.width + x) * 4) as usize;
        Arc::make_mut(&mut icon.pixels)[idx..idx + 4].copy_from_slice(&bgra);
    }

    // Sharp-cornered tile: solid border, centered dark glyph.
    let mut sharp = solid(32, 32, [180, 200, 220, 255]);
    for y in 12..20 {
        for x in 12..20 {
            set(&mut sharp, x, y, [0, 0, 0, 255]);
        }
    }
    assert!(is_plated_square_tile(&sharp));

    // Rounded tile: transparent corner cut-outs, same solid border ring.
    // The old corner-sampling detector missed this shape entirely.
    let mut rounded = solid(32, 32, [180, 200, 220, 255]);
    for y in 0..6 {
        for x in 0..6 {
            if x + y < 5 {
                set(&mut rounded, x, y, [0, 0, 0, 0]);
                set(&mut rounded, 31 - x, y, [0, 0, 0, 0]);
                set(&mut rounded, x, 31 - y, [0, 0, 0, 0]);
                set(&mut rounded, 31 - x, 31 - y, [0, 0, 0, 0]);
            }
        }
    }
    assert!(is_plated_square_tile(&rounded));

    // Folder-like pictorial art: transparent corners, partial coverage.
    let mut folder = solid(32, 32, [0, 0, 0, 0]);
    for y in 10..30 {
        for x in 4..28 {
            set(&mut folder, x, y, [220, 180, 60, 255]);
        }
    }
    assert!(!is_plated_square_tile(&folder));

    // Circle glyph art: coverage well below the opaque-square floor.
    let mut circle = solid(32, 32, [0, 0, 0, 0]);
    for y in 0..32 {
        for x in 0..32 {
            let dx = x as i32 - 16;
            let dy = y as i32 - 16;
            if dx * dx + dy * dy <= 15 * 15 {
                set(&mut circle, x, y, [255, 0, 0, 255]);
            }
        }
    }
    assert!(!is_plated_square_tile(&circle));
}

#[test]
fn normalize_to_square_without_upscale_preserves_native_resolution() {
    let mut pixels = Vec::with_capacity(32 * 24 * 4);
    for _ in 0..(32 * 24) {
        pixels.extend_from_slice(&[255, 0, 0, 255]);
    }
    let icon = RawIcon {
        width: 32,
        height: 24,
        pixels: Arc::from(pixels),
    };
    let norm = normalize_to_square_with_upscale(icon, RECYCLE_BIN_ICON_PX, false)
        .expect("normalized without upscale");
    // Must stay at native 32x32 rather than inflating to a blurry 256x256 bitmap.
    assert_eq!((norm.width, norm.height), (32, 32));
}

#[test]
fn downscale_icon_for_surface_prefilters_large_icons_without_upscaling_small_ones() {
    let large = RawIcon {
        width: 256,
        height: 256,
        pixels: Arc::from(vec![0xffu8; 256 * 256 * 4]),
    };
    let downscaled = downscale_icon_for_surface(large, 64);
    assert_eq!((downscaled.width, downscaled.height), (64, 64));

    let small = RawIcon {
        width: 32,
        height: 32,
        pixels: Arc::from(vec![0xffu8; 32 * 32 * 4]),
    };
    let preserved = downscale_icon_for_surface(small, 64);
    assert_eq!((preserved.width, preserved.height), (32, 32));
}

#[test]
fn native_recycle_bin_icons_extract_for_both_empty_and_full_states() {
    let empty = extract_recycle_bin_icon(false).expect("empty native recycle bin icon");
    let full = extract_recycle_bin_icon(true).expect("full native recycle bin icon");
    assert_eq!(empty.width, empty.height);
    assert_eq!(full.width, full.height);
    assert!(empty.width >= 16 && empty.width <= RECYCLE_BIN_ICON_PX);
    assert!(full.width >= 16 && full.width <= RECYCLE_BIN_ICON_PX);
    assert!(has_visible_pixels(&empty.pixels, empty.width, empty.height));
    assert!(has_visible_pixels(&full.pixels, full.width, full.height));
}

#[test]
fn mrt_asset_selection_prefers_unplated_targetsize_then_scale() {
    let candidates = vec![
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.png"),
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-100.png"),
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-150.png"),
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-200.png"),
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.targetsize-48_altform-unplated.png"),
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.targetsize-64_altform-unplated.png"),
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.targetsize-256_altform-unplated.png"),
        PathBuf::from(
            r"C:\Pkg\Assets\Square44x44Logo.targetsize-64_altform-unplated_contrast-white.png",
        ),
        PathBuf::from(r"C:\Pkg\Assets\OtherLogo.targetsize-64_altform-unplated.png"),
    ];

    let ranked_64 = rank_mrt_asset_candidates("Square44x44Logo", &candidates, 64);
    assert_eq!(
        ranked_64[0],
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.targetsize-64_altform-unplated.png")
    );
    assert_eq!(
        ranked_64[1],
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.targetsize-256_altform-unplated.png")
    );
    assert_eq!(
        ranked_64[2],
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.targetsize-48_altform-unplated.png")
    );
    assert!(!ranked_64.iter().any(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("OtherLogo"))
    }));

    let scale_only = vec![
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-100.png"),
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-150.png"),
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-200.png"),
    ];
    let ranked_scale = rank_mrt_asset_candidates("Square44x44Logo", &scale_only, 64);
    assert_eq!(
        ranked_scale[0],
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-200.png")
    );
    assert_eq!(
        ranked_scale[1],
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-150.png")
    );
    assert_eq!(
        ranked_scale[2],
        PathBuf::from(r"C:\Pkg\Assets\Square44x44Logo.scale-100.png")
    );
}

#[test]
fn cache_entries_without_a_checksum_or_visible_pixels_are_rejected() {
    let valid = RawIcon {
        width: 2,
        height: 2,
        pixels: Arc::from(vec![
            10, 20, 30, 255, 10, 20, 30, 255, 10, 20, 30, 255, 10, 20, 30, 255,
        ]),
    };
    let encoded = encode_cache_bytes(&valid, 42).expect("encode valid");
    assert_eq!(&encoded[..8], b"OTICON11");
    let decoded = decode_cache_bytes(encoded.clone(), 42, Some(2)).expect("decode valid");
    assert_eq!((decoded.width, decoded.height), (2, 2));

    // Legacy entries lack the checksum, so their icons are extracted again.
    for old_magic in [b"OTICON10", b"OTICON09", b"OTICON08"] {
        let mut legacy = encoded.clone();
        legacy[..8].copy_from_slice(old_magic);
        assert!(decode_cache_bytes(legacy, 42, Some(2)).is_none());
    }

    // Zero-alpha payload must be rejected on both encode and decode.
    let blank = RawIcon {
        width: 2,
        height: 2,
        pixels: Arc::from(vec![0u8; 16]),
    };
    assert!(encode_cache_bytes(&blank, 42).is_none());
    let mut corrupt_blank = encoded;
    corrupt_blank[CACHE_HEADER_LEN..].fill(0);
    assert!(decode_cache_bytes(corrupt_blank, 42, Some(2)).is_none());
}

#[test]
fn a_partly_lost_cache_payload_is_a_miss_at_every_icon_size() {
    // A power loss can keep the length of a file but drop its last clusters.
    for size in [64u32, 80, 96, 112, 160, 224, 256] {
        let pixels: Vec<u8> = (0..size * size)
            .flat_map(|i| [i as u8, (i >> 8) as u8, 90, 255])
            .collect();
        let icon = RawIcon {
            width: size,
            height: size,
            pixels: Arc::from(pixels),
        };
        let encoded = encode_cache_bytes(&icon, 7).expect("encode");
        assert_eq!(
            decode_cache_bytes(encoded.clone(), 7, Some(size)).as_ref(),
            Some(&icon)
        );

        let mut zeroed_tail = encoded.clone();
        let half = CACHE_HEADER_LEN + icon.pixels.len() / 2;
        zeroed_tail[half..].fill(0);
        assert!(decode_cache_bytes(zeroed_tail, 7, Some(size)).is_none());

        let mut one_pixel = encoded.clone();
        let last = one_pixel.len() - 2;
        one_pixel[last] ^= 1;
        assert!(decode_cache_bytes(one_pixel, 7, Some(size)).is_none());

        let mut truncated = encoded;
        truncated.pop();
        assert!(decode_cache_bytes(truncated, 7, Some(size)).is_none());
    }
}

#[test]
fn an_app_updated_during_the_extraction_does_not_keep_its_old_icon() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-icon-update-race-{}-{:x}",
        std::process::id(),
        hash_key(&format!("{:?}", std::time::SystemTime::now()))
    ));
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("app.exe");
    fs::write(&exe, b"old version").unwrap();
    let spec = exe.to_string_lossy().into_owned();
    let icon = test_square(16);

    let before = fingerprint(&spec).expect("source state");
    fs::write(&exe, b"new version, new icon").unwrap();
    write_cached_sized(&spec, 16, before, &icon);
    assert!(
        read_cached_sized(&spec, 16).is_none(),
        "the old icon must not be stored for the new version"
    );

    let current = fingerprint(&spec).expect("source state");
    write_cached_sized(&spec, 16, current, &icon);
    assert_eq!(read_cached_sized(&spec, 16), Some(icon));
    let _ = fs::remove_file(cache_path_for_size(&spec, 16));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn read_cached_sized_rejects_oversized_file() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-icon-oversized-{}-{:x}",
        std::process::id(),
        hash_key(&format!("{:?}", std::time::SystemTime::now()))
    ));
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("app.exe");
    fs::write(&exe, b"binary").unwrap();
    let spec = exe.to_string_lossy().into_owned();
    let fp = fingerprint(&spec).expect("source state");
    let icon = test_square(16);
    let mut bytes = encode_cache_bytes(&icon, fp).expect("encode");
    bytes.push(0xAA);
    let cache_path = cache_path_for_size(&spec, 16);
    if let Some(parent) = cache_path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&cache_path, &bytes).unwrap();
    assert!(read_cached_sized(&spec, 16).is_none());
    let _ = fs::remove_file(&cache_path);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_row_icon_is_asked_for_again_after_a_while() {
    let start = Instant::now();
    let missing = ProcessIconSlot::Missing(start);
    assert_eq!(missing.icon_bytes(), 0);
    assert_eq!(missing.icon(), None);
    assert!(
        !missing.retry_due(start) && !missing.retry_due(start + PROCESS_ICON_MISS_TTL / 2),
        "a failure is not repeated on every refresh"
    );
    assert!(missing.retry_due(start + PROCESS_ICON_MISS_TTL));

    let icon = test_square(32);
    let found = ProcessIconSlot::Found(icon.clone());
    assert_eq!(found.icon_bytes(), icon.pixels.len());
    assert!(!found.retry_due(start + Duration::from_hours(24)));
    assert_eq!(found.icon(), Some(icon));
}

#[test]
fn a_blank_row_icon_recovers_once_its_executable_is_readable() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-row-icon-{}-{:x}",
        std::process::id(),
        hash_key(&format!("{:?}", std::time::SystemTime::now()))
    ));
    let exe = dir.join("app.exe");
    let path = exe.to_string_lossy().into_owned();
    assert!(extract_process_icon_cached(&path).is_none());

    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    fs::create_dir_all(&dir).unwrap();
    fs::copy(format!(r"{system}\explorer.exe"), &exe).unwrap();
    let key = path.to_ascii_lowercase();
    let expired = Instant::now()
        .checked_sub(PROCESS_ICON_MISS_TTL)
        .expect("uptime above a minute");
    PROCESS_ICON_CACHE
        .lock()
        .unwrap()
        .insert(key, ProcessIconSlot::Missing(expired));
    assert!(
        extract_process_icon_cached(&path).is_some(),
        "an expired failure must not hide the icon"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn instant_generic_icon_for_path_returns_visible_icons_without_touching_disk() {
    let fake_dir = Path::new(r"Z:\NonExistent\OneDriveCloudOnly\Folder");
    let folder = instant_generic_icon_for_path(fake_dir, true).expect("generic folder icon");
    assert_eq!((folder.width, folder.height), (ICON_PX, ICON_PX));
    assert!(has_visible_pixels(
        &folder.pixels,
        folder.width,
        folder.height
    ));

    let fake_file = Path::new(r"Z:\NonExistent\OneDriveCloudOnly\document.txt");
    let file = instant_generic_icon_for_path(fake_file, false).expect("generic txt icon");
    assert_eq!((file.width, file.height), (ICON_PX, ICON_PX));
    assert!(has_visible_pixels(&file.pixels, file.width, file.height));
}

#[test]
fn memory_cache_stores_and_retrieves_entries() {
    let spec = r"C:\Test\MemoryCacheHit.exe";
    let icon = RawIcon {
        width: 4,
        height: 4,
        pixels: Arc::from(vec![255u8; 4 * 4 * 4]),
    };
    insert_memory_cache(spec, 4, &icon);
    let (w, h, px) = lookup_memory_cached(r"c:\test\memorycachehit.exe", 4)
        .expect("case-insensitive memory cache hit");
    assert_eq!((w, h), (4, 4));
    assert_eq!(px.len(), 64);
}

fn test_square(edge: u32) -> RawIcon {
    RawIcon {
        width: edge,
        height: edge,
        pixels: Arc::from(vec![255u8; (edge * edge * 4) as usize]),
    }
}

fn test_icon(bytes: usize) -> RawIcon {
    RawIcon {
        width: 1,
        height: 1,
        pixels: Arc::from(vec![255u8; bytes]),
    }
}

fn test_key(name: &str) -> MemoryCacheKey {
    memory_cache_key(name, 4)
}

#[test]
fn memory_cache_evicts_oldest_by_byte_budget() {
    let mut cache = MemoryIconCache {
        entries: HashMap::new(),
        bytes: 0,
    };
    for (tick, name) in ["a", "b", "c"].into_iter().enumerate() {
        cache.insert(test_key(name), &test_icon(40), tick as u64 + 1, 16, 100);
    }
    assert_eq!((cache.entries.len(), cache.bytes), (2, 80));
    assert!(!cache.entries.contains_key(&test_key("a")));
    // Touching `b` makes `c` the oldest.
    cache.entries[&test_key("b")]
        .last_used
        .store(10, Ordering::Relaxed);
    cache.insert(test_key("d"), &test_icon(50), 11, 16, 100);
    assert!(cache.entries.contains_key(&test_key("b")));
    assert!(!cache.entries.contains_key(&test_key("c")));
    assert_eq!(cache.bytes, 90);
    // Oversized payloads are rejected without disturbing the cache.
    cache.insert(test_key("huge"), &test_icon(101), 12, 16, 100);
    assert_eq!((cache.entries.len(), cache.bytes), (2, 90));
}

#[test]
fn memory_cache_replace_and_entry_cap_keep_bytes_exact() {
    let mut cache = MemoryIconCache {
        entries: HashMap::new(),
        bytes: 0,
    };
    cache.insert(test_key("a"), &test_icon(30), 1, 2, 1000);
    cache.insert(test_key("a"), &test_icon(10), 2, 2, 1000);
    assert_eq!((cache.entries.len(), cache.bytes), (1, 10));
    cache.insert(test_key("b"), &test_icon(20), 3, 2, 1000);
    cache.insert(test_key("c"), &test_icon(5), 4, 2, 1000);
    assert_eq!((cache.entries.len(), cache.bytes), (2, 25));
    cache.bytes = 0;
    cache.recompute_bytes();
    assert_eq!(cache.bytes, 25);
}

#[test]
fn concurrent_disk_cache_writes_publish_one_intact_entry() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-icon-write-race-{}-{:x}",
        std::process::id(),
        hash_key(&format!("{:?}", std::time::SystemTime::now()))
    ));
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("app.exe");
    fs::write(&exe, b"payload").unwrap();
    let spec = exe.to_string_lossy().into_owned();
    let icon = RawIcon {
        width: 16,
        height: 16,
        pixels: Arc::from(vec![255u8; 16 * 16 * 4]),
    };
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let spec = spec.clone();
            let icon = icon.clone();
            std::thread::spawn(move || {
                let fp = fingerprint(&spec).unwrap();
                for _ in 0..25 {
                    write_cached_sized(&spec, 16, fp, &icon);
                }
            })
        })
        .collect();
    for handle in threads {
        handle.join().unwrap();
    }
    let cached = read_cached_sized(&spec, 16).expect("concurrent writes must not tear the entry");
    assert_eq!((cached.width, cached.height), (16, 16));
    assert_eq!(cached.pixels.len(), 16 * 16 * 4);
    let _ = fs::remove_file(cache_path_for_size(&spec, 16));
    let _ = fs::remove_file(cache_path_for_size(&spec, 16).with_extension("tmp"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn write_locks_are_per_cache_entry() {
    let dir = std::env::temp_dir().join(format!("opentaskbar-icon-locks-{}", std::process::id()));
    let first = dir.join("first_40.oticon");
    let second = dir.join("second_40.oticon");
    let first_lock = write_lock_for(&first);
    let held = first_lock.lock().unwrap();

    // The same destination shares one lock, so its writes stay serialized...
    let same = write_lock_for(&first);
    assert!(Arc::ptr_eq(&first_lock, &same));
    assert!(
        same.try_lock().is_err(),
        "a second writer of the same icon must wait"
    );
    drop(same);

    // ...while a different icon never waits for it.
    let other = write_lock_for(&second);
    assert!(!Arc::ptr_eq(&first_lock, &other));
    assert!(
        other.try_lock().is_ok(),
        "a different icon must not share the write lock"
    );

    drop(held);
}

#[test]
fn write_lock_registry_reclaims_finished_entries() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-icon-lock-registry-{}",
        std::process::id()
    ));
    let finished = dir.join("finished_40.oticon");
    drop(write_lock_for(&finished));

    // Creating a lock for another key reaps slots whose writers are gone.
    let live_path = dir.join("live_40.oticon");
    let live = write_lock_for(&live_path);
    let locks = WRITE_LOCKS
        .get()
        .expect("registry initialized")
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(
        !locks.contains_key(&finished),
        "a finished writer's lock must not stay in the registry"
    );
    assert!(locks.contains_key(&live_path));
    drop(locks);
    drop(live);
}

#[test]
fn disk_cache_write_of_one_icon_does_not_block_another() {
    let dir = std::env::temp_dir().join(format!(
        "opentaskbar-icon-write-parallel-{}-{:x}",
        std::process::id(),
        hash_key(&format!("{:?}", std::time::SystemTime::now()))
    ));
    fs::create_dir_all(&dir).unwrap();
    let first_exe = dir.join("first.exe");
    let second_exe = dir.join("second.exe");
    fs::write(&first_exe, b"payload").unwrap();
    fs::write(&second_exe, b"payload").unwrap();
    let first_spec = first_exe.to_string_lossy().into_owned();
    let second_spec = second_exe.to_string_lossy().into_owned();
    let icon = RawIcon {
        width: 16,
        height: 16,
        pixels: Arc::from(vec![255u8; 16 * 16 * 4]),
    };

    // Simulate a slow writer that is mid-write for the first icon.
    let first_lock = write_lock_for(&cache_path_for_size(&first_spec, 16));
    let held = first_lock.lock().unwrap();
    let blocked_icon = icon.clone();
    let blocked_spec = first_spec.clone();
    let blocked = std::thread::spawn(move || {
        let fp = fingerprint(&blocked_spec).unwrap();
        write_cached_sized(&blocked_spec, 16, fp, &blocked_icon);
    });
    let (done_tx, done_rx) = mpsc::channel();
    let other_icon = icon;
    let other_spec = second_spec.clone();
    let other = std::thread::spawn(move || {
        let fp = fingerprint(&other_spec).unwrap();
        write_cached_sized(&other_spec, 16, fp, &other_icon);
        let _ = done_tx.send(());
    });

    let finished = done_rx.recv_timeout(Duration::from_secs(10)).is_ok();
    drop(held);
    blocked.join().unwrap();
    other.join().unwrap();

    assert!(
        finished,
        "writing one icon must not wait for another icon's writer"
    );
    assert!(read_cached_sized(&first_spec, 16).is_some());
    assert!(read_cached_sized(&second_spec, 16).is_some());
    for spec in [&first_spec, &second_spec] {
        let _ = fs::remove_file(cache_path_for_size(spec, 16));
        let _ = fs::remove_file(cache_path_for_size(spec, 16).with_extension("tmp"));
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn normalize_square_removes_asymmetric_transparent_padding() {
    // Content fills its bounding box except one quadrant, so the cropped
    // coverage (0.75) stays below the opaque-square padding threshold and
    // the padding-removal behavior itself is what is exercised here.
    let mut pixels = vec![0; 16 * 16 * 4];
    for y in 3..11 {
        for x in 1..9 {
            if x >= 5 && y >= 7 {
                continue;
            }
            let offset = (y * 16 + x) * 4;
            pixels[offset..offset + 4].copy_from_slice(&[0, 255, 0, 255]);
        }
    }
    let icon = RawIcon {
        width: 16,
        height: 16,
        pixels: Arc::from(pixels),
    };
    let normalized = normalize_to_square(icon, 16).expect("visible icon");
    assert_eq!((normalized.width, normalized.height), (16, 16));
    // Left-edge midpoint comes from filled content (padding removed)...
    assert_eq!(normalized.pixels[(8 * 16) * 4 + 3], 255);
    // ...while the removed quadrant stays transparent at the corner it maps to.
    assert_eq!(normalized.pixels[(15 * 16 + 15) * 4 + 3], 0);
}

#[test]
fn default_folder_icon_is_extracted_once_and_cached() {
    let spec = imageres_spec(-3);
    let key = MemoryCacheKey {
        spec_lower: spec.to_ascii_lowercase(),
        size: ICON_PX,
    };
    if let Ok(mut cache) = memory_cache().write() {
        cache.entries.remove(&key);
    }
    FOLDER_ICON_EXTRACTIONS.store(0, Ordering::Relaxed);
    let first = extract_default_folder_icon();
    let second = extract_default_folder_icon();
    assert!(first.is_some(), "imageres.dll folder icon must extract");
    assert_eq!(
        first.map(|icon| icon.pixels),
        second.map(|icon| icon.pixels)
    );
    assert_eq!(
        FOLDER_ICON_EXTRACTIONS.load(Ordering::Relaxed),
        1,
        "the second call must hit the bounded icon cache"
    );
}

#[test]
fn worker_frames_are_accepted_only_when_already_normalized() {
    let pixels: Arc<[u8]> = Arc::from(vec![255u8; 4 * 4 * 4]);
    let square = RawIcon {
        width: 4,
        height: 4,
        pixels: Arc::clone(&pixels),
    };
    let accepted = accept_worker_icon(Some(square), 4).expect("square worker frame is accepted");
    assert!(
        Arc::ptr_eq(&accepted.pixels, &pixels),
        "an already-normalized frame must pass through without another normalize/copy"
    );
    let wide = RawIcon {
        width: 4,
        height: 2,
        pixels: Arc::from(vec![255u8; 4 * 2 * 4]),
    };
    assert!(
        accept_worker_icon(Some(wide), 4).is_none(),
        "a mis-sized worker frame is still rejected"
    );
    assert!(accept_worker_icon(None, 4).is_none());
}

fn dummy_worker_child() -> Option<Worker> {
    // A cheap long-lived child with both pipes: `more` copies stdin to stdout
    // and blocks until the parent closes stdin, exactly like the real worker.
    let child = Command::new("cmd.exe")
        .args(["/C", "more"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    Worker::from_child(child)
}

/// The idle pool is shared by the whole process; tests that use it take turns.
static WORKER_POOL_TESTS: Mutex<()> = Mutex::new(());

fn use_worker_pool() -> std::sync::MutexGuard<'static, ()> {
    WORKER_POOL_TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn worker_leases_are_recycled_and_the_idle_pool_is_bounded() {
    let _pool = use_worker_pool();
    let pool = || {
        WORKER_POOL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    pool().idle.clear();

    let mut first = WorkerLease::new();
    let Some(worker) = dummy_worker_child() else {
        return; // process creation is environment-dependent; nothing to assert
    };
    let pid = worker.child.id();
    first.worker = Some(worker);
    drop(first);

    let mut second = WorkerLease::new();
    let reused = second.get_or_spawn().map(|worker| worker.child.id());
    assert_eq!(
        reused,
        Some(pid),
        "a finished lease must hand its process to the next resolve call"
    );
    second.discard();

    for _ in 0..=WORKER_POOL_CAPACITY {
        let Some(worker) = dummy_worker_child() else {
            return;
        };
        let mut lease = WorkerLease::new();
        lease.worker = Some(worker);
        drop(lease);
    }
    assert_eq!(
        pool().idle.len(),
        WORKER_POOL_CAPACITY,
        "idle extractor processes must stay bounded"
    );
    pool().idle.clear();
}

/// Builds a solid 32bpp HICON of `edge x edge` for window-icon tests.
fn solid_hicon(edge: i32) -> HICON {
    // SAFETY: creates a DIBSECTION and a mask bitmap, wraps them in an HICON via
    // `CreateIconIndirect`, and deletes both source bitmaps afterwards.
    unsafe {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: edge,
                biHeight: -edge,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            bmiColors: [std::mem::zeroed()],
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(
            std::ptr::null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        assert!(!color.is_null());
        assert!(!bits.is_null());
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u8>(), (edge * edge * 4) as usize);
        for px in pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[40, 90, 200, 255]);
        }
        let mask = CreateBitmap(edge, edge, 1, 1, std::ptr::null());
        assert!(!mask.is_null());
        let ii = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let hicon = CreateIconIndirect(&ii);
        SysDeleteObject(color);
        SysDeleteObject(mask);
        assert!(!hicon.is_null());
        hicon
    }
}

#[test]
fn hwnd_icon_uses_the_largest_source_and_never_upscales() {
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SendMessageW,
        UnregisterClassW, WM_SETICON, WNDCLASSW, WS_POPUP,
    };
    use windows_sys::w;

    unsafe extern "system" fn probe_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: default handling for the fixture window's own messages.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    let class_icon = solid_hicon(32);
    let small_icon = solid_hicon(16);
    let big_icon = solid_hicon(48);
    let class_name = w!("OpenTaskbarHwndIconProbe");
    let class = WNDCLASSW {
        lpfnWndProc: Some(probe_wndproc),
        hIcon: class_icon,
        lpszClassName: class_name,
        // SAFETY: WNDCLASSW is plain data; zero is valid for every other field.
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: the class name and window procedure are 'static and the window is
    // hidden, queried, then destroyed below.
    unsafe {
        assert_ne!(RegisterClassW(&raw const class), 0);
        let hwnd = CreateWindowExW(
            0,
            class_name,
            w!("probe"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        );
        assert!(!hwnd.is_null());

        // Only a 16 px ICON_SMALL2 is published: the 32 px class icon must win
        // instead of the smaller source being upscaled to the requested 64.
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_SMALL2 as WPARAM,
            small_icon as LPARAM,
        );
        let icon = extract_hwnd_icon_bgra(hwnd as isize, None, 64).expect("class icon extracted");
        assert_eq!((icon.width, icon.height), (32, 32));

        // A window that publishes ICON_BIG later is preferred over the class icon.
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as WPARAM, big_icon as LPARAM);
        let icon = extract_hwnd_icon_bgra(hwnd as isize, None, 64).expect("big icon extracted");
        assert_eq!((icon.width, icon.height), (48, 48));

        // Larger sources are still downscaled to the requested size.
        let icon = extract_hwnd_icon_bgra(hwnd as isize, None, 32).expect("downscaled icon");
        assert_eq!((icon.width, icon.height), (32, 32));

        assert_ne!(DestroyWindow(hwnd), 0);
        assert_ne!(UnregisterClassW(class_name, std::ptr::null_mut()), 0);
    }
    // SAFETY: the icons are no longer referenced by any window.
    unsafe {
        DestroyIcon(class_icon);
        DestroyIcon(small_icon);
        DestroyIcon(big_icon);
    }
}

/// A worker that needs `start_ms` to come up and then answers every request with a miss.
fn slow_starting_worker(start_ms: u32) -> Option<Worker> {
    scripted_worker(&format!(
        "Start-Sleep -Milliseconds {start_ms}; $o=[Console]::OpenStandardOutput(); \
         while($null -ne [Console]::In.ReadLine()){{$o.WriteByte(0);$o.Flush()}}"
    ))
}

/// A worker that answers every request with an opaque white 2x2 icon.
fn answering_worker() -> Option<Worker> {
    scripted_worker(
        "$o=[Console]::OpenStandardOutput(); \
         [byte[]]$f=@(1,2,0,0,0,2,0,0,0,16,0,0,0)+@(255)*16; \
         while($null -ne [Console]::In.ReadLine()){$o.Write($f,0,$f.Length);$o.Flush()}",
    )
}

fn scripted_worker(script: &str) -> Option<Worker> {
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()
        .and_then(Worker::from_child)
}

#[test]
fn an_icon_still_loads_when_every_idle_worker_has_died() {
    let _pool = use_worker_pool();
    let idle: Vec<Worker> = (0..WORKER_POOL_CAPACITY)
        .filter_map(|_| dummy_worker_child())
        .map(|mut worker| {
            worker.started = true;
            let _ = worker.child.kill();
            let _ = worker.child.wait();
            worker
        })
        .collect();
    if idle.len() < WORKER_POOL_CAPACITY || answering_worker().is_none() {
        return; // process creation is environment-dependent; nothing to assert
    }
    let pool = || {
        WORKER_POOL
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    pool().idle = idle;

    let mut lease = WorkerLease::new();
    let icon = fetch_from_worker(&mut lease, r"C:\app.exe", 2, answering_worker);
    assert_eq!(
        icon.map(|icon| (icon.width, icon.height)),
        Some((2, 2)),
        "the retry must run on a new process, not on another dead one"
    );
    drop(lease);
    pool().idle.clear();
}

#[test]
fn a_slow_worker_start_is_not_mistaken_for_a_stalled_icon() {
    let _pool = use_worker_pool();
    let Some(worker) = slow_starting_worker(1700) else {
        return;
    };
    let mut lease = WorkerLease {
        worker: Some(worker),
    };
    assert!(fetch_from_worker_sized(&mut lease, r"C:\missing.exe", 64).is_none());
    assert!(
        lease.worker.is_some(),
        "the starting worker must be kept, not killed and started again"
    );
}

#[test]
fn sources_off_this_computer_are_left_to_the_worker_thread() {
    for remote in [
        r"\\server\share\app.exe",
        r"\\?\UNC\server\share\app.exe,1",
        r"\\server\share\app.ico,-3",
    ] {
        assert!(is_remote_spec(remote), "{remote}");
    }
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    for local in [
        format!(r"{system}\explorer.exe"),
        format!(r"\\?\{system}\explorer.exe,0"),
        r"shell:AppsFolder\App_123!App".to_owned(),
        "guid:1234".to_owned(),
    ] {
        assert!(!is_remote_spec(&local), "{local}");
    }
    // What a worker already loaded is still shown at once.
    let share = r"\\icon-test\share\app.exe";
    assert!(read_cached_raw_local(share, 64).is_none());
    insert_memory_cache(share, 64, &solid(64));
    assert!(read_cached_raw_local(share, 64).is_some());
}

fn solid(edge: u32) -> RawIcon {
    RawIcon {
        width: edge,
        height: edge,
        pixels: [40u8, 90, 200, 255].repeat((edge * edge) as usize).into(),
    }
}

#[test]
fn a_known_icon_bridges_a_size_change_with_the_best_fit() {
    let spec = r"C:\icon-test-bridge\app.exe";
    assert!(cached_at_any_size(spec, 96).is_none());
    for edge in [64, 128, 256] {
        insert_memory_cache(spec, edge, &solid(edge));
    }
    let fit = |size| cached_at_any_size(&spec.to_uppercase(), size).map(|icon| icon.width);
    assert_eq!(fit(96), Some(128), "scale down rather than up");
    assert_eq!(fit(64), Some(64));
    assert_eq!(fit(192), Some(256));
}

/// Mean step between neighbouring pixels: falls when an icon is enlarged from a small frame.
fn detail(icon: &RawIcon) -> f64 {
    let (w, h) = (icon.width as usize, icon.height as usize);
    let at = |x: usize, y: usize, c: usize| f64::from(icon.pixels[(y * w + x) * 4 + c]);
    let mut sum = 0.0;
    for y in 0..h {
        for x in 1..w {
            for c in 0..4 {
                sum += (at(x, y, c) - at(x - 1, y, c)).powi(2);
            }
        }
    }
    (sum / (w * h) as f64).sqrt()
}

#[test]
fn a_window_showing_its_programs_icon_gets_the_sharp_frame_and_others_keep_theirs() {
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    let paths: Vec<String> = ["regedit.exe", r"System32\mmc.exe", r"System32\cmd.exe"]
        .iter()
        .map(|name| format!(r"{system}\{name}"))
        .collect();
    let mut sharper = 0;
    for (index, path) in paths.iter().enumerate() {
        // What a window reports for WM_GETICON at 100% scaling.
        let Some(shown) = private_icon_frame(path, 0, 32) else {
            continue;
        };
        let mut pixels = shown.pixels.to_vec();
        for at in (20..32).flat_map(|y| (20..32).map(move |x| (y * 32 + x) * 4)) {
            pixels[at..at + 4].copy_from_slice(&[30, 30, 230, 255]);
        }
        let badged = RawIcon {
            pixels: pixels.into(),
            ..shown.clone()
        };
        let other = &paths[(index + 1) % paths.len()];
        for size in [64, 96, 128, 256] {
            let blurred = normalize_to_square(shown.clone(), size).unwrap();
            let window = window_artwork(shown.clone(), Some(path), size).unwrap();
            assert_eq!(Some(&window), extract_private_icon(path, size).as_ref());
            println!(
                "MEASURE {path} {size}px detail before={:.1} after={:.1}",
                detail(&blurred),
                detail(&window)
            );
            sharper += usize::from(detail(&window) > detail(&blurred));

            assert_eq!(
                window_artwork(badged.clone(), Some(path), size),
                normalize_to_square_with_upscale(badged.clone(), size, false),
                "a badge must survive"
            );
            for exe in [None, Some(other.as_str()), Some(r"C:\missing.exe")] {
                assert_eq!(
                    window_artwork(shown.clone(), exe, size),
                    normalize_to_square_with_upscale(shown.clone(), size, false)
                );
            }
        }
    }
    assert!(sharper >= 9, "only {sharper} of 12 sizes got sharper");
}

/// Every dock size from 100% to 400% keeps shape, clean edges and transparency.
#[test]
fn a_transparent_glyph_keeps_shape_and_clean_edges_at_every_dock_size() {
    // White 2:1 pill with soft edges on transparent black, 200 x 100 inside 256 x 256.
    let edge = 256usize;
    let mut pixels = vec![0u8; edge * edge * 4];
    for y in 0..edge {
        for x in 0..edge {
            let (dx, dy) = (
                (x as f64 + 0.5 - 128.0) / 100.0,
                (y as f64 + 0.5 - 128.0) / 50.0,
            );
            let alpha = ((1.0 - dx.hypot(dy)) * 40.0).clamp(0.0, 1.0) * 255.0;
            if alpha >= 1.0 {
                pixels[(y * edge + x) * 4..][..4].copy_from_slice(&[
                    255,
                    255,
                    255,
                    alpha.round() as u8,
                ]);
            }
        }
    }
    let source = RawIcon {
        width: 256,
        height: 256,
        pixels: pixels.into(),
    };
    for size in [16u32, 32, 64, 96, 128, 192, 256] {
        let icon = normalize_to_square(source.clone(), size).unwrap();
        assert_eq!((icon.width, icon.height), (size, size));
        let (mut left, mut right, mut top, mut bottom) = (size, 0, size, 0);
        for (index, pixel) in icon.pixels.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] == 0 {
                assert_eq!(pixel, &[0, 0, 0, 0], "{size}px: colour under transparency");
                continue;
            }
            let (x, y) = (index as u32 % size, index as u32 / size);
            (left, right) = (left.min(x), right.max(x + 1));
            (top, bottom) = (top.min(y), bottom.max(y + 1));
            if pixel[3] > 24 {
                assert!(
                    pixel[..3].iter().all(|&c| c >= 245),
                    "{size}px: dark fringe {pixel:?}"
                );
            }
        }
        let ratio = f64::from(right - left) / f64::from(bottom - top);
        assert!((ratio - 2.0).abs() < 0.3, "{size}px: aspect {ratio:.2}");
        assert!(right - left >= size - 1, "{size}px: fills the width");
        assert!(top.abs_diff(size - bottom) <= 1, "{size}px: centred");
        assert_eq!(icon.pixels[3], 0, "{size}px: corner stays clear");
    }
}

/// GDI objects, window objects, kernel handles and private bytes of this process.
fn resources() -> [i64; 4] {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::{
        GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
    };
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..PROCESS_MEMORY_COUNTERS_EX::default()
    };
    let mut handles = 0;
    // SAFETY: read-only counters of the current process, written to live locals.
    unsafe {
        let process = GetCurrentProcess();
        assert_ne!(
            GetProcessMemoryInfo(process, (&raw mut memory).cast(), memory.cb),
            0
        );
        assert_ne!(GetProcessHandleCount(process, &raw mut handles), 0);
        [
            i64::from(GetGuiResources(process, GR_GDIOBJECTS)),
            i64::from(GetGuiResources(process, GR_USEROBJECTS)),
            i64::from(handles),
            memory.PrivateUsage as i64,
        ]
    }
}

/// Repeats what days of use do to the icons of a few programs: cold and warm loads at every
/// scaling step, damaged cache files, program updates, tray artwork, row icons, extraction
/// processes and display queries. Touches only copies in a temporary folder.
#[test]
#[ignore = "one minute resource measurement; run alone with --ignored --nocapture"]
fn a_minute_of_icon_use_leaks_no_handles_or_memory() {
    use opentaskbar_core::settings::IconStyle;
    use std::time::Instant;
    const WARM_UP: Duration = Duration::from_secs(12);
    const TOTAL: Duration = Duration::from_secs(60);
    const SIZES: [u32; 9] = [64, 80, 96, 112, 128, 160, 192, 224, 256];

    let _pool = use_worker_pool();
    // SAFETY: the extraction worker runs in the same apartment type.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let dir = std::env::temp_dir().join(format!("opentaskbar-icon-soak-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let system = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"));
    let sources: Vec<Vec<u8>> = ["notepad.exe", "regedit.exe", "explorer.exe"]
        .iter()
        .filter_map(|name| fs::read(system.join(name)).ok())
        .collect();
    assert!(sources.len() > 1, "system programs to copy");
    let specs: Vec<String> = (0..sources.len())
        .map(|i| {
            dir.join(format!("app{i}.exe"))
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let install = |app: usize, version: usize| {
        fs::write(&specs[app], &sources[(app + version) % sources.len()]).unwrap();
    };
    (0..specs.len()).for_each(|app| install(app, 0));

    let start = Instant::now();
    let (mut baseline, mut last_report) = (None, start);
    let (mut rounds, mut loads, mut healed, mut updates) = (0usize, 0u64, 0u64, 0u64);
    while start.elapsed() < TOTAL {
        for (app, spec) in specs.iter().enumerate() {
            let size = SIZES[(rounds + app) % SIZES.len()];
            let state = fingerprint(spec).expect("source state");
            let icon = read_cached_sized(spec, size).unwrap_or_else(|| {
                let icon = extract_best_sized(spec, size).expect("the program has an icon");
                write_cached_sized(spec, size, state, &icon);
                icon
            });
            assert_eq!((icon.width, icon.height), (size, size));
            assert_eq!(read_cached_sized(spec, size).as_ref(), Some(&icon));
            insert_memory_cache_sized(spec, size, &icon);
            assert!(lookup_memory_cached(spec, size).is_some());
            let look = crate::icon_style::IconLook::new(IconStyle::Monochrome, rounds % 2 == 0);
            assert!(crate::icon_style::bake(&icon, look, size).is_some());
            loads += 1;
            if (rounds + app) % 5 == 0 {
                let path = cache_path_for_size(spec, size);
                let mut bytes = fs::read(&path).unwrap();
                let at = CACHE_HEADER_LEN + rounds % (bytes.len() - CACHE_HEADER_LEN);
                bytes[at] ^= 0x55;
                fs::write(&path, bytes).unwrap();
                assert!(read_cached_sized(spec, size).is_none());
                healed += 1;
            }
            assert!(extract_process_icon_cached(spec).is_some());
        }
        let hicon = solid_hicon(16 + 8 * (rounds % 5) as i32);
        assert!(tray_hicon_to_bgra(hicon).is_some());
        // SAFETY: created above and not used afterwards.
        unsafe { DestroyIcon(hicon) };
        assert!(extract_recycle_bin_icon(rounds % 2 == 0).is_some());
        let displays = crate::monitors::enumerate_monitors();
        assert!(displays.iter().any(|display| display.is_primary));
        let _ = crate::monitors::monitor_for_point_px(-5_000, rounds as i32);
        if rounds % 40 == 0 {
            install(rounds / 40 % specs.len(), 1 + rounds / 40);
            release_process_icon_cache();
            let mut lease = WorkerLease::new();
            lease.worker = dummy_worker_child();
            drop(lease);
            updates += 1;
        }
        rounds += 1;
        if baseline.is_none() && start.elapsed() >= WARM_UP {
            baseline = Some(resources());
        }
        if last_report.elapsed() >= Duration::from_secs(8) {
            last_report = Instant::now();
            println!("{:>3}s {:?}", start.elapsed().as_secs(), resources());
        }
    }
    let (before, after) = (baseline.expect("warm baseline"), resources());
    println!(
        "{:.0}s rounds={rounds} loads={loads} healed={healed} updates={updates}\n\
         [gdi, user, handles, private bytes] {before:?} -> {after:?}",
        start.elapsed().as_secs_f64()
    );
    WORKER_POOL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .idle
        .clear();
    for spec in &specs {
        for size in SIZES {
            let _ = fs::remove_file(cache_path_for_size(spec, size));
        }
    }
    let _ = fs::remove_dir_all(&dir);
    for (what, (limit, grown)) in ["GDI objects", "window objects", "handles", "private bytes"]
        .iter()
        .zip(
            [8, 8, 40, 12 * 1024 * 1024].iter().zip(
                before
                    .iter()
                    .zip(after)
                    .map(|(before, after)| after - before),
            ),
        )
    {
        assert!(grown <= *limit, "{what} grew by {grown}");
    }
}
