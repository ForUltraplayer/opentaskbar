use super::*;

const EXPECTED_BUILTIN_CATALOG_WIDGETS: &[(&str, &str)] = &[
    ("clock", "Time & Weather"),
    ("worldclock", "Time & Weather"),
    ("prayer", "Time & Weather"),
    ("weather", "Time & Weather"),
    ("dayprogress", "Time & Weather"),
    ("weekprogress", "Time & Weather"),
    ("monthprogress", "Time & Weather"),
    ("yearprogress", "Time & Weather"),
    ("stopwatch", "Time & Weather"),
    ("countdown", "Time & Weather"),
    ("stats", "System & Hardware"),
    ("netspeed", "System & Hardware"),
    ("battery", "System & Hardware"),
    ("bluetoothbattery", "System & Hardware"),
    ("storage", "System & Hardware"),
    ("aiusage_claude", "AI Quotas"),
    ("aiusage_codex", "AI Quotas"),
    ("aiusage_opencode", "AI Quotas"),
    ("aiusage_copilot", "AI Quotas"),
    ("aiusage_deepseek", "AI Quotas"),
    ("aiusage_ollama", "AI Quotas"),
    ("aiusage_kimi", "AI Quotas"),
    ("aiusage_openrouter", "AI Quotas"),
    ("aiusage_cursor", "AI Quotas"),
    ("dev_resend", "Developer"),
    ("dev_linear", "Developer"),
    ("dev_supabase", "Developer"),
    ("dev_github_notifications", "Developer"),
    ("dev_github_activity", "Developer"),
    ("dev_github_overview", "Developer"),
    ("dev_leetcode", "Developer"),
    ("media", "Media & Controls"),
    ("audio", "Media & Controls"),
    ("brightness", "Media & Controls"),
    ("quicksettings", "Media & Controls"),
    ("keyboard", "Media & Controls"),
    ("focus", "Productivity"),
    ("awake", "Productivity"),
    ("stickynotes", "Productivity"),
    ("screenshot", "Productivity"),
    ("twitch", "Productivity"),
    ("quicknotes", "Productivity"),
    ("todo", "Productivity"),
    ("filedrop", "Productivity"),
    ("clipboardhistory", "Productivity"),
    ("currency", "Finance"),
    ("crypto", "Finance"),
    ("stockmarket", "Finance"),
    ("gitstatus", "Developer"),
    ("githubactivity", "Developer"),
    ("email", "Productivity"),
    ("dev_plausible", "Developer"),
    ("dev_datafast", "Developer"),
    ("dev_dub", "Developer"),
    ("social_youtube", "Productivity"),
    ("social_twitch", "Productivity"),
    ("social_kick", "Productivity"),
    ("social_instagram", "Productivity"),
    ("social_x", "Productivity"),
    ("kick", "Productivity"),
];

#[test]
fn builtin_catalog_entries_have_valid_categories() {
    let catalog: Vec<_> = registry::BUILTINS
        .iter()
        .filter(|widget| widget.catalog)
        .collect();
    let expected_ids: std::collections::HashSet<_> = EXPECTED_BUILTIN_CATALOG_WIDGETS
        .iter()
        .map(|(id, _)| *id)
        .collect();
    let actual_ids: std::collections::HashSet<_> = catalog.iter().map(|widget| widget.id).collect();

    assert_eq!(
        catalog.len(),
        actual_ids.len(),
        "built-in catalog contains duplicate IDs"
    );
    assert_eq!(
        actual_ids, expected_ids,
        "built-in catalog IDs differ from the expected inventory"
    );

    for &(id, expected_category) in EXPECTED_BUILTIN_CATALOG_WIDGETS {
        let widget = registry::BUILTINS
            .iter()
            .find(|widget| widget.id == id)
            .expect("expected built-in descriptor must exist");
        assert!(widget.catalog, "{id} must be a catalog entry");
        assert!(widget.dock_descriptor, "{id} must have a dock descriptor");
        assert_eq!(
            widget.category, expected_category,
            "wrong category for {id}"
        );
        assert!(
            WIDGET_CATEGORIES.contains(&widget.category),
            "unknown category {} for {}",
            widget.category,
            widget.id
        );
        assert!(widget.width_dips >= 48.0);
    }
    assert!(widget_descriptor("clock").is_some());
    assert!(widget_descriptor("aiusage_claude").is_some());
    assert!(widget_descriptor("aiusage_cursor").is_some());
    assert!(widget_descriptor("bluetoothbattery").is_some());
    assert!(widget_descriptor("dayprogress").is_some());
    assert!(widget_descriptor("weekprogress").is_some());
    assert!(widget_descriptor("monthprogress").is_some());
    assert!(widget_descriptor("yearprogress").is_some());
    assert!(widget_descriptor("keyboard").is_some());
}

#[test]
fn flyout_gate_covers_every_flyout_widget() {
    // Derived from the descriptor table so a newly added flyout widget is covered
    // automatically; AI providers and custom widgets have their own dispatch branches.
    for w in registry::BUILTINS {
        // Media keeps its catalog descriptor flag but is explicitly excluded from the
        // flyout gate (body clicks are handled directly).
        let expected = w.has_flyout && w.id != "media";
        assert_eq!(
            widget_has_flyout(w.id),
            expected,
            "descriptor/gate mismatch for {}",
            w.id
        );
        assert_eq!(widget_has_flyout(&w.id.to_uppercase()), expected);
    }
    assert!(!widget_has_flyout("media"));
    assert!(!widget_has_flyout("screenshot"));
    assert!(widget_has_flyout("keyboard"));
    for ai in telemetry::AI_PROVIDERS {
        assert!(
            !widget_has_flyout(ai.id),
            "{} must not expose a popup flyout",
            ai.id
        );
        assert!(
            !widget_has_hover_flyout(ai.id),
            "{} must not auto-open on hover",
            ai.id
        );
    }
    assert!(widget_has_flyout("CUSTOM:demo"));
    for disabled in ["worldclock", "unknown"] {
        assert!(
            !widget_has_flyout(disabled),
            "{disabled} should not have a flyout"
        );
    }
}

#[test]
fn calendar_cell_mapping_follows_culture_first_day() {
    // 2024-01-01 was a Monday (.NET weekday 1).
    // en-US: Sunday-first -> one leading blank.
    let en_us = 0;
    assert_eq!(telemetry::calendar_leading_blanks(en_us, 1), 1);
    assert_eq!(
        WidgetRuntime::calendar_cell_date(2024, 1, 0, en_us),
        (2023, 12, 31)
    );
    assert_eq!(
        WidgetRuntime::calendar_cell_date(2024, 1, 1, en_us),
        (2024, 1, 1)
    );
    // Arabic: Saturday-first -> two leading blanks.
    let ar_sa = 6;
    assert_eq!(telemetry::calendar_leading_blanks(ar_sa, 1), 2);
    assert_eq!(
        WidgetRuntime::calendar_cell_date(2024, 1, 0, ar_sa),
        (2023, 12, 30)
    );
    assert_eq!(
        WidgetRuntime::calendar_cell_date(2024, 1, 2, ar_sa),
        (2024, 1, 1)
    );
    // Monday-first (de-DE) keeps the historical no-blank mapping for Monday.
    assert_eq!(telemetry::calendar_leading_blanks(1, 1), 0);
    assert_eq!(
        WidgetRuntime::calendar_cell_date(2024, 1, 0, 1),
        (2024, 1, 1)
    );
}

#[test]
fn calendar_cell_mapping_handles_sunday_first_months_and_month_edges() {
    // 2023-10-01 was a Sunday: no blanks in en-US, six in Monday-first.
    assert_eq!(telemetry::weekday_of(2023, 10, 1), 0);
    assert_eq!(telemetry::calendar_leading_blanks(0, 0), 0);
    assert_eq!(telemetry::calendar_leading_blanks(1, 0), 6);
    assert_eq!(
        WidgetRuntime::calendar_cell_date(2023, 10, 0, 0),
        (2023, 10, 1)
    );
    assert_eq!(
        WidgetRuntime::calendar_cell_date(2023, 10, 0, 1),
        (2023, 9, 25)
    );
    // Trailing cells still roll into the next month.
    assert_eq!(
        WidgetRuntime::calendar_cell_date(2024, 1, 32, 0),
        (2024, 2, 1)
    );
    assert!(telemetry::first_day_of_week() <= 6);
}

#[test]
fn hover_does_not_request_settings_reload() {
    // regression: opening a flyout on hover (no live user event) must
    // never report "settings changed" to the dock, even for the
    // bluetoothbattery widget that used to return `true` unconditionally.
    assert!(!WidgetRuntime::flyout_settings_changed(
        "bluetoothbattery",
        false
    ));
    assert!(!WidgetRuntime::flyout_settings_changed(
        "quicksettings",
        false
    ));
    assert!(!WidgetRuntime::flyout_settings_changed("stats", false));
    assert!(!WidgetRuntime::flyout_settings_changed(
        "clipboardhistory",
        false
    ));
    // Real click/commit paths keep the previous save + live-reload behaviour.
    // bluetoothbattery is flyout-free now, so it never requests a reload.
    assert!(!WidgetRuntime::flyout_settings_changed(
        "bluetoothbattery",
        true
    ));
    // quicksettings/netspeed never report a reload (their arms return false);
    // stockmarket click-driven changes do.
    assert!(!WidgetRuntime::flyout_settings_changed(
        "quicksettings",
        true
    ));
    assert!(WidgetRuntime::flyout_settings_changed("stockmarket", true));
    assert!(WidgetRuntime::flyout_settings_changed("crypto", true));
    assert!(!WidgetRuntime::flyout_settings_changed("crypto", false));
    assert!(WidgetRuntime::flyout_settings_changed(
        "clipboardhistory",
        true
    ));
    // Widgets without a click-driven settings mutation never request a reload.
    assert!(!WidgetRuntime::flyout_settings_changed("stats", true));
}

#[test]
fn widget_poll_snapshot_has_one_second_ttl() {
    assert_eq!(POLL_TTL, std::time::Duration::from_secs(1));
    let now = Instant::now();
    let mut snap = WidgetPollSnapshot::with_samples(Vec::new(), "EN".to_owned(), now);
    assert!(snap.is_fresh(now + std::time::Duration::from_millis(900)));
    assert!(!snap.is_fresh(now + POLL_TTL));
    // A subsequent refresh produces an empty drive list without touching the cache timestamp.
    snap.drives.clear();
    assert_eq!(snap.keyboard_code, "EN");
}

#[test]
fn long_pause_advances_timers_by_real_elapsed_time() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    runtime.stopwatch_running = true;
    runtime.countdown_running = true;
    runtime.countdown_remaining_secs = 3600;
    // Display off / session lock for 10 minutes, then a single resume tick.
    runtime.advance_timers(&settings, 600.0);
    assert_eq!(runtime.stopwatch_secs, 600);
    assert_eq!(runtime.countdown_remaining_secs, 3000);
    // Garbage input never advances anything.
    runtime.advance_timers(&settings, f64::NAN);
    runtime.advance_timers(&settings, -5.0);
    assert_eq!(runtime.stopwatch_secs, 600);
    runtime.advance_timers(&settings, f64::INFINITY);
    assert_eq!(runtime.countdown_remaining_secs, 3000);
}

#[test]
fn long_focus_pause_matches_regular_progression() {
    for break_minutes in [0, 5] {
        let initial = FocusSession {
            running: true,
            break_minutes,
            ..FocusSession::default()
        };
        let elapsed = (initial.focus_minutes + break_minutes) * 60 * 100 + 300;
        let mut expected = initial.clone();
        let event = expected.tick(elapsed);
        let mut resumed = initial;
        assert_eq!(advance_focus(&mut resumed, elapsed), event);
        assert_eq!(resumed.phase, expected.phase);
        assert_eq!(resumed.remaining_secs, expected.remaining_secs);
        assert_eq!(resumed.sessions_completed, expected.sessions_completed);
        assert_eq!(resumed.session_number, expected.session_number);
        assert_eq!(resumed.focus_minutes_total, expected.focus_minutes_total);
    }
}

#[test]
fn animation_tick_does_not_change_poll_snapshot() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let before = runtime.poll_snapshot.sampled_at();
    runtime.poll_snapshot.refresh();
    let after = runtime.poll_snapshot.sampled_at();
    assert!(!runtime.animation_tick(&settings));
    assert_eq!(runtime.poll_snapshot.sampled_at(), after);
    assert_ne!(before, after);
}

#[test]
fn fast_ticks_accumulate_into_whole_seconds_with_centisecond_carry() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    runtime.stopwatch_running = true;
    runtime.countdown_running = true;
    runtime.countdown_remaining_secs = 10;
    for _ in 0..60 {
        runtime.advance_timers(&settings, 0.016);
    }
    assert_eq!(
        runtime.stopwatch_secs, 0,
        "0.96 s must not become a second yet"
    );
    assert_eq!(runtime.stopwatch_cs, 96);
    assert_eq!(runtime.countdown_remaining_secs, 10);
    runtime.advance_timers(&settings, 0.05);
    assert_eq!(runtime.stopwatch_secs, 1);
    assert_eq!(runtime.stopwatch_cs, 1);
    assert_eq!(runtime.countdown_remaining_secs, 9);
    let before = (runtime.stopwatch_secs, runtime.stopwatch_cs);
    assert!(!runtime.animation_tick(&settings));
    assert_eq!((runtime.stopwatch_secs, runtime.stopwatch_cs), before);
}

#[test]
fn focus_secondary_click_resets_the_shared_session() {
    let mut runtime = WidgetRuntime::default();
    runtime.focus.with_mut(|s| {
        s.running = true;
        s.remaining_secs = 1;
    });
    runtime.focus_running = true;
    runtime.focus_remaining_secs = 1;
    let mut settings = DockSettings::default();
    assert!(matches!(
        runtime.handle_secondary_click("focus", &mut settings),
        Some(DirectClickOutcome::Handled)
    ));
    let snap = runtime.focus.snapshot();
    assert!(!snap.running);
    assert_eq!(snap.remaining_secs, snap.focus_minutes * 60);
    assert_eq!(runtime.focus_remaining_secs, snap.remaining_secs);
    assert_eq!(runtime.focus_running, snap.running);
}

#[test]
fn weather_unit_is_shared_by_chip_flyout_and_tooltip() {
    let mut settings = DockSettings::default();
    settings.weather_unit = opentaskbar_core::settings::TemperatureUnit::Fahrenheit;
    // A stale legacy `extra` copy must never shadow the typed field.
    settings
        .extra
        .insert("WeatherUnit".into(), serde_json::json!("Celsius"));
    let snap = telemetry::WeatherCache {
        temp_c_val: Some(0.0),
        feels_like_c_val: Some(10.0),
        today_hi_c: Some(5.0),
        today_lo_c: Some(-5.0),
        city: "Izmir".to_owned(),
        ..Default::default()
    };
    let (temp, feels, range) = weather_display(&snap, &settings);
    assert_eq!(temp, "32°F");
    assert_eq!(feels, "50°F");
    assert_eq!(range, "41°F / 23°F");
    let runtime = WidgetRuntime::default();
    *runtime.weather.lock().unwrap() = snap;
    let chip = runtime.chip_spec("weather", &settings, true);
    let WidgetChipSpec::Weather {
        temp, today_range, ..
    } = chip
    else {
        panic!("expected weather chip");
    };
    assert_eq!(temp, "32°F");
    assert_eq!(today_range.as_deref(), Some("41°F / 23°F"));
}

#[test]
fn tooltip_cache_invalidates_on_settings_change() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings {
        weather_city: "Izmir".to_owned(),
        ..Default::default()
    };
    let _ = runtime.hover_tooltip("weather", None, &settings);
    let first_key = runtime.tooltip_text.as_ref().unwrap().settings_key.clone();
    settings.weather_city = "Ankara".to_owned();
    let _ = runtime.hover_tooltip("weather", None, &settings);
    let second_key = runtime.tooltip_text.as_ref().unwrap().settings_key.clone();
    assert_ne!(first_key, second_key);
    assert!(second_key.contains("Ankara"));
}

#[test]
fn live_stats_tick_keeps_the_cached_top_process_list() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let stamp = Instant::now();
    runtime.last_stats_top = Some(stamp);
    let _ = runtime.live_spec("stats", &settings, true);
    assert_eq!(runtime.last_stats_top, Some(stamp));
}

#[test]
fn stats_flyout_top_processes_show_cpu_share_next_to_memory() {
    let runtime = WidgetRuntime::default();
    if let Ok(mut top) = runtime.stats_top.lock() {
        top.push(("worker".to_owned(), None, 5_450_000_000, Some(12.4)));
        // Small measured values still get a fractional digit.
        top.push(("idle".to_owned(), None, 1_000_000, Some(0.2)));
        // First-sweep rows have no previous baseline to diff against.
        top.push(("fresh".to_owned(), None, 2_000_000, None));
    }
    let spec = runtime.build_stats_spec(&DockSettings::default(), true);
    let table = spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::ProcessTable { rows, .. } => Some(rows),
        _ => None,
    });
    let rows = table.expect("process table present");
    let busy = rows
        .iter()
        .find(|row| row.label == "worker")
        .expect("worker row present");
    assert_eq!(
        busy.cpu.as_deref(),
        Some(loc::t_fmt("Percent", &[&telemetry::culture_number(12.4, 1)]).as_str()),
        "CPU share shown in its column: {busy:?}"
    );
    let idle = rows
        .iter()
        .find(|row| row.label == "idle")
        .expect("idle row present");
    assert_eq!(
        idle.cpu,
        Some(loc::t_fmt("Percent", &[&telemetry::culture_number(0.2, 1)]))
    );
    let fresh = rows
        .iter()
        .find(|row| row.label == "fresh")
        .expect("fresh row present");
    assert_eq!(fresh.cpu, None, "missing CPU share hidden: {fresh:?}");

    // Sorting by memory (default) puts the heaviest process first; switching
    // to the CPU column reorders by CPU share instead.
    assert_eq!(rows.first().map(|row| row.label.as_str()), Some("worker"));
    let mut runtime = runtime;
    runtime.stats_process_sort = StatsProcessSort::Cpu;
    let spec = runtime.build_stats_spec(&DockSettings::default(), true);
    let rows = spec
        .blocks
        .iter()
        .find_map(|block| match block {
            FlyoutBlock::ProcessTable { rows, sorted, .. } => {
                assert_eq!(*sorted, flyout::ProcessTableSort::Cpu);
                Some(rows)
            }
            _ => None,
        })
        .expect("process table present");
    assert_eq!(rows.first().map(|row| row.label.as_str()), Some("worker"));
}

#[test]
fn stats_top_processes_back_off_while_the_flyout_is_closed() {
    // Interval selection: fast while the Stats flyout is open, slow otherwise.
    assert_eq!(
        WidgetRuntime::stats_top_process_interval(true),
        Duration::from_secs(5)
    );
    assert_eq!(
        WidgetRuntime::stats_top_process_interval(false),
        Duration::from_mins(1)
    );

    let mut runtime = WidgetRuntime::default();
    let stamp = Instant::now()
        .checked_sub(Duration::from_secs(6))
        .expect("now is well after the Unix epoch");
    runtime.last_stats_top = Some(stamp);
    // Flyout closed: 6 s is far below the 60 s background interval - no resample spawn,
    // and the TTL early return must not leave `in_flight` wedged set.
    runtime.sample_top_processes_async(Instant::now());
    assert_eq!(runtime.last_stats_top, Some(stamp));
    assert!(!runtime.stats_top_in_flight.load(Ordering::Acquire));

    // A live handle that has not been detached counts as an open flyout.
    let handle = flyout::LiveUpdateHandle::new();
    if let Ok(mut slot) = runtime.stats_live_update.lock() {
        *slot = Some(handle);
    }
    assert!(runtime.stats_flyout_open());
}

#[test]
fn bluetooth_summary_pairs_reuse_the_cache_until_the_revision_moves() {
    let runtime = WidgetRuntime::default();
    let first = runtime.wireless_battery_summary_pairs();
    assert_eq!(first, [] as [(std::string::String, u8); 0]);
    // Same (empty) revision: the cached Vec is reused verbatim.
    assert_eq!(runtime.wireless_battery_summary_pairs(), first);
}

#[test]
fn media_runtime_exposes_timeline_position_without_rebuilding_state() {
    let mut runtime = WidgetRuntime::default();
    let mut snapshot = telemetry::MediaSessionSnapshot::default();
    snapshot.title = "Song".into();
    snapshot.artist = "Artist".into();
    snapshot.playing = true;
    snapshot.position_secs = 10;
    snapshot.duration_secs = 100;
    {
        let mut guard = runtime.media_session.lock().unwrap();
        *guard = snapshot;
    }
    let sample = media_ext::timeline_from_snapshot(
        &runtime.media_session.lock().unwrap(),
        runtime.timeline_epoch,
    );
    runtime
        .media_timeline
        .update(sample, 1.0, runtime.now_secs(), runtime.now_secs());
    let shown = runtime.media_snapshot().position_secs;
    assert!(
        shown >= 10,
        "extrapolated position must not rewind the SMTC sample"
    );
}

fn wireless_sample(id: &str, level_01: f32, stale: bool) -> wireless_battery::WirelessReading {
    wireless_battery::WirelessReading {
        id: id.to_owned(),
        name: "Arctis Nova Pro Wireless".to_owned(),
        level_01,
        sampled_at: Instant::now(),
        is_connected: !stale,
        is_charging: true,
        source: wireless_battery::BatterySource::SteelSeriesHid,
        stale,
        device_kind: wireless_battery::WirelessDeviceKind::Headphones,
        secondary_level: Some(0.5),
    }
}

#[test]
fn wireless_rows_carry_every_sample_field_together() {
    let row = wireless_reading_to_row(wireless_sample("hid:1038:12E0:A", 0.75, false))
        .expect("known level");
    assert_eq!(row.percent, 75);
    assert_eq!(row.secondary_level, Some(50));
    assert!(row.sampled_at.is_some());
    assert!(row.is_live() && row.charging);
    assert_eq!(row.kind, BluetoothDeviceKind::Headphones);

    // A retained last-known row is not live and never "charging".
    let stale = wireless_reading_to_row(wireless_sample("hid:1038:12E0:B", 0.75, true))
        .expect("known level");
    assert!(!stale.is_live() && !stale.charging);

    // Unknown charge is dropped rather than rendered as 0%.
    assert!(wireless_reading_to_row(wireless_sample("hid:1038:12E0:C", -1.0, false)).is_none());
}

#[test]
fn wireless_ignore_binds_to_the_stable_id() {
    let a = wireless_reading_to_row(wireless_sample("hid:1038:12E0:A", 0.5, false)).unwrap();
    let b = wireless_reading_to_row(wireless_sample("hid:1038:12E0:B", 0.5, false)).unwrap();
    let ignored = vec![a.id.clone()];
    assert!(bt_is_ignored(&ignored, &a));
    assert!(
        !bt_is_ignored(&ignored, &b),
        "same-name device must stay visible"
    );
}

#[test]
fn wireless_pnp_fallback_respects_disabled_vendors_and_ignores() {
    let mut settings = DockSettings::default();
    assert!(should_run_pnp_fallback(&settings, true, false));
    // Native Bluetooth saw a device (e.g. hidden via ignore list): skip the fallback.
    assert!(!should_run_pnp_fallback(&settings, true, true));
    // Explicitly disabling Bluetooth must also suppress the PnP fallback.
    settings.set_wireless_disabled_vendors(vec!["bluetooth".to_owned()]);
    assert!(!should_run_pnp_fallback(&settings, true, false));

    let mut policy_settings = DockSettings::default();
    policy_settings
        .ignored_wireless_devices
        .push("bt:AABBCCDDEEFF".to_owned());
    policy_settings
        .wireless_device_aliases
        .insert("bt:112233445566".to_owned(), "Work Buds".to_owned());
    let rows = vec![
        BluetoothBatteryDevice::new(
            "bt:AABBCCDDEEFF".to_owned(),
            "Hidden".to_owned(),
            70,
            BluetoothDeviceKind::Headphones,
        ),
        BluetoothBatteryDevice::new(
            "bt:112233445566".to_owned(),
            "Buds".to_owned(),
            85,
            BluetoothDeviceKind::Headphones,
        ),
    ];
    let filtered = filter_pnp_fallback_rows(&policy_settings, rows);
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].id, "bt:112233445566");
    assert_eq!(filtered[0].name, "Work Buds");
}

