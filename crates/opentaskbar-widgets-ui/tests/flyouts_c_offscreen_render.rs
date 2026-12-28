//! Native Direct2D offscreen render tests for Team C redesigned flyouts:
//! quick settings, Wi-Fi picker, Bluetooth picker, audio mixer, clipboard history,
//! and file drop shelf.
//!
//! Always verifies offscreen Direct2D rasterization and layout integrity. When
//! `OPENTASKBAR_DUMP_FLYOUTS_C` is set to a directory path, also writes PNG files
//! for visual side-by-side comparison against the design gallery.
//! Set `OPENTASKBAR_PARITY_PNG_DIR` as well for reproducible mixer artwork.

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::Arc;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::local_widget_data::FileDropEntry;
use opentaskbar_ui::flyout::{
    ClipboardItemKind, FlyoutBlock, FlyoutButton, FlyoutIcon, FlyoutSpec, ImageStripItem,
    QuickTile, render_flyout_spec_bgra,
};
use opentaskbar_widgets_ui::local_widgets::classify_clipboard_text;

fn bgra_to_rgba_image(width: u32, height: u32, bgra: &[u8]) -> Result<image::RgbaImage, String> {
    let mut rgba = Vec::with_capacity(bgra.len());
    for px in bgra.as_chunks::<4>().0 {
        // D2D opaque/cleared DIB pixels are BGRA; force opaque alpha for crisp PNG preview.
        rgba.extend_from_slice(&[px[2], px[1], px[0], 0xff]);
    }
    image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| format!("invalid RGBA dimensions {width}x{height}"))
}

#[path = "support/process_icons.rs"]
mod process_icons;

fn synthetic_thumb(top: (u8, u8, u8), bottom: (u8, u8, u8)) -> Arc<FlyoutIcon> {
    let (w, h) = (86u32, 62u32);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let t = y as f32 / (h - 1) as f32;
        let r = (f32::from(top.0) + (f32::from(bottom.0) - f32::from(top.0)) * t) as u8;
        let g = (f32::from(top.1) + (f32::from(bottom.1) - f32::from(top.1)) * t) as u8;
        let b = (f32::from(top.2) + (f32::from(bottom.2) - f32::from(top.2)) * t) as u8;
        for _ in 0..w {
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    Arc::new(FlyoutIcon {
        width: w,
        height: h,
        bgra: bgra.into(),
    })
}

/// FNV-1a 64-bit: a dependency-free deterministic hash for golden comparisons.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn render_hash(width: u32, height: u32, bgra: &[u8]) -> u64 {
    fnv1a64(bgra) ^ ((u64::from(width) << 32) | u64::from(height))
}

/// Pixel protection for the Team C flyouts.
///
/// The exact hash is the strict check and is recorded from the unmodified
/// renderer on a reference machine. Glyph anti-aliasing and dithered gradients
/// differ between machines even with the same fonts and layout, so when the
/// exact hash does not match (CI runners), the surface size and the dominant
/// fill colours are verified instead: every recorded colour must still cover
/// its share and no new colour may become dominant. A colour or theme change
/// fails on every machine; a small geometry change only on the reference one.
type Fingerprint = (&'static str, u64, (u32, u32), &'static [(u8, u8, u8)]);
const GOLDEN: &[Fingerprint] = &[
    (
        "01-quicksettings-dark",
        0x0af3_e1dd_5bea_4344,
        (570, 713),
        &[(1, 1, 1), (3, 3, 3), (3, 11, 15)],
    ),
    (
        "01-quicksettings-light",
        0x69f5_10dd_3422_44e4,
        (570, 713),
        &[(15, 15, 15), (0, 6, 10)],
    ),
    (
        "02-quicknetworkwifi-dark",
        0xd45c_1225_5fec_e94c,
        (570, 701),
        &[(1, 1, 1), (1, 2, 3)],
    ),
    (
        "02-quicknetworkwifi-expanded-dark",
        0xf73f_2b2d_f66e_6152,
        (570, 779),
        &[(1, 1, 1), (2, 2, 2)],
    ),
    (
        "03-quicknetworkbt-dark",
        0x5c54_108f_d14d_82e8,
        (570, 717),
        &[(1, 1, 1), (3, 3, 3)],
    ),
    (
        "04-audio-dark",
        0x5b03_f1f0_99c1_48e7,
        (570, 666),
        &[(1, 1, 1), (3, 3, 3), (3, 11, 15)],
    ),
    (
        "05-clipboardhistory-dark",
        0x3df8_7806_d137_336b,
        (570, 812),
        &[(1, 1, 1)],
    ),
    (
        "05-clipboardhistory-preview-dark",
        0xa191_c8ef_73d6_dce1,
        (570, 1191),
        &[(1, 1, 1)],
    ),
    (
        "06-filedrop-empty-dark",
        0xdf18_cbfc_3eaa_9ac9,
        (570, 306),
        &[(1, 2, 2), (1, 1, 1)],
    ),
    (
        "06-filedrop-dark",
        0x1a86_ace3_1f10_b4f3,
        (570, 486),
        &[(1, 1, 1), (1, 2, 2)],
    ),
];

