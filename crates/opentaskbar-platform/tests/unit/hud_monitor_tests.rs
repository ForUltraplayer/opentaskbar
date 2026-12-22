use super::*;

#[test]
fn mib_rows_span_bounds() {
    let row = 1352;
    assert!(win::rows_span_valid(0, 8, row));
    assert!(win::rows_span_valid(64, 8, row));
    assert!(!win::rows_span_valid(usize::MAX, 8, row));
    assert!(!win::rows_span_valid(isize::MAX as usize / row + 1, 8, row));
    assert!(!win::rows_span_valid(1, usize::MAX, row));
}

#[test]
fn network_probe_take_is_once_per_generation() {
    let mut seen = probe::network_generation();
    assert!(probe::take_network(&mut seen).is_none());
}

#[test]
fn brightness_probe_uses_the_fast_cadence_only_after_a_change() {
    let now = Instant::now();
    assert_eq!(
        brightness_probe_interval(now, None),
        BRIGHTNESS_IDLE_INTERVAL
    );
    assert_eq!(
        brightness_probe_interval(now, Some(now + BRIGHTNESS_ACTIVE_HOLD)),
        BRIGHTNESS_POLL_INTERVAL
    );
    // An expired window is idle again.
    assert_eq!(
        brightness_probe_interval(now, Some(now)),
        BRIGHTNESS_IDLE_INTERVAL
    );
    assert!(BRIGHTNESS_IDLE_INTERVAL >= BRIGHTNESS_POLL_INTERVAL * 10);
}

fn tick(monitor: &mut HudMonitor, flags: HudFlags, sample: HudSample<'_>) -> Option<HudEvent> {
    monitor.evaluate(flags, sample)
}

fn bt_sample(bt: &[(String, u8)]) -> HudSample<'_> {
    HudSample {
        bluetooth: Some(bt),
        ..HudSample::default()
    }
}

fn full_sample(bt: &[(String, u8)]) -> HudSample<'_> {
    HudSample {
        volume: Some((40, false)),
        brightness: Some(70),
        capslock: Some(false),
        numlock: Some(true),
        keyboard: Some(KeyboardSample {
            hkl: 0x041F_041F,
            foreground: 0x10,
        }),
        power: Some(PowerSample {
            ac_online: true,
            battery_pct: Some(80),
        }),
        network: Some(NetworkSample {
            connected: true,
            wireless: true,
            name: "Wi-Fi".to_owned(),
        }),
        bluetooth: Some(bt),
    }
}

#[test]
fn first_poll_seeds_baseline_silently() {
    let mut monitor = HudMonitor::default();
    let bt = vec![("Buds".to_owned(), 80)];
    assert_eq!(tick(&mut monitor, HudFlags::ALL, full_sample(&bt)), None);
    // Same readings again: still nothing.
    assert_eq!(tick(&mut monitor, HudFlags::ALL, full_sample(&bt)), None);
    assert_eq!(monitor.pending.len(), 0);
}

#[test]
fn volume_delta_emits_exact_event() {
    let mut monitor = HudMonitor::default();
    let flags = HudFlags {
        volume: true,
        ..HudFlags::default()
    };
    let sample = |pct| HudSample {
        volume: Some((pct, false)),
        ..HudSample::default()
    };
    assert_eq!(tick(&mut monitor, flags, sample(50)), None);
    let event = tick(&mut monitor, flags, sample(60)).expect("volume HUD");
    assert_eq!(
        event,
        HudEvent {
            kind: HudKind::Volume,
            icon: ICON_VOLUME_MID,
            title: opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::Volume).to_owned(),
            subtitle: "60%".to_owned(),
            progress: Some(0.6),
            accent_rgb: None,
            duration_ms: DEFAULT_DURATION_MS,
        }
    );
    let muted = tick(
        &mut monitor,
        flags,
        HudSample {
            volume: Some((60, true)),
            ..HudSample::default()
        },
    )
    .expect("mute HUD");
    assert_eq!(muted.icon, ICON_VOLUME_MUTE);
    assert_eq!(muted.progress, Some(0.0));
}