#[test]
fn wireless_stale_label_formats_percent_and_name_without_double_percent() {
    let pct = format_percent(75);
    let stale_pct = loc::t_fmt("WirelessBatteryStale", &[&pct]);
    assert!(stale_pct.contains("75"));
    assert!(stale_pct.contains('%'));
    assert!(!stale_pct.contains("%%"));

    let stale_name = loc::t_fmt("WirelessBatteryStale", &["AirPods Pro"]);
    assert!(stale_name.contains("AirPods Pro"));
    assert!(!stale_name.contains('%'));
}

#[test]
fn wireless_refresh_guard_clears_queue_and_loading_on_unwind() {
    let queue = Arc::new(Mutex::new(WirelessRefreshQueue {
        in_flight: true,
        pending: Some((DockSettings::default(), true)),
    }));
    let cache = Arc::new(Mutex::new(telemetry::BluetoothBatteryCache {
        loading: true,
        ..Default::default()
    }));
    let q2 = Arc::clone(&queue);
    let c2 = Arc::clone(&cache);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _guard = WirelessRefreshGuard {
            queue: q2,
            cache: c2,
            completed: false,
        };
        panic!("simulated worker panic");
    }));
    let q = queue.lock().unwrap();
    assert!(!q.in_flight);
    assert!(q.pending.is_none());
    drop(q);
    assert!(!cache.lock().unwrap().loading);
}

#[test]
fn wireless_poll_cadence_uses_the_validated_range() {
    let mut settings = DockSettings {
        wireless_battery_poll_seconds: 5,
        ..Default::default()
    };
    assert_eq!(wireless_poll_secs(&settings), 15);
    settings.wireless_battery_poll_seconds = 45;
    assert_eq!(wireless_poll_secs(&settings), 45);
}

#[test]
fn gpu_thermal_hysteresis_uses_five_entries_and_two_exits() {
    let mut runtime = WidgetRuntime::default();
    assert_eq!(thermal_band(69), 0);
    assert_eq!(thermal_band(70), 1);
    assert_eq!(thermal_band(85), 2);
    for _ in 0..4 {
        assert_eq!(runtime.update_gpu_thermal(Some(72)), 0);
    }
    assert_eq!(runtime.update_gpu_thermal(Some(72)), 1);
    assert_eq!(runtime.update_gpu_thermal(Some(64)), 1);
    assert_eq!(runtime.update_gpu_thermal(Some(64)), 0);
}

#[test]
fn live_spec_rebuilds_clock_and_stats_from_current_state() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let clock = runtime.live_spec("clock", &settings, true);
    assert!(
        clock
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::ClockHero { .. }))
    );
    assert!(
        clock
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::CalendarGrid { .. }))
    );
    let stats = runtime.live_spec("stats", &settings, true);
    assert!(
        stats
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::MetricTabs(tabs) if tabs.len() >= 2))
    );
    assert!(
        stats
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::InteractiveAreaPlot { .. }))
    );
    let availability_note = loc::t("StatsAvailabilityNote");
    assert!(
        !stats
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::Note(note) if note == &availability_note))
    );
    let stopwatch = runtime.live_spec("stopwatch", &settings, true);
    assert_ne!(stopwatch.blocks, [] as [FlyoutBlock; 0]);
    let countdown = runtime.live_spec("countdown", &settings, true);
    assert_ne!(countdown.blocks, [] as [FlyoutBlock; 0]);
}

#[test]
fn quick_settings_registers_seventeen_distinct_shortcuts() {
    assert_eq!(QUICK_SETTINGS_SHORTCUT_COUNT, 17);
    let mut uris = std::collections::HashSet::new();
    for id in 100..=116 {
        let uri = shortcut_uri(id);
        assert_ne!(uri, "ms-settings:", "shortcut {id} must have a URI");
        assert!(uris.insert(uri), "duplicate shortcut URI for {id}");
    }
}

#[test]
fn catalog_uses_the_registered_ai_providers() {
    assert!(
        !catalog()
            .iter()
            .any(|w| w.id.eq_ignore_ascii_case("aiusage_ag"))
    );
    assert_eq!(
        catalog()
            .iter()
            .filter(|w| w.id.starts_with("aiusage_"))
            .count(),
        9
    );
    // The Settings catalog exposes only the individual providers in this category.
    assert_eq!(
        catalog()
            .iter()
            .filter(|w| w.category == "AI Quotas")
            .count(),
        9
    );
    assert_eq!(canonical_widget_id("btbattery"), "bluetoothbattery");
}

#[test]
fn cloud_balance_chips_share_dock_and_island_values() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    for (id, name, ratio) in [
        ("aiusage_ollama", "Ollama", Some(0.75)),
        ("aiusage_kimi", "Kimi", None),
    ] {
        runtime.ai_usage.lock().unwrap().providers.insert(
            id.to_owned(),
            telemetry::AiUsageSnapshot {
                has_cred: true,
                balance_text: Some("$75.00".to_owned()),
                credit_ratio: ratio,
                ..Default::default()
            },
        );
        let chip = runtime.chip_spec(id, &settings, true);
        assert!(
            matches!(&chip, WidgetChipSpec::AiBalance {provider_id,credit_ratio,..} if *provider_id == id && *credit_ratio == ratio)
        );
        assert_eq!(
            chip.details_lines(),
            [(name.to_owned(), "$75.00".to_owned())]
        );
        let meta = telemetry::ai_provider_meta(id).unwrap();
        let island = runtime.build_ai_island_detail(meta, &settings);
        assert_eq!(island.headline, "$75.00");
        assert_eq!(
            island.has_full_flyout,
            widget_has_flyout("aiusage_deepseek")
        );
    }
}

#[test]
fn cached_ai_full_detail_is_rendered_instead_of_default() {
    let runtime = WidgetRuntime::default();
    let full = telemetry::AiFullDetail {
        provider_id: "aiusage_claude".to_owned(),
        plan: Some("Pro".to_owned()),
        used: 0.5,
        ..Default::default()
    };
    runtime
        .ai_full
        .lock()
        .unwrap()
        .insert("aiusage_claude".to_owned(), (Instant::now(), full));
    assert_eq!(
        runtime
            .ai_full_detail("aiusage_claude")
            .and_then(|d| d.plan)
            .as_deref(),
        Some("Pro")
    );
    assert!(runtime.ai_full_detail("aiusage_claude").is_some());
    assert!(runtime.ai_full_detail("aiusage_codex").is_none());
}

#[test]
fn cached_ai_full_detail_from_a_rotated_credential_is_hidden() {
    // Regression (W-01): a full detail fetched under the previous token must
    // not be served once the chip snapshot carries a new credential
    // fingerprint, even inside the 600 s cache TTL.
    let runtime = WidgetRuntime::default();
    let full = telemetry::AiFullDetail {
        provider_id: "aiusage_claude".to_owned(),
        credential_id: "fnv1a:old-account".to_owned(),
        ..Default::default()
    };
    runtime
        .ai_full
        .lock()
        .unwrap()
        .insert("aiusage_claude".to_owned(), (Instant::now(), full));
    runtime.ai_usage.lock().unwrap().providers.insert(
        "aiusage_claude".to_owned(),
        telemetry::AiUsageSnapshot {
            credential_id: "fnv1a:new-account".to_owned(),
            ..Default::default()
        },
    );
    assert!(runtime.ai_full_detail("aiusage_claude").is_none());

    // Same credential again: the cached detail is served.
    runtime
        .ai_usage
        .lock()
        .unwrap()
        .providers
        .get_mut("aiusage_claude")
        .unwrap()
        .credential_id = "fnv1a:old-account".to_owned();
    assert!(runtime.ai_full_detail("aiusage_claude").is_some());
}

#[test]
fn bool_flight_guard_releases_the_claim_on_drop() {
    // Regression (W-07): the stats-top / system-info workers rely on this
    // guard so a panic cannot wedge their in-flight flag forever.
    let in_flight = Arc::new(std::sync::atomic::AtomicBool::new(true));
    {
        let _guard = BoolFlightGuard {
            in_flight: Arc::clone(&in_flight),
        };
    }
    assert!(!in_flight.load(std::sync::atomic::Ordering::Relaxed));
}

#[test]
fn stopped_stopwatch_centiseconds_do_not_drift() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    runtime.stopwatch_running = false;
    runtime.stopwatch_secs = 12;
    runtime.stopwatch_cs = 34;
    for _ in 0..40 {
        runtime.advance_timers(&settings, 0.05);
    }
    assert_eq!(runtime.stopwatch_secs, 12);
    assert_eq!(runtime.stopwatch_cs, 34);
}

#[test]
fn battery_cell_tracks_charge_power_source_motion_and_saver() {
    use opentaskbar_ui::atmosphere::SurfaceAtmosphere;
    use opentaskbar_ui::flyout::{
        LIVE_FAST_TICK_MS, LIVE_TICK_MS, layout_flyout, live_tick_ms_for_spec,
    };

    let mut sample = telemetry::BatteryInfo {
        has_battery: true,
        percent: 99,
        on_ac: true,
        charging: false,
        saver_enabled: Some(false),
        life_secs: Some(4500),
    };
    let build = |reading: &telemetry::BatteryInfo, motion| {
        WidgetRuntime::build_battery_spec(reading, motion, true)
            .expect("battery spec when battery is present")
    };
    let check_hero = |spec: &FlyoutSpec, percent, status: String| {
        assert!(matches!(&spec.blocks[..], [
            FlyoutBlock::Hero { value, caption: Some(caption), large: true, .. },
            FlyoutBlock::Spacer(_),
            FlyoutBlock::GlyphActionRow { id: 1, .. }
        ] if value == &format_percent(percent) && caption == &status));
    };

    let plugged = build(&sample, true);
    check_hero(&plugged, 99, loc::t("BatteryOnAcPower"));
    assert_eq!(live_tick_ms_for_spec(&plugged), Some(LIVE_TICK_MS));
    assert!(
        matches!(plugged.blocks.last(), Some(FlyoutBlock::GlyphActionRow { badge: Some(text), .. }) if text == &loc::t("QuickOff"))
    );
    for dpi in [1.0, 1.25, 2.0] {
        let (_, _, targets) = layout_flyout(&plugged, (plugged.width_dips * dpi) as i32, dpi);
        assert_eq!(targets.len(), 1);
    }

    sample.charging = true;
    let charging = build(&sample, true);
    check_hero(&charging, 99, loc::t("Charging"));
    assert_eq!(
        charging.atmosphere,
        Some(SurfaceAtmosphere::Battery {
            percent: 99,
            charging: true,
            flowing: true
        })
    );
    assert_eq!(live_tick_ms_for_spec(&charging), Some(LIVE_FAST_TICK_MS));
    let still = build(&sample, false);
    assert_eq!(
        still.atmosphere,
        Some(SurfaceAtmosphere::Battery {
            percent: 99,
            charging: true,
            flowing: false
        })
    );
    assert_eq!(live_tick_ms_for_spec(&still), Some(LIVE_TICK_MS));

    sample.saver_enabled = Some(true);
    let saver = build(&sample, true);
    assert_eq!(saver.atmosphere, still.atmosphere);
    assert!(
        matches!(saver.blocks.last(), Some(FlyoutBlock::GlyphActionRow { badge: Some(text), .. }) if text == &loc::t("QuickOn"))
    );
    sample.saver_enabled = None;
    let unknown = build(&sample, true);
    assert!(matches!(
        unknown.blocks.last(),
        Some(FlyoutBlock::GlyphActionRow { badge: None, .. })
    ));
    sample.saver_enabled = Some(false);
    sample.percent = 100;
    let full = build(&sample, true);
    check_hero(&full, 100, loc::t("BatteryFull"));
    assert_eq!(live_tick_ms_for_spec(&full), Some(LIVE_TICK_MS));

    sample.charging = false;
    sample.on_ac = false;
    sample.percent = 25;
    check_hero(
        &build(&sample, true),
        25,
        loc::t_fmt("BatteryDischargingTime", &[&awake::duration_label(75)]),
    );
    sample.life_secs = None;
    sample.percent = 0;
    check_hero(&build(&sample, true), 0, loc::t("WidgetDetailOnBattery"));
    sample.has_battery = false;
    assert!(WidgetRuntime::build_battery_spec(&sample, true, true).is_none());
}

#[test]
fn stopwatch_flyout_spec_tracks_state_buttons_and_laps() {
    use opentaskbar_ui::atmosphere::{SurfaceAtmosphere, TimerMood};
    use opentaskbar_ui::flyout::live_tick_ms_for_spec;

    fn buttons(spec: &FlyoutSpec) -> Vec<(u32, String, bool)> {
        spec.blocks
            .iter()
            .find_map(|block| match block {
                FlyoutBlock::ButtonBar(buttons) => Some(
                    buttons
                        .iter()
                        .map(|button| (button.id, button.label.clone(), button.primary))
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default()
    }

    let mut runtime = WidgetRuntime::default();

    // Ready: idle mood, Start is the tinted primary, Lap and Reset disabled, no laps, no live tick.
    let idle = runtime.build_stopwatch_spec();
    assert_eq!(
        idle.atmosphere,
        Some(SurfaceAtmosphere::Stopwatch(TimerMood::Idle))
    );
    assert!(idle.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::StopwatchHero { whole, elapsed_cs: 0, .. } if whole == "00:00"
    )));
    assert_eq!(
        buttons(&idle),
        vec![
            (1, loc::t("TimedWidgetStart"), true),
            (3, loc::t("StopwatchLap"), false),
            (2, loc::t("Reset"), false),
        ]
    );
    assert!(
        !idle
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::LapTable { .. }))
    );
    assert_eq!(live_tick_ms_for_spec(&idle), None);

    // Running with two laps: Pause is primary, LapTable shows newest-first splits & summary.
    runtime.stopwatch_running = true;
    runtime.stopwatch_secs = 75;
    runtime.stopwatch_cs = 9;
    runtime.stopwatch_laps = vec![(30, 10), (61, 50)];
    let running = runtime.build_stopwatch_spec();
    assert_eq!(
        running.atmosphere,
        Some(SurfaceAtmosphere::Stopwatch(TimerMood::Running))
    );
    assert!(running.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::StopwatchHero { whole, elapsed_cs: 7509, .. } if whole == "01:15"
    )));
    assert_eq!(buttons(&running)[0], (1, loc::t("TimedWidgetPause"), true));
    let lap_rows = running
        .blocks
        .iter()
        .find_map(|block| match block {
            FlyoutBlock::LapTable { rows, summary, .. } => Some((rows.clone(), summary.clone())),
            _ => None,
        })
        .expect("LapTable should appear once laps are recorded");
    assert_eq!(lap_rows.0.len(), 2);
    assert_eq!(lap_rows.0[0].0, "2");
    assert_eq!(lap_rows.0[1].0, "1");
    assert!(
        lap_rows.0[1].3,
        "fastest lap (30.10s < 31.40s) should be marked best"
    );
    assert!(
        lap_rows.1.is_some(),
        "lap summary should appear when > 1 lap"
    );
    assert!(live_tick_ms_for_spec(&running).is_some());

    // Paused: elapsed time is kept, primary button reads Resume, and the live tick stops.
    runtime.stopwatch_running = false;
    let paused = runtime.build_stopwatch_spec();
    assert_eq!(
        paused.atmosphere,
        Some(SurfaceAtmosphere::Stopwatch(TimerMood::Paused))
    );
    assert_eq!(buttons(&paused)[0], (1, loc::t("TimedWidgetResume"), true));
    assert_eq!(live_tick_ms_for_spec(&paused), None);
}

#[test]
fn direct_clicks_open_flyout_for_all_flyout_widgets() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    for id in [
        "clock",
        "weather",
        "dayprogress",
        "weekprogress",
        "monthprogress",
        "yearprogress",
        "stats",
        "netspeed",
        "storage",
        "audio",
        "keyboard",
        "twitch",
        "aiusage_claude",
        "aiusage_cursor",
        "dev_github_activity",
        "dev_github_notifications",
        "dev_github_overview",
        "dev_linear",
        "dev_supabase",
        "dev_resend",
        "dev_leetcode",
    ] {
        assert_eq!(
            runtime.handle_direct_click(id, 20.0, 140.0, &mut settings),
            DirectClickOutcome::OpenFlyout,
            "{id} should open its flyout on direct click"
        );
    }
    assert!(widget_has_flyout("battery"));
    assert_eq!(
        runtime.handle_direct_click_with_launcher(
            "battery",
            20.0,
            140.0,
            &mut settings,
            |uri| panic!("unexpected launch {uri}")
        ),
        DirectClickOutcome::OpenFlyout
    );
    assert!(widget_has_flyout("storage"));
    assert_eq!(
        runtime.handle_direct_click_with_launcher(
            "storage",
            20.0,
            140.0,
            &mut settings,
            |uri| panic!("unexpected launch {uri}")
        ),
        DirectClickOutcome::OpenFlyout
    );
    // Bluetooth Battery is flyout-free: its click opens native Bluetooth settings.
    assert!(!widget_has_flyout("bluetoothbattery"));
    let launched_bt = std::cell::RefCell::new(Vec::new());
    assert_eq!(
        runtime.handle_direct_click_with_launcher(
            "bluetoothbattery",
            20.0,
            140.0,
            &mut settings,
            |uri| launched_bt.borrow_mut().push(uri.to_owned()),
        ),
        DirectClickOutcome::Handled,
        "bluetoothbattery body click must not open a flyout"
    );
    assert_eq!(*launched_bt.borrow(), vec!["ms-settings:bluetooth"]);
    // Media is flyout-free: a body click is handled in place.
    assert!(!widget_has_flyout("media"));
    assert_eq!(
        runtime.handle_direct_click("media", 20.0, 244.0, &mut settings),
        DirectClickOutcome::Handled,
        "media body click must not open a flyout"
    );
    // Only the picker and flyout zones are exercised here: the Wi-Fi, Bluetooth
    // and Night light zones reach real OS radio/registry state, and unit tests
    // must never mutate the machine they run on. Their hit-testing is covered by
    // `quick_settings_zone` in the layout tests.
    for (width, wifi, bluetooth, flyout) in
        [(216.0, 54.0, 112.0, 185.0), (177.12, 42.0, 94.0, 157.0)]
    {
        assert_eq!(
            runtime.handle_direct_click("quicksettings", wifi, width, &mut settings),
            DirectClickOutcome::OpenNetworkFlyout(crate::NetworkPickerFocus::Wifi)
        );
        assert_eq!(
            runtime.handle_direct_click("quicksettings", bluetooth, width, &mut settings),
            DirectClickOutcome::OpenNetworkFlyout(crate::NetworkPickerFocus::Bluetooth)
        );
        assert_eq!(
            runtime.handle_direct_click("quicksettings", flyout, width, &mut settings),
            DirectClickOutcome::OpenFlyout
        );
    }
}

#[test]
fn quick_settings_tooltips_follow_the_six_chip_zones() {
    // Regression: the tooltip used the old four-zone order, so the Wi-Fi chevron
    // named Bluetooth, the Bluetooth toggle named Night light and Night light
    // fell through to the widget name.
    let runtime = WidgetRuntime {
        wifi_on: false,
        bluetooth_on: true,
        night_light_on: false,
        ..WidgetRuntime::default()
    };
    let settings = DockSettings::default();
    let tip = |zone: u8| runtime.build_hover_tooltip("quicksettings", Some(zone), &settings);
    assert!(tip(0).starts_with(&loc::t_fmt("RadioWifiStatus", &[""])));
    assert_eq!(tip(1), loc::t("QuickAvailableNetworks"));
    assert!(tip(2).starts_with(&loc::t_fmt("RadioBluetoothStatus", &[""])));
    assert_eq!(tip(3), loc::t("BluetoothDevices"));
    assert!(tip(4).starts_with(&loc::t_fmt("NightLightStatus", &[""])));
    assert_eq!(tip(5), loc::t("QuickSettingsPanel"));
}

#[test]
fn media_and_wireless_flyout_open_paths_are_all_gated_off() {
    // Pure regression: both public open paths bail out at `widget_has_flyout`, so
    // neither Media nor Wireless Battery can open a dock flyout regardless of id casing,
    // alias, or edge anchor.
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    for id in [
        "media",
        "Media",
        "MEDIA",
        "bluetoothbattery",
        "BluetoothBattery",
        "btbattery",
    ] {
        assert!(!widget_has_flyout(id), "{id} must not expose a flyout");
        assert!(
            !runtime.open_widget_flyout_on_edge(
                id,
                0,
                false,
                0,
                0,
                opentaskbar_ui::flyout::FlyoutEdge::Bottom,
                &mut settings,
            ),
            "open_widget_flyout_on_edge must reject {id}"
        );
    }
}

#[test]
fn middle_click_records_lap_when_running_and_resets_when_stopped() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    runtime.stopwatch_running = true;
    runtime.stopwatch_secs = 7;
    runtime.stopwatch_cs = 42;
    assert!(runtime.handle_middle_click("stopwatch", &settings));
    assert_eq!(runtime.stopwatch_laps, vec![(7, 42)]);
    runtime.stopwatch_running = false;
    assert!(runtime.handle_middle_click("stopwatch", &settings));
    assert_eq!(runtime.stopwatch_secs, 0);
    assert_eq!(runtime.stopwatch_cs, 0);
    assert_eq!(runtime.stopwatch_laps, [] as [(u64, u32); 0]);
    assert!(!runtime.handle_middle_click("unknown_widget", &settings));
}

#[test]
fn clock_weekday_redundancy_and_percent_helpers() {
    assert!(clock_weekday_is_redundant("Fri, Nov 27", "Fri"));
    assert!(clock_weekday_is_redundant("Cum, 27 Kas", "cum"));
    assert!(clock_weekday_is_redundant("27.11.2026", ""));
    assert!(!clock_weekday_is_redundant("27.11.2026", "Cum"));
    assert!(!clock_weekday_is_redundant("12月13日", "日"));
    let pct = format_percent(42);
    assert!(pct.contains("42"));
    assert!(pct.contains('%'));
    let dp = day_progress_percent_text(0.5);
    assert!(dp.contains("50"));
}

#[test]
fn wheel_step_uses_five_percent_per_detent() {
    let mut rem = 0;
    assert_eq!(media_ext::volume_from_wheel_step(50, 120, &mut rem, 5), 55);
    assert_eq!(rem, 0);
    assert_eq!(media_ext::volume_from_wheel_step(55, -120, &mut rem, 5), 50);
    assert_eq!(rem, 0);
    // Fractional high-res scroll carries across calls.
    assert_eq!(media_ext::volume_from_wheel_step(50, 60, &mut rem, 5), 50);
    assert_eq!(rem, 60);
    assert_eq!(media_ext::volume_from_wheel_step(50, 60, &mut rem, 5), 55);
    assert_eq!(rem, 0);
}

#[test]
fn audio_wheel_settings_default_on_and_clamp_the_step() {
    let mut settings = DockSettings::default();
    // Wheel volume defaults on; only the canonical extra key switches it off.
    assert!(audio_wheel_volume_enabled(&settings));
    assert_eq!(volume_wheel_step(&settings), 5);
    set_setting(
        &mut settings,
        AUDIO_WHEEL_VOLUME_SETTING,
        serde_json::Value::Bool(false),
    );
    assert!(!audio_wheel_volume_enabled(&settings));
    for (stored, expected) in [(1, 1), (0, 1), (7, 7), (99, VOLUME_WHEEL_STEP_MAX)] {
        set_setting(
            &mut settings,
            VOLUME_WHEEL_STEP_SETTING,
            serde_json::json!(stored),
        );
        assert_eq!(volume_wheel_step(&settings), expected);
    }
}

