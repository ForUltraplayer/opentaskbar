#[path = "../../../../../tools/desktop_audit.rs"]
mod audit;
use audit::Mode;
#[test]
#[ignore = "opens Windows audit sheets"]
fn desktop_populated() {
    run(Mode::Populated);
}
#[test]
#[ignore = "opens Windows audit sheets"]
fn desktop_empty() {
    run(Mode::Empty);
}

use super::*;
use crate::flyout_detail::{StorageFlyoutState, build_storage_gallery_spec};
use crate::local_widgets::*;
use opentaskbar_core::local_widget_data::{ClipboardEntryContent, LocalWidgetData};
use opentaskbar_platform::power_mode::*;
use opentaskbar_ui::flyout::*;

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
                name: "Sessiz".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_POWER_SAVER,
                name: "Güç tasarrufu".into(),
                is_active: false,
            },
            PowerPlan {
                id: GUID_PLAN_BALANCED,
                name: "Dengeli".into(),
                is_active: true,
            },
            PowerPlan {
                id: GUID_PLAN_HIGH_PERFORMANCE,
                name: "Yüksek performans".into(),
                is_active: false,
            },
        ],
        active_plan: Some(GUID_PLAN_BALANCED),
        available: true,
    }
}

fn populate(runtime: &mut WidgetRuntime, settings: &mut DockSettings) {
    runtime.wifi_on = true;
    runtime.bluetooth_on = true;
    runtime.cpu_pct = 32;
    runtime.ram_pct = 62;
    runtime.gpu_pct = 43;
    runtime.gpu_samples = 4;
    runtime.gpu_temp_c = Some(61);
    runtime.stopwatch_secs = 139;
    runtime.stopwatch_cs = 35;
    runtime.stopwatch_laps = vec![(54, 31), (97, 42)];
    runtime.countdown_total_secs = 900;
    runtime.countdown_remaining_secs = 526;
    runtime.net.adapter_name = "Wi-Fi".into();
    runtime.net.rx_bps = Some(13_002_342);
    runtime.net.tx_bps = Some(3_355_443);
    runtime.net.session_rx = Some(2_815_047_680);
    runtime.net.session_tx = Some(421_031_000);
    for i in 0..60 {
        let t = i as f32;
        let wave = 0.42 + 0.16 * (t * 0.27).sin() + 0.1 * (t * 1.4).cos() + 0.18 * (t * 0.53).sin();
        runtime.stats.cpu_history.push(wave);
        runtime
            .net_down_history
            .push_back((wave * 23_000_000.0) as u64);
        runtime.net_up_history.push_back(
            ((0.4 + 0.12 * (t * 0.51).cos() + 0.08 * (t * 0.9).sin()) * 7_000_000.0) as u64,
        );
    }
    for (name, bytes, cpu) in [
        ("Tarayıcı", 1_491_200_000, 12.4),
        ("Kod düzenleyici", 724_000_000, 8.3),
        ("Müzik", 145_000_000, 2.6),
    ] {
        runtime.stats_top.lock().unwrap().push(TopProcessRow {
            name: name.into(),
            bytes,
            cpu_percent: Some(cpu),
            ..Default::default()
        });
    }
    for key in [TWITCH_CHANNELS_SETTING, KICK_CHANNELS_SETTING] {
        settings
            .extra
            .insert(key.to_owned(), serde_json::json!(["oyunatolyesi"]));
    }
    runtime
        .twitch
        .lock()
        .unwrap()
        .channels
        .push(telemetry::TwitchChannelStatus {
            login: "oyunatolyesi".into(),
            display_name: "Oyun Atölyesi".into(),
            game_name: "Strateji".into(),
            title: "Akşam yayını".into(),
            is_live: true,
            viewers: 12480,
            followers: Some(48200),
            ..Default::default()
        });
    runtime
        .kick
        .lock()
        .unwrap()
        .channels
        .push(telemetry::KickChannelStatus {
            slug: "oyunatolyesi".into(),
            display_name: "Oyun Atölyesi".into(),
            category_name: "Sohbet".into(),
            title: "Soru ve cevap".into(),
            is_live: true,
            viewers: 3280,
            followers: Some(12400),
            ..Default::default()
        });
    settings.youtube_channel_id = "@kentarsivi".into();
    let mut social = runtime.social.lock().unwrap();
    social.youtube.data = Some(telemetry::YouTubeStats {
        title: "Kent Arşivi".into(),
        subscriber_count: 48200,
        view_count: 1_245_000,
        video_count: 87,
        hidden_subscriber_count: false,
        avatar_url: None,
    });
    let stats = telemetry::SocialFollowerStats {
        handle: "kentarsivi".into(),
        display_name: "Kent Arşivi".into(),
        followers: 41800,
        following: Some(312),
        delta_24h: Some(184),
        avatar_url: None,
    };
    social.x.data = Some(stats.clone());
    social.instagram.data = Some(stats.clone());
    social.twitch.data = Some(stats.clone());
    social.kick.data = Some(stats);
}