/// Colours covering at least 5 % of the image, quantized to 4 bits per
/// channel, with their share in per mille (sorted by share).
fn dominant_colors(bgra: &[u8]) -> Vec<((u8, u8, u8), u32)> {
    let mut counts: std::collections::HashMap<(u8, u8, u8), u32> = std::collections::HashMap::new();
    for px in bgra.as_chunks::<4>().0 {
        let key = (px[2] >> 4, px[1] >> 4, px[0] >> 4);
        *counts.entry(key).or_insert(0) += 1;
    }
    let total = f64::from(counts.values().sum::<u32>());
    let mut list: Vec<((u8, u8, u8), u32)> = counts
        .into_iter()
        .map(|(color, count)| {
            (
                color,
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    (f64::from(count) / total * 1000.0) as u32
                },
            )
        })
        .filter(|(_, share)| *share >= 50)
        .collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    list
}

/// Hysteresis keeps a colour near the 5 % boundary from flipping the check:
/// recorded colours must still reach 3 %, and a colour only counts as new
/// from 8 %.
fn check_golden(name: &str, width: u32, height: u32, bgra: &[u8]) -> Result<(), String> {
    let hash = render_hash(width, height, bgra);
    let Some((_, expected_hash, expected_dims, expected_colors)) =
        GOLDEN.iter().find(|(golden, ..)| *golden == name).copied()
    else {
        println!(
            "GOLDEN {name} {hash:#018x} dims={width}x{height} palette={:?}",
            dominant_colors(bgra)
        );
        return Ok(());
    };
    if hash == expected_hash {
        return Ok(());
    }
    if (width, height) != expected_dims {
        return Err(format!(
            "{name}: rendered {width}x{height}, expected {}x{}",
            expected_dims.0, expected_dims.1
        ));
    }
    let actual = dominant_colors(bgra);
    // Already quantized to 4 bits per channel when recorded. Allow a single
    // bucket of tolerance per channel because live OS accent/D2D rounding can
    // shift a boundary tint (e.g. `(1, 2, 2)` on CI vs `(1, 1, 2)` locally).
    let palette_close = |a: (u8, u8, u8), b: (u8, u8, u8)| {
        a.0.abs_diff(b.0) <= 1 && a.1.abs_diff(b.1) <= 1 && a.2.abs_diff(b.2) <= 1
    };
    let quantized: Vec<(u8, u8, u8)> = expected_colors.to_vec();
    let missing: Vec<_> = quantized
        .iter()
        .filter(|c| {
            !actual
                .iter()
                .any(|(a, share)| palette_close(*a, **c) && *share >= 30)
        })
        .collect();
    let unexpected: Vec<_> = actual
        .iter()
        .filter(|(c, share)| *share >= 80 && !quantized.iter().any(|q| palette_close(*c, *q)))
        .collect();
    if missing.is_empty() && unexpected.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{name}: hash {hash:#018x} != {expected_hash:#018x}; dominant colours changed: missing {missing:?}, unexpected {unexpected:?}, actual {actual:?}"
    ))
}