#[test]
fn ai_usage_ring_changes_ai_chip_spec_and_honors_per_provider_override() {
    let runtime = WidgetRuntime::default();
    {
        let mut guard = runtime.ai_usage.lock().unwrap();
        guard.providers.insert(
            "aiusage_claude".to_owned(),
            telemetry::AiUsageSnapshot {
                windows: vec![
                    telemetry::AiWindowData {
                        label: "5h".to_owned(),
                        used: 0.20,
                        reset_text: "2h 0m".to_owned(),
                        reset_unix_ms: None,
                    },
                    telemetry::AiWindowData {
                        label: "7d".to_owned(),
                        used: 0.80,
                        reset_text: "3d 0h".to_owned(),
                        reset_unix_ms: None,
                    },
                ],
                has_cred: true,
                ..Default::default()
            },
        );
        guard.providers.insert(
            "aiusage_opencode".to_owned(),
            telemetry::AiUsageSnapshot {
                windows: vec![
                    telemetry::AiWindowData {
                        label: "1h".to_owned(),
                        used: 0.15,
                        reset_text: "30m".to_owned(),
                        reset_unix_ms: None,
                    },
                    telemetry::AiWindowData {
                        label: "7d".to_owned(),
                        used: 0.45,
                        reset_text: "4d".to_owned(),
                        reset_unix_ms: None,
                    },
                    telemetry::AiWindowData {
                        label: "30d".to_owned(),
                        used: 0.90,
                        reset_text: "12d".to_owned(),
                        reset_unix_ms: None,
                    },
                ],
                has_cred: true,
                ..Default::default()
            },
        );
    }

    let mut settings = DockSettings {
        ai_usage_ring: AiUsageRing::Session,
        ..Default::default()
    };
    let WidgetChipSpec::AiDual {
        rows: session_rows, ..
    } = runtime.chip_spec("aiusage_claude", &settings, true)
    else {
        panic!("expected AiDual");
    };
    assert_eq!(session_rows[0].0, "5h");

    settings.ai_usage_ring = AiUsageRing::Weekly;
    let WidgetChipSpec::AiDual {
        rows: weekly_rows, ..
    } = runtime.chip_spec("aiusage_claude", &settings, true)
    else {
        panic!("expected AiDual");
    };
    assert_eq!(weekly_rows[0].0, "7d");

    settings.ai_usage_ring = AiUsageRing::Highest;
    let WidgetChipSpec::AiOpenCode {
        columns: highest_cols,
    } = runtime.chip_spec("aiusage_opencode", &settings, true)
    else {
        panic!("expected AiOpenCode");
    };
    assert_eq!(highest_cols[0].0, "30d");

    // Per-provider override in settings.extra["AiUsageRingOverrides"] wins over global.
    settings.extra.insert(
        "AiUsageRingOverrides".to_owned(),
        serde_json::json!({ "aiusage_claude": "Session" }),
    );
    assert_eq!(
        resolved_ai_usage_ring(&settings, "aiusage_claude"),
        AiUsageRing::Session
    );
    let WidgetChipSpec::AiDual {
        rows: overridden_rows,
        ..
    } = runtime.chip_spec("aiusage_claude", &settings, true)
    else {
        panic!("expected AiDual");
    };
    assert_eq!(overridden_rows[0].0, "5h");
}

#[test]
fn widget_chip_uses_active_theme_data_colors() {
    if !std::env::args().any(|arg| arg == "--exact") {
        let executable = std::env::current_exe().expect("test executable path");
        let output = std::process::Command::new(executable)
            .args([
                "--exact",
                "tests::widget_chip_uses_active_theme_data_colors",
            ])
            .output()
            .expect("run isolated theme test");
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("1 passed; 0 failed"),
            "isolated theme test failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    use opentaskbar_design::tokens::{Rgba, TokenMap, TokenValue};

    let mut overrides = TokenMap::new();
    // The Sticky Notes chip paints its icon with `pal.warning`, which is
    // overridden by the authored `WidgetWarning` token.
    overrides.insert(
        "WidgetWarning".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(17, 85, 119)),
    );
    opentaskbar_design::theme::apply_token_overrides(overrides);
    let runtime = WidgetRuntime::default();
    let WidgetChipSpec::Simple { icon_color, .. } =
        runtime.chip_spec("stickynotes", &DockSettings::default(), true)
    else {
        panic!("expected a simple chip");
    };
    assert_eq!(icon_color, (17, 85, 119));
}

#[test]
fn ai_quota_missing_window_is_distinct_from_zero_usage() {
    let runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let WidgetChipSpec::AiDual { rows, .. } = runtime.chip_spec("aiusage_claude", &settings, true)
    else {
        panic!("expected AiDual");
    };
    assert!(rows.iter().all(|row| row.1.is_none()));
    let WidgetChipSpec::AiOpenCode { columns } =
        runtime.chip_spec("aiusage_opencode", &settings, true)
    else {
        panic!("expected AiOpenCode");
    };
    assert!(columns.iter().all(|column| column.2.is_none()));
    assert!(matches!(
        runtime.chip_spec("aiusage_copilot", &settings, true),
        WidgetChipSpec::AiCopilot { used: None, .. }
    ));

    {
        let mut cache = runtime.ai_usage.lock().expect("AI cache lock");
        cache.providers.insert(
            "aiusage_claude".to_owned(),
            telemetry::AiUsageSnapshot {
                windows: vec![telemetry::AiWindowData {
                    label: "5h".to_owned(),
                    used: 0.0,
                    reset_text: "2h".to_owned(),
                    reset_unix_ms: None,
                }],
                ..Default::default()
            },
        );
    }
    let WidgetChipSpec::AiDual { rows, .. } = runtime.chip_spec("aiusage_claude", &settings, true)
    else {
        panic!("expected AiDual");
    };
    assert_eq!(
        rows.iter().find(|row| row.0 == "5h").map(|row| row.1),
        Some(Some(0.0))
    );
    assert_eq!(
        rows.iter().find(|row| row.0 == "7d").map(|row| row.1),
        Some(None)
    );
}

#[test]
fn network_chip_uses_shared_scale_and_preserves_zero() {
    let mut runtime = WidgetRuntime::default();
    runtime.net.rx_bps = Some(0);
    runtime.net.tx_bps = Some(32_768);
    runtime.net_down_history = VecDeque::from([0, 65_536]);
    runtime.net_up_history = VecDeque::from([32_768, 0]);
    let spec = runtime.chip_spec("netspeed", &DockSettings::default(), true);
    let WidgetChipSpec::NetSpeed {
        down_history,
        up_history,
        ..
    } = spec
    else {
        panic!("expected network speed chip");
    };
    assert_eq!(down_history, vec![0.0, 1.0]);
    assert_eq!(up_history, vec![0.5, 0.0]);
    assert_eq!(network_speed_text(None), loc::t("SystemDataUnavailable"));
    assert_eq!(network_speed_text(Some(0)), telemetry::format_speed(0));
}

#[test]
fn battery_wave_obeys_focus_and_animation_settings() {
    let runtime = WidgetRuntime {
        battery_charging: true,
        ..Default::default()
    };
    let mut settings = DockSettings::default();
    settings.set_widget_enabled("battery", true);
    let elapsed = Duration::from_millis(670);
    assert!(runtime.needs_animation_tick_with_os(&settings, true));
    assert!(battery_wave_phase_with_os(&settings, true, true, elapsed, true) > 0.0);
    assert_eq!(
        battery_wave_phase_with_os(&settings, false, true, elapsed, true),
        0.0
    );
    assert_eq!(
        battery_wave_phase_with_os(&settings, true, false, elapsed, true),
        0.0
    );

    // OS reduced motion suppresses the charging wave deterministically.
    assert!(!runtime.needs_animation_tick_with_os(&settings, false));
    assert_eq!(
        battery_wave_phase_with_os(&settings, true, true, elapsed, false),
        0.0
    );

    settings.focus_mode = true;
    assert!(!runtime.needs_animation_tick_with_os(&settings, true));
    assert_eq!(
        battery_wave_phase_with_os(&settings, true, true, elapsed, true),
        0.0
    );

    settings.focus_mode = false;
    settings.animations_enabled = false;
    assert!(!runtime.needs_animation_tick_with_os(&settings, true));
    assert_eq!(
        battery_wave_phase_with_os(&settings, true, true, elapsed, true),
        0.0
    );
}

#[test]
fn per_widget_density_drives_weather_and_storage_compact_widths() {
    let mut runtime = WidgetRuntime {
        poll_snapshot: WidgetPollSnapshot::with_samples(
            vec![
                telemetry::DriveSpace {
                    letter: 'C',
                    free_gb: 100.0,
                    total_gb: 500.0,
                },
                telemetry::DriveSpace {
                    letter: 'D',
                    free_gb: 200.0,
                    total_gb: 1000.0,
                },
            ],
            "EN".to_owned(),
            Instant::now(),
        ),
        ..Default::default()
    };
    // The fixture models two fixed drives even on hosts without a D: drive.
    runtime.poll_snapshot.fixed_ready_drives = runtime.poll_snapshot.drives.clone();
    let mut settings = DockSettings::default();
    assert_eq!(
        runtime.widget_width_dips_with_settings("weather", &settings),
        196.0
    );
    let full_storage = runtime.widget_width_dips_with_settings("storage", &settings);
    settings
        .widget_density_overrides
        .insert("weather".to_owned(), WidgetDensityMode::Compact);
    settings
        .widget_density_overrides
        .insert("storage".to_owned(), WidgetDensityMode::Compact);
    assert_eq!(
        runtime.widget_width_dips_with_settings("weather", &settings),
        120.0
    );
    assert!(runtime.widget_width_dips_with_settings("storage", &settings) < full_storage);
    let WidgetChipSpec::Storage { drives } = runtime.chip_spec("storage", &settings, true) else {
        panic!("expected Storage chip");
    };
    assert_eq!(
        drives,
        [
            ("C:".to_owned(), String::new()),
            ("D:".to_owned(), String::new())
        ]
    );

    settings
        .extra
        .insert("StorageCompactMode".to_owned(), serde_json::json!(true));
    let WidgetChipSpec::Storage { drives } = runtime.chip_spec("storage", &settings, true) else {
        panic!("expected Storage chip");
    };
    assert_eq!(drives.len(), 1);
    assert_eq!(drives[0].0, "C:");
}

#[test]
fn screenshot_chip_tooltips_match_dispatched_capture_modes() {
    use widget_screenshot::*;
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let spec = runtime.chip_spec("screenshot", &settings, true);
    assert!(matches!(spec, WidgetChipSpec::Screenshot { .. }));
    let lines = spec.details_lines();
    assert_eq!(lines.len(), 1);
    for (x, label, action) in [
        (12.0, "ScreenshotModeRegion", SCREENSHOT_ACTION_SNIP),
        (52.0, "ScreenshotModeWindow", SCREENSHOT_ACTION_WINDOW),
        (92.0, "ScreenshotModeFullscreen", SCREENSHOT_ACTION_INSTANT),
    ] {
        let zone = screenshot_chip_zone(x, 104.0);
        assert_eq!(
            runtime.hover_tooltip("screenshot", Some(zone), &settings),
            loc::t(label)
        );
        assert!(capture_chip_zone(x, 104.0, |command| {
            assert_eq!(command, action);
            true
        }));
    }
    assert_eq!(
        runtime.hover_tooltip("screenshot", None, &settings),
        loc::t("WidgetScreenshot")
    );
}

#[test]
fn widget_width_applies_density_without_preview_floor() {
    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    let full = runtime.widget_width_dips_for_density(
        "keyboard",
        &settings,
        opentaskbar_core::settings::widget_density_for(&settings, "keyboard"),
    );
    assert_eq!(full, 60.0);
    settings
        .widget_density_overrides
        .insert("keyboard".to_owned(), WidgetDensityMode::Compact);
    let compact = runtime.widget_width_dips_for_density(
        "keyboard",
        &settings,
        opentaskbar_core::settings::widget_density_for(&settings, "keyboard"),
    );
    assert!((compact - 49.2).abs() < 0.001);
}

#[test]
fn weather_icon_only_switch_is_independent_of_density() {
    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    for (density_mode, normal_width) in [
        (WidgetDensityMode::Full, 196.0),
        (WidgetDensityMode::Compact, 120.0),
    ] {
        settings.global_widget_density = density_mode;
        let density = opentaskbar_core::settings::widget_density_for(&settings, "weather");
        for (icon_only, expected) in [(false, normal_width), (true, 90.0), (false, normal_width)] {
            set_setting(
                &mut settings,
                "WeatherCompactMode",
                serde_json::json!(icon_only),
            );
            assert_eq!(
                runtime.widget_width_dips_for_density("weather", &settings, density),
                expected
            );
            assert!(matches!(
                runtime.chip_spec("weather", &settings, true),
                WidgetChipSpec::Weather { icon_only: actual, .. } if actual == icon_only
            ));
        }
    }
}

#[test]
fn semantic_compact_widgets_do_not_double_compact_under_compact_density() {
    let runtime = WidgetRuntime::default();
    let settings = DockSettings {
        global_widget_density: WidgetDensityMode::Compact,
        ..Default::default()
    };

    for (id, expected) in [
        ("weather", 120.0_f32),
        ("prayer", 90.0_f32),
        ("netspeed", 88.0_f32),
    ] {
        let density = opentaskbar_core::settings::widget_density_for(&settings, id);
        let width = runtime.widget_width_dips_for_density(id, &settings, density);
        assert!(
            (width - expected).abs() < 0.001,
            "{id} should keep semantic compact width {expected}, got {width}"
        );
    }

    // Storage returns its semantic compact width without multiplying by 0.82 again.
    let storage_base = runtime.widget_width_dips_with_settings("storage", &settings);
    let storage_density = opentaskbar_core::settings::widget_density_for(&settings, "storage");
    let storage_width =
        runtime.widget_width_dips_for_density("storage", &settings, storage_density);
    assert!((storage_width - storage_base).abs() < 0.001);
}

#[test]
fn island_detail_spec_covers_builtin_catalog_widgets_with_localized_titles() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let builtins: Vec<&str> = registry::BUILTINS
        .iter()
        .filter(|widget| widget.catalog)
        .map(|widget| widget.id)
        .collect();
    for id in builtins {
        let spec = runtime.island_detail_spec(id, &settings);
        assert_eq!(spec.widget_id, id);
        assert!(!spec.title.trim().is_empty(), "empty title for {id}");
        assert!(
            !spec.title.starts_with("aiusage_"),
            "title for {id} must be localized, got {}",
            spec.title
        );
        if id == "media" {
            assert_eq!(
                spec.actions.len(),
                3,
                "media must expose 3 transport actions"
            );
        } else if id == "prayer" {
            assert_eq!(
                spec.actions.len(),
                1,
                "prayer must expose 1 primary action (Choose a city / Refresh)"
            );
        } else if island_quotes::is_quote_page(id) {
            assert!(
                runtime
                    .island_quotes(id, &settings)
                    .is_some_and(|(_, rows)| !rows.is_empty())
            );
        } else if matches!(
            id,
            "email" | "todo" | "filedrop" | "keyboard" | "screenshot"
        ) {
            assert!(
                !spec.actions.is_empty(),
                "pack7 detail actions must not be empty for {id}"
            );
        } else if let Some(empty) = &spec.empty {
            assert!(
                !empty.message.is_empty(),
                "empty state without text for {id}"
            );
        } else {
            assert!(!spec.rows.is_empty(), "rows must not be empty for {id}");
        }
        let max_rows = if id == "prayer" { 6 } else { 4 };
        assert!(spec.rows.len() <= max_rows, "too many rows for {id}");
        let max_actions = if matches!(
            id,
            "email" | "todo" | "filedrop" | "keyboard" | "screenshot"
        ) {
            10
        } else {
            3
        };
        assert!(
            spec.actions.len() <= max_actions,
            "too many actions for {id}"
        );
        assert_eq!(spec.has_full_flyout, widget_has_flyout(id));
    }

    // Verify quick actions mutate timer state cleanly.
    assert!(runtime.handle_island_detail_action("stopwatch", "toggle", &settings));
    assert!(runtime.stopwatch_running);
    assert!(runtime.handle_island_detail_action("stopwatch", "lap", &settings));
    assert_eq!(runtime.stopwatch_laps.len(), 1);
    assert!(runtime.handle_island_detail_action("stopwatch", "reset", &settings));
    assert!(!runtime.stopwatch_running);
    assert_eq!(runtime.stopwatch_laps, [] as [(u64, u32); 0]);
    assert!(runtime.handle_island_detail_action("githubactivity", "refresh", &settings));
    assert!(runtime.handle_island_detail_action("email", "refresh", &settings));

    let prev_cd = runtime.countdown_remaining_secs;
    assert!(runtime.handle_island_detail_action("countdown", "add_1m", &settings));
    assert_eq!(runtime.countdown_remaining_secs, prev_cd + 60);
}

#[test]
fn lazy_subsystems_stay_unallocated_until_enabled_and_drop_when_disabled() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    assert_eq!(runtime.lazy_subsystems_allocated(), 0);
    runtime.tick(&settings);
    assert_eq!(runtime.lazy_subsystems_allocated(), 0);

    settings.set_media_lyrics_enabled(true);
    runtime.tick(&settings);
    assert_eq!(runtime.lazy_subsystems_allocated(), 1);
    settings.set_media_lyrics_enabled(false);
    runtime.tick(&settings);
    assert_eq!(runtime.lazy_subsystems_allocated(), 0);
}

#[test]
fn app_groups_flyout_renders_group_headers_member_rows_and_icons() {
    let groups = vec![
        DockAppGroup {
            id: "g1".to_owned(),
            name: "tarayıcı".to_owned(),
            executable_paths: vec![
                r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_owned(),
                r"C:\Program Files\LibreWolf\LibreWolf.exe".to_owned(),
            ],
        },
        DockAppGroup {
            id: "g2".to_owned(),
            name: "Dev".to_owned(),
            executable_paths: vec![r"C:\Tools\Code.exe".to_owned()],
        },
    ];
    let running = vec![opentaskbar_shell::tracker::RunningWindow {
        hwnd: 42,
        pid: 100,
        title: "Chrome".to_owned(),
        exe_path: r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_owned(),
        aumid: String::new(),
        is_foreground: false,
    }];
    let sample_icon = |path: &str| {
        Some(FlyoutIcon {
            width: 32,
            height: 32,
            bgra: vec![u8::try_from(path.len()).unwrap_or(1); 32 * 32 * 4],
        })
    };

    let (spec, actions) = build_app_groups_flyout_spec(&groups, &running, true, sample_icon);
    assert_eq!(spec.width_dips, 316.0);
    assert_eq!(
        actions,
        vec![
            GroupFlyoutAction::LaunchGroup(0),
            GroupFlyoutAction::LaunchMember(groups[0].executable_paths[0].clone()),
            GroupFlyoutAction::LaunchMember(groups[0].executable_paths[1].clone()),
            GroupFlyoutAction::LaunchGroup(1),
            GroupFlyoutAction::LaunchMember(groups[1].executable_paths[0].clone()),
        ]
    );
    assert!(matches!(
        &spec.blocks[0],
        FlyoutBlock::StatusHeader {
            title,
            action_id: Some(100),
            action_label: Some(_),
            ..
        } if title == "tarayıcı"
    ));
    assert!(matches!(
        &spec.blocks[1],
        FlyoutBlock::ActionRow {
            id: 101,
            title,
            badge: Some(_),
            icon: Some(_),
            ..
        } if title == "Chrome"
    ));
    assert!(matches!(
        &spec.blocks[2],
        FlyoutBlock::ActionRow {
            id: 102,
            title,
            badge: None,
            icon: Some(_),
            ..
        } if title == "LibreWolf"
    ));
    assert!(matches!(&spec.blocks[3], FlyoutBlock::Separator));
    assert!(matches!(
        &spec.blocks[4],
        FlyoutBlock::StatusHeader {
            title,
            action_id: Some(103),
            action_label: Some(_),
            ..
        } if title == "Dev"
    ));
    assert!(matches!(
        &spec.blocks[5],
        FlyoutBlock::ActionRow {
            id: 104,
            title,
            badge: None,
            icon: Some(_),
            ..
        } if title == "Code"
    ));
}

#[test]
fn app_groups_flyout_handles_empty_groups_cleanly() {
    let (spec, actions) = build_app_groups_flyout_spec(&[], &[], false, |_| None);
    assert_eq!(spec.width_dips, 316.0);
    assert_eq!(actions, [] as [GroupFlyoutAction; 0]);
    assert_eq!(spec.blocks.len(), 1);
    assert!(matches!(&spec.blocks[0], FlyoutBlock::Note(_)));
}

#[test]
fn clock_and_weather_atmospheres_reach_chips_and_flyout_specs() {
    use opentaskbar_ui::atmosphere::SurfaceAtmosphere;
    let runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    assert!(matches!(
        runtime.chip_spec("clock", &settings, true).atmosphere(),
        Some(SurfaceAtmosphere::Clock(_))
    ));
    assert!(matches!(
        WidgetRuntime::build_calendar_spec(
            2026,
            12,
            None,
            flyout::CalendarView::Days,
            &reminders::ReminderBook::default(),
            None,
            &settings,
        )
        .atmosphere,
        Some(SurfaceAtmosphere::Clock(_))
    ));
    assert_eq!(
        runtime.prayer_flyout_for("prayer", &settings).atmosphere,
        runtime
            .prayer_period(&settings)
            .map(SurfaceAtmosphere::Prayer)
    );
    let mut cache = runtime.weather.lock().expect("weather fixture");
    *cache = telemetry::WeatherCache::default();
    assert!(
        WidgetRuntime::weather_spec(&cache, &settings, false)
            .atmosphere
            .is_none()
    );
    drop(cache);
    assert!(
        runtime
            .chip_spec("weather", &settings, false)
            .atmosphere()
            .is_none()
    );
    let mut cache = runtime.weather.lock().expect("weather fixture");
    cache.temp_c = "15".to_owned();
    cache.kind = WeatherKind::Rain;
    assert!(matches!(
        WidgetRuntime::weather_spec(&cache, &settings, false).atmosphere,
        Some(SurfaceAtmosphere::Weather(WeatherKind::Rain, _))
    ));
    drop(cache);
    assert!(matches!(
        runtime.chip_spec("weather", &settings, false).atmosphere(),
        Some(SurfaceAtmosphere::Weather(WeatherKind::Rain, _))
    ));
}

#[test]
fn sky_motif_requires_space_after_measured_localized_content() {
    use opentaskbar_core::settings::{ClockDateLayout, ClockDateStyle};
    use opentaskbar_ui::chip_spec::{ChipChrome, chip_motif_fits};
    let mut settings = DockSettings::default();
    // Widths come from the same layout settings as the live chip. The measured
    // content end includes the clock glyph, time and any date or weekday column.
    for seconds in [false, true] {
        settings.clock_show_seconds = seconds;
        for style in [ClockDateStyle::Hidden, ClockDateStyle::DayAndShortDate] {
            settings.date_style = style;
            for layout in [
                ClockDateLayout::Beside,
                ClockDateLayout::DateFirst,
                ClockDateLayout::Below,
            ] {
                settings.clock_date_layout = layout;
                let width = clock_width_dips(&settings);
                assert!(!chip_motif_fits(width, width - 35.0, ChipChrome::Card));
                assert_eq!(
                    chip_motif_fits(width, width - 36.0, ChipChrome::Card),
                    width >= 120.0
                );
                assert!(!chip_motif_fits(width, 0.0, ChipChrome::Bare));
            }
        }
    }
    for compact in [false, true] {
        let width = weather_width_dips(compact);
        assert!(chip_motif_fits(width, width - 36.0, ChipChrome::Card));
        assert!(!chip_motif_fits(width, width - 35.0, ChipChrome::Card));
        assert!(!chip_motif_fits(width, 0.0, ChipChrome::Bare));
    }
}