fn run(mode: Mode) {
    let full = matches!(mode, Mode::Populated);
    let mut settings = DockSettings::default();
    let mut runtime = WidgetRuntime::default();
    let mut audio = telemetry::AudioTelemetry::default();
    let mut focus = crate::focus_break::FocusSession::default();
    let mut network = QuickNetworkSnapshot {
        scanned: true,
        ..Default::default()
    };
    let mut store = LocalWidgetStore::from_path_for_test("unused-test-path".into());
    let mut data = LocalWidgetData::default();
    let mut book = sticky_notes::NoteBook::default();
    let mut drives = Vec::new();
    if full {
        screen_time::warm_sample_icons();
        populate(&mut runtime, &mut settings);
        use opentaskbar_platform::brightness::{
            BrightnessController, BrightnessSource, MockBrightnessBackend, MonitorBrightness,
        };

        let monitors = vec![
            MonitorBrightness {
                id: r"\\.\display1".to_owned(),
                name: "Dahili ekran".to_owned(),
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
                name: "Stüdyo ekranı".to_owned(),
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
                name: "HDMI giriş".to_owned(),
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

        runtime.brightness = Arc::new(BrightnessController::with_backend(backend, Duration::ZERO));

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

        focus.running = true;
        focus.remaining_secs = 1080;
        focus.session_number = 2;
        audio.audio = (66, false);
        audio.mic = Some((34, false));
        audio.out_name = Some("Stüdyo kulaklığı".into());
        audio.in_name = Some("Dahili mikrofon".into());
        audio.sessions.push(media_ext::AudioAppSession {
            session_id: "player".into(),
            app_name: "Müzik".into(),
            exe_path: None,
            volume: 46,
            muted: false,
            icon_glyph: 0xe8d6,
        });
        drives.push(telemetry::DriveSpace {
            letter: 'C',
            total_gb: 512.,
            free_gb: 176.,
        });
        drives.push(telemetry::DriveSpace {
            letter: 'D',
            total_gb: 1024.,
            free_gb: 330.,
        });
        network.bluetooth.push(QuickBluetoothRow {
            name: "Kulaklık".into(),
            battery: Some(78),
            glyph: telemetry::BluetoothDeviceKind::Headphones.fluent_glyph_u16(),
            device_type_key: "BluetoothTypeHeadphones",
            connected: true,
        });
        network.expanded_bluetooth = Some("Kulaklık".into());
        for (ssid, connected) in [("Stüdyo", true), ("Atölye", false)] {
            network.wifi.push(quick_network::WifiNetwork {
                ssid: ssid.into(),
                signal_bars: 3,
                secured: true,
                connected,
                hidden: false,
                band: None,
                security: quick_network::WifiSecurity::Wpa2,
                sign_in: quick_network::WifiSignIn::Saved,
            });
        }
        network.expanded_wifi = Some("Stüdyo".into());
        let id = book.add("Alışveriş").unwrap();
        book.set_item(id, 0, "Kahve").unwrap();
        for (time, title) in [
            (1, "Sunumu düzenle"),
            (2, "Tasarım toplantısı"),
            (3, "Haftalık plan"),
        ] {
            data.add_note(title.into(), "Ölçek ve kontrast denetimi".into(), time)
                .unwrap();
            data.add_task(title.into(), time).unwrap();
            data.add_clipboard_entry(ClipboardEntryContent::Text(title.into()), None, time, 10)
                .unwrap();
            data.add_file_reference(format!(r"C:\Test\{title}.pdf"), time, 10)
                .unwrap();
        }
    }
    store.publish_load(Ok((data, None)));
    audit::render(mode, "panels", |is_dark, glass, scale| {
        let mut samples = if full {
            crate::team_b_flyout_dump_tests::service_panels(is_dark)
        } else {
            std::collections::BTreeMap::default()
        };
        let mut images = Vec::new();
        let ids = crate::registry::BUILTINS
            .iter()
            .filter(|w| w.catalog && widget_has_flyout(&w.id))
            .map(|w| w.id.as_ref())
            .chain(["wifi", "bluetooth", "wirelessdetail", "awake-menu"]);
        for id in ids {
            let sample_key = match id {
                "dev_github_activity" => "contributionmap",
                "dev_plausible" => "analytics",
                other => other,
            };
            let spec = if let Some(panel) = samples.remove(sample_key) {
                panel
            } else {
                match id {
                    "prayer" if full => crate::team_b_flyout_dump_tests::prayer_panel(is_dark),
                    _ if full && telemetry::DeveloperWidget::from_id(id).is_some() => {
                        developer_panel(id, is_dark)
                    }
                    "clock" => WidgetRuntime::build_calendar_spec_with_now(
                        2026,
                        12,
                        Some((2026, 12, 15)),
                        flyout::CalendarView::Days,
                        &crate::reminders::ReminderBook::default(),
                        None,
                        &settings,
                        (2026, 12, 15),
                        14,
                        30,
                        "14:30".into(),
                    ),
                    "stopwatch" => runtime.build_stopwatch_spec(is_dark),
                    "countdown" => runtime.build_countdown_spec(is_dark),
                    "stats" => runtime.build_stats_spec(&settings, is_dark),
                    "netspeed" => runtime.build_netspeed_gallery_spec(&settings, is_dark),
                    "dayprogress" | "weekprogress" | "monthprogress" | "yearprogress" => {
                        WidgetRuntime::build_period_progress_spec_at(
                            id, 2026, 12, 15, 14, 30, is_dark,
                        )
                    }
                    "prayer" => runtime.prayer_flyout_for(id, &settings, is_dark),
                    "weather" => WidgetRuntime::weather_spec(
                        &runtime.weather_snapshot_for_widget(id, &settings),
                        &settings,
                        is_dark,
                    ),
                    "powermode" => power_mode::build_power_mode_flyout(
                        &battery_laptop_snapshot(PowerMode::Balanced),
                        &power_mode::PowerModeFlyoutSession::default(),
                    ),
                    "bluetoothbattery" => {
                        wireless_battery_flyout::sample_wireless_flyout_grid(if full {
                            4
                        } else {
                            0
                        })
                    }
                    "wirelessdetail" if full => {
                        wireless_battery_flyout::sample_wireless_flyout_detail_hover()
                    }
                    "wirelessdetail" => {
                        wireless_battery_flyout::sample_wireless_flyout_detail_no_history()
                    }
                    "storage" => build_storage_gallery_spec(
                        &StorageFlyoutState::new(drives.clone()),
                        is_dark,
                    ),
                    "audio" => WidgetRuntime::audio_panel(is_dark, None, &audio.sessions, &audio),
                    "brightness" => {
                        runtime.build_brightness_spec(&settings, is_dark, &mut Vec::new())
                    }
                    "quicksettings" => quick_settings_panel(&runtime, &settings, is_dark, false),
                    "wifi" => runtime.network_picker_spec(
                        &network,
                        is_dark,
                        NetworkPickerFocus::Wifi,
                        true,
                    ),
                    "bluetooth" => runtime.network_picker_spec(
                        &network,
                        is_dark,
                        NetworkPickerFocus::Bluetooth,
                        true,
                    ),
                    "keyboard" => runtime
                        .keyboard_flyout_spec(&[(1, "TR".into(), "Türkçe Q".into())], is_dark),
                    "focus" => crate::focus_break::build_focus_flyout(&focus, is_dark),
                    "awake" | "awake-menu" => awake::build_awake_flyout(
                        &if full {
                            awake::AwakeSnapshot {
                                mood: opentaskbar_ui::atmosphere::CaffeineMood::ActiveTimed,
                                remaining_secs: Some(2730),
                                preset_minutes: Some(60),
                                keep_display: true,
                                default_minutes: 60,
                            }
                        } else {
                            runtime.awake.snapshot(&settings, Instant::now())
                        },
                        id == "awake-menu",
                        is_dark,
                    ),
                    "screentime" if full => screen_time::sample_screen_time_flyout_spec(6),
                    "screentime" => screen_time::build_screen_time_flyout(
                        &opentaskbar_widgets::screen_time::ScreenTimeStore::default(),
                        opentaskbar_widgets::screen_time::CivilDate {
                            year: 2026,
                            month: 12,
                            day: 15,
                        },
                        6,
                        true,
                    ),
                    "twitch" => runtime.twitch_flyout_with_logins(&settings).0,
                    "kick" => runtime.kick_flyout_with_logins(&settings, is_dark).0,
                    "stickynotes" => sticky_notes::NotesPanel::default().spec(&book, is_dark),
                    "quicknotes" => quick_notes_spec(&store, &QuickNotesView::default(), is_dark),
                    "todo" => todo_spec(&store, &TodoView::default(), is_dark),
                    "filedrop" => file_drop_spec(&store, &FileDropView::default(), is_dark),
                    "clipboardhistory" => clipboard_history_spec(
                        &store,
                        &ClipboardHistoryView::default(),
                        true,
                        is_dark,
                    ),
                    "currency" => WidgetRuntime::currency_spec(
                        &runtime.currency_widget_display(id, &settings),
                        is_dark,
                    ),
                    "crypto" => WidgetRuntime::crypto_spec(
                        &crypto_display_for_symbol_from_shared(
                            &runtime.crypto,
                            None,
                            &settings,
                            true,
                        ),
                        is_dark,
                    ),
                    "stockmarket" => WidgetRuntime::stock_market_spec(
                        &runtime.stock_market_widget_display(id, &settings, true),
                        is_dark,
                    ),
                    "gitstatus" => runtime.git_status_spec(
                        &runtime.git_status_display_for_id(id),
                        &settings,
                        is_dark,
                    ),
                    "githubactivity" => runtime.github_activity_spec(
                        &runtime.github_activity_display_for_id(id),
                        &settings,
                        is_dark,
                    ),
                    "email" => runtime.email_activity_spec_with_expanded(
                        id,
                        &email_activity_display_from_shared(&runtime.email_activity),
                        &settings,
                        is_dark,
                        None,
                    ),
                    "dev_plausible" | "dev_datafast" | "dev_dub" => {
                        runtime.build_analytics_spec(id, &settings, is_dark)
                    }
                    "social_youtube" => runtime.youtube_panel(&settings, full),
                    "social_twitch" | "social_kick" | "social_x" | "social_instagram" => {
                        let handle = match (full, id) {
                            (false, _) => "",
                            (_, "social_twitch" | "social_kick") => "oyunatolyesi",
                            _ => "kentarsivi",
                        };
                        runtime.follower_panel(
                            telemetry::SocialFollowerPlatform::from_widget_id(id).unwrap(),
                            handle,
                            full,
                        )
                    }
                    _ if telemetry::DeveloperWidget::from_id(id).is_some() => {
                        runtime.live_spec(id, &settings, is_dark)
                    }
                    _ => panic!("no builder {id}"),
                }
            };

            let mut border = BorderStyle::from_widget_settings(is_dark, &settings);
            border.glass_mode = glass;
            border.glass_config.enabled = glass;
            let (w, h, bgra) =
                render_flyout_spec_with_border_bgra(&spec, is_dark, scale, border).unwrap();
            images.push((
                id.to_owned(),
                image::RgbaImage::from_raw(w, h, bgra).unwrap(),
            ));
        }
        assert_eq!(images.len(), 53);
        images.sort_by_key(|(_, img)| std::cmp::Reverse(img.height()));
        images
    });
}
fn developer_panel(id: &str, dark: bool) -> FlyoutSpec {
    use telemetry::DeveloperData as Data;
    let stars = vec![401, 419, 424, 451, 478, 500, 513];
    let item = |number, title: &str| telemetry::GitHubItem {
        number,
        title: title.to_owned(),
        repo: "test/dock".to_owned(),
        url: String::new(),
        updated_at: "2026-12-15T12:00:00Z".into(),
    };
    let data = match id {
        "dev_resend" => Data::Resend {
            sent: 1520,
            delivered: 1488,
            statuses: [("delivered".to_owned(), 1488), ("bounced".into(), 32)].into(),
            domains: Some(3),
        },

        "dev_supabase" => Data::Supabase {
            name: "Kent Arşivi".into(),
            status: "ACTIVE_HEALTHY".into(),
            project_ref: "test".into(),
            region: Some("eu-central-1".into()),
            requests: Some(41800),
        },

        "dev_linear" => Data::Linear {
            name: "Tasarım".into(),
            assigned: 4,
            started: 2,
            high_priority: 1,
            issues: vec![
                serde_json::from_value(serde_json::json!({
                "identifier":"UI-42",
                "title":"Açık tema renklerini denetle",
                "priority":2,
                "state":{"name":"Devam ediyor","type":"started"}
                }))
                .unwrap(),
            ],
        },

        "dev_github_notifications" => Data::GitHubNotifications {
            login: "test".into(),
            open_prs: 1,
            open_issues: 1,
            prs: vec![item(41, "Ağ grafiğini güncelle")],
            issues: vec![item(42, "Yüksek DPI hizalaması")],
        },

        "dev_github_overview" => Data::GitHubOverview {
            login: "test".into(),
            stars: 513,
            day_growth: 13,
            week_growth: 35,
            month_growth: 62,
            year_growth: 112,
            day_series: stars.clone(),
            week_series: stars.clone(),
            month_series: stars.clone(),
            year_series: stars,
            top_repos: vec![telemetry::StarredRepo {
                name: "test/dock".into(),
                url: String::new(),
                stars: 513,
                recent_growth: 13,
            }],
        },

        "dev_leetcode" => Data::LeetCode {
            username: "test".into(),
            solved: 230,
            easy: 90,
            medium: 100,
            hard: 40,
            streak: 18,
            active: 92,
            ranking: Some(8210),
            dock_cells: [1; telemetry::HEATMAP_DOCK_DAYS],
            flyout_cells: (0..112).map(|i| ((i * 7 + i / 7) % 5) as u8).collect(),
        },

        _ => panic!("missing developer data for {id}"),
    };
    let mut blocks = Vec::new();
    developer::build_flyout_blocks(
        &data,
        developer::DeveloperFlyoutState::default(),
        &mut blocks,
        crate::flyout_detail::gallery_tones(dark),
    );
    let gallery = matches!(blocks.first(), Some(FlyoutBlock::Gallery { .. }));
    FlyoutSpec {
        atmosphere: None,
        title: if gallery {
            "".into()
        } else {
            widget_name(id).into()
        },
        subtitle: None,
        width_dips: developer::DETAIL_WIDTH,
        blocks,
    }
}