fn render_and_maybe_dump(name: &str, spec: &FlyoutSpec, is_dark: bool) -> Result<(), String> {
    // Pin the text environment before the first render creates the shared
    // DirectWrite factory: register the bundled Inter faces for this process
    // so glyph rasterization does not depend on which fonts the machine
    // happens to have installed.
    opentaskbar_design::fonts::ensure_inter_fonts();
    let dump_dir = std::env::var("OPENTASKBAR_DUMP_FLYOUTS_C")
        .ok()
        .filter(|dir| !dir.trim().is_empty());
    let dpi = if dump_dir.is_some() { 1.0 } else { 1.5 };
    let Some((w, h, bgra)) = render_flyout_spec_bgra(spec, is_dark, dpi) else {
        return Err(format!("offscreen D2D render failed for {name}"));
    };
    assert_ne!(w, 0);
    assert_ne!(h, 0);
    assert_eq!(bgra.len(), (w * h * 4) as usize);
    assert!(bgra.iter().any(|&b| b != 0), "blank surface for {name}");

    // The golden hashes are recorded at the normal test DPI; dump mode uses a
    // different DPI for review PNGs, so only assert outside dump mode.
    if dump_dir.is_none() {
        check_golden(name, w, h, &bgra)?;
    }

    if let Some(dir) = dump_dir {
        let out_dir = PathBuf::from(dir);
        std::fs::create_dir_all(&out_dir)
            .map_err(|err| format!("failed to create dump dir: {err}"))?;
        let img = bgra_to_rgba_image(w, h, &bgra)?;
        img.save(out_dir.join(format!("{name}.png")))
            .map_err(|err| format!("failed to save rendered PNG {name}: {err}"))?;
    }
    Ok(())
}

fn quick_settings_fixture(is_dark: bool) -> FlyoutSpec {
    let blue = if is_dark {
        (0xa6, 0xcb, 0xff)
    } else {
        (0x1d, 0x66, 0xd7)
    };
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks: vec![
            FlyoutBlock::PanelHeader {
                glyph: 0xE713,
                glyph_color: blue,
                title: Cow::Borrowed(loc::t(loc::Key::WidgetQuickSettings)),
                subtitle: None,
                action_id: None,
                action_glyph: None,
                action_active: false,
            },
            FlyoutBlock::QuickSettingsGrid(vec![
                QuickTile {
                    id: 100,
                    more_id: Some(150),
                    glyph: 0xE701,
                    label: Cow::Borrowed(loc::t(loc::Key::WiFi)),
                    active: true,
                },
                QuickTile {
                    id: 101,
                    more_id: Some(151),
                    glyph: 0xE702,
                    label: Cow::Borrowed(loc::t(loc::Key::Bluetooth)),
                    active: true,
                },
                QuickTile {
                    id: 102,
                    more_id: None,
                    glyph: 0xE708,
                    label: Cow::Borrowed(loc::t(loc::Key::NightLight)),
                    active: false,
                },
                QuickTile {
                    id: 103,
                    more_id: None,
                    glyph: 0xE709,
                    label: Cow::Borrowed(loc::t(loc::Key::QuickAirplaneMode)),
                    active: false,
                },
                QuickTile {
                    id: 110,
                    more_id: None,
                    glyph: 0xE7ED,
                    label: Cow::Borrowed(loc::t(loc::Key::Focus)),
                    active: false,
                },
                QuickTile {
                    id: 114,
                    more_id: None,
                    glyph: 0xEC58,
                    label: Cow::Borrowed(loc::t(loc::Key::QuickMobileHotspot)),
                    active: false,
                },
                QuickTile {
                    id: 113,
                    more_id: None,
                    glyph: 0xE7F4,
                    label: Cow::Borrowed(loc::t(loc::Key::QuickProject)),
                    active: false,
                },
                QuickTile {
                    id: 115,
                    more_id: None,
                    glyph: 0xE776,
                    label: Cow::Borrowed(loc::t(loc::Key::QuickAccessibility)),
                    active: false,
                },
                QuickTile {
                    id: 120,
                    more_id: None,
                    glyph: 0xE720,
                    label: Cow::Borrowed(loc::t(loc::Key::Microphone)),
                    active: false,
                },
            ]),
            FlyoutBlock::Spacer(12.0),
            FlyoutBlock::InlineSlider {
                id: 10,
                glyph: 0xE706,
                label: loc::t(loc::Key::QuickBrightness).to_owned(),
                value_text: loc::t(loc::Key::Percent.arg("100")),
                ratio: 1.0,
                enabled: true,
            },
            FlyoutBlock::Spacer(10.0),
            FlyoutBlock::FullWidthButton {
                id: 30,
                label: Cow::Borrowed(loc::t(loc::Key::QuickOpenAudioMixer)),
                primary: false,
            },
        ],
    }
}