fn currency_fixture(base: &str, quote: &str, rate: f64) -> telemetry::CurrencyCache {
    let mut cache = telemetry::CurrencyCache::default();
    cache.base = base.to_owned();
    cache.quote = quote.to_owned();
    cache.status = telemetry::CurrencyStatus::Available;
    cache.snapshot = Some(telemetry::CurrencyQuoteSnapshot {
        base: base.to_owned(),
        quote: quote.to_owned(),
        published_on: "2026-06-03".to_owned(),
        latest_reference_date: "2026-06-03".to_owned(),
        retrieved_at_unix_ms: 0,
        rate,
        change_percent: Some(7.5),
        history: vec![
            telemetry::CurrencyRatePoint {
                date: "2026-06-01".to_owned(),
                value: Some(40.0),
            },
            telemetry::CurrencyRatePoint {
                date: "2026-06-02".to_owned(),
                value: None,
            },
            telemetry::CurrencyRatePoint {
                date: "2026-06-03".to_owned(),
                value: Some(rate),
            },
        ],
        eur_to_quote: Some(51.6),
        gbp_to_quote: Some(34.4),
    });
    cache
}

#[test]
fn currency_snapshot_is_shared_by_chip_and_island() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let mut cache = currency_fixture("USD", "TRY", 43.0);
    *runtime.currency.lock().expect("currency cache fixture") = cache.clone();

    let display = currency_display(&cache, &settings);
    assert_eq!(display.pair, "USD/TRY");
    assert!(display.rate.is_some());
    assert!(display.change.is_some());

    assert!(matches!(
        runtime.chip_spec("currency", &settings, false),
        WidgetChipSpec::Currency {
            rate: Some(_),
            change: Some(_),
            ..
        }
    ));
    let (spec, rows) = runtime
        .island_quotes("currency", &settings)
        .expect("currency quotes");
    assert_eq!(rows[0].price, display.rate.as_deref().unwrap_or(""));
    assert_eq!(rows.len(), 3);
    assert_eq!(spec.headline, "4300.00 TRY");
    assert_eq!(spec.actions[1].label, "USD");
    runtime.converter_base = 1;
    runtime.converter_amount = 2.0;
    let (spec, _) = runtime
        .island_quotes("currency", &settings)
        .expect("converted EUR");
    assert_eq!(spec.headline, "103.20 TRY");

    cache.status = telemetry::CurrencyStatus::Stale;
    *runtime
        .currency
        .lock()
        .expect("stale currency cache fixture") = cache.clone();
    let stale_display = currency_display(&cache, &settings);
    assert!(stale_display.stale);
    assert!(matches!(
        runtime.chip_spec("currency", &settings, false),
        WidgetChipSpec::Currency { stale: true, .. }
    ));
}

#[test]
fn currency_instances_resolve_to_the_currency_widget() {
    assert_eq!(canonical_widget_id("currency:EUR-TRY"), "currency");
    assert_eq!(canonical_widget_id("Currency:usd-jpy"), "currency");
    assert_eq!(
        descriptor_for("currency:EUR-TRY").map(|w| w.id),
        Some("currency")
    );
    // Malformed instance IDs stay unknown instead of aliasing the widget.
    assert_eq!(canonical_widget_id("currency:EUR-EUR"), "currency:EUR-EUR");
}

#[test]
fn currency_instances_read_independent_pairs_and_caches() {
    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    settings.set_currency_extra_pairs(&[("EUR".to_owned(), "TRY".to_owned())]);
    assert_eq!(
        settings.currency_instance_ids(),
        ["currency", "currency:EUR-TRY"]
    );

    *runtime.currency.lock().expect("primary cache") = currency_fixture("USD", "TRY", 43.0);
    *runtime
        .currency_cache_for("currency:EUR-TRY")
        .lock()
        .expect("instance cache") = currency_fixture("EUR", "TRY", 51.6);

    let primary = runtime.chip_spec("currency", &settings, false);
    let extra = runtime.chip_spec("currency:EUR-TRY", &settings, false);
    let pair_of = |spec: &WidgetChipSpec| match spec {
        WidgetChipSpec::Currency { pair, rate, .. } => (pair.clone(), rate.clone()),
        other => panic!("not a currency chip: {other:?}"),
    };
    let (primary_pair, primary_rate) = pair_of(&primary);
    let (extra_pair, extra_rate) = pair_of(&extra);
    assert_eq!(primary_pair, "USD/TRY");
    assert_eq!(extra_pair, "EUR/TRY");
    assert_ne!(primary_rate, extra_rate);
    assert!(
        runtime
            .build_hover_tooltip("currency:EUR-TRY", None, &settings)
            .starts_with("EUR/TRY")
    );
    assert!(
        runtime
            .build_hover_tooltip("currency", None, &settings)
            .starts_with("USD/TRY")
    );

    // A pair without data yet still names its own pair, not "invalid".
    let pending = runtime.chip_spec("currency:GBP-TRY", &settings, false);
    assert_eq!(pair_of(&pending).0, "GBP/TRY");
}

#[test]
fn dock_expands_one_currency_chip_per_configured_pair() {
    let mut settings = DockSettings::default();
    let currency = descriptor_for("currency").expect("currency descriptor");
    let clock = descriptor_for("clock").expect("clock descriptor");
    let ids = |settings: &DockSettings| {
        registry::expand_widget_instances(vec![clock, currency, clock], settings)
            .iter()
            .map(|w| w.id)
            .collect::<Vec<_>>()
    };
    // A file without additional pairs keeps exactly one Currency chip.
    assert_eq!(ids(&settings), ["clock", "currency", "clock"]);

    settings.set_currency_extra_pairs(&[
        ("EUR".to_owned(), "TRY".to_owned()),
        ("GBP".to_owned(), "TRY".to_owned()),
    ]);
    assert_eq!(
        ids(&settings),
        [
            "clock",
            "currency",
            "currency:EUR-TRY",
            "currency:GBP-TRY",
            "clock"
        ]
    );
    let instance = registry::expand_widget_instances(vec![currency], &settings)[1];
    assert!(!instance.catalog, "instances never add catalog cards");
    assert!(instance.has_flyout);
    // Interned: the same pair always yields the same descriptor.
    assert!(std::ptr::eq(
        instance,
        registry::expand_widget_instances(vec![currency], &settings)[1]
    ));
}

#[test]
fn dock_expands_one_worldclock_chip_per_configured_city() {
    let mut settings = DockSettings::default();
    let worldclock = descriptor_for("worldclock").expect("worldclock descriptor");
    let clock = descriptor_for("clock").expect("clock descriptor");
    let ids = |settings: &DockSettings| {
        registry::expand_widget_instances(vec![clock, worldclock], settings)
            .iter()
            .map(|w| w.id)
            .collect::<Vec<_>>()
    };
    // No picked watchlist: exactly one World Clock chip (the cycling default).
    assert_eq!(ids(&settings), ["clock", "worldclock"]);

    settings.worldclock_cities = vec![
        "istanbul".to_owned(),
        "tokyo".to_owned(),
        "london".to_owned(),
    ];
    assert_eq!(
        ids(&settings),
        [
            "clock",
            "worldclock",
            "worldclock@tokyo",
            "worldclock@london"
        ]
    );
    let instance = registry::expand_widget_instances(vec![worldclock], &settings)[1];
    assert!(!instance.catalog, "instances never add catalog cards");
    assert_eq!(
        island_productivity::split_instance(instance.id),
        ("worldclock", Some("tokyo"))
    );
    assert_eq!(canonical_widget_id(instance.id), "worldclock");
    // Interned: the same city always yields the same descriptor.
    assert!(std::ptr::eq(
        instance,
        registry::expand_widget_instances(vec![worldclock], &settings)[1]
    ));
}

#[test]
fn dock_expands_one_email_chip_per_connected_account() {
    let email = descriptor_for("email").expect("email descriptor");
    let clock = descriptor_for("clock").expect("clock descriptor");
    let ids = |count: usize| {
        registry::expand_email_dock_instances(vec![clock, email], count)
            .iter()
            .map(|w| w.id)
            .collect::<Vec<_>>()
    };
    // 0 or 1 account keeps the plain chip unchanged.
    assert_eq!(ids(0), ["clock", "email"]);
    assert_eq!(ids(1), ["clock", "email"]);
    // More than one replaces it at its order position, interned.
    assert_eq!(ids(3), ["clock", "email:0", "email:1", "email:2"]);
    let first = registry::expand_email_dock_instances(vec![email], 2)[0];
    let again = registry::expand_email_dock_instances(vec![email], 2)[0];
    assert!(std::ptr::eq(first, again), "email instances are interned");
    assert!(!first.catalog, "instances never add catalog cards");
    assert_eq!(canonical_widget_id(first.id), "email");
}

#[test]
fn dock_expands_one_gitstatus_and_githubactivity_chip_per_extra_instance() {
    let mut settings = DockSettings::default();
    let gitstatus = descriptor_for("gitstatus").expect("gitstatus descriptor");
    let githubactivity = descriptor_for("githubactivity").expect("githubactivity descriptor");
    let expanded = |settings: &DockSettings| {
        registry::expand_widget_instances(vec![gitstatus, githubactivity], settings)
            .iter()
            .map(|w| w.id)
            .collect::<Vec<_>>()
    };

    // No extras: exactly the two primary chips (unchanged old behavior).
    assert_eq!(expanded(&settings), ["gitstatus", "githubactivity"]);

    settings.set_git_status_extra_repo_paths(vec![
        "D:\\repos\\one".to_owned(),
        "D:\\repos\\two".to_owned(),
    ]);
    settings.set_github_activity_extra_usernames(vec!["octocat".to_owned()]);
    assert_eq!(
        expanded(&settings),
        [
            "gitstatus",
            "gitstatus:1",
            "gitstatus:2",
            "githubactivity",
            "githubactivity:1"
        ]
    );
    for (id, expected_index) in [("gitstatus:1", 1_usize), ("gitstatus:2", 2_usize)] {
        let instance = registry::expand_widget_instances(vec![gitstatus], &settings)
            .into_iter()
            .find(|w| w.id == id)
            .expect("instance descriptor");
        assert!(!instance.catalog, "instances never add catalog cards");
        assert_eq!(canonical_widget_id(id), "gitstatus");
        assert_eq!(git_status_instance_index(id), Some(expected_index));
    }
    assert_eq!(git_status_instance_index("gitstatus"), Some(0));
    assert_eq!(canonical_widget_id("githubactivity:1"), "githubactivity");
    assert_eq!(github_activity_instance_index("githubactivity:1"), Some(1));
    assert_eq!(github_activity_instance_index("githubactivity"), Some(0));
    // Interned: the same instance always yields the same descriptor.
    assert!(std::ptr::eq(
        registry::expand_widget_instances(vec![gitstatus], &settings)[1],
        registry::expand_widget_instances(vec![gitstatus], &settings)[1]
    ));
}

#[test]
fn git_instance_chips_render_from_seeded_snapshots() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    settings.set_git_status_repo_path("D:\\repos\\main".to_owned());
    settings.set_git_status_extra_repo_paths(vec!["D:\\repos\\extra".to_owned()]);
    settings.set_github_activity_extra_usernames(vec!["octocat".to_owned()]);

    // Seed the extra caches directly: no live git/GitHub polling in unit tests.
    let git_extra =
        std::sync::Arc::new(std::sync::Mutex::new(telemetry::GitStatusCache::default()));
    {
        let mut guard = git_extra.lock().unwrap();
        guard.snapshot = Some(telemetry::GitStatusSnapshot {
            repository_name: "extra".to_owned(),
            branch: Some("feature".to_owned()),
            ahead: Some(1),
            behind: Some(0),
            changed_files: 3,
            last_commit: None,
            retrieved_at_unix: 0,
        });
        guard.state = telemetry::GitStatusState::Available;
    }
    runtime.git_status_extra = vec![git_extra];
    let gh_extra = std::sync::Arc::new(std::sync::Mutex::new(
        telemetry::GitHubActivityCache::default(),
    ));
    {
        let mut guard = gh_extra.lock().unwrap();
        guard.snapshot = Some(telemetry::GitHubActivitySnapshot {
            repository: "octocat".to_owned(),
            account_login: "octocat".to_owned(),
            open_pull_requests: 7,
            open_issues: 2,
            reviews_requested: 1,
            pull_requests: Vec::new(),
            issues: Vec::new(),
            reviews: Vec::new(),
            latest_workflow: None,
            retrieved_at_unix: 0,
        });
        guard.state = telemetry::GitHubActivityState::Available;
    }
    runtime.github_activity_extra = vec![gh_extra];

    let spec = runtime.chip_spec("gitstatus:1", &settings, true);
    let WidgetChipSpec::IslandDevPill {
        primary, secondary, ..
    } = &spec
    else {
        panic!("expected IslandDevPill for gitstatus:1, got {spec:?}");
    };
    assert_eq!(primary, "feature");
    assert!(
        secondary.as_deref().is_some_and(|text| text.contains('3')),
        "{secondary:?}"
    );
    assert!(
        runtime
            .build_hover_tooltip("gitstatus:1", None, &settings)
            .starts_with("feature ·")
    );

    let spec = runtime.chip_spec("githubactivity:1", &settings, true);
    assert!(
        matches!(
            spec,
            WidgetChipSpec::GitHubPrIssues {
                ref prs,
                ref issues,
                available: true,
                issues_muted: false,
            } if prs == "7" && issues == "2"
        ),
        "expected GitHubPrIssues for githubactivity:1, got {spec:?}"
    );
    assert!(
        runtime
            .build_hover_tooltip("githubactivity:1", None, &settings)
            .starts_with("octocat ·")
    );

    if let Ok(mut guard) = runtime.github_activity.lock() {
        guard.snapshot = Some(telemetry::GitHubActivitySnapshot {
            repository: "owner/repo".to_owned(),
            account_login: "octocat".to_owned(),
            open_pull_requests: 0,
            open_issues: 0,
            reviews_requested: 0,
            latest_workflow: None,
            pull_requests: Vec::new(),
            issues: Vec::new(),
            reviews: Vec::new(),
            retrieved_at_unix: 0,
        });
        guard.state = telemetry::GitHubActivityState::Available;
    }
    let zero_spec = runtime.chip_spec("githubactivity", &settings, true);
    assert!(matches!(
        zero_spec,
        WidgetChipSpec::GitHubPrIssues {
            ref prs,
            ref issues,
            available: true,
            issues_muted: false,
        } if prs == "0" && issues == "0"
    ));

    let zero_pill = runtime.island_chip_spec("githubactivity", &settings, true);
    assert!(matches!(
        zero_pill,
        WidgetChipSpec::IslandDevPill {
            icon: IslandDevIcon::PullRequest,
            ref primary,
            secondary: Some(ref issues),
            secondary_icon: Some(IslandDevIcon::Issue),
            ..
        } if primary == "0" && issues == "0"
    ));

    // Flyout specs are built from the same per-instance snapshot.
    let git_spec = runtime.git_status_spec(
        &runtime.git_status_display_for_id("gitstatus:1"),
        &settings,
        true,
    );
    assert!(
        format!("{:?}", git_spec.blocks).contains("feature"),
        "gitstatus:1 flyout must show its own branch"
    );
}
#[test]
fn dock_expands_one_weather_and_prayer_chip_per_extra_location() {
    let mut settings = DockSettings::default();
    let weather = descriptor_for("weather").expect("weather descriptor");
    let prayer = descriptor_for("prayer").expect("prayer descriptor");
    let ids = |settings: &DockSettings| {
        registry::expand_widget_instances(vec![weather, prayer], settings)
            .iter()
            .map(|w| w.id)
            .collect::<Vec<_>>()
    };
    // No extras: byte-identical legacy single chips.
    assert_eq!(ids(&settings), ["weather", "prayer"]);

    settings.weather_city = "Istanbul".to_owned();
    settings.set_weather_extra_cities(&["Ankara".to_owned(), "New York".to_owned()]);
    settings.prayer_country = "TR".to_owned();
    settings.prayer_city = "Istanbul".to_owned();
    settings.set_prayer_extra_locations(&[("DE".to_owned(), "Berlin".to_owned())]);
    assert_eq!(
        ids(&settings),
        [
            "weather",
            "weather@ankara",
            "weather@new_york",
            "prayer",
            "prayer@de_berlin"
        ]
    );
    assert_eq!(canonical_widget_id("weather@ankara"), "weather");
    assert_eq!(canonical_widget_id("prayer@de_berlin"), "prayer");
}

#[test]
fn weather_and_prayer_instance_chips_read_their_own_location() {
    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings {
        weather_city: "Istanbul".to_owned(),
        prayer_country: "TR".to_owned(),
        prayer_city: "Istanbul".to_owned(),
        ..DockSettings::default()
    };
    settings.set_weather_extra_cities(&["Ankara".to_owned()]);
    settings.set_prayer_extra_locations(&[("DE".to_owned(), "Berlin".to_owned())]);

    *runtime.weather.lock().unwrap() = telemetry::WeatherCache {
        city: "Istanbul".to_owned(),
        temp_c: "10".to_owned(),
        temp_c_val: Some(10.0),
        condition: "Clear".to_owned(),
        ..telemetry::WeatherCache::default()
    };
    let extra_cache = runtime.weather_cache_for_city(&settings, "Ankara");
    *extra_cache.lock().unwrap() = telemetry::WeatherCache {
        city: "Ankara".to_owned(),
        temp_c: "20".to_owned(),
        temp_c_val: Some(20.0),
        condition: "Rain".to_owned(),
        ..telemetry::WeatherCache::default()
    };

    let WidgetChipSpec::Weather { temp, place, .. } =
        runtime.chip_spec("weather@ankara", &settings, true)
    else {
        panic!("expected weather chip");
    };
    assert_eq!(place, "Ankara");
    assert_eq!(temp, "20°C");
    assert!(
        runtime
            .build_hover_tooltip("weather@ankara", None, &settings)
            .contains("Ankara")
    );

    // Prayer: the extra location has its own runtime cache; the primary has none.
    let day_min = (telemetry::now_unix_sec().expect("system time") / 86400 + 1) * 1440;
    let day = |start: i64| {
        let (y, m, d) = telemetry::civil_date_from_utc_offset(start * 60, 0);
        telemetry::PrayerDay {
            d: telemetry::civil_date_string(y, m, d).expect("valid date"),
            u: [300, 360, 720, 900, 1080, 1200].map(|v| start + v),
            o: [0; 6],
        }
    };
    let key = telemetry::PrayerRefreshKey::new("DE", "Berlin", settings.prayer_method_id());
    let extra_runtime = runtime.prayer_extra_runtime(&key);
    extra_runtime.lock().unwrap().cache = Some(telemetry::PrayerCache {
        v: telemetry::PRAYER_CACHE_VERSION,
        cc: key.country.clone(),
        city: key.city.clone(),
        m: key.method,
        tz: "UTC".to_owned(),
        days: [day(day_min), day(day_min + 1440)],
    });
    let WidgetChipSpec::Prayer {
        available, city, ..
    } = runtime.chip_spec("prayer@de_berlin", &settings, true)
    else {
        panic!("expected prayer chip");
    };
    assert!(available, "extra prayer chip must use its own cache");
    assert_eq!(city, "Berlin");
    let WidgetChipSpec::Prayer { available, .. } = runtime.chip_spec("prayer", &settings, true)
    else {
        panic!("expected prayer chip");
    };
    assert!(
        !available,
        "primary prayer chip must not borrow the extra cache"
    );

    // Removing an instance chip drops only that extra location.
    let mut edited = settings.clone();
    assert!(edited.remove_weather_instance("weather@ankara"));
    assert_eq!(edited.weather_extra_cities(), Vec::<String>::new());
    assert!(edited.remove_prayer_instance("prayer@de_berlin"));
    assert_eq!(
        edited.prayer_extra_locations(),
        Vec::<(String, String)>::new()
    );
    assert!(!edited.remove_weather_instance("weather"));
}

#[test]
fn currency_click_opens_single_pair_flyout() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    for id in [
        "currency",
        "currency:EUR-TRY",
        "crypto",
        "crypto:ETH",
        "stockmarket",
        "stockmarket:NVDA",
    ] {
        assert!(
            matches!(
                runtime.handle_direct_click(id, 20.0, 208.0, &mut settings),
                DirectClickOutcome::OpenFlyout
            ),
            "{id} click must open its own flyout"
        );
        assert!(!registry::widget_opens_no_dock_popup(id));
        assert!(widget_has_flyout(id));
    }
}

#[test]
fn crypto_snapshot_is_shared_by_chip_island_and_flyout_with_completed_candles() {
    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time should follow the Unix epoch")
        .as_secs();
    let assets = [("BTC", 92_480.0, -1.24), ("ETH", 3_210.0, 2.31)]
        .map(|(symbol, price, change)| telemetry::CryptoAssetSnapshot {
            symbol: symbol.to_owned(),
            pair: format!("{symbol}/USD"),
            status: telemetry::CryptoAssetStatus::Available,
            close_price: Some(price),
            high_price: Some(price + 50.0),
            low_price: Some(price - 50.0),
            change_percent: Some(change),
            day_change_percent: Some(change),
            history: (0..24).map(|index| price - f64::from(index)).collect(),
            last_closed_at_unix: Some(now),
        })
        .to_vec();
    let mut cache = telemetry::CryptoCache::default();
    cache.watchlist = settings.crypto_watchlist();
    cache.quote = settings.crypto_quote();
    cache.period_hours = settings.crypto_period_hours();
    cache.status = telemetry::CryptoStatus::Available;
    cache.snapshot = Some(telemetry::CryptoMarketSnapshot {
        watchlist: cache.watchlist.clone(),
        quote: cache.quote.clone(),
        period_hours: cache.period_hours,
        retrieved_at_unix_ms: now * 1000,
        assets,
    });
    *runtime.crypto.lock().expect("crypto cache fixture") = cache.clone();

    let display = crypto_display(&cache, &settings);
    assert_eq!(display.pair, "BTC/USD");
    assert_eq!(display.price.as_deref(), Some("$92,480"));
    assert_eq!(display.change.as_deref(), Some("−1.24%"));
    assert!(!display.change_positive);
    assert!(!display.stale);
    let flyout_display =
        crypto_display_for_widget_from_shared(&runtime.crypto, "crypto", &settings, true);
    assert_eq!(flyout_display.history.len(), 24);
    assert_eq!(flyout_display.watchlist.len(), 2);
    assert_eq!(flyout_display.watchlist[1].pair, "ETH/USD");

    assert!(matches!(
        runtime.chip_spec("crypto", &settings, false),
        WidgetChipSpec::Crypto {
            symbol,
            pair,
            price: Some(price),
            change: Some(_),
            ..
        } if symbol == "BTC" && pair == "BTC/USD" && price == "$92,480"
    ));
    let (_, rows) = runtime
        .island_quotes("crypto", &settings)
        .expect("crypto quotes");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].price, "$92,480");
    assert_eq!(rows[1].change.as_deref(), Some("+2.31%"));

    let flyout = WidgetRuntime::crypto_spec(&flyout_display, false);
    assert_eq!(flyout.width_dips, 344.0);
    assert!(flyout.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::HistoryChart { points, .. } if points.len() == 24
    )));
    let watchlist_rows: Vec<_> = flyout
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::StatRow { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(watchlist_rows, vec!["Bitcoin BTC", "Ethereum ETH"]);
    // Pinning ETH updates the primary `crypto` dock chip immediately from cache
    // without reordering `CryptoWatchlist`.
    settings.set_crypto_pinned("ETH");
    assert_eq!(settings.crypto_watchlist(), ["BTC", "ETH"]);
    assert!(matches!(
        runtime.chip_spec("crypto", &settings, false),
        WidgetChipSpec::Crypto {
            symbol,
            pair,
            price: Some(price),
            ..
        } if symbol == "ETH" && pair == "ETH/USD" && price == "$3,210"
    ));
    settings.set_crypto_pinned("");
    // Separate chip & flyout for `crypto:ETH` shows ETH's own price and stats.
    assert!(matches!(
        runtime.chip_spec("crypto:ETH", &settings, false),
        WidgetChipSpec::Crypto {
            symbol,
            pair,
            price: Some(price),
            ..
        } if symbol == "ETH" && pair == "ETH/USD" && price == "$3,210"
    ));

    cache.status = telemetry::CryptoStatus::Stale;
    *runtime.crypto.lock().expect("stale crypto cache fixture") = cache.clone();
    let stale_display = crypto_display(&cache, &settings);
    assert!(stale_display.stale);
    assert!(matches!(
        runtime.chip_spec("crypto", &settings, false),
        WidgetChipSpec::Crypto { stale: true, .. }
    ));
}

