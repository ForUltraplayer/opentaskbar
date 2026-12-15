//! Native Direct2D offscreen render tests for Team C redesigned flyouts:
//! quick settings, Wi-Fi picker, Bluetooth picker, audio mixer, clipboard history,
//! and file drop shelf.
//!
//! Always verifies offscreen Direct2D rasterization and layout integrity. When
//! `OPENTASKBAR_DUMP_FLYOUTS_C` is set to a directory path, also writes PNG files
//! for visual side-by-side comparison against the design gallery.

use std::path::PathBuf;
use std::sync::Arc;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::local_widget_data::FileDropEntry;
use opentaskbar_ui::atmosphere::{AudioMood, SurfaceAtmosphere};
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

fn synthetic_app_icon(rgb: (u8, u8, u8)) -> FlyoutIcon {
    let (w, h) = (24u32, 24u32);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 - 11.5;
            let dy = y as f32 - 11.5;
            let inside = dx * dx + dy * dy <= 10.5 * 10.5;
            let alpha = if inside { 255 } else { 0 };
            bgra.extend_from_slice(&[rgb.2, rgb.1, rgb.0, alpha]);
        }
    }
    FlyoutIcon {
        width: w,
        height: h,
        bgra,
    }
}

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
        bgra,
    })
}

fn render_and_maybe_dump(name: &str, spec: &FlyoutSpec, is_dark: bool) -> Result<(), String> {
    let Some((w, h, bgra)) = render_flyout_spec_bgra(spec, is_dark, 1.5) else {
        return Err(format!("offscreen D2D render failed for {name}"));
    };
    assert_ne!(w, 0);
    assert_ne!(h, 0);
    assert_eq!(bgra.len(), (w * h * 4) as usize);
    assert!(bgra.iter().any(|&b| b != 0), "blank surface for {name}");

    if let Ok(dir) = std::env::var("OPENTASKBAR_DUMP_FLYOUTS_C")
        && !dir.trim().is_empty()
    {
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
        title: String::new(),
        subtitle: None,
        width_dips: 360.0,
        blocks: vec![
            FlyoutBlock::PanelHeader {
                glyph: 0xE713,
                glyph_color: blue,
                title: loc::t("WidgetQuickSettings"),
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
                    label: loc::t("WiFi"),
                    active: true,
                },
                QuickTile {
                    id: 101,
                    more_id: Some(151),
                    glyph: 0xE702,
                    label: loc::t("Bluetooth"),
                    active: true,
                },
                QuickTile {
                    id: 102,
                    more_id: None,
                    glyph: 0xE708,
                    label: loc::t("NightLight"),
                    active: false,
                },
                QuickTile {
                    id: 103,
                    more_id: None,
                    glyph: 0xE709,
                    label: loc::t("QuickAirplaneMode"),
                    active: false,
                },
                QuickTile {
                    id: 110,
                    more_id: None,
                    glyph: 0xE7ED,
                    label: loc::t("Focus"),
                    active: false,
                },
                QuickTile {
                    id: 114,
                    more_id: None,
                    glyph: 0xEC58,
                    label: loc::t("QuickMobileHotspot"),
                    active: false,
                },
                QuickTile {
                    id: 113,
                    more_id: None,
                    glyph: 0xE7F4,
                    label: loc::t("QuickProject"),
                    active: false,
                },
                QuickTile {
                    id: 115,
                    more_id: None,
                    glyph: 0xE776,
                    label: loc::t("QuickAccessibility"),
                    active: false,
                },
                QuickTile {
                    id: 120,
                    more_id: None,
                    glyph: 0xE720,
                    label: loc::t("Microphone"),
                    active: false,
                },
            ]),
            FlyoutBlock::Spacer(4.0),
            FlyoutBlock::InlineSlider {
                id: 10,
                glyph: 0xE706,
                label: loc::t("QuickBrightness"),
                value_text: loc::t_fmt("Percent", &["100"]),
                ratio: 1.0,
                enabled: true,
            },
            FlyoutBlock::Spacer(4.0),
            FlyoutBlock::FullWidthButton {
                id: 30,
                label: loc::t("QuickOpenAudioMixer"),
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
            title: loc::t("WiFi"),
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
            detail: Some(format!("{} · 5 GHz · WPA3", loc::t("QuickConnected"))),
            expanded: expanded_connected,
        },
    ];
    if expanded_connected {
        blocks.push(FlyoutBlock::Spacer(4.0));
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(304, loc::t("Cancel"), false),
            FlyoutButton::new(305, loc::t("QuickDisconnect"), true),
        ]));
    }
    blocks.push(FlyoutBlock::Spacer(4.0));
    blocks.push(FlyoutBlock::Note(loc::t("QuickAvailableNetworks")));
    for (i, (ssid, bars, sec, detail)) in [
        ("Salon", 5u8, true, "5 GHz · WPA2".to_owned()),
        (
            "Misafir",
            4,
            false,
            format!("2.4 GHz · {}", loc::t("QuickWifiOpen")),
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
        atmosphere: Some(SurfaceAtmosphere::QuickNetworkWifi),
        title: String::new(),
        subtitle: None,
        width_dips: 360.0,
        blocks,
    }
}