fn wifi_fixture(expanded_connected: bool) -> FlyoutSpec {
    let mint = (0x74, 0xe2, 0xc4);
    let mut blocks = vec![
        FlyoutBlock::RadioHeader {
            back_id: Some(10),
            glyph: 0xE701,
            glyph_color: mint,
            title: loc::t(loc::Key::WiFi).to_owned(),
            toggle_id: 1,
            enabled: true,
            accent: mint,
        },
        FlyoutBlock::WifiNetworkRow {
            id: 100,
            ssid: "Stüdyo".to_owned(),
            signal_bars: 5,
            secured: true,
            connected: true,
            detail: Some(format!(
                "{} · 5 GHz · WPA3",
                loc::t(loc::Key::QuickConnected)
            )),
            expanded: expanded_connected,
        },
    ];
    if expanded_connected {
        blocks.push(FlyoutBlock::Spacer(8.0));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(304, loc::t(loc::Key::QuickCancel), false),
            FlyoutButton::new(305, loc::t(loc::Key::QuickDisconnect), true)
                .with_tone((0xa6, 0xcb, 0xff)),
        ]));
    }
    blocks.push(FlyoutBlock::Spacer(12.0));
    blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
        loc::Key::QuickAvailableNetworks,
    ))));
    blocks.push(FlyoutBlock::Spacer(6.0));
    for (i, (ssid, bars, sec, detail)) in [
        ("Salon", 5u8, true, "5 GHz · WPA2".to_owned()),
        (
            "Misafir",
            4,
            false,
            format!("2.4 GHz · {}", loc::t(loc::Key::QuickWifiOpen)),
        ),
        ("Atölye", 2, true, "2.4 GHz · WPA2".to_owned()),
        ("Teras", 1, true, "5 GHz · WPA3".to_owned()),
    ]
    .into_iter()
    .enumerate()
    {
        blocks.push(FlyoutBlock::WifiNetworkRow {
            id: 101 + i as u32,
            ssid: ssid.to_owned(),
            signal_bars: bars,
            secured: sec,
            connected: false,
            detail: Some(detail),
            expanded: false,
        });
    }
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks,
    }
}