#[test]
fn crypto_monogram_and_color_hash_are_deterministic_and_clean_room() {
    assert_eq!(crypto_monogram("btc"), "BT");
    assert_eq!(crypto_monogram("X"), "X");
    assert_eq!(crypto_monogram("  sol "), "SO");
    assert_eq!(crypto_monogram("   "), "?");

    let btc_color = crypto_monogram_color_rgb("BTC");
    assert_eq!(btc_color, crypto_monogram_color_rgb(" btc "));
    assert!(CRYPTO_MONOGRAM_PALETTE.contains(&btc_color));
    for ticker in ["BTC", "ETH", "SOL", "ADA", "DOGE", "AVAX", "LINK", "XRP"] {
        assert!(CRYPTO_MONOGRAM_PALETTE.contains(&crypto_monogram_color_rgb(ticker)));
    }
}

#[test]
fn configured_prayer_flyout_and_chip_share_the_active_period() {
    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    settings.set_widget_enabled("prayer", true);
    settings.prayer_country = "TR".to_owned();
    settings.prayer_city = "Ankara".to_owned();
    let key = runtime.prayer_key(&settings).expect("configured city");
    // Put tomorrow's Fajr first: the documented cold-start sky is Isha
    // independently of the local time, timezone or clock format on the runner.
    let day_min = (telemetry::now_unix_sec().expect("system time") / 86400 + 1) * 1440;
    let day = |start: i64| {
        let (y, m, d) = telemetry::civil_date_from_utc_offset(start * 60, 0);
        telemetry::PrayerDay {
            d: telemetry::civil_date_string(y, m, d).expect("valid date"),
            u: [300, 360, 720, 900, 1080, 1200].map(|v| start + v),
            o: [0; 6],
        }
    };
    runtime.prayer.lock().expect("prayer fixture").cache = Some(telemetry::PrayerCache {
        v: telemetry::PRAYER_CACHE_VERSION,
        cc: key.country,
        city: key.city,
        m: key.method,
        tz: "UTC".to_owned(),
        days: [day(day_min), day(day_min + 1440)],
    });
    let expected = Some(opentaskbar_ui::atmosphere::SurfaceAtmosphere::Prayer(
        telemetry::PrayerPeriod::Isha,
    ));
    assert_eq!(
        runtime.prayer_flyout_for("prayer", &settings).atmosphere,
        expected
    );
    assert_eq!(
        runtime.chip_spec("prayer", &settings, true).atmosphere(),
        expected
    );
}

#[test]
fn markets_widget_is_retired_from_catalog() {
    assert!(opentaskbar_core::settings::is_retired_widget("Markets"));
    assert!(!opentaskbar_core::settings::is_supported_widget_id(
        "Markets"
    ));
}

#[test]
fn weather_flyout_uses_dark_icon_colors_for_true_black_in_light_theme() {
    let mut settings = DockSettings::default();
    settings.widget_background = opentaskbar_core::settings::SurfaceBackground::TrueBlack;
    let cache = telemetry::WeatherCache {
        city: "Ankara".to_owned(),
        temp_c: "14".to_owned(),
        condition: "Cloudy".to_owned(),
        kind: WeatherKind::Cloudy,
        forecast_days: vec![("Tue".to_owned(), "Rain".to_owned(), "12° / 5°".to_owned())],
        forecast_kinds: vec![WeatherKind::Rain],
        ..telemetry::WeatherCache::default()
    };
    let spec = WidgetRuntime::weather_spec(&cache, &settings, false);
    assert!(spec.atmosphere.is_some());
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::WeatherSummary { glyph_color, .. }
            if *glyph_color == weather_icon_color(WeatherKind::Cloudy, true)
    )));
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::WeatherForecastRow { glyph_color, .. }
            if *glyph_color == weather_icon_color(WeatherKind::Rain, true)
    )));
    // Unavailable weather stays neutral, so Light theme keeps its light-mode icon color.
    let unavailable = telemetry::WeatherCache::default();
    let neutral = WidgetRuntime::weather_spec(&unavailable, &settings, false);
    assert!(neutral.atmosphere.is_none());
    assert!(neutral.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::WeatherSummary { glyph_color, .. }
            if *glyph_color == weather_icon_color(WeatherKind::Clear, false)
    )));
}

#[test]
fn disconnected_wireless_devices_are_not_shown() {
    let (rows, none_found) = connected_wireless_rows(vec![
        wireless_sample("hid:1038:12E0:A", 0.75, false),
        wireless_sample("hid:1038:12E0:B", 0.5, true),
    ]);
    let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["hid:1038:12E0:A"]);
    assert!(!none_found);

    // Only last-known devices: nothing is shown, but the pass did find devices, so the
    // PnP fallback is not needed.
    let (rows, none_found) =
        connected_wireless_rows(vec![wireless_sample("hid:1038:12E0:B", 0.5, true)]);
    assert_eq!(rows.len(), 0);
    assert!(!none_found);
    assert!(connected_wireless_rows(Vec::new()).1);
}

#[test]
fn twitch_flyout_builds_clickable_live_and_offline_rows_with_followers() {
    use opentaskbar_ui::atmosphere::SurfaceAtmosphere;
    use opentaskbar_ui::flyout::FlyoutBlock;
    let mut settings = opentaskbar_core::settings::DockSettings::default();
    settings.extra.insert(
        TWITCH_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["alpha", "beta"]),
    );
    let runtime = WidgetRuntime::with_settings(&settings);
    {
        let mut cache = runtime.twitch.lock().unwrap();
        cache.channels = vec![
            telemetry::TwitchChannelStatus {
                login: "alpha".to_owned(),
                display_name: "Alpha".to_owned(),
                is_live: true,
                title: "Ranked".to_owned(),
                game_name: "Valorant".to_owned(),
                viewers: 12_400,
                followers: Some(4_800_000),
                started_at_unix: None,
            },
            telemetry::TwitchChannelStatus {
                login: "beta".to_owned(),
                display_name: "Beta".to_owned(),
                is_live: false,
                followers: Some(950_000),
                ..Default::default()
            },
        ];
    }
    let (spec, row_logins) = runtime.twitch_flyout_with_logins(&settings);
    assert_eq!(
        spec.atmosphere,
        Some(SurfaceAtmosphere::LiveStream { live_count: 1 })
    );
    assert_eq!(row_logins, vec!["alpha".to_owned(), "beta".to_owned()]);
    assert!(matches!(
        &spec.blocks[0],
        FlyoutBlock::HeroHeader {
            right_value: Some(value),
            ..
        } if value == "1"
    ));
    let rows: Vec<(u32, String, Option<String>, Option<String>)> = spec
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::GlyphActionRow {
                id,
                title,
                subtitle,
                badge,
                ..
            } => Some((*id, title.clone(), subtitle.clone(), badge.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, 100);
    assert_eq!(rows[0].1, "Alpha");
    assert_eq!(
        rows[0].2.as_deref(),
        Some(format!("Valorant · {} · Ranked", format_twitch_followers(4_800_000)).as_str())
    );
    assert_eq!(rows[0].3.as_deref(), Some("12.4K"));
    assert_eq!(rows[1].0, 101);
    assert_eq!(rows[1].1, "Beta");
    assert_eq!(rows[1].2, None);
    assert_eq!(rows[1].3.as_deref(), Some("950.0K"));
}

#[test]
fn twitch_chip_and_flyout_hero_adapt_for_single_and_multi_channel_states() {
    use opentaskbar_ui::flyout::FlyoutBlock;

    let twitch_chip = |runtime: &WidgetRuntime, settings: &DockSettings| match runtime
        .chip_spec("twitch", settings, true)
    {
        WidgetChipSpec::Twitch {
            live_count,
            configured,
            label,
            ..
        } => (live_count, configured, label),
        other => panic!("expected Twitch chip, got {other:?}"),
    };

    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();

    // Unconfigured: `—`
    assert_eq!(twitch_chip(&runtime, &settings), (0, false, "—".to_owned()));

    // Single configured channel, before first poll completes: `—` (never fabricates 0 followers)
    settings.extra.insert(
        TWITCH_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["elraenn"]),
    );
    assert_eq!(twitch_chip(&runtime, &settings), (0, true, "—".to_owned()));

    // Single configured channel, offline with known followers: `<followers>`
    {
        let mut cache = runtime.twitch.lock().unwrap();
        cache.channels = vec![telemetry::TwitchChannelStatus {
            login: "elraenn".to_owned(),
            display_name: "Elraenn".to_owned(),
            is_live: false,
            followers: Some(4_800_000),
            ..Default::default()
        }];
    }
    assert_eq!(
        twitch_chip(&runtime, &settings),
        (0, true, "4.8M".to_owned())
    );
    let (offline_flyout, offline_logins) = runtime.twitch_flyout_with_logins(&settings);
    assert_eq!(offline_logins, vec!["elraenn".to_owned()]);
    assert!(matches!(
        &offline_flyout.blocks[0],
        FlyoutBlock::HeroHeader {
            right_value: Some(value),
            ..
        } if value == "4.8M"
    ));
    let offline_tooltip = runtime.build_hover_tooltip("twitch", None, &settings);
    assert!(offline_tooltip.contains("Elraenn"));
    assert!(offline_tooltip.contains("4.8M"));

    // Single configured channel, offline with unknown followers: `—`
    runtime.twitch.lock().unwrap().channels[0].followers = None;
    assert_eq!(twitch_chip(&runtime, &settings), (0, true, "—".to_owned()));

    // Single configured channel, live: `● <viewers>` on chip, `<viewers>` on hero
    {
        let mut cache = runtime.twitch.lock().unwrap();
        cache.channels = vec![telemetry::TwitchChannelStatus {
            login: "elraenn".to_owned(),
            display_name: "Elraenn".to_owned(),
            is_live: true,
            title: "Just chatting".to_owned(),
            game_name: "Just Chatting".to_owned(),
            viewers: 14_200,
            followers: Some(4_800_000),
            started_at_unix: None,
        }];
    }
    assert_eq!(
        twitch_chip(&runtime, &settings),
        (1, true, "● 14.2K".to_owned())
    );
    let (live_flyout, _) = runtime.twitch_flyout_with_logins(&settings);
    assert!(matches!(
        &live_flyout.blocks[0],
        FlyoutBlock::HeroHeader {
            right_value: Some(value),
            ..
        } if value == "14.2K"
    ));
    let live_tooltip = runtime.build_hover_tooltip("twitch", None, &settings);
    assert!(live_tooltip.contains("● 14.2K"));
    assert!(live_tooltip.contains("4.8M"));

    // Multiple channels: `● <live_count>` when live, `0` when all offline
    settings.extra.insert(
        TWITCH_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["elraenn", "shroud"]),
    );
    {
        let mut cache = runtime.twitch.lock().unwrap();
        cache.channels = vec![
            telemetry::TwitchChannelStatus {
                login: "elraenn".to_owned(),
                display_name: "Elraenn".to_owned(),
                is_live: true,
                viewers: 14_200,
                followers: Some(4_800_000),
                ..Default::default()
            },
            telemetry::TwitchChannelStatus {
                login: "shroud".to_owned(),
                display_name: "shroud".to_owned(),
                is_live: true,
                viewers: 8_500,
                followers: Some(11_000_000),
                ..Default::default()
            },
        ];
    }
    assert_eq!(
        twitch_chip(&runtime, &settings),
        (2, true, "● 2".to_owned())
    );
    let multi_tooltip = runtime.build_hover_tooltip("twitch", None, &settings);
    assert!(multi_tooltip.contains("● 14.2K"));
    assert!(multi_tooltip.contains("4.8M"));

    for channel in &mut runtime.twitch.lock().unwrap().channels {
        channel.is_live = false;
        channel.viewers = 0;
    }
    assert_eq!(twitch_chip(&runtime, &settings), (0, true, "0".to_owned()));
}

#[test]
fn twitch_island_detail_shows_live_and_follower_stats_and_actions() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    settings.extra.insert(
        TWITCH_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["elraenn", "shroud"]),
    );
    {
        let mut cache = runtime.twitch.lock().unwrap();
        cache.channels = vec![
            telemetry::TwitchChannelStatus {
                login: "elraenn".to_owned(),
                display_name: "Elraenn".to_owned(),
                is_live: true,
                viewers: 14_200,
                followers: Some(4_800_000),
                ..Default::default()
            },
            telemetry::TwitchChannelStatus {
                login: "shroud".to_owned(),
                display_name: "shroud".to_owned(),
                is_live: false,
                followers: Some(11_000_000),
                ..Default::default()
            },
        ];
    }
    let spec = runtime.island_detail_spec("twitch", &settings);
    assert_eq!(spec.widget_id, "twitch");
    assert_eq!(spec.headline, "● 1");
    assert_eq!(spec.rows.len(), 2);
    assert_eq!(spec.rows[0].label, "Elraenn");
    assert!(spec.rows[0].value.contains("● 14.2K"));
    assert!(spec.rows[0].value.contains("4.8M"));
    assert_eq!(spec.rows[1].label, "shroud");
    assert!(spec.rows[1].value.contains("11.0M"));
    // The live card's only control is the live-first primary channel link.
    let actions: Vec<(&str, &str)> = spec
        .actions
        .iter()
        .map(|a| (a.id.as_str(), a.label.as_str()))
        .collect();
    assert_eq!(actions, vec![("open", "twitch.tv/elraenn")]);
    let live = spec.live.as_ref().expect("twitch live card");
    assert!(live.active);
    assert_eq!(live.viewers.as_deref(), Some("14,200"));
    // Unconfigured refresh returns true without starting any network work.
    assert!(runtime.handle_island_detail_action("twitch", "refresh", &DockSettings::default()));
}

#[test]
fn analytics_widgets_render_chips_island_details_and_flyouts_from_cached_data() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings {
        plausible_site_id: "example.com".to_owned(),
        ..Default::default()
    };

    // Seed deterministic snapshots into the runtime cache (zero network traffic).
    {
        let mut cache = runtime.analytics.lock().unwrap();
        cache.providers.insert(
            "dev_plausible",
            telemetry::AnalyticsSnapshot {
                primary_count: Some(8240),
                secondary_count: Some(19420),
                trend_pct: Some(16.0),
                secondary_trend_pct: Some(12.0),
                ..Default::default()
            },
        );
        cache.providers.insert(
            "dev_datafast",
            telemetry::AnalyticsSnapshot {
                primary_count: Some(4012),
                trend_pct: Some(32.0),
                daily: vec![
                    telemetry::AnalyticsDailyPoint {
                        date: "12-05".to_owned(),
                        count: 290,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "12-06".to_owned(),
                        count: 410,
                    },
                ],
                ..Default::default()
            },
        );
        cache.providers.insert(
            "dev_dub",
            telemetry::AnalyticsSnapshot {
                primary_count: Some(3910),
                trend_pct: Some(9.0),
                daily: vec![
                    telemetry::AnalyticsDailyPoint {
                        date: "12-05".to_owned(),
                        count: 540,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "12-06".to_owned(),
                        count: 610,
                    },
                ],
                ..Default::default()
            },
        );
    }

    for (id, expected_val, expected_trend) in [
        ("dev_plausible", "8.2K", "+16%"),
        ("dev_datafast", "4.0K", "+32%"),
        ("dev_dub", "3.9K", "+9%"),
    ] {
        assert!(widget_has_flyout(id), "{id} must expose a flyout");
        assert_eq!(
            runtime.handle_direct_click(id, 20.0, 148.0, &mut settings),
            DirectClickOutcome::OpenFlyout
        );

        let WidgetChipSpec::Analytics {
            provider_id,
            value_text,
            trend_text,
            trend_positive,
            ..
        } = runtime.chip_spec(id, &settings, true)
        else {
            panic!("expected Analytics chip spec for {id}");
        };
        assert_eq!(provider_id, id);
        assert_eq!(value_text, expected_val);
        assert_eq!(trend_text.as_deref(), Some(expected_trend));
        assert_eq!(trend_positive, Some(true));

        let island = runtime.island_detail_spec(id, &settings);
        assert!(island.headline.contains(expected_val));
        assert!(island.headline.contains(expected_trend));
        assert!(island.has_full_flyout);
        assert_ne!(island.rows, Vec::new());

        let flyout = runtime.build_analytics_spec(id, &settings, true);
        assert!(flyout.blocks.iter().any(|b| matches!(
            b,
            FlyoutBlock::Hero { right_meta: Some(meta), .. } if meta == expected_trend
        )));
    }

    // DataFast and Dub flyouts include a daily BarChart (without fabricated traffic source shares).
    let df_flyout = runtime.build_analytics_spec("dev_datafast", &settings, true);
    assert!(
        df_flyout
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::BarChart { .. }))
    );
    assert!(
        !df_flyout
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::ShareBarRow { .. }))
    );
    let dub_flyout = runtime.build_analytics_spec("dev_dub", &settings, true);
    assert!(
        dub_flyout
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::BarChart { .. }))
    );
    assert!(
        !dub_flyout
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::ShareBarRow { .. }))
    );
}

#[test]
fn island_flip_clock_uses_the_page_city_for_digits_and_tooltip() {
    let runtime = WidgetRuntime::default();
    let settings = DockSettings {
        worldclock_cities: vec![
            "istanbul".to_owned(),
            "london".to_owned(),
            "tokyo".to_owned(),
        ],
        clock_24_hour: true,
        ..Default::default()
    };
    let city_hour =
        |id: &str, city: &str| {
            let WidgetChipSpec::IslandProductivity(
                island_productivity::ProductivityChip::FlipClock { hours, tooltip, .. },
            ) = runtime.island_chip_spec(id, &settings, true)
            else {
                panic!("missing flip clock for {id}")
            };
            assert!(tooltip.starts_with(city), "{tooltip}");
            hours
        };
    assert_ne!(
        city_hour("worldclock@london", "London"),
        city_hour("worldclock@tokyo", "Tokyo")
    );
}

#[test]
fn worldclock_chip_middle_click_cycle_and_flyout_atmosphere_shift() {
    use opentaskbar_ui::atmosphere::SurfaceAtmosphere;

    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings {
        worldclock_cities: vec![
            "istanbul".to_owned(),
            "new_york".to_owned(),
            "tokyo".to_owned(),
        ],
        ..Default::default()
    };

    // Registry metadata and category.
    let wc_descriptor = widget_descriptor("worldclock").expect("worldclock descriptor");
    assert_eq!(wc_descriptor.category, "Time & Weather");
    // World Clock has no dock flyout (maintainer call); middle-click keeps working.
    assert!(!widget_has_flyout("worldclock"));
    assert_eq!(canonical_widget_id("WorldClock"), "worldclock");

    // Chip spec starts on first tracked city and exposes SurfaceAtmosphere::WorldClock.
    let spec = runtime.chip_spec("worldclock", &settings, true);
    let WidgetChipSpec::WorldClock { code, .. } = &spec else {
        panic!("expected WorldClock chip spec, got {spec:?}");
    };
    assert_eq!(code, "IST");
    assert!(matches!(
        spec.atmosphere(),
        Some(SurfaceAtmosphere::WorldClock { .. })
    ));

    // With a picked watchlist every city has its own chip showing its own city,
    // and middle-click no longer cycles a shared active city.
    for (chip_id, expected_code) in [
        ("worldclock", "IST"),
        ("worldclock@new_york", "NYC"),
        ("worldclock@tokyo", "TYO"),
    ] {
        let spec = runtime.chip_spec(chip_id, &settings, true);
        let WidgetChipSpec::WorldClock { code, .. } = &spec else {
            panic!("expected WorldClock chip spec for {chip_id}, got {spec:?}");
        };
        assert_eq!(code, expected_code, "{chip_id}");
        assert!(
            !runtime.handle_middle_click(chip_id, &settings),
            "{chip_id} must not cycle in watchlist mode"
        );
    }
    assert!(
        runtime
            .build_hover_tooltip("worldclock@tokyo", None, &settings)
            .starts_with("Tokyo ·")
    );

    // Without a picked watchlist the single chip keeps cycling through the
    // default cities and wraps around.
    let mut cycling = WidgetRuntime::default();
    let defaults = DockSettings::default();
    assert!(cycling.handle_middle_click("worldclock", &defaults));
    assert_eq!(cycling.worldclock_active_city(&defaults).id, "london");
    assert!(cycling.handle_middle_click("worldclock", &defaults));
    assert_eq!(cycling.worldclock_active_city(&defaults).id, "new_york");
    assert!(cycling.handle_middle_click("worldclock", &defaults));
    assert_eq!(cycling.worldclock_active_city(&defaults).id, "tokyo");
    assert!(cycling.handle_middle_click("worldclock", &defaults));
    assert_eq!(cycling.worldclock_active_city(&defaults).id, "istanbul");
}