fn bluetooth_fixture() -> FlyoutSpec {
    let blue = (0xa6, 0xcb, 0xff);
    FlyoutSpec {
        atmosphere: Some(SurfaceAtmosphere::QuickNetworkBluetooth),
        title: String::new(),
        subtitle: None,
        width_dips: 360.0,
        blocks: vec![
            FlyoutBlock::RadioHeader {
                back_id: Some(10),
                glyph: 0xE702,
                glyph_color: blue,
                title: loc::t("Bluetooth"),
                toggle_id: 2,
                enabled: true,
                accent: blue,
            },
            FlyoutBlock::Note(loc::t("QuickBluetoothConnectedDevices")),
            FlyoutBlock::BluetoothPeerRow {
                id: 200,
                name: "Stüdyo Kulaklık".to_owned(),
                battery: Some(78),
                glyph: 0xE995,
                device_type: Some(loc::t("BluetoothTypeHeadphones")),
                connected: true,
                expanded: false,
            },
            FlyoutBlock::BluetoothPeerRow {
                id: 201,
                name: "Kablosuz Fare".to_owned(),
                battery: Some(42),
                glyph: 0xE962,
                device_type: Some(loc::t("BluetoothTypeMouse")),
                connected: true,
                expanded: false,
            },
            FlyoutBlock::Spacer(4.0),
            FlyoutBlock::Note(loc::t("BluetoothDevices")),
            FlyoutBlock::BluetoothPeerRow {
                id: 202,
                name: "Mekanik Klavye".to_owned(),
                battery: None,
                glyph: 0xE765,
                device_type: Some(loc::t("BluetoothTypeKeyboard")),
                connected: false,
                expanded: false,
            },
            FlyoutBlock::BluetoothPeerRow {
                id: 203,
                name: "Taşınabilir Hoparlör".to_owned(),
                battery: None,
                glyph: 0xE7F5,
                device_type: Some(loc::t("BluetoothTypeSpeaker")),
                connected: false,
                expanded: false,
            },
            FlyoutBlock::Spacer(8.0),
            FlyoutBlock::FullWidthButton {
                id: 302,
                label: loc::t("QuickBluetoothAddDevice"),
                primary: false,
            },
        ],
    }
}