fn bluetooth_fixture() -> FlyoutSpec {
    let blue = (0xa6, 0xcb, 0xff);
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks: vec![
            FlyoutBlock::RadioHeader {
                back_id: Some(10),
                glyph: 0xE702,
                glyph_color: blue,
                title: loc::t(loc::Key::Bluetooth).to_owned(),
                toggle_id: 2,
                enabled: true,
                accent: blue,
            },
            FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::QuickBluetoothConnectedDevices,
            ))),
            FlyoutBlock::Spacer(7.0),
            FlyoutBlock::BluetoothPeerRow {
                id: 200,
                name: "Stüdyo Kulaklık".to_owned(),
                battery: Some(78),
                glyph: 0xE995,
                device_type: Some(loc::t(loc::Key::BluetoothTypeHeadphones).to_owned()),
                connected: true,
                expanded: false,
            },
            FlyoutBlock::BluetoothPeerRow {
                id: 201,
                name: "Kablosuz Fare".to_owned(),
                battery: Some(42),
                glyph: 0xE962,
                device_type: Some(loc::t(loc::Key::BluetoothTypeMouse).to_owned()),
                connected: true,
                expanded: false,
            },
            FlyoutBlock::Spacer(9.0),
            FlyoutBlock::Note(Cow::Borrowed(loc::t(loc::Key::BluetoothDevices))),
            FlyoutBlock::Spacer(7.0),
            FlyoutBlock::BluetoothPeerRow {
                id: 202,
                name: "Mekanik Klavye".to_owned(),
                battery: None,
                glyph: 0xE765,
                device_type: Some(loc::t(loc::Key::BluetoothTypeKeyboard).to_owned()),
                connected: false,
                expanded: false,
            },
            FlyoutBlock::BluetoothPeerRow {
                id: 203,
                name: "Taşınabilir Hoparlör".to_owned(),
                battery: None,
                glyph: 0xE7F5,
                device_type: Some(loc::t(loc::Key::BluetoothTypeSpeaker).to_owned()),
                connected: false,
                expanded: false,
            },
            FlyoutBlock::Spacer(12.0),
            FlyoutBlock::FullWidthButton {
                id: 302,
                label: Cow::Borrowed(loc::t(loc::Key::QuickBluetoothAddDevice)),
                primary: false,
            },
        ],
    }
}

fn audio_fixture() -> FlyoutSpec {
    let mut icons = if std::env::var_os("OPENTASKBAR_PARITY_PNG_DIR").is_some() {
        // The live review samples processes in arbitrary order. Use two
        // repeated, separately owned icons for byte-for-byte cache parity.
        let a = synthetic_thumb((65, 118, 209), (37, 62, 145));
        let b = synthetic_thumb((237, 137, 76), (124, 36, 106));
        vec![(*a).clone(), (*b).clone(), (*a).clone(), (*b).clone()]
    } else {
        std::env::var_os("OPENTASKBAR_DUMP_FLYOUTS_C")
            .into_iter()
            .flat_map(|_| process_icons::review_icons(4))
            .collect()
    }
    .into_iter();
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks: vec![
            FlyoutBlock::PanelHeader {
                glyph: 0xE767,
                glyph_color: (0xa6, 0xcb, 0xff),
                title: Cow::Borrowed(loc::t(loc::Key::AudioMixerTitle)),
                subtitle: None,
                action_id: None,
                action_glyph: None,
                action_active: false,
            },
            FlyoutBlock::AudioSliderSection {
                label: loc::t(loc::Key::AudioOutput).to_owned(),
                device_name: "Stüdyo Kulaklık".to_owned(),
                value_text: loc::t(loc::Key::Percent.arg("72")),
                ratio: 0.72,
                muted: false,
                mute_id: 1,
                slider_id: 2,
                icon: None,
                icon_glyph: 0,
                compact: false,
            },
            FlyoutBlock::AudioSliderSection {
                label: loc::t(loc::Key::AudioInput).to_owned(),
                device_name: "Masaüstü Mikrofon".to_owned(),
                value_text: loc::t(loc::Key::Percent.arg("46")),
                ratio: 0.46,
                muted: false,
                mute_id: 3,
                slider_id: 4,
                icon: None,
                icon_glyph: 0,
                compact: false,
            },
            FlyoutBlock::Separator,
            FlyoutBlock::Spacer(6.0),
            FlyoutBlock::StatRow {
                label: Cow::Borrowed(loc::t(loc::Key::AudioApps)),
                value: String::new(),
            },
            FlyoutBlock::Spacer(14.0),
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: "Web Tarayıcı".to_owned(),
                value_text: loc::t(loc::Key::Percent.arg("68")),
                ratio: 0.68,
                muted: false,
                mute_id: 100,
                slider_id: 101,
                icon: icons.next(),
                icon_glyph: 0xE774,
                compact: true,
            },
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: "Müzik Çalar".to_owned(),
                value_text: loc::t(loc::Key::Percent.arg("36")),
                ratio: 0.36,
                muted: false,
                mute_id: 102,
                slider_id: 103,
                icon: icons.next(),
                icon_glyph: 0xE774,
                compact: true,
            },
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: "Oyun Başlatıcı".to_owned(),
                value_text: loc::t(loc::Key::AudioMuted).to_owned(),
                ratio: 0.80,
                muted: true,
                mute_id: 104,
                slider_id: 105,
                icon: icons.next(),
                icon_glyph: 0xE774,
                compact: true,
            },
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: "Sesli Sohbet".to_owned(),
                value_text: loc::t(loc::Key::Percent.arg("56")),
                ratio: 0.56,
                muted: false,
                mute_id: 106,
                slider_id: 107,
                icon: icons.next(),
                icon_glyph: 0xE774,
                compact: true,
            },
        ],
    }
}