#[test]
fn brightness_chip_widths_tooltips_flyout_and_wheel_work_deterministically() {
    use opentaskbar_platform::brightness::{
        BrightnessController, BrightnessSource, MockBrightnessBackend, MonitorBrightness,
    };

    let monitors = vec![
        MonitorBrightness {
            id: r"\\.\display1".to_owned(),
            name: "Built-in Display".to_owned(),
            device_name: r"\\.\DISPLAY1".to_owned(),
            is_primary: true,
            is_internal: true,
            level: 60,
            min_raw: 0,
            max_raw: 100,
            source: BrightnessSource::InternalWmi,
        },
        MonitorBrightness {
            id: r"\\.\display2".to_owned(),
            name: "Dell U2723QE".to_owned(),
            device_name: r"\\.\DISPLAY2".to_owned(),
            is_primary: false,
            is_internal: false,
            level: 80,
            min_raw: 0,
            max_raw: 100,
            source: BrightnessSource::ExternalDdcCi,
        },
        MonitorBrightness {
            id: r"\\.\display3".to_owned(),
            name: "HDMI Capture".to_owned(),
            device_name: r"\\.\DISPLAY3".to_owned(),
            is_primary: false,
            is_internal: false,
            level: 0,
            min_raw: 0,
            max_raw: 0,
            source: BrightnessSource::Unsupported,
        },
    ];
    let backend = Arc::new(MockBrightnessBackend::new(monitors));
    let mut settings = DockSettings::default();
    let mut runtime = WidgetRuntime::with_settings(&settings);
    runtime.brightness = Arc::new(BrightnessController::with_backend(backend, Duration::ZERO));

    // Aliases and metadata
    assert_eq!(canonical_widget_id("screenbrightness"), "brightness");
    assert_eq!(canonical_widget_id("monitorbrightness"), "brightness");
    assert!(widget_has_flyout("brightness"));

    // Width modes: 136 DIP with warm bar + %, 48 DIP icon-only (clamped min 48 DIP in Compact density)
    assert_eq!(
        runtime.widget_width_dips_with_settings("brightness", &settings),
        136.0
    );
    assert_eq!(
        runtime.widget_width_dips_for_density("brightness", &settings, 0.82),
        136.0 * 0.82
    );
    settings.set_brightness_show_percent(false);
    assert_eq!(
        runtime.widget_width_dips_with_settings("brightness", &settings),
        48.0
    );
    assert_eq!(
        runtime.widget_width_dips_for_density("brightness", &settings, 0.82),
        48.0
    );
    settings.set_brightness_show_percent(true);

    // Direct click opens flyout
    assert_eq!(
        runtime.handle_direct_click("brightness", 20.0, 84.0, &mut settings),
        DirectClickOutcome::OpenFlyout
    );

    // Populate snapshot synchronously via mock refresh
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_cb = Arc::clone(&done);
    runtime.brightness.refresh_async(
        true,
        Some(Arc::new(move || done_cb.store(true, Ordering::Release))),
    );
    let start = Instant::now();
    while !done.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        done.load(Ordering::Acquire),
        "mock brightness scan finished"
    );

    // Chip spec reflects primary level, monitor count, linked and show_percent
    let WidgetChipSpec::Brightness {
        percent,
        monitor_count,
        linked,
        show_percent,
    } = runtime.chip_spec("brightness", &settings, true)
    else {
        panic!("expected Brightness chip spec");
    };
    assert_eq!(percent, Some(60));
    assert_eq!(monitor_count, 3);
    assert!(!linked);
    assert!(show_percent);

    // Hover tooltip reflects display count and linked suffix
    let tip_unlinked = runtime.build_hover_tooltip("brightness", None, &settings);
    assert!(tip_unlinked.contains("60%"));
    assert!(!tip_unlinked.contains(&loc::t("BrightnessLinked")));
    settings.set_brightness_unison(true);
    let tip_linked = runtime.build_hover_tooltip("brightness", None, &settings);
    assert!(tip_linked.contains(&loc::t("BrightnessLinked")));

    // Wheel step on Monitor 2 in unison moves both supported monitors together (+5%)
    let pct = runtime.adjust_brightness_wheel(120, Some(r"\\.\DISPLAY2"), &settings);
    assert_eq!(pct, Some(85));
    let snap = runtime.brightness_snapshot();
    assert_eq!(snap.monitors[0].level, 65);
    assert_eq!(snap.monitors[1].level, 85);
    assert_eq!(snap.monitors[2].level, 0);

    // Unlinked wheel step on Monitor 2 moves only Monitor 2 (-5%)
    settings.set_brightness_unison(false);
    let pct = runtime.adjust_brightness_wheel(-120, Some(r"\\.\DISPLAY2"), &settings);
    assert_eq!(pct, Some(80));
    let snap = runtime.brightness_snapshot();
    assert_eq!(snap.monitors[0].level, 65);
    assert_eq!(snap.monitors[1].level, 80);

    // Flyout: 320 DIP, one hero, 3 monitor cards and the tools below them. No step buttons.
    let mut session = BrightnessSession::default();
    let flyout_spec = runtime.build_brightness_spec(&settings, true, &mut session.slots);
    assert_eq!(flyout_spec.width_dips, 320.0);
    assert_eq!(flyout_spec.title, "");
    assert!(matches!(
        &flyout_spec.blocks[0],
        FlyoutBlock::HeroHeader { right_value: Some(value), .. }
            if *value == format_percent(65)
    ));
    assert_eq!(slider_ids(&flyout_spec), [100, 101, 102]);
    let tools: Vec<u32> = flyout_spec
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::ButtonBar(buttons) => Some(buttons.iter().map(|b| b.id)),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(tools, [1, 2, 3]);
    assert!(WidgetRuntime::flyout_settings_changed("brightness", true));
    assert!(!WidgetRuntime::flyout_settings_changed("brightness", false));

    // Island detail spec includes all 3 monitors and 3 quick actions
    let island = runtime.island_detail_spec("brightness", &settings);
    assert_eq!(island.headline, "65%");
    assert_eq!(island.rows.len(), 3);
    assert_eq!(island.actions.len(), 3);
    assert_eq!(island.actions[2].id, "toggle_link");
    assert!(runtime.handle_island_detail_action("brightness", "bright_up", &settings));
    assert_eq!(runtime.brightness_snapshot().monitors[0].level, 70);
}

fn slider_ids(spec: &FlyoutSpec) -> Vec<u32> {
    spec.blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::BrightnessSlider { slider_id, .. } => Some(*slider_id),
            _ => None,
        })
        .collect()
}

#[test]
fn brightness_flyout_gestures_stay_open_and_bound_to_their_monitor() {
    use opentaskbar_platform::brightness::{
        BrightnessController, BrightnessSource, MockBrightnessBackend, MonitorBrightness,
    };
    use opentaskbar_ui::flyout::{LiveEvent, LiveOutcome};

    let monitor = |n: u8, level: u8, is_primary: bool| MonitorBrightness {
        id: format!("monitor-{n}"),
        name: "Twin Display".to_owned(),
        device_name: format!(r"\\.\DISPLAY{n}"),
        is_primary,
        is_internal: false,
        level,
        min_raw: 0,
        max_raw: 100,
        source: BrightnessSource::ExternalDdcCi,
    };
    let backend = Arc::new(MockBrightnessBackend::new(vec![
        monitor(1, 60, true),
        monitor(2, 80, false),
    ]));
    let mut settings = DockSettings::default();
    let mut runtime = WidgetRuntime::with_settings(&settings);
    runtime.brightness = Arc::new(BrightnessController::with_backend(
        backend.clone(),
        Duration::ZERO,
    ));
    let rescan = |runtime: &WidgetRuntime| {
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done_cb = Arc::clone(&done);
        runtime.brightness.refresh_async(
            true,
            Some(Arc::new(move || done_cb.store(true, Ordering::Release))),
        );
        let start = Instant::now();
        while !done.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(done.load(Ordering::Acquire), "mock scan finished");
    };
    rescan(&runtime);

    let mut session = BrightnessSession::default();
    runtime.build_brightness_spec(&settings, true, &mut session.slots);
    let mut changed = false;
    let mut send = |runtime: &mut WidgetRuntime, event| {
        runtime.brightness_flyout_event(&mut session, event, &mut settings, true, &mut changed)
    };
    let levels = |runtime: &WidgetRuntime| {
        let mut levels: Vec<(String, u8)> = runtime
            .brightness_snapshot()
            .monitors
            .into_iter()
            .map(|m| (m.id, m.level))
            .collect();
        levels.sort();
        levels
    };
    let expect = |a: u8, b: u8| vec![("monitor-1".to_owned(), a), ("monitor-2".to_owned(), b)];

    // Drag and release: only the captured monitor moves, and the flyout stays open.
    send(
        &mut runtime,
        LiveEvent::Slider {
            id: 101,
            ratio: 0.9,
        },
    );
    assert!(matches!(
        send(&mut runtime, LiveEvent::SliderEnd { id: 101 }),
        LiveOutcome::KeepOpen
    ));
    assert_eq!(levels(&runtime), expect(60, 90));

    // Four quarter detents make one step; halves on two different sliders make none.
    let wheel = |id, delta| LiveEvent::Wheel {
        id,
        step: 0.05,
        delta,
    };
    for _ in 0..4 {
        send(&mut runtime, wheel(100, 30));
    }
    assert_eq!(levels(&runtime), expect(65, 90));
    send(&mut runtime, wheel(100, 60));
    send(&mut runtime, wheel(101, 60));
    assert_eq!(levels(&runtime), expect(65, 90));

    // A rescan that swaps the display order keeps every slider on its monitor.
    backend.set_monitors(vec![monitor(2, 90, true), monitor(1, 65, false)]);
    rescan(&runtime);
    let LiveOutcome::Update(spec) = send(&mut runtime, LiveEvent::Update) else {
        panic!("rescan must redraw");
    };
    assert_eq!(slider_ids(&spec), [101, 100]);
    send(
        &mut runtime,
        LiveEvent::Slider {
            id: 101,
            ratio: 0.4,
        },
    );
    assert_eq!(levels(&runtime), expect(65, 40));

    // A slider whose monitor is gone writes nothing, not even to the primary.
    backend.set_monitors(vec![monitor(1, 65, true)]);
    rescan(&runtime);
    send(
        &mut runtime,
        LiveEvent::Slider {
            id: 101,
            ratio: 0.1,
        },
    );
    send(&mut runtime, wheel(101, -120));
    assert_eq!(levels(&runtime), [("monitor-1".to_owned(), 65)]);
}

#[test]
fn social_youtube_widget_builds_chip_island_detail_and_flyout_from_cached_stats() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings {
        youtube_channel_id: "@OpenTaskbar".to_owned(),
        ..DockSettings::default()
    };
    {
        let mut cache = runtime.social.lock().unwrap();
        cache.youtube.data = Some(telemetry::YouTubeStats {
            title: "OpenTaskbar Channel".to_owned(),
            subscriber_count: 12_400,
            view_count: 1_200_000,
            video_count: 88,
            hidden_subscriber_count: false,
        });
    }

    let yt_chip = runtime.chip_spec("social_youtube", &settings, true);
    assert!(matches!(
        yt_chip,
        WidgetChipSpec::Social {
            widget_id: "social_youtube",
            ref label,
            ref value_text,
            ..
        } if label == "OpenTaskbar Channel" && value_text == "12.4K"
    ));

    let yt_flyout = runtime.social_youtube_flyout(&settings);
    assert_eq!(yt_flyout.title, "OpenTaskbar Channel");
    assert!(yt_flyout.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::Hero { value, .. } if value == "12.4K"
    )));

    let yt_island = runtime.island_detail_spec("social_youtube", &settings);
    assert_eq!(yt_island.subtitle, "OpenTaskbar Channel");
    assert_eq!(yt_island.rows.len(), 3);

    assert_eq!(
        runtime.handle_direct_click("social_youtube", 20.0, 112.0, &mut settings),
        DirectClickOutcome::OpenFlyout
    );
}

#[test]
fn battery_wave_timer_wakes_once_per_phase_step() {
    let settings = {
        let mut settings = DockSettings::default();
        settings.set_widget_enabled("battery", true);
        settings
    };
    let phase = |ms: u64| {
        battery_wave_phase_with_os(&settings, true, true, Duration::from_millis(ms), true)
    };
    // Just past a boundary: one full step plus the 2 ms guard.
    assert_eq!(battery_wave_next_tick_ms(Duration::from_millis(0)), 69);
    assert_eq!(battery_wave_next_tick_ms(Duration::from_millis(67)), 69);
    // Mid-step: only the remainder of the step.
    assert_eq!(battery_wave_next_tick_ms(Duration::from_millis(100)), 36);
    // The last step is shortened by the 1600 ms cycle wrap.
    assert_eq!(battery_wave_next_tick_ms(Duration::from_millis(1590)), 12);
    assert_eq!(battery_wave_next_tick_ms(Duration::from_millis(1600)), 69);
    // Every wake lands on a new phase, and no phase change is ever skipped.
    let mut elapsed = 0_u64;
    while elapsed < 5_000 {
        let delay = u64::from(battery_wave_next_tick_ms(Duration::from_millis(elapsed)));
        assert!((3..=69).contains(&delay), "delay {delay} at {elapsed}");
        let next = elapsed + delay;
        assert_ne!(
            phase(elapsed),
            phase(next),
            "wake at {next} repeats a phase"
        );
        // The phase is constant between the wake-ups (the 2 ms guard aside).
        assert_eq!(phase(elapsed), phase(next - 3));
        elapsed = next;
    }
}

#[test]
fn minimized_timers_open_the_card_even_at_the_right_edge() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    for id in ["focus", "stopwatch", "countdown"] {
        for x in [2.0, 52.0, 103.0] {
            assert_eq!(
                runtime.handle_direct_click(id, x, 104.0, &mut settings),
                DirectClickOutcome::OpenFlyout
            );
        }
    }
    assert!(!runtime.stopwatch_running && !runtime.countdown_running && !runtime.focus_running);
}

#[test]
fn awake_only_toggles_inside_the_visible_switch() {
    std::thread::spawn(|| {
        let mut runtime = WidgetRuntime::default();
        let settings = DockSettings::default();
        for (x, y, w, h) in [
            (10.0, 20.0, 96.0, 40.0),
            (70.0, 2.0, 96.0, 40.0),
            (94.0, 20.0, 96.0, 40.0),
            (32.0, 20.0, 48.0, 40.0),
        ] {
            assert_eq!(
                runtime.handle_awake_click(x, y, w, h, &settings),
                DirectClickOutcome::OpenFlyout
            );
        }
        assert!(!runtime.awake.is_active());
        // OFF state shows the switch: clicking inside its track toggles ON.
        assert_eq!(
            runtime.handle_awake_click(70.0, 20.0, 96.0, 40.0, &settings),
            DirectClickOutcome::Handled
        );
        assert!(runtime.awake.is_active());
        // ON state hides the switch: clicking anywhere on the compact chip opens the menu.
        for (x, y, w, h) in [
            (14.0, 20.0, 56.0, 40.0),
            (40.0, 20.0, 56.0, 40.0),
            (60.0, 24.0, 96.0, 48.0),
        ] {
            assert_eq!(
                runtime.handle_awake_click(x, y, w, h, &settings),
                DirectClickOutcome::OpenFlyout
            );
        }
        assert!(runtime.awake.is_active());
        runtime.awake.deactivate();
    })
    .join()
    .expect("awake switch test thread");
}

#[test]
fn awake_chip_middle_click_toggles_and_reports_the_caffeine_atmosphere() {
    use opentaskbar_ui::atmosphere::SurfaceAtmosphere;

    // The execution state is thread-affine; a private thread scopes it to this test.
    std::thread::spawn(|| {
        let mut runtime = WidgetRuntime::default();
        let mut settings = DockSettings {
            awake_default_minutes: 30,
            ..DockSettings::default()
        };

        let off = runtime.chip_spec("awake", &settings, true);
        assert_eq!(
            off.atmosphere(),
            Some(SurfaceAtmosphere::Caffeine(CaffeineMood::Off))
        );
        assert!(matches!(
            &off,
            WidgetChipSpec::Awake {
                remaining: None,
                ..
            }
        ));

        assert!(runtime.handle_middle_click("Awake", &settings));
        assert!(runtime.awake.holds_request());
        let on = runtime.chip_spec("awake", &settings, true);
        assert_eq!(
            on.atmosphere(),
            Some(SurfaceAtmosphere::Caffeine(CaffeineMood::ActiveTimed))
        );
        let WidgetChipSpec::Awake { remaining, .. } = &on else {
            panic!("awake chip spec expected");
        };
        assert_eq!(
            remaining.as_deref(),
            Some(awake::duration_label(30).as_str())
        );
        // Two builds within the same minute share one cache key: no per-second redraws.
        let (mut first, mut second) = (String::new(), String::new());
        on.write_cache_key(&mut first);
        runtime
            .chip_spec("awake", &settings, true)
            .write_cache_key(&mut second);
        assert_eq!(first, second);

        assert!(runtime.handle_middle_click("awake", &settings));
        assert!(!runtime.awake.is_active());
        assert!(!runtime.awake.holds_request());

        // Indefinite default shows the infinity label and the overdrive mood.
        settings.awake_default_minutes = 0;
        assert!(runtime.handle_middle_click("awake", &settings));
        let forever = runtime.chip_spec("awake", &settings, false);
        assert_eq!(
            forever.atmosphere(),
            Some(SurfaceAtmosphere::Caffeine(CaffeineMood::ActiveIndefinite))
        );
        assert!(
            matches!(&forever, WidgetChipSpec::Awake { remaining: Some(r), .. } if r == "\u{221E}")
        );

        // Removing the widget releases a running session instead of leaving it hidden.
        settings.enabled_widgets.clear();
        settings.installed_widgets.clear();
        runtime.release_disabled_widget_state(&settings);
        assert!(!runtime.awake.is_active());
        assert!(!runtime.awake.holds_request());
    })
    .join()
    .expect("awake chip test thread");
}

#[test]
fn awake_widget_is_a_flyout_catalog_widget() {
    assert!(widget_has_flyout("awake"));
    assert!(widget_has_flyout("Awake"));
    assert_eq!(canonical_widget_id("Awake"), "awake");
    assert!(WidgetRuntime::flyout_settings_changed("awake", true));
    assert!(!WidgetRuntime::flyout_settings_changed("awake", false));
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    assert_eq!(
        runtime.handle_direct_click_with_launcher("awake", 10.0, 96.0, &mut settings, |_| {}),
        DirectClickOutcome::OpenFlyout
    );
}

#[test]
fn analytics_flyouts_attach_brand_headers_and_structured_blocks() {
    use opentaskbar_ui::atmosphere::{AnalyticsAtmosphereKind, SurfaceAtmosphere};

    let runtime = WidgetRuntime::default();
    let settings = DockSettings {
        plausible_site_id: "example.com".to_owned(),
        ..Default::default()
    };
    let daily = |base: u64| {
        vec![
            telemetry::AnalyticsDailyPoint {
                date: "12-05".to_owned(),
                count: base,
            },
            telemetry::AnalyticsDailyPoint {
                date: "12-06".to_owned(),
                count: base + 120,
            },
        ]
    };
    {
        let mut cache = runtime.analytics.lock().unwrap();
        cache.providers.insert(
            "dev_plausible",
            telemetry::AnalyticsSnapshot {
                primary_count: Some(8240),
                secondary_count: Some(19420),
                trend_pct: Some(16.0),
                secondary_trend_pct: Some(12.0),
                daily: daily(290),
                ..Default::default()
            },
        );
        cache.providers.insert(
            "dev_datafast",
            telemetry::AnalyticsSnapshot {
                primary_count: Some(4012),
                trend_pct: Some(32.0),
                daily: daily(410),
                ..Default::default()
            },
        );
        cache.providers.insert(
            "dev_dub",
            telemetry::AnalyticsSnapshot {
                primary_count: Some(3910),
                trend_pct: Some(9.0),
                daily: daily(540),
                ..Default::default()
            },
        );
    }

    for (id, kind, title) in [
        (
            "dev_plausible",
            AnalyticsAtmosphereKind::Plausible { live_active: true },
            "example.com".to_owned(),
        ),
        (
            "dev_datafast",
            AnalyticsAtmosphereKind::DataFast { live_active: true },
            widget_name("dev_datafast"),
        ),
        (
            "dev_dub",
            AnalyticsAtmosphereKind::Dub { has_clicks: true },
            widget_name("dev_dub"),
        ),
    ] {
        let spec = runtime.build_analytics_spec(id, &settings, true);
        assert_eq!(
            spec.atmosphere,
            Some(SurfaceAtmosphere::Analytics(kind)),
            "{id} must carry its brand header wash"
        );
        // The branded HeroHeader row owns the identity, like the Weather flyout.
        assert!(
            spec.title.is_empty(),
            "{id} header title comes from the block"
        );

        let header = spec
            .blocks
            .iter()
            .find_map(|block| match block {
                FlyoutBlock::GalleryHeader {
                    glyph,
                    glyph_color,
                    title,
                    right_caption,
                } => Some((*glyph, *glyph_color, title, right_caption)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{id} must open with a GalleryHeader row"));
        assert_eq!(header.0, 0xE9D2);
        assert_eq!(header.1, kind.accent(true));
        assert_eq!(header.2, &title);
        assert!(header.3.is_some());

        // Hero primary metric keeps the period trend in its status pill.
        assert!(spec.blocks.iter().any(|block| matches!(
            block,
            FlyoutBlock::Hero { right_meta: Some(meta), large: true, .. } if meta.starts_with('+')
        )));
        assert!(spec.blocks.iter().any(|block| matches!(
            block,
            FlyoutBlock::BarChart { accent, .. } if *accent == kind.accent(true)
        )));
        assert!(!spec.blocks.iter().any(|block| matches!(
            block,
            FlyoutBlock::HeroHeader { .. } | FlyoutBlock::MetricTiles(_)
        )));
    }

    // Without cached traffic the calm wash stays attached and the status reads Idle.
    runtime.analytics.lock().unwrap().providers.clear();
    let calm = runtime.build_analytics_spec("dev_plausible", &settings, false);
    assert_eq!(
        calm.atmosphere,
        Some(SurfaceAtmosphere::Analytics(
            AnalyticsAtmosphereKind::Plausible { live_active: false }
        ))
    );
    assert!(calm.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::GalleryHeader {
            glyph: 0xE9D2,
            right_caption: Some(_),
            ..
        }
    )));
    assert!(!calm.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Hero { .. } | FlyoutBlock::MetricTiles(_) | FlyoutBlock::Chart { .. }
    )));
}

#[test]
fn kick_flyout_renders_live_and_clickable_offline_rows_with_followers() {
    use opentaskbar_ui::atmosphere::SurfaceAtmosphere;
    use opentaskbar_ui::flyout::FlyoutBlock;

    let mut settings = opentaskbar_core::settings::DockSettings::default();
    settings.extra.insert(
        KICK_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["xqc", "elraenn"]),
    );
    let runtime = WidgetRuntime::with_settings(&settings);
    {
        let mut cache = runtime.kick.lock().unwrap();
        cache.channels = vec![
            telemetry::KickChannelStatus {
                slug: "xqc".to_owned(),
                display_name: "xQc".to_owned(),
                is_live: true,
                title: "BIG STREAM".to_owned(),
                category_name: "Just Chatting".to_owned(),
                viewers: 7_669,
                followers: Some(1_942_619),
                started_at_unix: None,
            },
            telemetry::KickChannelStatus {
                slug: "elraenn".to_owned(),
                display_name: "Elraenn".to_owned(),
                is_live: false,
                title: String::new(),
                category_name: String::new(),
                viewers: 0,
                followers: Some(1_546_197),
                started_at_unix: None,
            },
        ];
    }
    let (spec, slugs) = runtime.kick_flyout_with_logins(&settings, true);
    assert_eq!(
        spec.atmosphere,
        Some(SurfaceAtmosphere::KickLive { live_count: 1 })
    );
    assert_eq!(slugs, vec!["xqc".to_owned(), "elraenn".to_owned()]);
    let rows: Vec<(u32, String, Option<String>, Option<String>)> = spec
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::GlyphActionRow {
                id,
                title,
                subtitle,
                badge,
                ..
            } => Some((*id, title.clone(), subtitle.clone(), badge.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, 100);
    assert_eq!(rows[0].1, "xQc");
    assert!(
        rows[0]
            .2
            .as_deref()
            .is_some_and(|s| s.contains("Just Chatting")
                && s.contains("1.9M")
                && s.contains("BIG STREAM"))
    );
    assert_eq!(rows[0].3.as_deref(), Some("7.7K"));

    assert_eq!(rows[1].0, 101);
    assert_eq!(rows[1].1, "Elraenn");
    assert_eq!(rows[1].3.as_deref(), Some("1.5M"));
}

#[test]
fn kick_chip_and_single_channel_hero_show_viewers_or_followers() {
    use opentaskbar_ui::flyout::FlyoutBlock;

    assert_eq!(kick_chip_label(false, 0, 0, 0, None), "—");
    assert_eq!(
        kick_chip_label(true, 1, 1, 7_669, Some(1_942_619)),
        "● 7.7K"
    );
    assert_eq!(kick_chip_label(true, 0, 1, 0, Some(1_546_197)), "1.5M");
    assert_eq!(kick_chip_label(true, 0, 1, 0, None), "0");
    assert_eq!(kick_chip_label(true, 2, 3, 7_669, Some(1_942_619)), "● 2");
    assert_eq!(kick_chip_label(true, 0, 3, 0, Some(1_546_197)), "0");

    let mut settings = opentaskbar_core::settings::DockSettings::default();
    settings.extra.insert(
        KICK_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["elraenn"]),
    );
    let mut runtime = WidgetRuntime::with_settings(&settings);
    {
        let mut cache = runtime.kick.lock().unwrap();
        cache.channels = vec![telemetry::KickChannelStatus {
            slug: "elraenn".to_owned(),
            display_name: "Elraenn".to_owned(),
            is_live: false,
            followers: Some(1_546_197),
            ..Default::default()
        }];
    }
    let spec = runtime.kick_flyout_with_logins(&settings, true).0;
    let hero_right = spec.blocks.iter().find_map(|b| match b {
        FlyoutBlock::HeroHeader { right_value, .. } => right_value.clone(),
        _ => None,
    });
    assert_eq!(hero_right.as_deref(), Some("1.5M"));

    let island = runtime.island_detail_spec("kick", &settings);
    assert_eq!(island.headline, "1.5M");
    assert_eq!(island.rows.len(), 1);
    assert_eq!(island.rows[0].label, "Elraenn");
    assert!(island.rows[0].value.contains("1.5M"));
    // The offline live card links to the channel instead of refresh / settings buttons.
    assert_eq!(island.actions.len(), 1);
    assert_eq!(island.actions[0].label, "kick.com/elraenn");
    let live = island.live.as_ref().expect("kick live card");
    assert!(!live.active);
    assert_eq!(live.meta, loc::t("KickOfflineSection"));
}