#[test]
fn capslock_delta_emits_exact_event() {
    let mut monitor = HudMonitor::default();
    let flags = HudFlags {
        capslock: true,
        ..HudFlags::default()
    };
    let sample = |caps| HudSample {
        capslock: Some(caps),
        numlock: Some(true),
        ..HudSample::default()
    };
    assert_eq!(tick(&mut monitor, flags, sample(false)), None);
    assert_eq!(
        tick(&mut monitor, flags, sample(true)),
        Some(HudEvent {
            kind: HudKind::CapsLock,
            icon: ICON_KEYBOARD,
            title: opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::HudCapsLockOn).to_owned(),
            subtitle: String::new(),
            progress: None,
            accent_rgb: Some(ACCENT_GREEN),
            duration_ms: 1200,
        })
    );
    let off = tick(&mut monitor, flags, sample(false)).expect("caps off HUD");
    assert_eq!(
        off.title,
        opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::HudCapsLockOff)
    );
    assert_eq!(off.accent_rgb, None);
}

#[test]
fn bluetooth_newcomer_emits_event() {
    let mut monitor = HudMonitor::default();
    let flags = HudFlags {
        bluetooth: true,
        ..HudFlags::default()
    };
    let first = vec![("Buds".to_owned(), 80)];
    let second = vec![("Buds".to_owned(), 80), ("MX Mouse".to_owned(), 55)];
    assert_eq!(tick(&mut monitor, flags, bt_sample(&first)), None);
    let event = tick(&mut monitor, flags, bt_sample(&second)).expect("bt HUD");
    assert_eq!(event.kind, HudKind::Bluetooth);
    assert_eq!(event.title, "MX Mouse");
    assert!(event.subtitle.ends_with("55%"));
    assert_eq!(event.progress, Some(0.55));
    // Already known: no repeat.
    assert_eq!(tick(&mut monitor, flags, bt_sample(&second)), None);
    // Disconnect then reconnect fires again.
    assert_eq!(tick(&mut monitor, flags, bt_sample(&first)), None);
    assert!(tick(&mut monitor, flags, bt_sample(&second)).is_some());
}

#[test]
fn bluetooth_keys_are_bounded() {
    let mut monitor = HudMonitor::default();
    let devices: Vec<(String, u8)> = (0..200).map(|i| (format!("dev{i}"), 50)).collect();
    monitor.bluetooth_delta(&devices);
    assert!(monitor.last_bt_keys.len() <= MAX_BT_KEYS);
}

fn all_huds_off() -> DockSettings {
    let mut settings = DockSettings::default();
    settings.set_hud_volume_enabled(false);
    settings.set_hud_brightness_enabled(false);
    settings.set_hud_capslock_enabled(false);
    settings.set_hud_keyboard_lang_enabled(false);
    settings.set_hud_power_enabled(false);
    settings.set_hud_network_enabled(false);
    settings.set_hud_bluetooth_enabled(false);
    settings
}

#[test]
fn disabled_flags_emit_nothing_and_drop_state() {
    let mut monitor = HudMonitor::default();
    let settings = all_huds_off();
    assert!(!HudFlags::from_settings(&settings).any());
    assert_eq!(monitor.poll(&settings, Some((10, false)), &[]), None);
    assert_eq!(monitor.poll(&settings, Some((90, true)), &[]), None);
    assert_eq!(monitor.last_volume, None);

    // A kind that is off never reports even when its reading changes.
    let flags = HudFlags {
        volume: true,
        ..HudFlags::default()
    };
    let changing = |caps| HudSample {
        volume: Some((30, false)),
        capslock: Some(caps),
        ..HudSample::default()
    };
    assert_eq!(tick(&mut monitor, flags, changing(false)), None);
    assert_eq!(tick(&mut monitor, flags, changing(true)), None);
}