fn clipboard_fixture(with_enlarged_preview: bool) -> FlyoutSpec {
    let items = [
        "OpenTaskbar · Açık kaynaklı görev çubuğu",
        "https://example.org/docs",
        "cargo fmt --all -- --check",
        "#A6CBFF",
        r"C:\Projeler\tasarim\notlar.md",
        "Takvimde seçili güne not ekle",
        "Klavye kısayollarını gözden geçir",
    ];
    let mut blocks = vec![
        FlyoutBlock::PanelHeader {
            glyph: 0xE77F,
            glyph_color: (0xa6, 0xcb, 0xff),
            title: Cow::Borrowed(loc::t(loc::Key::WidgetClipboard)),
            subtitle: None,
            action_id: None,
            action_glyph: None,
            action_active: false,
        },
        FlyoutBlock::TextInput {
            id: 5,
            label: Cow::Owned(format!(
                "\u{E721}{}",
                loc::t(loc::Key::DropdownSearchPlaceholder)
            )),
            value: String::new(),
            numeric: false,
            password: false,
            min: 0.0,
            max: 0.0,
        },
        FlyoutBlock::Note(Cow::Owned(format!(
            "{} (4)",
            loc::t(loc::Key::ClipboardImage)
        ))),
        FlyoutBlock::Spacer(6.0),
        FlyoutBlock::ImageStrip(vec![
            ImageStripItem {
                id: 4000,
                delete_id: 5000,
                label: "Göl".to_owned(),
                thumbnail: Some(synthetic_thumb((0x38, 0x74, 0xa8), (0x1b, 0x3b, 0x59))),
            },
            ImageStripItem {
                id: 4001,
                delete_id: 5001,
                label: "Mavi".to_owned(),
                thumbnail: Some(synthetic_thumb((0x2e, 0x5a, 0x88), (0x19, 0x26, 0x3a))),
            },
            ImageStripItem {
                id: 4002,
                delete_id: 5002,
                label: "Çiçek".to_owned(),
                thumbnail: Some(synthetic_thumb((0x96, 0x4b, 0x6d), (0x3c, 0x23, 0x34))),
            },
            ImageStripItem {
                id: 4003,
                delete_id: 5003,
                label: "Gün batımı".to_owned(),
                thumbnail: Some(synthetic_thumb((0xc8, 0x6b, 0x3c), (0x39, 0x24, 0x33))),
            },
        ]),
    ];
    if with_enlarged_preview {
        let preview = synthetic_thumb((0x38, 0x74, 0xa8), (0x1b, 0x3b, 0x59));
        blocks.push(FlyoutBlock::Spacer(9.0));
        blocks.push(FlyoutBlock::ClipboardPreview(preview));
    }
    blocks.push(FlyoutBlock::Spacer(15.0));
    blocks.push(FlyoutBlock::Note(Cow::Owned(format!(
        "{} ({})",
        loc::t(loc::Key::ClipboardText),
        items.len()
    ))));
    for (idx, text) in items.iter().enumerate() {
        let kind = classify_clipboard_text(text);
        let open_id = matches!(
            kind,
            ClipboardItemKind::Link { .. } | ClipboardItemKind::FilePath { .. }
        )
        .then_some(6000 + idx as u32);
        blocks.push(FlyoutBlock::ClipboardItemRow {
            id: 1000 + idx as u32,
            pin_id: 2000 + idx as u32,
            delete_id: 3000 + idx as u32,
            open_id,
            kind,
            text: (*text).to_owned(),
            meta: None,
            pinned: idx == 0,
            copied_feedback: false,
        });
    }
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks,
    }
}