#[test]
fn youtube_chip_tracks_artwork_revision_even_without_timeline() {
    let runtime = WidgetRuntime::default();
    let channel_id = "@OpenTaskbar";
    runtime.social.lock().unwrap().youtube.data = Some(telemetry::YouTubeStats {
        title: "Channel".to_owned(),
        subscriber_count: 0,
        view_count: 0,
        video_count: 1,
        hidden_subscriber_count: false,
    });
    // Inject the configuration result so this fixture never depends on a local API key.
    let source = || {
        let chip = runtime.youtube_chip(true, channel_id, true);
        let snap = runtime.social.lock().unwrap().youtube.clone();
        let card = youtube_live_detail(true, channel_id, &snap, &runtime.media_snapshot());
        assert_eq!(chip.live_ambient().is_some(), card.active);
        chip.live_ambient()
    };
    assert!(source().is_none());
    {
        let mut media = runtime.media_session.lock().unwrap();
        media.title = "Video".to_owned();
        media.artist = "Channel".to_owned();
        media.playing = true;
    }
    assert_eq!(
        source().unwrap().palette,
        live_brand_palette(LivePlatform::YouTube)
    );
    assert!(
        runtime
            .youtube_chip(false, channel_id, true)
            .live_ambient()
            .is_none()
    );
    let art = media_ambient::sample_preview_artwork();
    let expected = media_ambient::extract_ambient_palette(art.0, art.1, &art.2).unwrap();
    {
        let mut media = runtime.media_session.lock().unwrap();
        media.cover_pixels = Some(art);
        media.artwork_revision += 1;
    }
    assert_eq!(source().unwrap().palette, expected);
    assert_eq!(runtime.media_ambient_palette(), Some(expected));
    runtime.media_session.lock().unwrap().artist = "Different channel".to_owned();
    assert!(source().is_none());
}

#[test]
fn live_widgets_feed_island_pills_and_expanded_cards() {
    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    settings.extra.insert(
        TWITCH_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["denizplays"]),
    );
    settings.extra.insert(
        KICK_CHANNELS_SETTING.to_owned(),
        serde_json::json!(["eceatolye"]),
    );
    let pill_of = |id: &str| match runtime.chip_spec(id, &settings, true) {
        WidgetChipSpec::Twitch { live, .. } | WidgetChipSpec::Kick { live, .. } => live,
        other => panic!("expected a live chip, got {other:?}"),
    };
    // Nobody live yet: no pill, and the expanded card offers the channel link only.
    assert_eq!(pill_of("twitch"), None);
    let mut runtime_mut = WidgetRuntime::default();
    let loading = runtime_mut.island_detail_spec("twitch", &settings);
    let live = loading.live.as_ref().expect("twitch live card");
    assert!(!live.active);
    assert_eq!(loading.actions.len(), 1);
    assert_eq!(loading.actions[0].id, "open");
    assert_eq!(loading.actions[0].label, "twitch.tv/denizplays");

    runtime.twitch.lock().unwrap().channels = vec![telemetry::TwitchChannelStatus {
        login: "denizplays".to_owned(),
        display_name: "denizplays".to_owned(),
        is_live: true,
        viewers: 2_418,
        ..Default::default()
    }];
    runtime.kick.lock().unwrap().channels = vec![telemetry::KickChannelStatus {
        slug: "eceatolye".to_owned(),
        display_name: "eceatolye".to_owned(),
        is_live: true,
        viewers: 384,
        ..Default::default()
    }];
    for platform in [LivePlatform::Twitch, LivePlatform::Kick] {
        let id = platform.brand_id();
        let dock = runtime.chip_spec(id, &settings, true).live_ambient();
        let island = runtime
            .island_chip_spec(id, &settings, false)
            .live_ambient();
        let card = runtime.island_live_detail(id, &settings).unwrap();
        assert_eq!(dock, island);
        assert_eq!(dock.unwrap().palette, live_brand_palette(card.platform));
        assert!(dock.unwrap().playing && card.active);
        assert!(
            runtime
                .chip_spec(id, &DockSettings::default(), true)
                .live_ambient()
                .is_none()
        );
    }
    let twitch = pill_of("twitch").expect("twitch pill");
    assert_eq!(
        (
            twitch.channel.as_str(),
            twitch.monogram.as_str(),
            twitch.viewers.as_str()
        ),
        ("denizplays", "D", "2,418")
    );
    assert_eq!(pill_of("kick").expect("kick pill").viewers, "384");

    // Unconfigured YouTube keeps its setup actions and has no playback pill.
    let youtube = runtime_mut.island_detail_spec("social_youtube", &settings);
    assert!(
        youtube
            .live
            .as_ref()
            .is_some_and(|live| live.link.is_none())
    );
    assert!(youtube.actions.iter().any(|action| action.id == "settings"));
    assert!(matches!(
        runtime.chip_spec("social_youtube", &settings, true),
        WidgetChipSpec::Social { playback: None, .. }
    ));
    // Other widgets never carry a live card.
    assert!(
        runtime_mut
            .island_detail_spec("clock", &settings)
            .live
            .is_none()
    );
}

#[test]
fn timer_toggle_books_running_time_and_ignores_paused_time() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let ago = |secs| {
        std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(secs))
            .expect("uptime exceeds the test interval")
    };

    // Three paused seconds since the last tick must not count after Start.
    runtime.last_tick = ago(3);
    assert!(runtime.handle_island_detail_action("stopwatch", "toggle", &settings));
    runtime.tick_timers(&settings);
    assert!(runtime.stopwatch_running);
    assert_eq!(runtime.stopwatch_secs, 0);

    // Two running seconds since the last tick must count on Pause.
    runtime.last_tick = ago(2);
    assert!(runtime.handle_island_detail_action("stopwatch", "toggle", &settings));
    assert!(!runtime.stopwatch_running);
    assert_eq!(runtime.stopwatch_secs, 2);
}

#[test]
fn unconfigured_and_paused_cards_offer_a_setup_action() {
    let mut runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    settings.set_git_status_repo_path(String::new());
    settings.set_clipboard_history_enabled(false);
    let first_action = |runtime: &mut WidgetRuntime, settings: &DockSettings, id: &str| {
        runtime
            .island_detail_spec(id, settings)
            .actions
            .first()
            .map(|action| action.id.clone())
    };
    for (id, expected) in [
        ("gitstatus", "open_settings"),
        ("clipboardhistory", "open_flyout"),
        ("quicknotes", "open_flyout"),
        ("clock", "open_flyout"),
    ] {
        assert_eq!(
            first_action(&mut runtime, &settings, id).as_deref(),
            Some(expected),
            "{id}"
        );
    }
    settings.set_clipboard_history_enabled(true);
    assert_eq!(
        first_action(&mut runtime, &settings, "clipboardhistory").as_deref(),
        Some("open_settings")
    );
}

#[test]
fn git_cards_state_their_status_once() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    for id in ["gitstatus", "githubactivity"] {
        let spec = runtime.island_detail_spec(id, &settings);
        // The card draws the developer body: its title and the status cell.
        let dev = spec.dev.expect("developer body");
        let IslandDevBody::StatGrid { cells, .. } = dev.body else {
            panic!("{id}: expected a status grid");
        };
        assert_eq!(dev.title, spec.title, "{id}");
        assert!(cells.iter().all(|cell| cell.value != dev.title), "{id}");
    }
}

#[test]
fn countdown_preset_resets_the_timer_and_leaves_other_timers_alone() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    assert!(runtime.handle_island_detail_action("countdown", "toggle", &settings));
    assert!(runtime.handle_island_detail_action("stopwatch", "toggle", &settings));
    assert!(runtime.countdown_running);

    assert!(runtime.handle_island_detail_action("countdown", "preset:5", &settings));
    assert!(!runtime.countdown_running);
    assert_eq!(runtime.countdown_total_secs, 300);
    assert_eq!(runtime.countdown_remaining_secs, 300);
    assert!(runtime.stopwatch_running);

    assert!(!runtime.handle_island_detail_action("countdown", "preset:7", &settings));
    assert!(!runtime.handle_island_detail_action("focus", "preset:5", &settings));
    assert_eq!(runtime.countdown_total_secs, 300);
}

#[test]
fn clock_detail_has_no_empty_state() {
    let mut runtime = WidgetRuntime::default();
    let spec = runtime.island_detail_spec("clock", &DockSettings::default());
    assert!(spec.empty.is_none());
}

#[test]
fn period_progress_widgets_render_chips_flyouts_and_island_cards() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    assert_eq!(registry::canonical_widget_id("date"), "clock");
    assert_eq!(
        registry::canonical_widget_id("week_progress"),
        "weekprogress"
    );
    assert_eq!(
        registry::canonical_widget_id("month_progress"),
        "monthprogress"
    );
    assert_eq!(
        registry::canonical_widget_id("year_progress"),
        "yearprogress"
    );

    for (id, min_seg, max_seg) in [
        ("dayprogress", 24u32, 24u32),
        ("weekprogress", 7, 7),
        ("monthprogress", 28, 31),
        ("yearprogress", 12, 12),
    ] {
        let chip = runtime.chip_spec(id, &settings, true);
        assert!(matches!(chip, WidgetChipSpec::DayProgress { .. }), "{id}");
        let tip = runtime.build_hover_tooltip(id, None, &settings);
        assert!(!tip.is_empty(), "{id}");
        let flyout = WidgetRuntime::build_period_progress_spec(id);
        assert!(!flyout.blocks.is_empty(), "{id}");
        assert!(
            matches!(
                runtime.island_system_pill(id, &settings),
                Some(island_system::SystemPill::Day { .. })
            ),
            "{id}"
        );
        let detail = runtime.island_system_detail(id, &settings);
        assert!(
            matches!(
                detail,
                Some((_, island_system::SystemCard::Day { segments, .. }))
                    if (min_seg..=max_seg).contains(&segments)
            ),
            "{id}"
        );
    }
}

#[test]
fn unconfigured_social_widgets_use_compact_empty_state() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    for id in ["social_x", "social_instagram", "social_youtube"] {
        let spec = runtime.island_detail_spec(id, &settings);
        assert!(spec.empty.is_some(), "{id} should use IslandEmptyState");
    }
}

#[test]
fn period_progress_display_modes_reach_dock_chips_and_island_pills() {
    use opentaskbar_core::settings::PeriodProgressChipMode;

    let runtime = WidgetRuntime::default();
    let mut settings = DockSettings::default();
    let cases = [
        ("dayprogress", "DayProgressUnit"),
        ("weekprogress", "WeekProgressUnit"),
        ("monthprogress", "MonthProgressUnit"),
        ("yearprogress", "YearProgressUnit"),
    ];

    for (id, unit_key) in cases {
        for (mode, expected_w) in [
            (PeriodProgressChipMode::Both, 112.0),
            (PeriodProgressChipMode::Bar, 76.0),
            (PeriodProgressChipMode::Percent, 52.0),
        ] {
            settings.set_period_progress_chip_mode(id, mode);
            assert!(
                (runtime.widget_width_dips_with_settings(id, &settings) - expected_w).abs()
                    < f32::EPSILON,
                "{id} {mode:?} width"
            );
            let spec = runtime.chip_spec(id, &settings, true);
            assert!(
                matches!(
                    spec,
                    WidgetChipSpec::DayProgress {
                        mode: actual_mode,
                        ref percent,
                        ..
                    } if actual_mode == mode && !percent.is_empty()
                ),
                "{id} {mode:?} spec"
            );
            assert!(
                matches!(
                    runtime.island_system_pill(id, &settings),
                    Some(island_system::SystemPill::Day { mode: actual_mode, .. })
                        if actual_mode == mode
                ),
                "{id} {mode:?} island pill"
            );
            let tooltip = runtime.build_hover_tooltip(id, None, &settings);
            assert!(
                tooltip.contains(&loc::t(unit_key)),
                "{id} tooltip should preserve {unit_key}: {tooltip}"
            );
        }
    }
}

#[test]
fn period_progress_flyout_uses_compact_sky_layout() {
    use opentaskbar_ui::atmosphere::SurfaceAtmosphere;
    use opentaskbar_ui::flyout::PeriodVisual;

    for id in [
        "dayprogress",
        "weekprogress",
        "monthprogress",
        "yearprogress",
    ] {
        let spec = WidgetRuntime::build_period_progress_spec(id);
        assert!((spec.width_dips - 360.0).abs() < f32::EPSILON, "{id}");
        assert!(
            matches!(
                (id, spec.atmosphere),
                ("dayprogress", Some(SurfaceAtmosphere::DayProgress(_)))
                    | ("weekprogress", Some(SurfaceAtmosphere::WeekProgress))
                    | ("monthprogress", Some(SurfaceAtmosphere::MonthProgress))
                    | ("yearprogress", Some(SurfaceAtmosphere::YearProgress))
            ),
            "{id}"
        );
        assert!(
            spec.blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::HeaderBar { .. })),
            "{id} should lead with HeaderBar"
        );
        assert!(
            spec.blocks.iter().any(|b| matches!(
                (id, b),
                (
                    "dayprogress",
                    FlyoutBlock::PeriodVisual(PeriodVisual::DayArc { .. })
                ) | (
                    "weekprogress",
                    FlyoutBlock::PeriodVisual(PeriodVisual::WeekBars { .. })
                ) | (
                    "monthprogress",
                    FlyoutBlock::PeriodVisual(PeriodVisual::MonthGrid { .. })
                ) | (
                    "yearprogress",
                    FlyoutBlock::PeriodVisual(PeriodVisual::YearDots { .. })
                )
            )),
            "{id} should emit its dedicated PeriodVisual"
        );
        assert!(
            spec.blocks
                .iter()
                .any(|b| matches!(b, FlyoutBlock::PeriodFooter { .. })),
            "{id} should end with PeriodFooter"
        );
    }
}

#[test]
fn storage_flyout_includes_explorer_and_disk_cleanup_button_bars() {
    let drives = vec![
        telemetry::DriveSpace {
            letter: 'C',
            free_gb: 120.0,
            total_gb: 500.0,
        },
        telemetry::DriveSpace {
            letter: 'D',
            free_gb: 400.0,
            total_gb: 1000.0,
        },
    ];
    let spec = WidgetRuntime::build_storage_spec(&drives);
    let drive_ids: Vec<u32> = spec
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::DriveCapacity { id, .. } => *id,
            _ => None,
        })
        .collect();
    assert_eq!(drive_ids, vec![STORAGE_DRIVE_BASE, STORAGE_DRIVE_BASE + 1]);

    let button_bars: Vec<&[opentaskbar_ui::flyout::FlyoutButton]> = spec
        .blocks
        .iter()
        .filter_map(|block| match block {
            FlyoutBlock::ButtonBar(buttons) => Some(buttons.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(button_bars.len(), 1);
    assert_eq!(button_bars[0].len(), 1);
    assert_eq!(button_bars[0][0].id, STORAGE_TOGGLE_CLEANUP);
    assert_eq!(button_bars[0][0].label, loc::t("StorageDiskCleanup"));
    assert!(!button_bars[0][0].primary);
    assert!(button_bars[0][0].full_width);
    assert_eq!(button_bars[0][0].glyph, Some(0xEA99));
}

#[test]
fn storage_island_card_includes_explorer_and_disk_cleanup_actions() {
    let mut runtime = WidgetRuntime::default();
    let settings = DockSettings::default();
    let spec = runtime.island_detail_spec("storage", &settings);
    let action_ids: Vec<&str> = spec.actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(action_ids, vec!["explorer", "disk_cleanup"]);
    assert_eq!(spec.actions[0].label, loc::t("OpenFileExplorer"));
    assert_eq!(spec.actions[1].label, loc::t("StorageDiskCleanup"));
}

#[test]
fn weather_flyout_renders_hourly_strip_daily_range_rows_and_failure_banner() {
    let settings = DockSettings::default();
    let cache = telemetry::WeatherCache {
        city: "Izmir".to_owned(),
        temp_c: "22°".to_owned(),
        temp_c_val: Some(22.0),
        feels_like: "21°".to_owned(),
        feels_like_c_val: Some(21.0),
        condition: "Light rain".to_owned(),
        kind: telemetry::WeatherKind::Rain,
        humidity: "68%".to_owned(),
        wind: "14 km/h".to_owned(),
        wind_kmh_val: Some(14.0),
        hourly: vec![
            telemetry::WeatherHourlyPoint {
                hour_label: "14:00".to_owned(),
                temp_c: 22.0,
                kind: telemetry::WeatherKind::Rain,
                precip_prob: Some(60),
            },
            telemetry::WeatherHourlyPoint {
                hour_label: "15:00".to_owned(),
                temp_c: 21.0,
                kind: telemetry::WeatherKind::Cloudy,
                precip_prob: Some(30),
            },
            telemetry::WeatherHourlyPoint {
                hour_label: "16:00".to_owned(),
                temp_c: 19.0,
                kind: telemetry::WeatherKind::Clear,
                precip_prob: Some(0),
            },
        ],
        forecast_days: vec![
            ("Tue".to_owned(), "Rain".to_owned(), "16° / 23°".to_owned()),
            ("Wed".to_owned(), "Clear".to_owned(), "15° / 25°".to_owned()),
        ],
        forecast_hi_lo_c: vec![(Some(23.0), Some(16.0)), (Some(25.0), Some(15.0))],
        forecast_kinds: vec![telemetry::WeatherKind::Rain, telemetry::WeatherKind::Clear],
        fetch_failed: true,
        last_fetch: Some(std::time::Instant::now()),
        ..Default::default()
    };

    let spec = WidgetRuntime::weather_spec(&cache, &settings, true);
    assert!(spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::WeatherSummary {
            columns,
            feels_like: Some(_),
            ..
        } if columns.len() == 3
    )));
    assert!(!spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::HourlyStrip(_) | FlyoutBlock::DailyRangeRow { .. }
    )));
    let daily_rows = spec
        .blocks
        .iter()
        .filter(|b| matches!(b, FlyoutBlock::WeatherForecastRow { .. }))
        .count();
    assert_eq!(daily_rows, 2);
    assert!(spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::StateBanner {
            kind: opentaskbar_ui::flyout::FlyoutStateKind::Stale,
            ..
        }
    )));
}

#[test]
fn currency_converter_formats_forward_and_swapped_rates_and_builds_controls() {
    let display = currency::CurrencyDisplay {
        pair: "USD/EUR".to_owned(),
        base: "USD".to_owned(),
        quote: "EUR".to_owned(),
        rate: Some("0.9200".to_owned()),
        rate_value: Some(0.92),
        change: Some("+0.42%".to_owned()),
        change_positive: true,
        stale: true,
        status_key: "CurrencyStatusStale",
        published_on: Some("2026-01-15".to_owned()),
        high_30d: Some("0.9250".to_owned()),
        low_30d: Some("0.9120".to_owned()),
        history: vec![Some(0.915), Some(0.918), Some(0.92)],
    };
    assert_eq!(
        currency::format_converted_currency("100", display.rate_value, false, "USD", "EUR"),
        "92.00 EUR"
    );
    assert_eq!(
        currency::format_converted_currency("92", display.rate_value, true, "USD", "EUR"),
        "100.00 USD"
    );
    assert_eq!(
        currency::format_converted_currency("12,5", display.rate_value, false, "USD", "EUR"),
        "11.50 EUR"
    );

    let spec = WidgetRuntime::currency_spec_with_converter(&display, true, "100", false);
    assert!(spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::TextInput { id, .. } if *id == currency::CURRENCY_INPUT_AMOUNT
    )));
    assert!(spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::ButtonBar(btns) if btns.iter().any(|btn| btn.id == currency::CURRENCY_ACTION_SWAP)
    )));
    assert!(spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::StateBanner {
            kind: opentaskbar_ui::flyout::FlyoutStateKind::Stale,
            ..
        }
    )));
}

#[test]
fn stock_and_crypto_flyouts_expose_mode_controls_and_status_banners() {
    let crypto_display = crypto::CryptoDisplay {
        symbol: "BTC".to_owned(),
        pinned_symbol: "BTC".to_owned(),
        pair: "BTC/USD".to_owned(),
        price: Some("$84,250".to_owned()),
        high_price: Some("$85,100".to_owned()),
        low_price: Some("$81,920".to_owned()),
        change: Some("+2.84%".to_owned()),
        change_positive: true,
        stale: false,
        status_key: "CryptoStatusAvailable",
        period_label: "24H".to_owned(),
        as_of: Some("Just now".to_owned()),
        history: vec![Some(82_100.0), Some(83_400.0), Some(84_250.0)],
        watchlist: vec![crypto::CryptoAssetDisplay {
            symbol: "ETH".to_owned(),
            pair: "ETH/USD".to_owned(),
            price: Some("$3,120".to_owned()),
            change: Some("-0.94%".to_owned()),
            change_positive: Some(false),
            day_change: Some("-0.94%".to_owned()),
            status_key: "CryptoStatusAvailable",
        }],
    };
    let crypto_spec = WidgetRuntime::crypto_spec_with_period(&crypto_display, true, 24);
    assert!(crypto_spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::GalleryHeader {
            right_caption: Some(cap),
            ..
        } if cap == "24H"
    )));
    assert!(crypto_spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::StatRow { label, .. } if label.contains("ETH")
    )));

    let unconfigured_stock = stock_market::StockMarketDisplay {
        symbol: "INDEXA".to_owned(),
        exchange: "US".to_owned(),
        currency: Some("USD".to_owned()),
        price: None,
        last_trade: None,
        previous_close: None,
        change: None,
        change_positive: true,
        freshness: None,
        stale: false,
        status_key: "StockMarketNotConfigured",
        period: opentaskbar_core::settings::StockMarketPeriod::Day,
        candles: Vec::new(),
    };
    let stock_line = WidgetRuntime::stock_market_spec_with_mode(&unconfigured_stock, true, false);
    assert!(stock_line.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::StateBanner {
            kind: opentaskbar_ui::flyout::FlyoutStateKind::Unconfigured,
            ..
        }
    )));
}

#[test]
fn email_disclosure_rows_toggle_expanded_state() {
    let rt = WidgetRuntime::default();
    let settings = DockSettings::default();
    let display = email::EmailActivityDisplay {
        total_unread: Some(3),
        accounts: vec![telemetry::EmailAccountSnapshot {
            address: "user@example.com".to_owned(),
            provider: telemetry::EmailProvider::Generic,
            unread_count: Some(3),
            state: telemetry::EmailAccountState::Available,
            stale: false,
        }],
        state_key: "EmailAvailable",
        stale: false,
    };
    let collapsed = rt.email_activity_spec_with_expanded("email", &display, &settings, true, None);
    assert!(collapsed.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::DisclosureRow {
            id: 100,
            expanded: false,
            ..
        }
    )));
    let expanded =
        rt.email_activity_spec_with_expanded("email", &display, &settings, true, Some(0));
    assert!(expanded.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::DisclosureRow {
            id: 100,
            expanded: true,
            ..
        }
    )));
}

#[test]
fn git_status_flyout_renders_callout_for_commit_and_empty_banner_when_unconfigured() {
    let rt = WidgetRuntime::default();
    let settings = DockSettings::default();
    let empty_display = git_status::GitStatusDisplay {
        state_key: "GitStatusChooseRepository",
        ..Default::default()
    };
    let empty_spec = rt.git_status_spec(&empty_display, &settings, true);
    assert!(empty_spec.blocks.iter().any(|b| matches!(
        b,
        FlyoutBlock::StateBanner {
            kind: opentaskbar_ui::flyout::FlyoutStateKind::Unconfigured,
            ..
        }
    )));

    let populated_display = git_status::GitStatusDisplay {
        repository_name: Some("workspace".to_owned()),
        branch: Some("main".to_owned()),
        ahead: Some(2),
        behind: Some(0),
        changed_files: Some(3),
        last_commit_sha: Some("a1b2c3d".to_owned()),
        last_commit_subject: Some("Refine layout geometry".to_owned()),
        state_key: "GitStatusAvailable",
        stale: false,
    };
    let populated = rt.git_status_spec(&populated_display, &settings, true);
    assert!(
        populated
            .blocks
            .iter()
            .any(|b| matches!(b, FlyoutBlock::Callout { .. }))
    );
}