fn audio_fixture() -> FlyoutSpec {
    FlyoutSpec {
        atmosphere: Some(SurfaceAtmosphere::Audio(AudioMood::Balanced)),
        title: String::new(),
        subtitle: None,
        width_dips: 360.0,
        blocks: vec![
            FlyoutBlock::PanelHeader {
                glyph: 0xE767,
                glyph_color: (0xa6, 0xcb, 0xff),
                title: loc::t("WidgetAudio"),
                subtitle: None,
                action_id: None,
                action_glyph: None,
                action_active: false,
            },
            FlyoutBlock::AudioSliderSection {
                label: loc::t("AudioOutput"),
                device_name: "Stüdyo Kulaklık".to_owned(),
                value_text: loc::t_fmt("Percent", &["72"]),
                ratio: 0.72,
                muted: false,
                mute_id: 1,
                slider_id: 2,
                icon: None,
                compact: false,
            },
            FlyoutBlock::AudioSliderSection {
                label: loc::t("AudioInput"),
                device_name: "Masaüstü Mikrofon".to_owned(),
                value_text: loc::t_fmt("Percent", &["46"]),
                ratio: 0.46,
                muted: false,
                mute_id: 3,
                slider_id: 4,
                icon: None,
                compact: false,
            },
            FlyoutBlock::Separator,
            FlyoutBlock::StatRow {
                label: loc::t("AudioApps"),
                value: String::new(),
            },
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: "Web Tarayıcı".to_owned(),
                value_text: loc::t_fmt("Percent", &["68"]),
                ratio: 0.68,
                muted: false,
                mute_id: 100,
                slider_id: 101,
                icon: Some(synthetic_app_icon((0x3b, 0x82, 0xf6))),
                compact: true,
            },
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: "Müzik Çalar".to_owned(),
                value_text: loc::t_fmt("Percent", &["36"]),
                ratio: 0.36,
                muted: false,
                mute_id: 102,
                slider_id: 103,
                icon: Some(synthetic_app_icon((0x22, 0xc5, 0x5e))),
                compact: true,
            },
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: "Oyun Başlatıcı".to_owned(),
                value_text: loc::t("AudioMuted"),
                ratio: 0.80,
                muted: true,
                mute_id: 104,
                slider_id: 105,
                icon: Some(synthetic_app_icon((0x47, 0x55, 0x69))),
                compact: true,
            },
            FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: "Sesli Sohbet".to_owned(),
                value_text: loc::t_fmt("Percent", &["56"]),
                ratio: 0.56,
                muted: false,
                mute_id: 106,
                slider_id: 107,
                icon: Some(synthetic_app_icon((0x63, 0x66, 0xf1))),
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
            title: loc::t("WidgetClipboard"),
            subtitle: None,
            action_id: None,
            action_glyph: None,
            action_active: false,
        },
        FlyoutBlock::TextInput {
            id: 5,
            label: format!("\u{E721}{}", loc::t("DropdownSearchPlaceholder")),
            value: String::new(),
            numeric: false,
            password: false,
            min: 0.0,
            max: 0.0,
        },
        FlyoutBlock::Note(format!("{} (4)", loc::t("ClipboardImage"))),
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
        blocks.push(FlyoutBlock::Spacer(4.0));
        blocks.push(FlyoutBlock::Image {
            glyph: 0xE91B,
            path: None,
            pixels: Some(Arc::new((
                preview.width,
                preview.height,
                preview.bgra.clone(),
            ))),
            size_dips: 160.0,
            centered: true,
        });
        blocks.push(FlyoutBlock::ButtonBar(vec![
            FlyoutButton::new(4100, loc::t("ClipboardCopyImage"), true),
            FlyoutButton::new(4101, loc::t("Cancel"), false),
        ]));
    }
    blocks.push(FlyoutBlock::Spacer(6.0));
    blocks.push(FlyoutBlock::Note(format!(
        "{} ({})",
        loc::t("ClipboardText"),
        items.len()
    )));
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
        title: String::new(),
        subtitle: None,
        width_dips: 360.0,
        blocks,
    }
}

fn file_drop_fixture(populated: bool) -> FlyoutSpec {
    let mut blocks = vec![
        FlyoutBlock::PanelHeader {
            glyph: 0xE8B7,
            glyph_color: (0xa6, 0xcb, 0xff),
            title: loc::t("WidgetFileDrop"),
            subtitle: None,
            action_id: None,
            action_glyph: None,
            action_active: false,
        },
        FlyoutBlock::DropZone {
            id: 1,
            label: loc::t("FileDropDropOrChoose"),
        },
    ];
    if populated {
        blocks.push(FlyoutBlock::Spacer(6.0));
        let remove = loc::t("FileDropRemove");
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
                remove_label: Some(remove.clone()),
            });
        }
    }
    FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: 360.0,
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