fn file_drop_fixture(populated: bool) -> FlyoutSpec {
    let mut blocks = vec![
        FlyoutBlock::PanelHeader {
            glyph: 0xE8B7,
            glyph_color: (0xa6, 0xcb, 0xff),
            title: Cow::Borrowed(loc::t(loc::Key::WidgetFileDrop)),
            subtitle: None,
            action_id: None,
            action_glyph: None,
            action_active: false,
        },
        FlyoutBlock::DropZone {
            id: 1,
            label: loc::t(loc::Key::FileDropDropOrChoose).to_owned(),
        },
    ];
    if populated {
        blocks.push(FlyoutBlock::Spacer(16.0));
        let remove = loc::t(loc::Key::FileDropRemove);
        for (idx, (path, name, sz)) in [
            (r"C:\Projeler\sunum.pdf", "sunum.pdf", "2.4 MB"),
            (r"C:\Projeler\notlar.md", "notlar.md", "14.2 KB"),
        ]
        .into_iter()
        .enumerate()
        {
            blocks.push(FlyoutBlock::FileReferenceRow {
                entry: FileDropEntry {
                    id: (idx + 1) as u64,
                    path: path.to_owned(),
                    added_at_unix_ms: 1,
                },
                id: 3000 + idx as u32,
                remove_id: 4000 + idx as u32,
                title: name.to_owned(),
                size_label: Some(sz.to_owned()),
                remove_label: Some(remove.to_owned()),
            });
        }
    }
    FlyoutSpec {
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks,
    }
}

#[test]
fn render_all_team_c_flyouts_offscreen() -> Result<(), String> {
    let prev = loc::language();
    loc::set_language("tr-TR");

    // Guard against stale embedded locale catalogs: all Team C keys must resolve.
    for key in [
        "QuickOpenAudioMixer",
        "QuickDisconnect",
        "QuickBluetoothConnectedDevices",
        "QuickBluetoothAddDevice",
        "QuickWifiOpen",
        "BluetoothTypeHeadphones",
        "ClipboardCopyImage",
        "FileDropDropOrChoose",
        "FileDropRemove",
    ] {
        assert_ne!(
            loc::t(key),
            key,
            "locale key {key} failed to resolve in tr-TR"
        );
    }

    render_and_maybe_dump("01-quicksettings-dark", &quick_settings_fixture(true), true)?;
    render_and_maybe_dump(
        "01-quicksettings-light",
        &quick_settings_fixture(false),
        false,
    )?;
    render_and_maybe_dump("02-quicknetworkwifi-dark", &wifi_fixture(false), true)?;
    render_and_maybe_dump(
        "02-quicknetworkwifi-expanded-dark",
        &wifi_fixture(true),
        true,
    )?;
    render_and_maybe_dump("03-quicknetworkbt-dark", &bluetooth_fixture(), true)?;
    render_and_maybe_dump("04-audio-dark", &audio_fixture(), true)?;
    render_and_maybe_dump("05-clipboardhistory-dark", &clipboard_fixture(false), true)?;
    render_and_maybe_dump(
        "05-clipboardhistory-preview-dark",
        &clipboard_fixture(true),
        true,
    )?;
    render_and_maybe_dump("06-filedrop-empty-dark", &file_drop_fixture(false), true)?;
    render_and_maybe_dump("06-filedrop-dark", &file_drop_fixture(true), true)?;

    loc::set_language(prev);
    Ok(())
}
