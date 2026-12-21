//! On-demand descriptor diagnostics. No sessions, report buffers or active probes.
use super::poll::enumerate_collection_metadata;
use super::*;
use crate::wireless_vendors_ext::{
    HP_HYPERX_VID, KINGSTON_HYPERX_VID, NUPHY_VID, compx_default_model_name, is_glorious_keyboard,
    is_keychron_keyboard,
};

/// Schedule one best-effort HID dump. UI callers should poll with `try_recv`.
/// Matches describe collection eligibility only, independent of settings, device
/// deduplication, probe ordering and runtime responses.
pub fn request_hid_collection_dump() -> std::io::Result<mpsc::Receiver<String>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("hid-collection-dump".into())
        .spawn(move || {
            let dump = format_dump(&enumerate_collection_metadata());
            drop(sender.send(dump));
        })?;
    Ok(receiver)
}

// Product descriptors can be user-editable. Only return literals, never any
// substring of a device-provided value, even when it looks like a model name.
fn safe_product(device: &HidDevice) -> &'static str {
    let product = device.product.trim();
    if product.is_empty() {
        return "";
    }
    let known = [
        compx_default_model_name(device.vid, device.pid),
        "WLMouse 8K Receiver",
        "WLMouse Wireless Receiver",
        "USB Receiver",
        "2.4G Receiver",
        "Wireless Receiver",
        "USB Keyboard",
        "USB Mouse",
        "Gaming Mouse",
    ];
    known
        .into_iter()
        .find(|name| product.eq_ignore_ascii_case(name))
        .unwrap_or("[redacted]")
}

fn format_dump(devices: &[HidDevice]) -> String {
    let mut rows: Vec<_> = devices.iter().map(format_collection).collect();
    rows.sort_unstable();
    let mut text = format!("HID collections: {} (descriptor filters only)", rows.len());
    for row in rows {
        text.push('\n');
        text.push_str(&row);
    }
    text
}