#[test]
fn settings_flag_enables_volume_poll() {
    let mut settings = all_huds_off();
    settings.set_hud_volume_enabled(true);
    settings.set_hud_duration_ms(2400);
    let mut monitor = HudMonitor::default();
    assert_eq!(monitor.poll(&settings, Some((10, false)), &[]), None);
    let event = monitor
        .poll(&settings, Some((20, false)), &[])
        .expect("volume HUD");
    assert_eq!(event.kind, HudKind::Volume);
    assert_eq!(event.subtitle, "20%");
    assert_eq!(event.duration_ms, 2400);

    // Turning everything off clears baselines; re-enabling seeds silently again.
    let off = all_huds_off();
    assert_eq!(monitor.poll(&off, Some((30, false)), &[]), None);
    assert_eq!(monitor.poll(&settings, Some((40, false)), &[]), None);
}

#[test]
fn keyboard_change_in_other_window_reseeds() {
    let mut monitor = HudMonitor::default();
    let flags = HudFlags {
        keyboard_lang: true,
        ..HudFlags::default()
    };
    let sample = |hkl, foreground| HudSample {
        keyboard: Some(KeyboardSample { hkl, foreground }),
        ..HudSample::default()
    };
    assert_eq!(tick(&mut monitor, flags, sample(0x0409_0409, 1)), None);
    // Different window with its own layout: silent.
    assert_eq!(tick(&mut monitor, flags, sample(0x041F_041F, 2)), None);
    // Same window, layout switched: HUD.
    let event = tick(&mut monitor, flags, sample(0x0409_0409, 2)).expect("layout HUD");
    assert_eq!(event.kind, HudKind::KeyboardLayout);
}

#[test]
fn multiple_changes_are_queued_and_bounded() {
    let mut monitor = HudMonitor::default();
    let bt: Vec<(String, u8)> = Vec::new();
    tick(&mut monitor, HudFlags::ALL, full_sample(&bt));
    let mut changed = full_sample(&bt);
    changed.volume = Some((90, false));
    changed.capslock = Some(true);
    changed.brightness = Some(20);
    changed.power = Some(PowerSample {
        ac_online: false,
        battery_pct: Some(79),
    });
    changed.network = Some(NetworkSample {
        connected: false,
        wireless: false,
        name: String::new(),
    });
    let first = tick(&mut monitor, HudFlags::ALL, changed).expect("first HUD");
    assert_eq!(first.kind, HudKind::CapsLock);
    assert!(monitor.pending.len() < MAX_PENDING_EVENTS);
    let mut drained = 1;
    while monitor
        .evaluate(HudFlags::ALL, HudSample::default())
        .is_some()
    {
        drained += 1;
    }
    assert!(drained <= MAX_PENDING_EVENTS);
}

#[test]
fn network_disconnect_reports_last_adapter_name() {
    let mut monitor = HudMonitor::default();
    let flags = HudFlags {
        network: true,
        ..HudFlags::default()
    };
    let sample = |connected: bool| HudSample {
        network: Some(NetworkSample {
            connected,
            wireless: connected,
            name: if connected {
                "Wi-Fi".to_owned()
            } else {
                String::new()
            },
        }),
        ..HudSample::default()
    };
    assert_eq!(tick(&mut monitor, flags, sample(true)), None);
    let event = tick(&mut monitor, flags, sample(false)).expect("network HUD");
    assert_eq!(event.icon, ICON_NETWORK_OFF);
    assert_eq!(event.subtitle, "Wi-Fi");
    assert_eq!(event.accent_rgb, Some(ACCENT_RED));
}

#[test]
fn layout_tag_and_toast_helper() {
    assert_eq!(short_layout_tag("tr-TR"), "TR");
    assert_eq!(short_layout_tag("en-US"), "EN");
    assert_eq!(short_layout_tag("zh-Hans-CN"), "ZH");
    assert_eq!(short_layout_tag(""), "");
    let toast = make_toast_hud(
        ICON_BRIGHTNESS,
        "Copied".to_owned(),
        "x".repeat(500),
        100_000,
    );
    assert_eq!(toast.kind, HudKind::Custom);
    assert!(toast.subtitle.chars().count() <= 160);
    assert_eq!(toast.duration_ms, 15_000);
}