#[test]
fn dump_lead_d_flyout_pngs_when_requested() {
    let Some(out_dir) = std::env::var_os("OPENTASKBAR_DUMP_FLYOUT_PNGS") else {
        return;
    };
    let out_path = std::path::PathBuf::from(out_dir);
    std::fs::create_dir_all(&out_path).expect("create flyout png output dir");

    let save_spec = |name: &str, spec: &opentaskbar_ui::flyout::FlyoutSpec, is_dark: bool| {
        let (w, h, bgra) = opentaskbar_ui::flyout::render_flyout_spec_offscreen(spec, is_dark, 1.0)
            .unwrap_or_else(|| panic!("offscreen render failed for {name}"));
        let mut rgba = Vec::with_capacity(bgra.len());
        for px in bgra.as_chunks::<4>().0 {
            let a = px[3];
            let (r, g, b) = if a == 0 {
                (0, 0, 0)
            } else if a == 255 {
                (px[2], px[1], px[0])
            } else {
                let af = f32::from(a);
                (
                    ((f32::from(px[2]) * 255.0) / af).min(255.0) as u8,
                    ((f32::from(px[1]) * 255.0) / af).min(255.0) as u8,
                    ((f32::from(px[0]) * 255.0) / af).min(255.0) as u8,
                )
            };
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        let img = image::RgbaImage::from_raw(w, h, rgba).expect("valid rgba buffer");
        let suffix = if is_dark { "dark" } else { "light" };
        img.save(out_path.join(format!("{name}-{suffix}.png")))
            .expect("save png");
    };

    let rt = WidgetRuntime::default();
    let settings = DockSettings::default();

    // 1. Weather (rain atmosphere + hourly strip + 5-day shared-scale ranges)
    let weather_cache = telemetry::WeatherCache {
        city: "Coastal Harbor".to_owned(),
        temp_c: "19°".to_owned(),
        temp_c_val: Some(19.0),
        feels_like: "18°".to_owned(),
        feels_like_c_val: Some(18.0),
        condition: "Light rain".to_owned(),
        kind: telemetry::WeatherKind::Rain,
        humidity: "74%".to_owned(),
        wind: "16 km/h".to_owned(),
        wind_kmh_val: Some(16.0),
        today_range: "14° / 20°".to_owned(),
        today_hi_c: Some(20.0),
        today_lo_c: Some(14.0),
        last_fetch: Some(std::time::Instant::now()),
        hourly: vec![
            telemetry::WeatherHourlyPoint {
                hour_label: "14:00".to_owned(),
                temp_c: 19.0,
                kind: telemetry::WeatherKind::Rain,
                precip_prob: Some(70),
            },
            telemetry::WeatherHourlyPoint {
                hour_label: "15:00".to_owned(),
                temp_c: 18.0,
                kind: telemetry::WeatherKind::Rain,
                precip_prob: Some(55),
            },
            telemetry::WeatherHourlyPoint {
                hour_label: "16:00".to_owned(),
                temp_c: 18.0,
                kind: telemetry::WeatherKind::Cloudy,
                precip_prob: Some(30),
            },
            telemetry::WeatherHourlyPoint {
                hour_label: "17:00".to_owned(),
                temp_c: 17.0,
                kind: telemetry::WeatherKind::Cloudy,
                precip_prob: Some(15),
            },
            telemetry::WeatherHourlyPoint {
                hour_label: "18:00".to_owned(),
                temp_c: 16.0,
                kind: telemetry::WeatherKind::Clear,
                precip_prob: Some(0),
            },
            telemetry::WeatherHourlyPoint {
                hour_label: "19:00".to_owned(),
                temp_c: 15.0,
                kind: telemetry::WeatherKind::Clear,
                precip_prob: Some(0),
            },
        ],
        forecast_days: vec![
            ("Tue".to_owned(), "Rain".to_owned(), "14° / 20°".to_owned()),
            (
                "Wed".to_owned(),
                "Cloudy".to_owned(),
                "13° / 22°".to_owned(),
            ),
            ("Thu".to_owned(), "Clear".to_owned(), "15° / 24°".to_owned()),
            ("Fri".to_owned(), "Clear".to_owned(), "16° / 25°".to_owned()),
            ("Sat".to_owned(), "Storm".to_owned(), "12° / 19°".to_owned()),
        ],
        forecast_hi_lo_c: vec![
            (Some(20.0), Some(14.0)),
            (Some(22.0), Some(13.0)),
            (Some(24.0), Some(15.0)),
            (Some(25.0), Some(16.0)),
            (Some(19.0), Some(12.0)),
        ],
        forecast_kinds: vec![
            telemetry::WeatherKind::Rain,
            telemetry::WeatherKind::Cloudy,
            telemetry::WeatherKind::Clear,
            telemetry::WeatherKind::Clear,
            telemetry::WeatherKind::Storm,
        ],
        ..Default::default()
    };
    let weather_spec_dark = WidgetRuntime::weather_spec(&weather_cache, &settings, true);
    save_spec("01-weather", &weather_spec_dark, true);
    let weather_spec_light = WidgetRuntime::weather_spec(&weather_cache, &settings, false);
    save_spec("01-weather", &weather_spec_light, false);

    // 1b. Turkish Weather fixture at 328 DIP identical to owner reference sample data (test only).
    loc::set_language("tr-TR");
    let weather_tr_cache = telemetry::WeatherCache {
        city: "İstanbul".to_owned(),
        temp_c: "7".to_owned(),
        temp_c_val: Some(7.0),
        condition: "Bulutlu".to_owned(),
        feels_like: "5°".to_owned(),
        feels_like_c_val: Some(5.0),
        humidity: "%74".to_owned(),
        wind: "7 km/sa".to_owned(),
        wind_kmh_val: Some(7.0),
        today_hi_c: Some(9.0),
        today_lo_c: Some(1.0),
        kind: telemetry::WeatherKind::Cloudy,
        forecast_days: vec![
            (
                "Çarşamba".to_owned(),
                "Bulutlu".to_owned(),
                "6° / 1°".to_owned(),
            ),
            (
                "Perşembe".to_owned(),
                "Parçalı bulutlu".to_owned(),
                "8° / 0°".to_owned(),
            ),
            (
                "Cuma".to_owned(),
                "Bulutlu".to_owned(),
                "11° / 2°".to_owned(),
            ),
        ],
        forecast_hi_lo_c: vec![
            (Some(6.0), Some(1.0)),
            (Some(8.0), Some(0.0)),
            (Some(11.0), Some(2.0)),
        ],
        forecast_kinds: vec![
            telemetry::WeatherKind::Cloudy,
            telemetry::WeatherKind::Clear,
            telemetry::WeatherKind::Cloudy,
        ],
        ..Default::default()
    };
    let weather_tr_dark = WidgetRuntime::weather_spec(&weather_tr_cache, &settings, true);
    save_spec("01-weather-tr", &weather_tr_dark, true);

    // 2. Crypto
    let crypto_display = crypto::CryptoDisplay {
        symbol: "BTC".to_owned(),
        pinned_symbol: "BTC".to_owned(),
        pair: "BTC/USD".to_owned(),
        price: Some("$84,250.40".to_owned()),
        high_price: Some("$85,100.00".to_owned()),
        low_price: Some("$81,920.00".to_owned()),
        change: Some("+2.84%".to_owned()),
        change_positive: true,
        stale: false,
        status_key: "CryptoStatusAvailable",
        period_label: "24H".to_owned(),
        as_of: Some("2m ago".to_owned()),
        history: vec![
            Some(82_100.0),
            Some(82_450.0),
            Some(82_900.0),
            Some(83_400.0),
            Some(83_120.0),
            Some(83_880.0),
            Some(84_250.4),
        ],
        watchlist: vec![
            crypto::CryptoAssetDisplay {
                symbol: "ETH".to_owned(),
                pair: "ETH/USD".to_owned(),
                price: Some("$3,120.15".to_owned()),
                change: Some("-0.94%".to_owned()),
                change_positive: Some(false),
                day_change: Some("-0.94%".to_owned()),
                status_key: "CryptoStatusAvailable",
            },
            crypto::CryptoAssetDisplay {
                symbol: "SOL".to_owned(),
                pair: "SOL/USD".to_owned(),
                price: Some("$168.50".to_owned()),
                change: Some("+4.12%".to_owned()),
                change_positive: Some(true),
                day_change: Some("+4.12%".to_owned()),
                status_key: "CryptoStatusAvailable",
            },
        ],
    };
    let crypto_spec = WidgetRuntime::crypto_spec_with_period(&crypto_display, true, 24);
    save_spec("02-crypto", &crypto_spec, true);

    // 3. Currency
    let currency_display = currency::CurrencyDisplay {
        pair: "USD/EUR".to_owned(),
        base: "USD".to_owned(),
        quote: "EUR".to_owned(),
        rate: Some("0.9214".to_owned()),
        rate_value: Some(0.9214),
        change: Some("+0.38%".to_owned()),
        change_positive: true,
        stale: false,
        status_key: "CurrencyStatusAvailable",
        published_on: Some("2026-01-15".to_owned()),
        high_30d: Some("0.9255".to_owned()),
        low_30d: Some("0.9162".to_owned()),
        history: vec![
            Some(0.9175),
            Some(0.9190),
            Some(0.9182),
            Some(0.9204),
            Some(0.9218),
            Some(0.9214),
        ],
    };
    let currency_spec =
        WidgetRuntime::currency_spec_with_converter(&currency_display, true, "250", false);
    save_spec("03-currency", &currency_spec, true);

    // 4. Stock Market (Line + Candlestick)
    let stock_display = stock_market::StockMarketDisplay {
        symbol: "INDEXA".to_owned(),
        exchange: "US".to_owned(),
        currency: Some("USD".to_owned()),
        price: Some("$214.85".to_owned()),
        last_trade: Some("$214.80".to_owned()),
        previous_close: Some("$211.42".to_owned()),
        change: Some("+1.62%".to_owned()),
        change_positive: true,
        freshness: Some("1m ago".to_owned()),
        stale: false,
        status_key: "StockMarketStatusAvailable",
        period: opentaskbar_core::settings::StockMarketPeriod::Day,
        candles: vec![
            telemetry::StockCandle {
                timestamp_unix: 1_700_000_000,
                open: 211.4,
                high: 213.2,
                low: 211.1,
                close: 212.8,
            },
            telemetry::StockCandle {
                timestamp_unix: 1_700_003_600,
                open: 212.8,
                high: 214.0,
                low: 212.2,
                close: 213.5,
            },
            telemetry::StockCandle {
                timestamp_unix: 1_700_007_200,
                open: 213.5,
                high: 214.6,
                low: 212.9,
                close: 213.1,
            },
            telemetry::StockCandle {
                timestamp_unix: 1_700_010_800,
                open: 213.1,
                high: 215.4,
                low: 213.0,
                close: 214.9,
            },
            telemetry::StockCandle {
                timestamp_unix: 1_700_014_400,
                open: 214.9,
                high: 216.4,
                low: 214.2,
                close: 214.85,
            },
        ],
    };
    let stock_line = WidgetRuntime::stock_market_spec_with_mode(&stock_display, true, false);
    save_spec("04-stockmarket-line", &stock_line, true);
    let stock_candle = WidgetRuntime::stock_market_spec_with_mode(&stock_display, true, true);
    save_spec("04-stockmarket-candle", &stock_candle, true);

    // 5. Awake
    let awake_snap = awake::AwakeSnapshot {
        mood: opentaskbar_ui::atmosphere::CaffeineMood::ActiveTimed,
        remaining_secs: Some(2_730),
        preset_minutes: Some(60),
        keep_display: true,
        default_minutes: 60,
    };
    let awake_spec = awake::build_awake_flyout(&awake_snap, true);
    save_spec("05-awake", &awake_spec, true);

    // 6. Keyboard
    let kb_spec = opentaskbar_ui::flyout::FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: 296.0,
        blocks: vec![
            FlyoutBlock::GalleryHeader {
                glyph: 0xE765,
                glyph_color: (96, 165, 250),
                title: loc::t("WidgetKeyboardLayout"),
                right_caption: None,
            },
            FlyoutBlock::ActionRow {
                id: 1,
                title: "English (US)".to_owned(),
                subtitle: Some("US".to_owned()),
                badge: Some("✓".to_owned()),
                icon: None,
                destructive: false,
            },
            FlyoutBlock::ActionRow {
                id: 2,
                title: "Turkish Q".to_owned(),
                subtitle: Some("TR".to_owned()),
                badge: None,
                icon: None,
                destructive: false,
            },
        ],
    };
    save_spec("06-keyboard", &kb_spec, true);

    // 7. Git Status
    let git_display = git_status::GitStatusDisplay {
        repository_name: Some("core-workspace".to_owned()),
        branch: Some("feat/ui-motion".to_owned()),
        ahead: Some(3),
        behind: Some(1),
        changed_files: Some(4),
        last_commit_sha: Some("c9e4f12".to_owned()),
        last_commit_subject: Some(
            "Add shared flyout height transitions and tabular figures".to_owned(),
        ),
        state_key: "GitStatusAvailable",
        stale: false,
    };
    let git_spec = rt.git_status_spec(&git_display, &settings, true);
    save_spec("07-gitstatus", &git_spec, true);

    // 8. GitHub Activity (Heatmap + Repo PR/Issue/Review)
    let mut gh_blocks = Vec::new();
    let gh_data = telemetry::DeveloperData::GitHubActivity {
        login: "maintainer".to_owned(),
        today: 6,
        week: 28,
        month: 112,
        year: 1_240,
        streak: 19,
        dock_cells: [2; telemetry::HEATMAP_DOCK_DAYS],
        flyout_cells: (0..telemetry::HEATMAP_FLYOUT_DAYS)
            .map(|i| ((i * 3 + 1) % 5) as u8)
            .collect(),
        island_cells: vec![2; telemetry::HEATMAP_ISLAND_DAYS],
        island_start_day: 20_000,
    };
    developer::build_flyout_blocks(
        &gh_data,
        developer::DeveloperFlyoutState::default(),
        &mut gh_blocks,
    );
    let gh_heatmap_spec = opentaskbar_ui::flyout::FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: 364.0,
        blocks: gh_blocks,
    };
    save_spec("08-githubactivity-heatmap", &gh_heatmap_spec, true);

    let gh_repo_display = github_activity::GitHubActivityDisplay {
        repository: Some("org/core-app".to_owned()),
        account_login: Some("maintainer".to_owned()),
        open_pull_requests: Some(5),
        open_issues: Some(14),
        reviews_requested: Some(2),
        pull_requests: vec![telemetry::GitHubItemSummary {
            number: 412,
            title: "Refactor shared animation easing".to_owned(),
            html_url: "https://github.com/org/core-app/pull/412".to_owned(),
        }],
        issues: vec![telemetry::GitHubItemSummary {
            number: 409,
            title: "Fix high-DPI chart stroke alignment".to_owned(),
            html_url: "https://github.com/org/core-app/issues/409".to_owned(),
        }],
        reviews: vec![],
        latest_workflow: None,
        state_key: "GitHubActivityAvailable",
        stale: false,
    };
    let gh_repo_spec = rt.github_activity_spec(&gh_repo_display, &settings, true);
    save_spec("08-githubactivity-repo", &gh_repo_spec, true);

    // 9. Email (one expanded DisclosureRow)
    let email_display = email::EmailActivityDisplay {
        total_unread: Some(5),
        accounts: vec![
            telemetry::EmailAccountSnapshot {
                address: "work@example.com".to_owned(),
                provider: telemetry::EmailProvider::Generic,
                unread_count: Some(5),
                state: telemetry::EmailAccountState::Available,
                stale: false,
            },
            telemetry::EmailAccountSnapshot {
                address: "alerts@example.org".to_owned(),
                provider: telemetry::EmailProvider::Generic,
                unread_count: Some(0),
                state: telemetry::EmailAccountState::Available,
                stale: false,
            },
        ],
        state_key: "EmailAvailable",
        stale: false,
    };
    let email_spec =
        rt.email_activity_spec_with_expanded("email", &email_display, &settings, true, Some(0));
    save_spec("09-email", &email_spec, true);

    // 10. Analytics
    {
        let mut an = rt.analytics.lock().expect("analytics lock");
        an.providers.insert(
            "dev_datafast",
            telemetry::AnalyticsSnapshot {
                primary_count: Some(14_820),
                secondary_count: Some(3_410),
                trend_pct: Some(12.4),
                secondary_trend_pct: Some(8.2),
                daily: vec![
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-09".to_owned(),
                        count: 1_840,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-10".to_owned(),
                        count: 2_120,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-11".to_owned(),
                        count: 2_490,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-12".to_owned(),
                        count: 2_310,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-13".to_owned(),
                        count: 2_890,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-14".to_owned(),
                        count: 1_620,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-15".to_owned(),
                        count: 1_550,
                    },
                ],
                loading: false,
                error: None,
                last_fetched: Some(std::time::Instant::now()),
                next_retry_at: None,
                config_fingerprint: String::new(),
                generation: 1,
            },
        );
    }
    let analytics_spec = rt.build_analytics_spec("dev_datafast", &settings, true);
    save_spec("10-analytics", &analytics_spec, true);
    loc::set_language("en-US");
}

#[test]
fn stock_day_range_uses_full_width_stat_row_for_both_endpoints() {
    let display = stock_market::StockMarketDisplay {
        symbol: "INDEXA".to_owned(),
        exchange: "US".to_owned(),
        currency: Some("USD".to_owned()),
        price: Some("$214.85".to_owned()),
        last_trade: Some("$214.80".to_owned()),
        previous_close: Some("$211.42".to_owned()),
        change: Some("+1.62%".to_owned()),
        change_positive: true,
        freshness: Some("1m ago".to_owned()),
        stale: false,
        status_key: "StockMarketStatusAvailable",
        period: opentaskbar_core::settings::StockMarketPeriod::Day,
        candles: vec![
            telemetry::StockCandle {
                timestamp_unix: 1,
                open: 212.0,
                high: 214.1,
                low: 211.10,
                close: 213.4,
            },
            telemetry::StockCandle {
                timestamp_unix: 2,
                open: 213.4,
                high: 216.40,
                low: 213.0,
                close: 214.85,
            },
        ],
    };
    for show_candles in [false, true] {
        let spec = WidgetRuntime::stock_market_spec_with_mode(&display, true, show_candles);
        assert_eq!(spec.width_dips, 380.0);
        assert!(spec.blocks.iter().any(|block| matches!(
            block,
            FlyoutBlock::StatRow { label, value }
                if label == &loc::t("StockDayRange")
                    && value.contains("$211.10")
                    && value.contains("$216.40")
        )));
    }
}

#[test]
fn weather_uses_gallery_summary_and_unboxed_columns_without_boxed_tiles() {
    let settings = DockSettings::default();
    let cache = telemetry::WeatherCache {
        city: "Coastal Harbor".to_owned(),
        temp_c: "19".to_owned(),
        condition: "Light rain".to_owned(),
        feels_like: "18°C".to_owned(),
        feels_like_c_val: Some(18.0),
        humidity: "74%".to_owned(),
        wind: "16 km/h".to_owned(),
        wind_kmh_val: Some(16.0),
        kind: telemetry::WeatherKind::Rain,
        ..Default::default()
    };
    let spec = WidgetRuntime::weather_spec(&cache, &settings, true);
    assert_eq!(spec.width_dips, 328.0);
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::WeatherSummary {
            location,
            condition,
            feels_like: Some(feels),
            columns,
            ..
        } if location == "Coastal Harbor"
            && condition == "Light rain"
            && feels.contains("18")
            && columns.len() == 3
    )));
    assert!(!spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::HeroHeader { .. } | FlyoutBlock::MetricTiles(_)
    )));
}

#[test]
fn github_repo_header_omits_sentence_status_and_wraps_it_in_note() {
    let rt = WidgetRuntime::default();
    let settings = DockSettings::default();
    let display = github_activity::GitHubActivityDisplay {
        repository: Some("org/core-app".to_owned()),
        account_login: Some("maintainer".to_owned()),
        open_pull_requests: Some(5),
        open_issues: Some(14),
        reviews_requested: Some(2),
        pull_requests: Vec::new(),
        issues: Vec::new(),
        reviews: Vec::new(),
        latest_workflow: None,
        state_key: "GitHubActivityAvailable",
        stale: false,
    };
    let spec = rt.github_activity_spec(&display, &settings, true);
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::GalleryHeader {
            title,
            right_caption: None,
            ..
        } if title == &loc::t("WidgetGitHubActivity")
    )));
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == &loc::t("GitHubActivityAvailable")
    )));
}

#[test]
fn analytics_peak_day_uses_full_width_stat_row_and_wraps_setup_hint() {
    let rt = WidgetRuntime::default();
    let settings = DockSettings::default();
    {
        let mut guard = rt.analytics.lock().expect("analytics lock");
        guard.providers.insert(
            "dev_datafast",
            telemetry::AnalyticsSnapshot {
                primary_count: Some(14_820),
                secondary_count: None,
                trend_pct: Some(12.4),
                secondary_trend_pct: None,
                daily: vec![
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-12".to_owned(),
                        count: 2_310,
                    },
                    telemetry::AnalyticsDailyPoint {
                        date: "2026-01-13".to_owned(),
                        count: 2_890,
                    },
                ],
                loading: false,
                error: None,
                last_fetched: Some(std::time::Instant::now()),
                next_retry_at: None,
                config_fingerprint: String::new(),
                generation: 1,
            },
        );
    }
    let spec = rt.build_analytics_spec("dev_datafast", &settings, true);
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::StatRow { label, value }
            if label == &loc::t("AnalyticsPeakDay")
                && value.contains("2026-01-13")
                && value.contains(&telemetry::format_exact_count(2_890))
    )));
    assert!(
        !spec
            .blocks
            .iter()
            .any(|block| matches!(block, FlyoutBlock::ShareBarRow { .. }))
    );

    // Unconfigured empty analytics renders wrapped setup hint Note without truncation.
    rt.analytics
        .lock()
        .expect("analytics lock")
        .providers
        .clear();
    let empty_spec = rt.build_analytics_spec("dev_datafast", &settings, true);
    let expected_hint = if !telemetry::analytics_has_api_key("dev_datafast") {
        loc::t("AnalyticsConfigureHint")
    } else {
        loc::t("AnalyticsSiteMissing")
    };
    assert!(empty_spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == &expected_hint
    )));
}

#[test]
fn email_connected_accounts_summary_renders_as_full_width_note() {
    let rt = WidgetRuntime::default();
    let settings = DockSettings::default();
    let display = email::EmailActivityDisplay {
        total_unread: Some(5),
        accounts: vec![
            telemetry::EmailAccountSnapshot {
                address: "work@example.com".to_owned(),
                provider: telemetry::EmailProvider::Outlook,
                unread_count: Some(5),
                state: telemetry::EmailAccountState::Available,
                stale: false,
            },
            telemetry::EmailAccountSnapshot {
                address: "alerts@example.org".to_owned(),
                provider: telemetry::EmailProvider::Generic,
                unread_count: Some(0),
                state: telemetry::EmailAccountState::Available,
                stale: false,
            },
        ],
        state_key: "EmailAvailable",
        stale: false,
    };
    let spec = rt.email_activity_spec_with_expanded("email", &display, &settings, true, Some(0));
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::GalleryHeader {
            right_caption: Some(rv),
            ..
        } if rv == &loc::t_fmt("EmailUnreadCount", &["5"])
    )));
    let expected = loc::t_fmt("EmailConnectedAccounts", &["2"]);
    assert!(spec.blocks.iter().any(|block| matches!(
        block,
        FlyoutBlock::Note(text) if text == &expected
    )));
}