fn format_collection(d: &HidDevice) -> String {
    let mut row = format!(
        "VID=0x{:04X} PID=0x{:04X} usage_page=0x{:04X} usage=0x{:04X} \
         feature_report_byte_length={} input_report_byte_length={} output_report_byte_length={} \
         product_string=\"{}\"",
        d.vid,
        d.pid,
        d.usage_page,
        d.usage,
        d.feature_len,
        d.input_len,
        d.output_len,
        safe_product(d)
    );
    let mut probe = |name: &str, result: Result<&str, &str>| {
        row.push(' ');
        row.push_str(name);
        let reason = match result {
            Ok(reason) => {
                row.push_str("=match(");
                reason
            }
            Err(reason) => {
                row.push_str("=skip(");
                reason
            }
        };
        row.push_str(reason);
        row.push(')');
    };
    let wired = is_ignored_wired_product(&d.product);
    let ignored = wired || is_ignored_wired(d.vid, d.pid, &d.product);
    let profile = is_verified_keyboard_24g_profile(d.vid, d.pid);
    let by20_keyboard = is_by_20b_keyboard_collection(d);
    let rongyuan_keyboard = is_rongyuan_phase1_pid(d.vid, d.pid);
    let glorious_keyboard = is_glorious_keyboard(d.vid, d.pid, &d.product);
    let keyboard = profile.is_some()
        || by20_keyboard
        || rongyuan_keyboard
        || is_phase2_reserved_collection(d)
        || is_keychron_keyboard(d.vid, d.pid, &d.product, d.usage_page)
        || glorious_keyboard
        || d.vid == NUPHY_VID;
    let mouse = if ignored {
        Err("wired")
    } else if keyboard {
        Err("keyboard")
    } else {
        Ok(())
    };
    probe(
        "WLMouse",
        mouse
            .and(wlmouse_shape(d))
            .map(|()| "vendor_page+feature=64/65"),
    );
    probe(
        "Compx",
        mouse.and(compx_shape(d)).map(|shape| match shape {
            CompxShape::Compx17 => "compx17",

            CompxShape::Nordic64 => "nordic64",
        }),
    );

    if let Ok(p) = mouse.and(mice::profile(d).ok_or("shape")) {
        probe("Mouse", Ok(p.label()));
    }
    // Other families are listed only for their vendor or product candidates.
    let page = d.usage_page;
    let io64 = matches!(d.input_len, 64 | 65) && matches!(d.output_len, 64 | 65);
    let check = |page_ok: bool, lengths_ok: bool| {
        if !page_ok {
            Err("usage_page_or_usage")
        } else if !lengths_ok {
            Err("report_length")
        } else {
            Ok("usage+length")
        }
    };
    let wireless = (!wired).then_some(()).ok_or("wired");
    match d.vid {
        0x046D | 0x9886 => {
            if d.vid == 0x046D {
                probe(
                    "HID++",
                    if is_logitech_webcam(d.pid) {
                        Err("webcam_excluded")
                    } else if hidpp_matches(d) {
                        Ok("vendor_page+length")
                    } else {
                        Err("usage_page_or_length")
                    },
                );
            }
            if let Some((label, outcome)) = logitech_headset_diagnostic_match(d) {
                probe(label, outcome);
            }
        }
        0x1532 => {
            if is_razer_audio_pid(d.pid) {
                probe(
                    "RazerAudio",
                    razer_audio_collection_match(d).map(|_| "usage+length"),
                );
            } else {
                probe(
                    "Razer",
                    if !is_razer_supported_pid(d.pid) {
                        Err("pid")
                    } else if d.feature_len >= 90 {
                        Ok("feature>=90")
                    } else {
                        Err("feature_len<90")
                    },
                );
            }
        }
        ASUS_VID => probe(
            "ASUS",
            if !is_asus_supported_pid(d.pid) {
                Err("pid")
            } else if asus_device_query(d).is_some() {
                Ok("usage+length")
            } else if !io64 {
                Err("report_length")
            } else {
                Err("usage_page_or_interface")
            },
        ),
        CORSAIR_VID => probe("Corsair", wireless.and(corsair_collection_match(d))),
        HP_HYPERX_VID | KINGSTON_HYPERX_VID => probe(
            "HyperX",
            wireless.and(
                crate::wireless_vendors_ext::hyperx_collection_match(
                    d.vid,
                    d.pid,
                    d.usage_page,
                    d.usage,
                    d.input_len,
                    d.output_len,
                    d.feature_len,
                )
                .map(|_| "usage+length"),
            ),
        ),
        0x1038 => {
            if is_steelseries_apex_pid(d.pid) {
                probe(
                    "SteelSeries",
                    if is_steelseries_apex_collection(d) {
                        Ok("apex_passive_ffc1")
                    } else {
                        check(
                            page == STEELSERIES_APEX_USAGE_PAGE
                                && d.usage == STEELSERIES_APEX_USAGE,
                            usize::from(d.input_len) == STEELSERIES_APEX_REPORT_LEN,
                        )
                    },
                );
            } else {
                probe(
                    "SteelSeries",
                    ss_collection_match(d).map(|_| "usage+length"),
                );
            }
        }
        NUPHY_VID => probe(
            "NuPhy",
            (!ignored)
                .then_some(())
                .ok_or("wired")
                .and(if is_nuphy_io_collection(d) {
                    Ok("nuphy_io")
                } else if is_nuphy_halo96_collection(d) {
                    Ok("halo96_passive")
                } else if is_nuphy_sonix_collection(d) {
                    Ok("sonix33")
                } else {
                    Err("usage_page_or_length")
                }),
        ),
        _ => {}
    }
    if glorious_keyboard {
        probe(
            "Glorious",
            (!ignored)
                .then_some(())
                .ok_or("wired")
                .and(check(matches!(page, 0xFF00..=0xFF02), d.feature_len >= 64)),
        );
    }
    if by20_keyboard {
        probe("Keyboard24g", (!ignored).then_some("by20").ok_or("wired"));
    } else if rongyuan_keyboard {
        probe(
            "Keyboard24g",
            (!ignored)
                .then_some(())
                .ok_or("wired")
                .and(if is_rongyuan_4011_collection(d) {
                    Ok("rongyuan_f7")
                } else if d.pid == RONGYUAN_4015_CABLE_PID {
                    Err("cable_charge_presence_only")
                } else {
                    check(
                        page == RONGYUAN_USAGE_PAGE && d.usage == RONGYUAN_USAGE,
                        d.feature_len >= 9,
                    )
                }),
        );
    } else if let Some((required, length)) = profile {
        let lengths = if length == COMPX_REPORT_LEN {
            usize::from(d.input_len) == length && usize::from(d.output_len) == length
        } else {
            io64
        };
        probe(
            "Keyboard24g",
            (!ignored)
                .then_some(())
                .ok_or("wired")
                .and(check(page == required, lengths)),
        );
    }
    if is_supported_gamepad_pid(d.vid, d.pid) {
        let matched = if is_nintendo_pid(d.vid, d.pid) {
            if !is_nintendo_bluetooth(d) {
                Err("usb_nintendo_skipped")
            } else {
                check(page == 1 && matches!(d.usage, 4 | 5), d.input_len >= 3)
            }
        } else {
            check(page == 1 && matches!(d.usage, 4 | 5), d.input_len >= 16)
        };
        probe("Gamepad", matched);
    }
    append_phase2_diagnostics(d, &mut probe);
    if let Some((label, outcome)) = usb_audio_diagnostic_match(d) {
        probe(label, outcome);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receiver(page: u16, feature: u16, input: u16, output: u16) -> HidDevice {
        HidDevice {
            path: r"\\?\HID#PRIVATE-PC#INSTANCE".into(),
            serial: "SECRET-SERIAL".into(),
            container: "PRIVATE-CONTAINER".into(),
            vid: 0x36A7,
            pid: 0xA884,
            usage_page: page,
            usage: 2,
            feature_len: feature,
            input_len: input,
            output_len: output,
            product: "  WLMouse 8K Receiver  ".into(),
            battery_caps: Vec::new(),
        }
    }

    #[test]
    fn exact_metadata_and_repeated_collections() {
        let expected = "VID=0x36A7 PID=0xA884 usage_page=0xFF02 usage=0x0002 \
            feature_report_byte_length=64 input_report_byte_length=17 output_report_byte_length=17 \
            product_string=\"WLMouse 8K Receiver\" WLMouse=match(vendor_page+feature=64/65) Compx=match(compx17)";
        let device = || receiver(0xFF02, 64, 17, 17);
        assert_eq!(format_collection(&device()), expected);
        assert_eq!(
            format_dump(&[device(), device()]),
            format!("HID collections: 2 (descriptor filters only)\n{expected}\n{expected}")
        );
        assert_eq!(
            format_dump(&[]),
            "HID collections: 0 (descriptor filters only)"
        );
    }

    #[test]
    fn beast_x_v2_collections() {
        for (page, usage, feature, input, expected) in [
            (0xFFFF, 0, 65, 0, true),
            (0xFFFF, 1, 513, 0, false),
            (0xFFFF, 1, 0, 9, false),
            (0xFFA0, 1, 0, 9, false),
        ] {
            let mut d = receiver(page, feature, input, 0);
            d.pid = 0xA856;
            d.usage = usage;
            assert_eq!(wlmouse_shape(&d).is_ok(), expected);
            assert_eq!(format_collection(&d).contains("WLMouse=match"), expected);
        }
    }

    #[test]
    fn receiver_pages_and_report_boundaries() {
        for (page, feature, input, output, wl, compx) in [
            (
                0xFFFF,
                65,
                0,
                0,
                "match(vendor_page+feature=64/65)",
                "skip(usage_page)",
            ),
            (
                0xFF01,
                64,
                65,
                65,
                "match(vendor_page+feature=64/65)",
                "skip(usage_page)",
            ),
            (0xFF00, 63, 64, 65, "skip(feature_len)", "match(nordic64)"),
            (0xFF02, 0, 65, 64, "skip(feature_len)", "match(nordic64)"),
            (
                0xFF02,
                0,
                17,
                16,
                "skip(feature_len)",
                "skip(input_or_output_len)",
            ),
            (
                0xFF00,
                0,
                17,
                17,
                "skip(feature_len)",
                "skip(input_or_output_len)",
            ),
            (0xFF03, 65, 17, 17, "skip(usage_page)", "skip(usage_page)"),
            (1, 0, 8, 0, "skip(usage_page)", "skip(usage_page)"),
        ] {
            let row = format_collection(&receiver(page, feature, input, output));
            assert!(
                row.ends_with(&format!("WLMouse={wl} Compx={compx}")),
                "{row}"
            );
        }
    }

    #[test]
    fn vendor_and_keyboard_routing() {
        let mut d = receiver(0xFF10, 9, 11, 0);
        d.usage = 1;
        d.vid = 0x373B;
        d.pid = 0x10F0;
        assert!(format_collection(&d).contains("Mouse=match(Nano)"));
        d.input_len = 9;
        assert!(format_collection(&d).contains("Compx=skip(profile)"));
        // Bug K1: 17-byte 3554:FA09 never matches BY 20B (reserved outside catalog);
        // 20-byte 3554:FA09 routes to BY 20B keyboard.
        d.vid = 0x3554;
        d.pid = 0xFA09;
        d.usage_page = 0xFF02;
        d.usage = 0x0002;
        d.input_len = 17;
        d.output_len = 17;
        let row_mouse = format_collection(&d);
        assert!(row_mouse.contains("Compx=skip(profile)"));
        assert!(!row_mouse.contains("Keyboard24g=match"));
        d.input_len = 20;
        d.output_len = 20;
        let row_kb = format_collection(&d);
        assert!(row_kb.contains("Compx=skip(keyboard)"));
        assert!(row_kb.contains("Keyboard24g=match(by20)"));
        d.vid = 0x046D;
        d.usage_page = 0xFF00;
        d.input_len = 20;
        assert!(format_collection(&d).contains("Compx=skip(vid) HID++=match(vendor_page+length)"));
        // Bug G1: "Wired" alone is no longer skipped; only Wraith W75 is wired-ignored.
        d.product = "Razer Viper V3 Pro Wired".into();
        assert!(!format_collection(&d).contains("Compx=skip(wired)"));
        d.product = "Wraith W75".into();
        assert!(format_collection(&d).contains("Compx=skip(wired)"));
    }

    #[test]
    fn untrusted_descriptors_cannot_inject_identifiers_or_payloads() {
        let mut d = receiver(1, 0, 8, 0);
        d.product.clear();
        let empty = format_collection(&d);
        assert!(empty.contains("product_string=\"\""));
        let redacted = empty.replace("product_string=\"\"", "product_string=\"[redacted]\"");
        for text in [
            "Alice",
            "Alice@example.com",
            "WLMouse 8K Receiver SN123456789",
            "AA:BB:CC:DD:EE:FF",
            "AABBCCDDEEFF",
            r"\\?\HID#VID_36A7#SECRET-SERIAL",
            "USB Mouse\r\nreport=DE AD BE EF",
            "USB Mouse\0private",
            "USB Mouse\u{202e}hidden",
        ] {
            d.product = text.into();
            assert_eq!(format_collection(&d), redacted);
        }
        d.product = " wlmouse beast x 8k ".into();
        assert!(format_collection(&d).contains("product_string=\"WLMouse Beast X 8K\""));
    }

    #[test]
    fn steelseries_12e0_diagnostics_matches_ffc0_and_skips_ff00() {
        let mut d = receiver(0xFF00, 64, 64, 64);
        d.vid = 0x1038;
        d.pid = 0x12E0;
        d.usage = 0x0001;
        d.product = "Arctis Nova Pro Wireless".into();
        let ff00_row = format_collection(&d);
        assert!(
            ff00_row.contains("SteelSeries=skip(usage_page_or_usage)"),
            "{ff00_row}"
        );
        assert!(
            ff00_row.contains("product_string=\"[redacted]\""),
            "{ff00_row}"
        );

        d.usage_page = 0xFFC0;
        d.feature_len = 1024;
        let ffc0_row = format_collection(&d);
        assert!(
            ffc0_row.contains("SteelSeries=match(usage+length)"),
            "{ffc0_row}"
        );
    }

    #[test]
    fn hyperx_diagnostics_matches_per_profile_collections() {
        // Cloud III S (03F0:06BE): matches 01C0:0001, skips FF00:0001.
        let mut d = receiver(0x01C0, 0, 64, 64);
        d.vid = HP_HYPERX_VID;
        d.pid = 0x06BE;
        d.usage = 0x0001;
        assert!(format_collection(&d).contains("HyperX=match(usage+length)"));
        d.usage_page = 0xFF00;
        assert!(format_collection(&d).contains("HyperX=skip(usage_page_or_usage)"));

        // Cloud Alpha (03F0:098D): matches FF43:0202.
        d.pid = 0x098D;
        d.usage_page = 0xFF43;
        d.usage = 0x0202;
        d.input_len = 32;
        d.output_len = 32;
        assert!(format_collection(&d).contains("HyperX=match(usage+length)"));

        // Cloud Flight (0951:16C4): matches FF53.
        d.vid = KINGSTON_HYPERX_VID;
        d.pid = 0x16C4;
        d.usage_page = 0xFF53;
        d.usage = 0x0001;
        d.input_len = 20;
        d.output_len = 20;
        assert!(format_collection(&d).contains("HyperX=match(usage+length)"));

        // Deferred Cloud Mini (03F0:089B): skipped by PID.
        d.vid = HP_HYPERX_VID;
        d.pid = 0x089B;
        d.usage_page = 0xFF00;
        d.input_len = 64;
        d.output_len = 64;
        assert!(format_collection(&d).contains("HyperX=skip(pid)"));
    }

    #[test]
    fn corsair_diagnostics_matches_ffc5_legacy_and_bragi_headset_interfaces() {
        let mut d = receiver(0xFFC5, 0, 5, 2);
        d.vid = CORSAIR_VID;
        d.pid = 0x0A55;
        d.usage = 0x0001;
        assert!(format_collection(&d).contains("Corsair=match(ffc5+length)"));
        d.usage_page = 0xFFC2;
        assert!(format_collection(&d).contains("Corsair=skip(usage_page_or_usage)"));

        d.pid = 0x0A97;
        d.usage_page = 0xFF42;
        d.usage = 0x0001;
        d.input_len = 64;
        d.output_len = 64;
        d.path = r"\\?\hid#vid_1b1c&pid_0a97&mi_03#1".into();
        assert!(format_collection(&d).contains("Corsair=skip(interface)"));
        d.path = r"\\?\hid#vid_1b1c&pid_0a97&mi_04#1".into();
        assert!(format_collection(&d).contains("Corsair=match(bragi_headset+length)"));
    }

    #[test]
    fn logitech_hidpp_headset_diagnostics_matches_ff43_and_g535_iface3() {
        let mut d = receiver(0xFF43, 0, 20, 20);
        d.vid = 0x046D;
        d.pid = 0x0A87;
        d.usage = 0x0202;
        assert!(format_collection(&d).contains("HID++=match(vendor_page+length)"));

        d.pid = 0x0AC4;
        d.usage_page = 0x000C;
        d.usage = 0x0001;
        d.path = r"\\?\hid#vid_046d&pid_0ac4&mi_03#1".into();
        assert!(format_collection(&d).contains("HID++=match(vendor_page+length)"));
        d.path = r"\\?\hid#vid_046d&pid_0ac4&mi_02#1".into();
        assert!(format_collection(&d).contains("HID++=skip(usage_page_or_length)"));

        // G735 (0AD8) uses Report 0xF2 (271 B) on FF03:0001, not classic HID++ on FF43:0202.
        let mut g735 = receiver(0xFF03, 0, 271, 271);
        g735.vid = 0x046D;
        g735.pid = 0x0AD8;
        g735.usage = 0x0001;
        let g735_row = format_collection(&g735);
        assert!(
            g735_row.contains("LogitechG735=match(g735_f2+271)"),
            "{g735_row}"
        );
        assert!(
            g735_row.contains("HID++=skip(usage_page_or_length)"),
            "{g735_row}"
        );
    }

    #[test]
    fn razer_audio_diagnostics_matches_listed_collections_and_redacts_product() {
        let mut d = receiver(0xFF14, 0, 64, 64);
        d.vid = RAZER_AUDIO_VID;
        d.pid = 0x0565;
        d.usage = 0x0001;
        d.product = "Razer BlackShark V2 HyperSpeed".into();
        let mtk_row = format_collection(&d);
        assert!(
            mtk_row.contains("RazerAudio=match(usage+length)"),
            "{mtk_row}"
        );
        assert!(
            mtk_row.contains("product_string=\"[redacted]\""),
            "{mtk_row}"
        );

        // Feature Report 0x07 (057D) matches iface 0 FF82:0001, skips wrong interface.
        d.pid = 0x057D;
        d.usage_page = 0xFF82;
        d.input_len = 0;
        d.output_len = 0;
        d.feature_len = 64;
        d.path = r"\\?\hid#vid_1532&pid_057d&mi_00#1".into();
        assert!(format_collection(&d).contains("RazerAudio=match(usage+length)"));
        d.path = r"\\?\hid#vid_1532&pid_057d&mi_01#1".into();
        assert!(format_collection(&d).contains("RazerAudio=skip(interface)"));

        // Deferred PID (0552) is not matched by RazerAudio.
        d.pid = 0x0552;
        assert!(!format_collection(&d).contains("RazerAudio="));

        // Listed Razer audio PID with feature_len >= 90 is routed exclusively to RazerAudio.
        d.pid = 0x0565;
        d.usage_page = 0xFF14;
        d.usage = 0x0001;
        d.input_len = 64;
        d.output_len = 64;
        d.feature_len = 91;
        let row = format_collection(&d);
        assert!(row.contains("RazerAudio=match(usage+length)"), "{row}");
        assert!(!row.contains("Razer="), "{row}");
    }

    #[test]
    fn corsair_sabre_v2_pro_is_claimed_exclusively_by_corsair_probe() {
        let mut d = receiver(0xFF02, 0, 17, 17);
        d.vid = CORSAIR_VID;
        d.pid = 0x2B2A;
        d.usage = 2;
        let row = format_collection(&d);
        assert!(!row.contains(" Mouse="), "{row}");
        assert!(row.contains("Corsair=match(compx17)"), "{row}");

        // A 0xFF42 64-byte collection on the same mouse PID is neither Mouse nor Bragi.
        d.usage_page = 0xFF42;
        d.usage = 1;
        d.input_len = 64;
        d.output_len = 64;
        let bragi_row = format_collection(&d);
        assert!(!bragi_row.contains(" Mouse="), "{bragi_row}");
        assert!(
            bragi_row.contains("Corsair=skip(usage_page_or_usage)"),
            "{bragi_row}"
        );
    }

    #[test]
    fn playstation_pids_match_gamepad_collection() {
        for pid in [0x05C4, 0x05C5, 0x09CC, 0x0BA0, 0x0CE6, 0x0DF2] {
            let mut d = receiver(0x0001, 64, 64, 64);
            d.vid = 0x054C;
            d.pid = pid;
            d.usage = 0x0005;
            d.product = "DualSense".into();
            let row = format_collection(&d);
            assert!(row.contains("Gamepad=match(usage+length)"), "{row}");
            assert!(row.contains("product_string=\"[redacted]\""), "{row}");
        }
    }

    #[test]
    fn nintendo_bt_pids_match_and_usb_skips() {
        for pid in [0x2006, 0x2007, 0x2009] {
            let mut bt = receiver(0x0001, 0, 49, 49);
            bt.vid = 0x057E;
            bt.pid = pid;
            bt.usage = 0x0005;
            bt.path = format!(
                r"\\?\hid#{{00001124-0000-1000-8000-00805f9b34fb}}_vid&0002057e_pid&{pid:04x}#8&1"
            );
            assert!(format_collection(&bt).contains("Gamepad=match(usage+length)"));
            let mut usb = bt.clone();
            usb.path = format!(r"\\?\hid#vid_057e&pid_{pid:04x}#7&1");
            assert!(format_collection(&usb).contains("Gamepad=skip(usb_nintendo_skipped)"));
        }
    }

    #[test]
    fn razer_allowlist_and_exclusions_in_diagnostics() {
        let mut kb = receiver(0xFF00, 91, 0, 0);
        kb.vid = 0x1532;
        kb.pid = 0x025C; // BlackWidow V3 Pro receiver
        assert!(format_collection(&kb).contains("Razer=match(feature>=90)"));
        kb.pid = 0x0277; // deferred
        assert!(format_collection(&kb).contains("Razer=skip(pid)"));
        kb.pid = 0x0552; // deferred audio headset
        assert!(format_collection(&kb).contains("Razer=skip(pid)"));
        kb.pid = 0x0528; // listed RazerAudio headset, never claimed by Razer=
        let audio_row = format_collection(&kb);
        assert!(audio_row.contains("RazerAudio="), "{audio_row}");
        assert!(!audio_row.contains("Razer="), "{audio_row}");
    }

    #[test]
    fn asus_raikiri_cabled_and_exclusions_in_diagnostics() {
        let mut pad = receiver(0xFF03, 0, 64, 64);
        pad.vid = ASUS_VID;
        pad.pid = ASUS_RAIKIRI_II_PID;
        pad.usage = 0x0001;
        pad.path = r"\\?\hid#vid_0b05&pid_1c92&mi_04#7&1".into();
        assert!(format_collection(&pad).contains("ASUS=match(usage+length)"));

        let mut azoth_cable = receiver(0xFF00, 0, 65, 65);
        azoth_cable.vid = ASUS_VID;
        azoth_cable.pid = 0x1A83;
        azoth_cable.usage = 0x0001;
        azoth_cable.path = r"\\?\hid#vid_0b05&pid_1a83&mi_01#7&1".into();
        assert!(format_collection(&azoth_cable).contains("ASUS=match(usage+length)"));

        // Wire §3.3: Claymore II dongle (196B) and Azoth Extreme SE cable (1CEF) match iface 1;
        // 1A05 (battery-less Scope RX TKL cable) stays skipped.
        azoth_cable.pid = ASUS_CLAYMORE_II_DONGLE_PID;
        azoth_cable.path = r"\\?\hid#vid_0b05&pid_196b&mi_01#7&1".into();
        assert!(format_collection(&azoth_cable).contains("ASUS=match(usage+length)"));
        azoth_cable.pid = ASUS_AZOTH_EXTREME_SE_CABLE_PID;
        azoth_cable.path = r"\\?\hid#vid_0b05&pid_1cef&mi_01#7&1".into();
        assert!(format_collection(&azoth_cable).contains("ASUS=match(usage+length)"));

        azoth_cable.pid = ASUS_CLAYMORE_II_DEFERRED_PID;
        assert!(format_collection(&azoth_cable).contains("ASUS=skip(pid)"));
    }

    #[test]
    fn logitech_superstrike_and_webcam_exclusion_in_diagnostics() {
        let mut rx = receiver(0xFF43, 0, 20, 20);
        rx.vid = LOGITECH_VID;
        rx.pid = HIDPP_SUPERSTRIKE_RX_PID;
        rx.usage = HIDPP_SUPERSTRIKE_USAGE_LONG;
        assert!(format_collection(&rx).contains("HID++=match(vendor_page+length)"));

        let mut cam = receiver(0xFF00, 0, 20, 20);
        cam.vid = LOGITECH_VID;
        cam.pid = 0x0825;
        cam.usage = HIDPP_USAGE_LONG;
        assert!(format_collection(&cam).contains("HID++=skip(webcam_excluded)"));
    }

    #[test]
    fn corsair_bragi_usage_compx_and_deferred_in_diagnostics() {
        let mut hub = receiver(BRAGI_USAGE_PAGE, 0, 65, 65);
        hub.vid = CORSAIR_VID;
        hub.pid = 0x1BA6;
        hub.usage = BRAGI_USAGE;
        assert!(format_collection(&hub).contains("Corsair=match(usage+length)"));
        // Event collection FF42:0002 must be skipped (Bug C2)
        hub.usage = 0x0002;
        assert!(format_collection(&hub).contains("Corsair=skip(usage_page_or_usage)"));
        // Deferred 1B7E must be skipped
        hub.usage = BRAGI_USAGE;
        hub.pid = CORSAIR_DARK_CORE_PRO_SE_CABLE_DEFERRED_PID;
        assert!(format_collection(&hub).contains("Corsair=skip(pid)"));
        // CompX SABRE v2 PRO matches FF02:0002 17B
        let mut sabre = receiver(0xFF02, 0, 17, 17);
        sabre.vid = CORSAIR_VID;
        sabre.pid = 0x2B2A;
        sabre.usage = 0x0002;
        assert!(format_collection(&sabre).contains("Corsair=match(compx17)"));
        // SLIPSTREAM v2 receiver (2B1B 65B) & cable (2B0F 1025B) match on FF42:0001
        let mut v2 = receiver(BRAGI_USAGE_PAGE, 0, 65, 65);
        v2.vid = CORSAIR_VID;
        v2.pid = CORSAIR_SLIPSTREAM_V2_RX_PID;
        v2.usage = BRAGI_USAGE;
        assert!(format_collection(&v2).contains("Corsair=match(slipstream_v2)"));
        v2.pid = 0x2B0F;
        v2.output_len = 1025;
        assert!(format_collection(&v2).contains("Corsair=match(slipstream_v2)"));
    }

    #[test]
    fn phase1_keyboards_ss1_gl1_k2_k3_in_diagnostics() {
        // SS1: Apex Pro TKL 2023 matches passive FFC1:0001 65B, skips FFC0
        let mut apex = receiver(0xFFC1, 0, 65, 0);
        apex.vid = STEELSERIES_VID;
        apex.pid = SS_APEX_TKL_2023_RX_PID;
        apex.usage = 0x0001;
        apex.path = r"\\?\hid#vid_1038&pid_1630&mi_04#7&1".into();
        assert!(format_collection(&apex).contains("SteelSeries=match(apex_passive_ffc1)"));
        apex.usage_page = 0xFFC0;
        assert!(format_collection(&apex).contains("SteelSeries=skip(usage_page_or_usage)"));

        // GL1: 320F:5088 only matches Glorious when product contains GMMK / Glorious
        let mut evision = receiver(0xFF1C, 64, 32, 32);
        evision.vid = 0x320F;
        evision.pid = 0x5088;
        evision.product = "ATK V75X 2.4G Dongle".into();
        assert!(!format_collection(&evision).contains("Glorious="));
        let mut gmmk = receiver(0xFF00, 65, 0, 0);
        gmmk.vid = 0x320F;
        gmmk.pid = 0x5088;
        gmmk.product = "Glorious GMMK 3 Wireless".into();
        assert!(format_collection(&gmmk).contains("Glorious=match(usage+length)"));

        // K2: 3151:4011 matches FFFF:0002 Feature F7, never CompX
        let mut ry = receiver(0xFFFF, 65, 0, 0);
        ry.vid = RONGYUAN_VID;
        ry.pid = RONGYUAN_4011_PID;
        ry.usage = 0x0002;
        ry.path = r"\\?\hid#vid_3151&pid_4011&mi_02#7&1".into();
        let ry_row = format_collection(&ry);
        assert!(ry_row.contains("Compx=skip(keyboard)"));
        assert!(ry_row.contains("Keyboard24g=match(rongyuan_f7)"));

        // K3: NuPhyIO / Halo96 passive (iface 1, input_len == 3) / SONiX
        let mut halo = receiver(0x000C, 0, 3, 0);
        halo.vid = NUPHY_VID;
        halo.pid = NUPHY_HALO96_V2_PID;
        halo.usage = 0x0001;
        halo.path = r"\\?\hid#vid_19f5&pid_3247&mi_01#7&1".into();
        assert!(format_collection(&halo).contains("NuPhy=match(halo96_passive)"));
        halo.path = r"\\?\hid#vid_19f5&pid_3247&mi_00#7&1".into();
        assert!(format_collection(&halo).contains("NuPhy=skip(usage_page_or_length)"));
        halo.path = r"\\?\hid#vid_19f5&pid_3247&mi_01#7&1".into();
        halo.input_len = 4;
        assert!(format_collection(&halo).contains("NuPhy=skip(usage_page_or_length)"));

        let mut air = receiver(0xFF60, 0, 33, 33);
        air.vid = NUPHY_VID;
        air.pid = NUPHY_AIR75_V2_SONIX_PID;
        air.usage = 0x0061;
        assert!(format_collection(&air).contains("NuPhy=match(sonix33)"));
    }

    #[test]
    fn cross_branch_reader_exclusivity_holds_for_all_shared_vendors() {
        // Corsair: no headset PID enters Bragi v1 / SLIPSTREAM v2 / CompX mouse/keyboard paths,
        // and no Corsair SABRE v2 PRO PID is claimed by the generic mice catalog.
        for pid in 0x0000u16..=0xFFFF {
            if corsair_headset_profile(pid).is_some() {
                assert!(
                    is_corsair_excluded_headset_pid(pid),
                    "Corsair headset 0x{pid:04X} must be excluded from mouse/keyboard paths"
                );
                assert!(!is_corsair_bragi_v1_pid(pid));
                assert!(!is_corsair_slipstream_v2_pid(pid));
                assert!(!is_corsair_compx_pid(pid));
            }
            if is_corsair_compx_pid(pid) {
                assert!(
                    !crate::wireless_battery::mice::is_catalog_pid(CORSAIR_VID, pid),
                    "Corsair CompX PID 0x{pid:04X} must not also sit in mice catalog"
                );
            }
            // Razer: audio headset/earbud PIDs and mouse/keyboard/dock PIDs are disjoint.
            if is_razer_audio_pid(pid) {
                assert!(
                    !is_razer_supported_pid(pid),
                    "Razer audio PID 0x{pid:04X} must not match keyboard/mouse Razer probe"
                );
            }
            // ASUS: headset PIDs stay excluded from ROG mouse/keyboard/controller probe,
            // and every ASUS audio profile is mirrored in `ASUS_HEADSET_PIDS`.
            if asus_audio_profile(ASUS_VID, pid).is_some() {
                assert!(
                    is_asus_headset_pid(pid),
                    "ASUS audio PID 0x{pid:04X} must be in ASUS_HEADSET_PIDS"
                );
            }
            if is_asus_headset_pid(pid) {
                assert!(
                    !is_asus_supported_pid(pid),
                    "ASUS headset PID 0x{pid:04X} must not match ROG mouse/keyboard probe"
                );
            }
            // SteelSeries: Apex passive keyboards are rejected by ss_collection_match / 0xD2 path.
            if is_steelseries_apex_pid(pid) {
                let mut d = receiver(0xFFC0, 0, 64, 64);
                d.vid = STEELSERIES_VID;
                d.pid = pid;
                d.usage = 0x0001;
                assert!(ss_collection_match(&d).is_err());
            }
            // Logitech: classic HID++ gaming headsets and extended headsets (G735/G930/Centurion/
            // G325/G321/ASTRO/G435) never collide with each other, Superstrike, webcams, or
            // generic `logitech_hidpp_matches` on 0xFF00.
            if hidpp_is_headset_pid(pid) {
                assert!(!is_logitech_superstrike_pid(pid));
                assert!(!is_logitech_webcam(pid));
                assert!(!is_logitech_extended_headset_pid(LOGITECH_VID, pid));
                let mut ff00 = receiver(0xFF00, 0, 20, 20);
                ff00.vid = LOGITECH_VID;
                ff00.pid = pid;
                ff00.usage = 0x0002;
                assert!(!logitech_hidpp_matches(&ff00));
            }
            if is_logitech_extended_headset_pid(LOGITECH_VID, pid) {
                assert!(!hidpp_is_headset_pid(pid));
                assert!(!is_logitech_superstrike_pid(pid));
                assert!(!is_logitech_webcam(pid));
                let mut ff00 = receiver(0xFF00, 0, 20, 20);
                ff00.vid = LOGITECH_VID;
                ff00.pid = pid;
                ff00.usage = 0x0002;
                assert!(
                    !hidpp_matches(&ff00),
                    "Logitech extended headset 046D:{pid:04X} must not match HID++ reader"
                );
            }
            // Sony: audio headset/earbud PIDs never collide with PlayStation controller PIDs.
            if sony_audio_profile(SONY_VID, pid).is_some() {
                assert!(
                    !is_playstation_pid(SONY_VID, pid),
                    "Sony audio PID 054C:{pid:04X} must not match PlayStation controller reader"
                );
            }
        }

        // Cross-branch VID/PID sweep for all shared audio + keyboard/mouse/controller VIDs:
        // no extended USB audio PID may overlap mice/catalog.rs or Phase 2 reserved devices.
        let shared_audio_vids: &[u16] = &[
            LOGITECH_VID,
            ASTRO_VID,
            SONY_VID,
            SONY_PLAYSTATION_VID,
            ASUS_VID,
            0x1532,
            CORSAIR_VID,
            STEELSERIES_VID,
            MCHOSE_CMEDIA_VID,
            MCHOSE_V9_PRO_RX_VID,
            MCHOSE_AUDIO_VID,
            0x41E4,
            ATK_AUDIO_VID,
            VGN_AUDIO_VID,
            AULA_AUDIO_VID,
            AKKO_AUDIO_VID,
            0x3151,
            ENDORFY_VID,
            0x3299,
            ALIENWARE_VID,
            0x0461,
            XBOX_AUDIO_VID,
            DARKRIM_VID,
        ];
        for &vid in shared_audio_vids {
            for pid in 0x0000u16..=0xFFFF {
                let probe_dev = HidDevice {
                    path: format!(r"\\?\hid#vid_{vid:04x}&pid_{pid:04x}&mi_00#1"),
                    vid,
                    pid,
                    usage_page: 0xFF00,
                    usage: 0x0001,
                    feature_len: 64,
                    input_len: 64,
                    output_len: 64,
                    product: String::new(),
                    serial: String::new(),
                    container: String::new(),
                    battery_caps: Vec::new(),
                };
                if usb_audio_diagnostic_match(&probe_dev).is_some() {
                    assert!(
                        !crate::wireless_battery::mice::is_catalog_pid(vid, pid),
                        "USB audio {vid:04X}:{pid:04X} must not sit in mice catalog"
                    );
                    assert!(
                        !is_phase2_reserved_collection(&probe_dev),
                        "USB audio {vid:04X}:{pid:04X} must not match Phase 2 keyboard/mouse reader"
                    );
                }
            }
        }

        // Shared-VID headset vs keyboard/mouse/controller collection exclusivity checks:
        // 1. MCHOSE: headsets (0D8C:0343 product-gated, 291D:385D, 3837:6009/600A/600D/6045/6011/6013)
        //    vs keyboards (41E4:2001/2004, 3837:3033/300D/1015) and excluded dock 3837:6008.
        let mut mchose_hs = receiver(0xFF90, 0, 64, 64);
        mchose_hs.vid = MCHOSE_AUDIO_VID;
        mchose_hs.pid = 0x6009;
        mchose_hs.usage = 0x0001;
        let mchose_hs_row = format_collection(&mchose_hs);
        assert!(
            mchose_hs_row.contains("MchoseAudio=match("),
            "{mchose_hs_row}"
        );
        assert!(!mchose_hs_row.contains("MCHOSE="), "{mchose_hs_row}");

        let mut mchose_dock = mchose_hs.clone();
        mchose_dock.pid = 0x6008;
        let mchose_dock_row = format_collection(&mchose_dock);
        assert!(
            !mchose_dock_row.contains("MchoseAudio="),
            "{mchose_dock_row}"
        );
        assert!(!mchose_dock_row.contains("MCHOSE="), "{mchose_dock_row}");

        let mut mchose_kb = receiver(0xFF80, 0, 64, 64);
        mchose_kb.vid = MCHOSE_AUDIO_VID;
        mchose_kb.pid = 0x1015;
        mchose_kb.usage = 0x0001;
        let mchose_kb_row = format_collection(&mchose_kb);
        assert!(mchose_kb_row.contains("MCHOSE=match("), "{mchose_kb_row}");
        assert!(!mchose_kb_row.contains("MchoseAudio="), "{mchose_kb_row}");

        // 2. ATK/VGN: headsets (373B:1262/12D4/12D6/107C, 372E:10BB) vs keyboards/mice
        //    (373B:111E/1242/1012, 372E:103E/106C/101F/1019).
        let mut atk_hs = receiver(0xFF90, 0, 64, 64);
        atk_hs.vid = ATK_AUDIO_VID;
        atk_hs.pid = 0x1262;
        atk_hs.usage = 0x0001;
        atk_hs.path = r"\\?\hid#vid_373b&pid_1262&mi_00#1".into();
        let atk_hs_row = format_collection(&atk_hs);
        assert!(atk_hs_row.contains("AtkAudio=match("), "{atk_hs_row}");
        assert!(!atk_hs_row.contains("VgnAtk="), "{atk_hs_row}");
        assert!(!atk_hs_row.contains(" Mouse="), "{atk_hs_row}");

        let mut atk_kb = receiver(0xFF60, 0, 64, 64);
        atk_kb.vid = ATK_AUDIO_VID;
        atk_kb.pid = 0x1242;
        atk_kb.usage = 0x0061;
        let atk_kb_row = format_collection(&atk_kb);
        assert!(atk_kb_row.contains("VgnAtk=match("), "{atk_kb_row}");
        assert!(!atk_kb_row.contains("AtkAudio="), "{atk_kb_row}");

        // 3. AULA: A7Pro headset (38A6:0001, product-gated) vs Kunlun X5 mouse (38A6:28F9).
        let mut aula_hs = receiver(0xFF90, 0, 64, 64);
        aula_hs.vid = AULA_AUDIO_VID;
        aula_hs.pid = AULA_A7PRO_PID;
        aula_hs.usage = 0x0001;
        aula_hs.product = "AULA-A7Pro".into();
        aula_hs.path = r"\\?\hid#vid_38a6&pid_0001&mi_00#1".into();
        let aula_hs_row = format_collection(&aula_hs);
        assert!(
            aula_hs_row.contains("MiscUsb2Audio=match(aula_a7pro_55)"),
            "{aula_hs_row}"
        );
        assert!(!aula_hs_row.contains("AULA="), "{aula_hs_row}");

        let mut aula_mouse = receiver(0xFFA8, 0, 64, 64);
        aula_mouse.vid = AULA_AUDIO_VID;
        aula_mouse.pid = 0x28F9;
        aula_mouse.usage = 0x0002;
        let aula_mouse_row = format_collection(&aula_mouse);
        assert!(aula_mouse_row.contains("AULA=match("), "{aula_mouse_row}");
        assert!(
            !aula_mouse_row.contains("MiscUsb2Audio="),
            "{aula_mouse_row}"
        );

        // 4. Akko: Verge S9 Ultra headset (36EB:1087) vs Rongyuan keyboards (3151:*).
        let mut akko_hs = receiver(0x008C, 0, 64, 64);
        akko_hs.vid = AKKO_AUDIO_VID;
        akko_hs.pid = AKKO_S9_ULTRA_RX_PID;
        akko_hs.usage = 0x0001;
        let akko_hs_row = format_collection(&akko_hs);
        assert!(
            akko_hs_row.contains("MiscUsb2Audio=match(akko_s9_008c)"),
            "{akko_hs_row}"
        );
        assert!(!akko_hs_row.contains("AkkoRongyuan="), "{akko_hs_row}");
        assert!(!akko_hs_row.contains("Keyboard24g="), "{akko_hs_row}");

        // 5. ENDORFY: Viro headset (3738:0072) vs Celeris 1800 keyboard (3738:00BB) & 3299 mice.
        let mut endorfy_hs = receiver(0xFF13, 0, 62, 62);
        endorfy_hs.vid = ENDORFY_VID;
        endorfy_hs.pid = ENDORFY_VIRO_PID;
        endorfy_hs.usage = 0x0001;
        let endorfy_hs_row = format_collection(&endorfy_hs);
        assert!(
            endorfy_hs_row.contains("MiscUsb1Audio=match(endorfy_race62)"),
            "{endorfy_hs_row}"
        );
        assert!(!endorfy_hs_row.contains("ENDORFY="), "{endorfy_hs_row}");
        assert!(!endorfy_hs_row.contains("EVision="), "{endorfy_hs_row}");

        // 6. Alienware: AW920H headset (413C:A515) vs Pro KB (413C:211D) & AW610M (0461:4EC0).
        let mut aw_hs = receiver(0xFF13, 0, 62, 62);
        aw_hs.vid = ALIENWARE_VID;
        aw_hs.pid = ALIENWARE_AW920H_PID;
        aw_hs.usage = 0x0001;
        aw_hs.path = r"\\?\hid#vid_413c&pid_a515&mi_05#1".into();
        let aw_hs_row = format_collection(&aw_hs);
        assert!(
            aw_hs_row.contains("MiscUsb1Audio=match(alienware_aw920h_62)"),
            "{aw_hs_row}"
        );
        assert!(!aw_hs_row.contains("Alienware="), "{aw_hs_row}");

        let mut aw_kb = receiver(0xFF00, 65, 65, 0);
        aw_kb.vid = ALIENWARE_VID;
        aw_kb.pid = 0x211D;
        aw_kb.usage = 0x0001;
        aw_kb.path = r"\\?\hid#vid_413c&pid_211d&mi_01#1".into();
        let aw_kb_row = format_collection(&aw_kb);
        assert!(aw_kb_row.contains("Alienware=match("), "{aw_kb_row}");
        assert!(!aw_kb_row.contains("MiscUsb1Audio="), "{aw_kb_row}");

        // 7. Xbox: Wireless Headset (045E:0B17) is never claimed by WGI/XInput controller paths.
        let xbox_hs_wgi = WgiBatterySample {
            vid: XBOX_AUDIO_VID,
            pid: XBOX_WIRELESS_HEADSET_PID,
            non_roamable_id: "XBHS1".into(),
            display_name: "Xbox Wireless Headset".into(),
            status: WgiBatteryStatus::Discharging,
            remaining_mwh: Some(800),
            full_charge_mwh: Some(1000),
        };
        assert!(parse_wgi_battery_sample(&xbox_hs_wgi, &[]).is_none());
        let xbox_hs_slot = XInputSlotInfo {
            slot: 0,
            battery_type: XINPUT_BATTERY_TYPE_NIMH,
            battery_level: 2,
            vid_pid: Some((XBOX_AUDIO_VID, XBOX_WIRELESS_HEADSET_PID)),
        };
        assert_eq!(
            resolve_xinput_readings(&[xbox_hs_wgi], &[xbox_hs_slot]),
            Vec::<WirelessReading>::new()
        );

        // Phase 2 exclusivity vs mice catalog: CHERRY XTRFY (046A:01D3/0330) and ENDORFY (3299:00A7)
        // are owned exclusively by Phase 2 modules, never duplicated in mice/catalog.rs.
        for (vid, pid) in [(0x046Au16, 0x01D3u16), (0x046A, 0x0330), (0x3299, 0x00A7)] {
            assert!(
                !crate::wireless_battery::mice::is_catalog_pid(vid, pid),
                "Phase 2 mouse {vid:04X}:{pid:04X} must not also sit in mice catalog"
            );
        }

        // 320F:5088: EVision (FF1C:0092, ATK V75X) vs Glorious (FF00, GMMK 3) never collide.
        let mut ev = receiver(0xFF1C, 64, 32, 32);
        ev.vid = 0x320F;
        ev.pid = 0x5088;
        ev.usage = 0x0092;
        ev.product = "ATK V75X 2.4G Dongle".into();
        let ev_row = format_collection(&ev);
        assert!(ev_row.contains("EVision=match("), "{ev_row}");
        assert!(!ev_row.contains("Glorious="), "{ev_row}");

        let mut gmmk = receiver(0xFF00, 65, 0, 0);
        gmmk.vid = 0x320F;
        gmmk.pid = 0x5088;
        gmmk.product = "Glorious GMMK 3 Wireless".into();
        let gmmk_row = format_collection(&gmmk);
        assert!(gmmk_row.contains("Glorious=match("), "{gmmk_row}");
        assert!(!gmmk_row.contains("EVision="), "{gmmk_row}");

        // 05AC:024F: AULA F108 Pro (33B FF60) vs MCHOSE BY 20B (20B FF02) vs Lofree Lite84 (17B FF02).
        let mut f108 = receiver(0xFF60, 0, 33, 33);
        f108.vid = 0x05AC;
        f108.pid = 0x024F;
        f108.usage = 0x0061;
        f108.product = "F108Pro Dongle".into();
        f108.path = r"\\?\hid#vid_05ac&pid_024f&mi_03#7&1".into();
        let f108_row = format_collection(&f108);
        assert!(f108_row.contains("AULA=match("), "{f108_row}");
        assert!(!f108_row.contains("Lofree="), "{f108_row}");

        let mut lite84 = receiver(0xFF02, 0, 17, 17);
        lite84.vid = 0x05AC;
        lite84.pid = 0x024F;
        lite84.usage = 0x0002;
        lite84.product = "2.4G Wireless Receiver".into();
        let lite84_row = format_collection(&lite84);
        assert!(lite84_row.contains("Lofree=match("), "{lite84_row}");
        assert!(!lite84_row.contains("AULA=match("), "{lite84_row}");

        // Phase 1 owners (3151:4011 Rongyuan and 19F5:3245/32F5 NuPhy SONiX) are never double-claimed by Phase 2.
        let mut ry = receiver(0xFFFF, 65, 0, 0);
        ry.vid = RONGYUAN_VID;
        ry.pid = RONGYUAN_4011_PID;
        ry.usage = 0x0002;
        ry.path = r"\\?\hid#vid_3151&pid_4011&mi_02#7&1".into();
        let ry_row = format_collection(&ry);
        assert!(
            ry_row.contains("Keyboard24g=match(rongyuan_f7)"),
            "{ry_row}"
        );
        assert!(!ry_row.contains("AkkoRongyuan="), "{ry_row}");

        let mut nuphy = receiver(0xFF60, 0, 33, 33);
        nuphy.vid = NUPHY_VID;
        nuphy.pid = NUPHY_AIR75_V2_SONIX_PID;
        nuphy.usage = 0x0061;
        let nuphy_row = format_collection(&nuphy);
        assert!(nuphy_row.contains("NuPhy=match(sonix33)"), "{nuphy_row}");
        assert!(!nuphy_row.contains("SONiX="), "{nuphy_row}");
    }
}
