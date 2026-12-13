// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(
    clippy::duration_suboptimal_units,
    clippy::redundant_closure_for_method_calls
)]
use crate::ui::flyout::FlyoutButton;
use crate::widgets::*;
use opentaskbar_platform::quick_network;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// `MessageBeep` type for the "Default Beep" system sound (`MB_OK`).
const VOLUME_FEEDBACK_BEEP: u32 = 0;

/// Sound to play when a volume slider is released, as the Windows volume flyout does:
/// the "Default Beep" at the new level, or nothing while the output is muted. The user's
/// sound scheme decides what (if anything) is heard.
#[must_use]
pub(crate) const fn volume_feedback_beep(muted: bool) -> Option<u32> {
    if muted {
        None
    } else {
        Some(VOLUME_FEEDBACK_BEEP)
    }
}

/// Plays [`volume_feedback_beep`] for the current output state.
fn play_volume_feedback() {
    let (_, muted) = get_audio_state();
    if let Some(kind) = volume_feedback_beep(muted) {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MessageBeep(u_type: u32) -> i32;
        }
        // SAFETY: `MessageBeep` is a stateless, asynchronous Win32 sound call.
        unsafe {
            let _ = MessageBeep(kind);
        }
    }
}

#[cfg(test)]
#[test]
fn releasing_a_volume_slider_beeps_unless_the_output_is_muted() {
    // MB_OK = the "Default Beep" sound the Windows volume flyout plays.
    assert_eq!(volume_feedback_beep(false), Some(0));
    assert_eq!(volume_feedback_beep(true), None);
}
/// Flyout click ID of the first row in the Keyboard Layout widget flyout.
const KEYBOARD_ROW_BASE: u32 = 100;

/// Cached Wi-Fi/Bluetooth lists are reused for this long before a silent
/// background refresh. Reopening the picker inside the window is instant.
const QUICK_NETWORK_CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
struct QuickBluetoothRow {
    name: String,
    battery: Option<u8>,
    glyph: u16,
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // distinct per-radio loading/scanned flags
struct QuickNetworkSnapshot {
    wifi: Vec<quick_network::WifiNetwork>,
    bluetooth: Vec<QuickBluetoothRow>,
    wifi_access_denied: bool,
    loading: bool,
    bluetooth_loading: bool,
    message: Option<String>,
    update: Option<flyout::LiveUpdateHandle>,
    scanned: bool,
    /// SSID awaiting a password entry in the picker (secured-network click).
    wifi_password_target: Option<String>,
    /// Last committed password text for `wifi_password_target`; the inline
    /// Bağlan button connects with it (Enter/click-away only store it).
    wifi_password_value: String,
    /// Committed SSID text for a hidden-network prompt (empty-SSID target).
    wifi_hidden_ssid_value: String,
    refreshed: Option<Instant>,
    bluetooth_refreshed: Option<Instant>,
    /// Radio state when the cached list was produced; a toggle invalidates it.
    radios: (bool, bool),
}

fn quick_network_snapshot() -> &'static Mutex<QuickNetworkSnapshot> {
    static SNAPSHOT: OnceLock<Mutex<QuickNetworkSnapshot>> = OnceLock::new();
    SNAPSHOT.get_or_init(|| Mutex::new(QuickNetworkSnapshot::default()))
}

/// Pairs the WinRT paired-device list with the unified battery snapshot. Matching is
/// MAC-first: the peer's PnP instance and the battery row's stable id must resolve to
/// the same canonical `bt:<MAC12>` (surviving different friendly names), falling back
/// to an exact name match and then the cleaned-name substring heuristic. Only
/// verified-live rows show a battery; a stale or disconnected row (or an unknown
/// level) leaves `battery: None` — never a made-up `0`.
fn quick_bluetooth_rows(
    peers: Vec<quick_network::BluetoothPeer>,
    battery: &[telemetry::BluetoothBatteryDevice],
) -> Vec<QuickBluetoothRow> {
    peers
        .into_iter()
        .map(|peer| {
            let peer_bt = telemetry::canonical_bt_id(&peer.instance_id);
            let lower = peer.name.to_lowercase();
            let meta = peer_bt
                .as_deref()
                .and_then(|bt| {
                    battery.iter().find(|device| {
                        telemetry::canonical_bt_id(&device.id)
                            .is_some_and(|device_bt| device_bt.eq_ignore_ascii_case(bt))
                    })
                })
                .or_else(|| {
                    battery
                        .iter()
                        .find(|device| device.name.eq_ignore_ascii_case(&peer.name))
                })
                .or_else(|| {
                    battery.iter().find(|device| {
                        let name = device.name.to_lowercase();
                        !name.is_empty() && (name.contains(&lower) || lower.contains(&name))
                    })
                });
            let kind = meta.map_or_else(
                || telemetry::classify_bluetooth_device(&peer.name, &peer.instance_id),
                |device| device.kind,
            );
            QuickBluetoothRow {
                name: peer.name,
                battery: meta
                    .filter(|device| device.is_live())
                    .map(|device| device.percent.min(100) as u8),
                glyph: kind.fluent_glyph_u16(),
            }
        })
        .collect()
}

static QUICK_NETWORK_SCANNING: AtomicBool = AtomicBool::new(false);
static QUICK_BLUETOOTH_SCANNING: AtomicBool = AtomicBool::new(false);

fn start_quick_network_scan(
    update: flyout::LiveUpdateHandle,
    wifi_on: bool,
    bluetooth_on: bool,
    bt_live_battery: Vec<telemetry::BluetoothBatteryDevice>,
) {
    // Wi-Fi and Bluetooth scans run on separate supervised threads: a hung
    // Bluetooth enumeration must not block the Wi-Fi list (or wedge the
    // scanning flag) forever.
    let (start_wifi, start_bluetooth, wifi_silent, bluetooth_silent) = {
        let mut state = quick_network_snapshot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let radios_changed = state.radios != (wifi_on, bluetooth_on);
        let wifi_stale = state
            .refreshed
            .is_none_or(|at| at.elapsed() >= QUICK_NETWORK_CACHE_TTL);
        let bluetooth_stale = state
            .bluetooth_refreshed
            .is_none_or(|at| at.elapsed() >= QUICK_NETWORK_CACHE_TTL);
        state.update = Some(update);
        state.message = None;
        let start_wifi = radios_changed || wifi_stale;
        let start_bluetooth = radios_changed || bluetooth_stale;
        if start_wifi && state.refreshed.is_none() {
            state.loading = true;
        }
        if start_bluetooth && state.bluetooth_refreshed.is_none() {
            state.bluetooth_loading = true;
        }
        (
            start_wifi,
            start_bluetooth,
            state.refreshed.is_some(),
            state.bluetooth_refreshed.is_some(),
        )
    };
    if start_wifi && !QUICK_NETWORK_SCANNING.swap(true, Ordering::SeqCst) {
        let spawned = std::thread::Builder::new()
            .name("opentaskbar-quick-network".to_owned())
            .spawn(move || {
                let scan = quick_network::scan_wifi();
                let (handle, changed) = {
                    let mut state = quick_network_snapshot()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let changed = state.wifi != scan.networks
                        || state.wifi_access_denied
                            != (scan.access == quick_network::WifiAccess::Denied);
                    state.wifi = scan.networks;
                    state.wifi_access_denied = scan.access == quick_network::WifiAccess::Denied;
                    state.loading = false;
                    state.scanned = true;
                    state.refreshed = Some(Instant::now());
                    state.radios = (wifi_on, bluetooth_on);
                    (state.update.clone(), changed)
                };
                QUICK_NETWORK_SCANNING.store(false, Ordering::SeqCst);
                if let Some(update) = handle
                    && (changed || !wifi_silent)
                {
                    update.notify();
                }
            });
        if spawned.is_err() {
            QUICK_NETWORK_SCANNING.store(false, Ordering::SeqCst);
            let mut state = quick_network_snapshot()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.loading = false;
            if !wifi_silent {
                state.message = Some(loc::t("QuickUnavailable"));
            }
        }
    }
    if start_bluetooth && !QUICK_BLUETOOTH_SCANNING.swap(true, Ordering::SeqCst) {
        let spawned = std::thread::Builder::new()
            .name("opentaskbar-quick-bluetooth".to_owned())
            .spawn(move || {
                // Supervised scan: enumeration can hang inside WinRT (observed
                // on Windows 11, where the async status query never returns),
                // so the inner thread is abandoned on timeout instead of
                // wedging this flag (and the Wi-Fi list) forever. The shared
                // cancel flag also stops the abandoned thread's bounded WinRT
                // waits as soon as the supervision window expires.
                let (tx, rx) = std::sync::mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = Arc::clone(&cancel);
                let inner = std::thread::Builder::new()
                    .name("opentaskbar-quick-bluetooth-scan".to_owned())
                    .spawn(move || {
                        let battery = telemetry::query_bluetooth_battery_unified(
                            &worker_cancel,
                            &bt_live_battery,
                        );
                        let rows = quick_bluetooth_rows(quick_network::bluetooth_peers(), &battery);
                        let _ = tx.send(rows);
                    });
                let rows = match inner {
                    Ok(_) => {
                        let rows = rx.recv_timeout(Duration::from_secs(12)).ok();
                        if rows.is_none() {
                            cancel.store(true, Ordering::SeqCst);
                        }
                        rows
                    }
                    Err(_) => None,
                };
                let (handle, changed) = {
                    let mut state = quick_network_snapshot()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let changed = rows.as_ref().is_some_and(|rows| state.bluetooth != *rows);
                    if let Some(rows) = rows {
                        state.bluetooth = rows;
                    }
                    state.bluetooth_loading = false;
                    state.bluetooth_refreshed = Some(Instant::now());
                    state.radios = (wifi_on, bluetooth_on);
                    (state.update.clone(), changed)
                };
                QUICK_BLUETOOTH_SCANNING.store(false, Ordering::SeqCst);
                if let Some(update) = handle
                    && (changed || !bluetooth_silent)
                {
                    update.notify();
                }
            });
        if spawned.is_err() {
            QUICK_BLUETOOTH_SCANNING.store(false, Ordering::SeqCst);
            let mut state = quick_network_snapshot()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.bluetooth_loading = false;
        }
    }
}

fn start_quick_wifi_connect(
    ssid: String,
    password: Option<String>,
    hidden: bool,
    update: flyout::LiveUpdateHandle,
    wifi_on: bool,
    bluetooth_on: bool,
) {
    {
        let mut state = quick_network_snapshot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.message = None;
        state.update = Some(update);
    }
    std::thread::Builder::new()
        .name("opentaskbar-quick-wifi".to_owned())
        .spawn(move || {
            let had_password = password.is_some();
            let retry_ssid = ssid.clone();
            let retry_password = password.clone();
            let connected = if hidden {
                quick_network::connect_wifi_hidden(&ssid, password.as_deref().unwrap_or(""))
            } else {
                quick_network::connect_wifi_with_password(&ssid, password.as_deref())
            };
            let update = if connected {
                let scan = quick_network::scan_wifi();
                let mut state = quick_network_snapshot()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state.wifi = scan.networks;
                state.wifi_access_denied = scan.access == quick_network::WifiAccess::Denied;
                state.loading = false;
                state.scanned = true;
                state.refreshed = Some(Instant::now());
                state.radios = (wifi_on, bluetooth_on);
                state.update.take()
            } else {
                // Keep the cached list: opening the Windows network flyout must not
                // erase the row the user just clicked. A failed password attempt
                // stays in our picker so the user can retry the network.
                if !had_password {
                    pins::launch("ms-availablenetworks:".to_owned());
                }
                let mut state = quick_network_snapshot()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state.loading = false;
                if had_password {
                    // Reopen the inline prompt under the same row for a retry.
                    state.wifi_password_target = Some(if hidden {
                        String::new()
                    } else {
                        retry_ssid.clone()
                    });
                    state.wifi_password_value = retry_password.clone().unwrap_or_default();
                    if hidden {
                        state.wifi_hidden_ssid_value = retry_ssid;
                    }
                }
                state.message = Some(loc::t(if had_password {
                    "QuickWiFiConnectFailed"
                } else {
                    "QuickChangeFailed"
                }));
                state.update.take()
            };
            if let Some(update) = update {
                update.notify();
            }
        })
        .ok();
}

impl WidgetRuntime {
    fn build_quick_network_spec(&self, is_dark: bool, focus: NetworkPickerFocus) -> FlyoutSpec {
        let _ = is_dark;
        let state = quick_network_snapshot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wifi_focus = focus == NetworkPickerFocus::Wifi;
        let password_target = state.wifi_password_target.clone();
        let mut blocks = Vec::new();
        let mut location_button = false;
        if wifi_focus {
            if state.loading {
                blocks.push(FlyoutBlock::Note(loc::t("QuickLoading")));
            } else if state.scanned && !state.radios.0 {
                // A switched-off radio is the real blocker; Windows may also report the
                // access request as denied then, which would wrongly blame location.
                blocks.push(FlyoutBlock::Note(loc::t("QuickWifiOff")));
            } else if state.wifi.is_empty() {
                if state.wifi_access_denied {
                    blocks.push(FlyoutBlock::Note(loc::t("QuickWifiLocationRequired")));
                    location_button = true;
                } else {
                    blocks.push(FlyoutBlock::Note(loc::t("QuickNoNetworks")));
                }
            } else {
                let mut prompt_shown = false;
                for (index, network) in state.wifi.iter().enumerate() {
                    blocks.push(FlyoutBlock::WifiNetworkRow {
                        id: 100 + index as u32,
                        ssid: if network.hidden {
                            loc::t("QuickHiddenNetwork")
                        } else {
                            network.ssid.clone()
                        },
                        signal_bars: network.signal_bars,
                        secured: network.secured,
                        connected: network.connected,
                    });
                    // The password field expands inline under the clicked
                    // network card; the list stays in place. Hidden networks
                    // also need their real SSID entered first.
                    if !prompt_shown && password_target.as_deref() == Some(network.ssid.as_str()) {
                        prompt_shown = true;
                        if network.hidden {
                            blocks.push(FlyoutBlock::TextInput {
                                id: 401,
                                label: loc::t("QuickWiFiSsidLabel"),
                                value: state.wifi_hidden_ssid_value.clone(),
                                numeric: false,
                                password: false,
                                min: 0.0,
                                max: 0.0,
                            });
                        }
                        blocks.push(FlyoutBlock::TextInput {
                            id: 400,
                            label: String::new(),
                            value: state.wifi_password_value.clone(),
                            numeric: false,
                            password: true,
                            min: 0.0,
                            max: 0.0,
                        });
                        blocks.push(FlyoutBlock::ButtonBar(vec![
                            FlyoutButton::new(303, loc::t("QuickWiFiConnect"), true),
                            FlyoutButton::new(304, loc::t("Cancel"), false).with_glyph(0xE711),
                        ]));
                    }
                }
            }
        } else if state.bluetooth_loading {
            blocks.push(FlyoutBlock::Note(loc::t("QuickLoading")));
        } else if state.bluetooth.is_empty() {
            blocks.push(FlyoutBlock::Note(loc::t("BluetoothNoDevices")));
        } else {
            for (index, peer) in state.bluetooth.iter().enumerate() {
                blocks.push(FlyoutBlock::BluetoothPeerRow {
                    id: 200 + index as u32,
                    name: peer.name.clone(),
                    battery: peer.battery,
                    glyph: peer.glyph,
                });
            }
        }
        if let Some(message) = &state.message {
            blocks.push(FlyoutBlock::Note(message.clone()));
        }
        drop(state);
        let buttons = if location_button {
            // One full-width action: the location page is the actual blocker, and
            // two half-width buttons truncate even short localizations.
            vec![
                FlyoutButton::new(301, loc::t("QuickOpenLocationSettings"), true)
                    .with_glyph(0xE707),
            ]
        } else if wifi_focus {
            vec![FlyoutButton::new(300, loc::t("NetworkSettings"), false).with_glyph(0xE701)]
        } else {
            vec![FlyoutButton::new(302, loc::t("QuickBluetoothSettings"), false).with_glyph(0xE702)]
        };
        blocks.push(FlyoutBlock::Spacer(10.0));
        blocks.push(FlyoutBlock::ButtonBar(buttons));
        FlyoutSpec {
            atmosphere: None,
            title: if wifi_focus {
                loc::t("WiFi")
            } else {
                loc::t("Bluetooth")
            },
            subtitle: None,
            width_dips: 320.0,
            blocks,
        }
    }

    /// One selectable row per installed keyboard layout, the active one highlighted.
    fn keyboard_layout_rows(
        &self,
        layouts: &[(isize, String, String)],
        id_base: u32,
    ) -> Vec<FlyoutBlock> {
        let active_hkl = active_keyboard_hkl(self.keyboard_target_hwnd);
        let active_code = active_keyboard_code();
        layouts
            .iter()
            .enumerate()
            .map(|(i, (hkl, code, display))| FlyoutBlock::BadgeRow {
                id: id_base + i as u32,
                code: code.clone(),
                title: display.clone(),
                active: if active_hkl != 0 {
                    *hkl == active_hkl
                } else {
                    code == &active_code
                },
            })
            .collect()
    }

    /// Switches the remembered foreground app (or the system default) to `layouts[index]`.
    fn activate_keyboard_layout_choice(
        &mut self,
        layouts: &[(isize, String, String)],
        index: usize,
    ) {
        let Some((hkl, code, _)) = layouts.get(index) else {
            return;
        };
        if let Some(target) = self.keyboard_target_hwnd {
            telemetry::activate_keyboard_layout_for(target, *hkl);
        } else {
            telemetry::activate_keyboard_layout(*hkl);
        }
        self.keyboard_override = Some((code.clone(), Instant::now()));
    }

    pub fn open_widget_flyout(
        &mut self,
        id: &str,
        owner_hwnd: usize,
        is_dark: bool,
        anchor_x: i32,
        anchor_y: i32,
        settings: &mut DockSettings,
    ) -> bool {
        self.open_widget_flyout_on_edge(
            id,
            owner_hwnd,
            is_dark,
            anchor_x,
            anchor_y,
            flyout::FlyoutEdge::Bottom,
            settings,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn open_widget_flyout_on_edge(
        &mut self,
        id: &str,
        owner_hwnd: usize,
        is_dark: bool,
        anchor_x: i32,
        anchor_y: i32,
        edge: flyout::FlyoutEdge,
        settings: &mut DockSettings,
    ) -> bool {
        self.open_widget_flyout_with_chip_refresh(
            id,
            owner_hwnd,
            is_dark,
            anchor_x,
            anchor_y,
            edge,
            settings,
            &mut |_| {},
            &mut |_| {},
        )
    }

    /// Like [`Self::open_widget_flyout_on_edge`]; live flyouts whose values the
    /// dock chip also shows pass each fresh chip spec to `refresh_chip`, because
    /// the dock cannot repaint while its flyout runs. Once a second the runtime
    /// also polls as the dock would and hands every chip's spec to
    /// `refresh_all`, so the rest of the dock keeps moving behind the flyout.
    #[allow(clippy::too_many_arguments)]
    pub fn open_widget_flyout_with_chip_refresh(
        &mut self,
        id: &str,
        owner_hwnd: usize,
        is_dark: bool,
        anchor_x: i32,
        anchor_y: i32,
        edge: flyout::FlyoutEdge,
        settings: &mut DockSettings,
        refresh_chip: &mut dyn FnMut(&WidgetChipSpec),
        refresh_all: &mut dyn FnMut(&crate::widgets::ChipSpecSource<'_>),
    ) -> bool {
        let background_id = id;
        // Media is flyout-free unless its opt-in player flyout is enabled.
        let has_flyout = matches!(id, "quicknetwork" | "quicknetworkwifi" | "quicknetworkbt")
            || widget_has_flyout(id)
            || (id == "media" && media_player_flyout_enabled(settings));
        if !has_flyout {
            return false;
        }
        let border = BorderStyle::from_widget_settings(is_dark, settings);
        let mut options = flyout::FlyoutOptions::default().with_edge(edge);
        if id == "brightness" {
            options =
                options.with_wheel_any_slider(settings.brightness_wheel_step() as f32 / 100.0);
        }
        // Both run the flyout modally on the dock thread; once a second they
        // let this runtime poll and repaint the dock chips (`refresh_all`).
        macro_rules! show_primary {
            ($spec:expr) => {{
                let spec: FlyoutSpec = $spec;
                flyout::with_background_tick(
                    &mut || self.background_refresh(background_id, settings, is_dark, refresh_all),
                    || {
                        flyout::show_primary_with_options(
                            owner_hwnd, is_dark, anchor_x, anchor_y, spec, border, options,
                        )
                    },
                )
            }};
        }
        macro_rules! show_live {
            ($wid:expr, $init:expr, $handler:expr) => {
                flyout::show_flyout_live_with_options(
                    $wid,
                    owner_hwnd,
                    is_dark,
                    anchor_x,
                    anchor_y,
                    $init,
                    border,
                    options.with_background_events(),
                    |ev| match ev {
                        LiveEvent::Background => {
                            self.background_refresh(background_id, settings, is_dark, refresh_all);
                            LiveOutcome::Unchanged
                        }
                        // A fresh handler per event: it borrows the runtime only
                        // while it runs, which leaves the arm above free to.
                        ev => ($handler)(ev),
                    },
                )
            };
        }
        let toggle_app_mute = |idx: usize| {
            if let Some(session) = media_ext::list_app_sessions().get(idx) {
                let _ = media_ext::set_app_mute(&session.session_id, !session.muted);
            }
        };
        let set_app_vol = |idx: usize, ratio: f32| {
            if let Some(session) = media_ext::list_app_sessions().get(idx) {
                let _ =
                    media_ext::set_app_volume(&session.session_id, (ratio * 100.0).round() as u32);
            }
        };

        if id.eq_ignore_ascii_case("calendar") {
            let handle = flyout::LiveUpdateHandle::new();
            crate::widgets::calendar::set_live_update_handle(Some(handle.clone()));
            flyout::set_next_live_update_handle(Some(handle));
            let (init, mut primary_url, mut row_urls) =
                crate::widgets::calendar::flyout_with_links(settings, is_dark);
            show_live!("calendar", init, |ev| match ev {
                LiveEvent::Click(crate::widgets::calendar::ACTION_JOIN_PRIMARY) => {
                    if let Some(ref url) = primary_url {
                        crate::widgets::calendar::launch_meeting_url(url);
                    }
                    LiveOutcome::Close
                }
                LiveEvent::Click(crate::widgets::calendar::ACTION_REFRESH) => {
                    crate::widgets::calendar::force_refresh(settings);
                    let (spec, next_primary, next_rows) =
                        crate::widgets::calendar::flyout_with_links(settings, is_dark);
                    primary_url = next_primary;
                    row_urls = next_rows;
                    LiveOutcome::Update(spec)
                }
                LiveEvent::Click(crate::widgets::calendar::ACTION_OPEN_SETTINGS) => {
                    crate::dock::spawn_settings_for_widget("calendar");
                    LiveOutcome::Close
                }
                LiveEvent::Click(btn) if btn >= crate::widgets::calendar::ACTION_TIMELINE_BASE => {
                    let idx = (btn - crate::widgets::calendar::ACTION_TIMELINE_BASE) as usize;
                    if let Some(Some(url)) = row_urls.get(idx) {
                        crate::widgets::calendar::launch_meeting_url(url);
                        LiveOutcome::Close
                    } else {
                        let (spec, next_primary, next_rows) =
                            crate::widgets::calendar::flyout_with_links(settings, is_dark);
                        primary_url = next_primary;
                        row_urls = next_rows;
                        LiveOutcome::Update(spec)
                    }
                }
                _ => {
                    let (spec, next_primary, next_rows) =
                        crate::widgets::calendar::flyout_with_links(settings, is_dark);
                    primary_url = next_primary;
                    row_urls = next_rows;
                    LiveOutcome::Update(spec)
                }
            });
            crate::widgets::calendar::set_live_update_handle(None);
            return false;
        }

        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            let mut state = crate::widgets::developer::DeveloperFlyoutState::default();
            let init = crate::widgets::developer::flyout_with_state(widget, settings, state);
            show_live!(id, init, |ev| match ev {
                LiveEvent::Click(action_id) => {
                    match crate::widgets::developer::handle_flyout_click(
                        widget, settings, &mut state, action_id,
                    ) {
                        crate::widgets::developer::DeveloperClickOutcome::OpenUrl(url) => {
                            pins::launch(url);
                            LiveOutcome::Close
                        }
                        crate::widgets::developer::DeveloperClickOutcome::RefreshFeed => {
                            crate::widgets::developer::request_refresh(widget);
                            LiveOutcome::Update(crate::widgets::developer::flyout_with_state(
                                widget, settings, state,
                            ))
                        }
                        crate::widgets::developer::DeveloperClickOutcome::Refresh
                        | crate::widgets::developer::DeveloperClickOutcome::None => {
                            LiveOutcome::Update(crate::widgets::developer::flyout_with_state(
                                widget, settings, state,
                            ))
                        }
                    }
                }
                _ => LiveOutcome::Update(crate::widgets::developer::flyout_with_state(
                    widget, settings, state,
                )),
            });
            return false;
        }

        if custom_widgets::is_custom(id) {
            let init = custom_widgets::flyout(id).unwrap_or_else(|| FlyoutSpec {
                atmosphere: None,
                title: widget_name(id),
                subtitle: None,
                width_dips: 280.0,
                blocks: vec![FlyoutBlock::Note(loc::t("AiUsageStatusLoading"))],
            });
            show_live!(id, init.clone(), |ev| match ev {
                LiveEvent::Click(action_id) => {
                    custom_widgets::click_widget(id, action_id, settings);
                    LiveOutcome::Close
                }
                _ =>
                    LiveOutcome::Update(custom_widgets::flyout(id).unwrap_or_else(|| init.clone()),),
            });
            return false;
        }

        let raw_id = id;
        let id = canonical_widget_id(id);
        if matches!(id, "quicknotes" | "todo" | "filedrop" | "clipboardhistory")
            && let Ok(mut store) = self.local_widget_store.lock()
        {
            store.ensure_loaded();
        }

        // Full `AiUsageWidget.BuildFlyout` — spend / breakdown / reset / plan chip /
        // AI quota widgets intentionally expose no popup flyout; quota state is
        // shown directly on the dock chip and configured in Settings.
        if telemetry::ai_provider_meta(id).is_some() {
            return false;
        }

        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            let handle = flyout::LiveUpdateHandle::new();
            if let Ok(mut slot) = self.analytics_live_update.lock() {
                *slot = Some(handle.clone());
            }
            flyout::set_next_live_update_handle(Some(handle));
            let init = self.build_analytics_spec(analytics.id, settings, is_dark);
            show_live!(analytics.id, init, |ev| match ev {
                LiveEvent::Click(1) => {
                    self.refresh_analytics_provider(analytics.id, settings, true);
                    LiveOutcome::Update(self.build_analytics_spec(analytics.id, settings, is_dark))
                }
                LiveEvent::Click(2) => {
                    let url = telemetry::analytics_dashboard_url(analytics.id, settings);
                    if !url.is_empty() {
                        pins::launch(url);
                    }
                    LiveOutcome::Close
                }
                LiveEvent::Click(3) => {
                    crate::dock::spawn_settings_for_widget(analytics.id);
                    LiveOutcome::Close
                }
                _ => {
                    LiveOutcome::Update(self.build_analytics_spec(analytics.id, settings, is_dark))
                }
            });
            if let Ok(mut slot) = self.analytics_live_update.lock() {
                *slot = None;
            }
            return false;
        }

        match id {
            "quicknotes" => {
                let mut view = local_widgets::QuickNotesView::default();
                let init = if let Ok(store) = self.local_widget_store.lock() {
                    local_widgets::restore_note_draft(&store, &mut view);
                    local_widgets::quick_notes_spec(&store, &view, is_dark)
                } else {
                    FlyoutSpec {
                        atmosphere: None,
                        title: loc::t("WidgetQuickNotes"),
                        subtitle: None,
                        width_dips: 320.0,
                        blocks: vec![FlyoutBlock::Note(loc::t("LocalWidgetDataError"))],
                    }
                };
                show_live!("quicknotes", init.clone(), |ev| match ev {
                    LiveEvent::TextChange { id, text } => {
                        match id {
                            local_widgets::NOTE_TITLE_ID => view.title = text,
                            local_widgets::NOTE_BODY_ID => view.body = text,
                            _ => {}
                        }
                        view.dirty = true;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Update => {
                        if view.dirty {
                            let saved = self
                                .local_widget_store
                                .lock()
                                .map_err(|_| {
                                    std::io::Error::other("local widget data lock poisoned")
                                })
                                .and_then(|mut store| {
                                    local_widgets::persist_note_draft(&mut store, &view)
                                });
                            if let Err(error) = saved {
                                view.message_key = Some(local_widgets::error_key(&error));
                            }
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_NEW_ID) => {
                        if view.dirty {
                            view.message_key = Some("QuickNotesDraftUnsaved");
                        } else {
                            view.selected_id = None;
                            view.creating = true;
                            view.title.clear();
                            view.body.clear();
                            view.confirm_delete_id = None;
                            view.confirm_discard = false;
                            view.message_key = None;
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::TextCommit {
                        id: local_widgets::NOTE_TITLE_ID,
                        text,
                    } => {
                        view.title = text;
                        view.dirty = true;
                        view.message_key = None;
                        let saved = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                local_widgets::persist_note_draft(&mut store, &view)
                            });
                        if let Err(error) = saved {
                            view.message_key = Some(local_widgets::error_key(&error));
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::TextCommit {
                        id: local_widgets::NOTE_BODY_ID,
                        text,
                    } => {
                        view.body = text;
                        view.dirty = true;
                        view.message_key = None;
                        let saved = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                local_widgets::persist_note_draft(&mut store, &view)
                            });
                        if let Err(error) = saved {
                            view.message_key = Some(local_widgets::error_key(&error));
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_SAVE_ID) => {
                        let save_result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                store.transact(|data| {
                                    let note_id = if let Some(note_id) = view.selected_id {
                                        data.update_note(
                                            note_id,
                                            view.title.clone(),
                                            view.body.clone(),
                                            local_widgets::current_unix_millis(),
                                        )?;
                                        note_id
                                    } else {
                                        data.add_note(
                                            view.title.clone(),
                                            view.body.clone(),
                                            local_widgets::current_unix_millis(),
                                        )?
                                    };
                                    data.clear_quick_note_draft();
                                    Ok(note_id)
                                })
                            });
                        match save_result {
                            Ok(note_id) => {
                                view.selected_id = Some(note_id);
                                view.creating = false;
                                view.dirty = false;
                                view.confirm_discard = false;
                                view.confirm_delete_id = None;
                                view.message_key = None;
                            }
                            Err(error) => view.message_key = Some(local_widgets::error_key(&error)),
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_PIN_ID) => {
                        let result = view.selected_id.map_or_else(
                            || Err(std::io::Error::other("no note selected")),
                            |note_id| {
                                self.local_widget_store
                                    .lock()
                                    .map_err(|_| {
                                        std::io::Error::other("local widget data lock poisoned")
                                    })
                                    .and_then(|mut store| {
                                        let pin = store
                                            .data()
                                            .and_then(|data| {
                                                data.notes().iter().find(|note| note.id == note_id)
                                            })
                                            .is_some_and(|note| !note.pinned);
                                        store.transact(|data| data.set_note_pinned(note_id, pin))
                                    })
                            },
                        );
                        if let Err(error) = result {
                            view.message_key = Some(local_widgets::error_key(&error));
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_DELETE_ID) => {
                        view.confirm_delete_id = view.selected_id;
                        view.confirm_discard = false;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_CONFIRM_DELETE_ID) => {
                        let result = view.selected_id.map_or_else(
                            || Err(std::io::Error::other("no note selected")),
                            |note_id| {
                                self.local_widget_store
                                    .lock()
                                    .map_err(|_| {
                                        std::io::Error::other("local widget data lock poisoned")
                                    })
                                    .and_then(|mut store| {
                                        store.transact(|data| data.delete_note(note_id))
                                    })
                            },
                        );
                        match result {
                            Ok(()) => {
                                view = local_widgets::QuickNotesView::default();
                                if let Ok(store) = self.local_widget_store.lock()
                                    && let Some(note_id) = local_widgets::default_note_id(&store)
                                {
                                    local_widgets::select_note(&store, &mut view, note_id);
                                }
                            }
                            Err(error) => view.message_key = Some(local_widgets::error_key(&error)),
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_CANCEL_DELETE_ID) => {
                        view.confirm_delete_id = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_DISCARD_ID) => {
                        view.confirm_discard = true;
                        view.confirm_delete_id = None;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_CONFIRM_DISCARD_ID) => {
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                store.transact(|data| {
                                    data.clear_quick_note_draft();
                                    Ok(())
                                })
                            });
                        match result {
                            Ok(()) => {
                                let selected_id = view.selected_id;
                                view = local_widgets::QuickNotesView::default();
                                if let Some(selected_id) = selected_id
                                    && let Ok(store) = self.local_widget_store.lock()
                                {
                                    local_widgets::select_note(&store, &mut view, selected_id);
                                }
                            }
                            Err(error) => view.message_key = Some(local_widgets::error_key(&error)),
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_CANCEL_DISCARD_ID) => {
                        view.confirm_discard = false;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::NOTE_ROW_BASE..local_widgets::NOTE_ROW_BASE + 200)
                            .contains(&id) =>
                    {
                        if view.dirty {
                            view.message_key = Some("QuickNotesDraftUnsaved");
                        } else if let Ok(store) = self.local_widget_store.lock() {
                            let index = (id - local_widgets::NOTE_ROW_BASE) as usize;
                            let note_id = store
                                .data()
                                .and_then(|data| {
                                    local_widgets::ordered_notes(data).get(index).copied()
                                })
                                .map(|note| note.id);
                            if let Some(note_id) = note_id {
                                local_widgets::select_note(&store, &mut view, note_id);
                            }
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_RETRY_ID) => {
                        if let Ok(mut store) = self.local_widget_store.lock() {
                            store.retry();
                            local_widgets::restore_note_draft(&store, &mut view);
                            LiveOutcome::Update(local_widgets::quick_notes_spec(
                                &store, &view, is_dark,
                            ))
                        } else {
                            LiveOutcome::Update(init.clone())
                        }
                    }
                    _ => LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                        local_widgets::quick_notes_spec(&store, &view, is_dark)
                    } else {
                        init.clone()
                    }),
                });
            }
            "todo" => {
                let mut view = local_widgets::TodoView::default();
                let init = if let Ok(store) = self.local_widget_store.lock() {
                    view.selected_id = local_widgets::default_task_id(&store);
                    local_widgets::todo_spec(&store, &view, is_dark)
                } else {
                    FlyoutSpec {
                        atmosphere: None,
                        title: loc::t("WidgetTodo"),
                        subtitle: None,
                        width_dips: 320.0,
                        blocks: vec![FlyoutBlock::Note(loc::t("LocalWidgetDataError"))],
                    }
                };
                show_live!("todo", init.clone(), |ev| match ev {
                    LiveEvent::TextCommit {
                        id: local_widgets::TASK_ADD_ID,
                        text,
                    } => {
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                store.transact(|data| {
                                    data.add_task(text, local_widgets::current_unix_millis())
                                })
                            });
                        match result {
                            Ok(task_id) => {
                                view.selected_id = Some(task_id);
                                view.message_key = None;
                            }
                            Err(error) => view.message_key = Some(local_widgets::error_key(&error)),
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::TASK_COMPLETE_ID) => {
                        let result = view.selected_id.map_or_else(
                            || Err(std::io::Error::other("no task selected")),
                            |task_id| {
                                self.local_widget_store
                                    .lock()
                                    .map_err(|_| {
                                        std::io::Error::other("local widget data lock poisoned")
                                    })
                                    .and_then(|mut store| {
                                        let completed = store
                                            .data()
                                            .and_then(|data| {
                                                data.tasks().iter().find(|task| task.id == task_id)
                                            })
                                            .is_some_and(|task| !task.completed);
                                        store.transact(|data| {
                                            data.set_task_completed(task_id, completed)
                                        })
                                    })
                            },
                        );
                        if let Err(error) = result {
                            view.message_key = Some(local_widgets::error_key(&error));
                        } else {
                            view.message_key = None;
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::TASK_DELETE_ID) => {
                        view.confirm_delete_id = view.selected_id;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::TASK_CONFIRM_DELETE_ID) => {
                        let result = view.selected_id.map_or_else(
                            || Err(std::io::Error::other("no task selected")),
                            |task_id| {
                                self.local_widget_store
                                    .lock()
                                    .map_err(|_| {
                                        std::io::Error::other("local widget data lock poisoned")
                                    })
                                    .and_then(|mut store| {
                                        store.transact(|data| data.delete_task(task_id))
                                    })
                            },
                        );
                        match result {
                            Ok(()) => {
                                view.confirm_delete_id = None;
                                view.message_key = None;
                                if let Ok(store) = self.local_widget_store.lock() {
                                    view.selected_id = local_widgets::default_task_id(&store);
                                }
                            }
                            Err(error) => view.message_key = Some(local_widgets::error_key(&error)),
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::TASK_CANCEL_DELETE_ID) => {
                        view.confirm_delete_id = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::TASK_ROW_BASE..local_widgets::TASK_ROW_BASE + 500)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::TASK_ROW_BASE) as usize;
                        if let Ok(store) = self.local_widget_store.lock() {
                            view.selected_id = store
                                .data()
                                .and_then(|data| {
                                    local_widgets::ordered_tasks(data).get(index).copied()
                                })
                                .map(|task| task.id);
                            view.confirm_delete_id = None;
                            view.message_key = None;
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::TASK_RETRY_ID) => {
                        if let Ok(mut store) = self.local_widget_store.lock() {
                            store.retry();
                            view.selected_id = local_widgets::default_task_id(&store);
                            LiveOutcome::Update(local_widgets::todo_spec(&store, &view, is_dark))
                        } else {
                            LiveOutcome::Update(init.clone())
                        }
                    }
                    _ => LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                        local_widgets::todo_spec(&store, &view, is_dark)
                    } else {
                        init.clone()
                    }),
                });
            }
            "clipboardhistory" => {
                let mut settings_changed = false;
                let mut view = local_widgets::ClipboardHistoryView::default();
                let init = if let Ok(mut store) = self.local_widget_store.lock() {
                    local_widgets::open_clipboard_history_spec(
                        &mut store,
                        &view,
                        settings.clipboard_history_enabled(),
                        settings.clipboard_retention_days(),
                        is_dark,
                    )
                } else {
                    FlyoutSpec {
                        atmosphere: None,
                        title: loc::t("WidgetClipboard"),
                        subtitle: None,
                        width_dips: 440.0,
                        blocks: vec![FlyoutBlock::Note(loc::t("LocalWidgetDataError"))],
                    }
                };
                show_live!("clipboardhistory", init.clone(), |ev| match ev {
                    LiveEvent::TextChange { id, text }
                        if id == local_widgets::CLIPBOARD_SEARCH_ID =>
                    {
                        view.search = text.chars().take(120).collect();
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::TextCommit { id, text }
                        if id == local_widgets::CLIPBOARD_SEARCH_ID =>
                    {
                        view.search = text.chars().take(120).collect();
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_ENABLE_ID) => {
                        if !settings.clipboard_history_enabled() {
                            settings.set_clipboard_history_enabled(true);
                            settings_changed = true;
                        }
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_CANCEL_CLEAR_ID)
                        if !settings.clipboard_history_enabled() =>
                        LiveOutcome::Close,
                    LiveEvent::Click(local_widgets::CLIPBOARD_CANCEL_CLEAR_ID) => {
                        view.confirm_clear = false;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_CLEAR_ID) => {
                        view.confirm_clear = true;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_CONFIRM_CLEAR_ID) => {
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                store.transact(|data| {
                                    data.clear_clipboard_history();
                                    Ok(())
                                })
                            });
                        view.confirm_clear = false;
                        view.message_key = Some(if result.is_ok() {
                            "ClipboardCleared"
                        } else {
                            "LocalWidgetDataError"
                        });
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::CLIPBOARD_PIN_BASE
                            ..local_widgets::CLIPBOARD_PIN_BASE + 10)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::CLIPBOARD_PIN_BASE) as usize;
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                let (entry_id, _, pinned) =
                                    local_widgets::clipboard_entry_at(&store, index, &view.search)?;
                                store.transact(|data| {
                                    data.set_clipboard_entry_pinned(entry_id, !pinned)
                                })
                            });
                        view.message_key = result.is_err().then_some("LocalWidgetDataError");
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::CLIPBOARD_COPY_BASE
                            ..local_widgets::CLIPBOARD_COPY_BASE + 10)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::CLIPBOARD_COPY_BASE) as usize;
                        let content = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|store| {
                                local_widgets::clipboard_entry_at(&store, index, &view.search)
                                    .map(|(_, content, _)| content)
                            });
                        let owner = owner_hwnd as _;
                        if content.is_ok_and(|content| {
                            // SAFETY: `owner` is the live flyout window on this UI thread.
                            unsafe {
                                crate::dock::clipboard_history::write_clipboard_entry(
                                    owner, &content,
                                )
                            }
                        }) {
                            LiveOutcome::Close
                        } else {
                            view.message_key = Some("ErrorClipboardCopy");
                            LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                                local_widgets::clipboard_history_spec(
                                    &store,
                                    &view,
                                    settings.clipboard_history_enabled(),
                                    is_dark,
                                )
                            } else {
                                init.clone()
                            })
                        }
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_RETRY_ID) => {
                        if let Ok(mut store) = self.local_widget_store.lock() {
                            store.retry();
                            LiveOutcome::Update(local_widgets::open_clipboard_history_spec(
                                &mut store,
                                &view,
                                settings.clipboard_history_enabled(),
                                settings.clipboard_retention_days(),
                                is_dark,
                            ))
                        } else {
                            LiveOutcome::Update(init.clone())
                        }
                    }
                    _ => LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                        local_widgets::clipboard_history_spec(
                            &store,
                            &view,
                            settings.clipboard_history_enabled(),
                            is_dark,
                        )
                    } else {
                        init.clone()
                    }),
                });
                return Self::flyout_settings_changed("clipboardhistory", settings_changed);
            }
            "filedrop" => {
                let mut view = local_widgets::FileDropView::default();
                let init = if let Ok(store) = self.local_widget_store.lock() {
                    local_widgets::file_drop_spec(&store, &view, is_dark)
                } else {
                    FlyoutSpec {
                        atmosphere: None,
                        title: loc::t("WidgetFileDrop"),
                        subtitle: None,
                        width_dips: 320.0,
                        blocks: vec![FlyoutBlock::Note(loc::t("LocalWidgetDataError"))],
                    }
                };
                show_live!("filedrop", init.clone(), |ev| match ev {
                    LiveEvent::DropFiles {
                        id: local_widgets::FILE_DROP_ZONE_ID,
                        paths,
                    } => {
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                local_widgets::add_file_drop_references(
                                    &mut store,
                                    &paths,
                                    settings.shelf_max_items(),
                                )
                            });
                        view.message = match result {
                            Ok(summary) if summary.limit_reached => {
                                Some(loc::t("FileDropLimitReached"))
                            }
                            Ok(summary) if summary.added > 0 => {
                                Some(loc::t_fmt("FileDropAdded", &[&summary.added.to_string()]))
                            }
                            Ok(summary) if summary.duplicates > 0 => {
                                Some(loc::t("FileDropAlreadyPresent"))
                            }
                            Ok(_) => Some(loc::t("FileDropNothingToAdd")),
                            Err(error) => {
                                Some(loc::t(local_widgets::file_drop_data_error_key(&error)))
                            }
                        };
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::file_drop_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::FILE_DROP_CLEAR_ID) => {
                        if settings.shelf_confirm_clear() {
                            view.confirm_clear = true;
                            view.message = None;
                        } else {
                            let result = self
                                .local_widget_store
                                .lock()
                                .map_err(|_| {
                                    std::io::Error::other("local widget data lock poisoned")
                                })
                                .and_then(|mut store| {
                                    store.transact(|data| {
                                        data.clear_file_references();
                                        Ok(())
                                    })
                                });
                            view.message = result.map_or_else(
                                |error| Some(loc::t(local_widgets::error_key(&error))),
                                |()| Some(loc::t("FileDropCleared")),
                            );
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::file_drop_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::FILE_DROP_CONFIRM_CLEAR_ID) => {
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                store.transact(|data| {
                                    data.clear_file_references();
                                    Ok(())
                                })
                            });
                        view.confirm_clear = false;
                        view.message = result.map_or_else(
                            |error| Some(loc::t(local_widgets::error_key(&error))),
                            |()| Some(loc::t("FileDropCleared")),
                        );
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::file_drop_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::FILE_DROP_CANCEL_CLEAR_ID) => {
                        view.confirm_clear = false;
                        view.message = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::file_drop_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::FILE_DROP_OPEN_FOLDER_ID) => {
                        let folder = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|store| local_widgets::file_drop_path_at(&store, 0))
                            .and_then(|path| {
                                let item_path = std::path::Path::new(&path);
                                let folder = match std::fs::metadata(item_path) {
                                    Ok(metadata) if metadata.is_dir() => item_path.to_path_buf(),
                                    Ok(_) => item_path
                                        .parent()
                                        .map(std::path::Path::to_path_buf)
                                        .ok_or_else(|| {
                                        std::io::Error::new(
                                            std::io::ErrorKind::NotFound,
                                            "file parent not found",
                                        )
                                    })?,
                                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                        item_path
                                            .parent()
                                            .map(std::path::Path::to_path_buf)
                                            .ok_or(error)?
                                    }
                                    Err(error) => return Err(error),
                                };
                                if folder.try_exists()? {
                                    Ok(folder)
                                } else {
                                    Err(std::io::Error::new(
                                        std::io::ErrorKind::NotFound,
                                        "containing folder not found",
                                    ))
                                }
                            });
                        match folder {
                            Ok(path) => {
                                pins::launch_with_args(
                                    "explorer.exe".to_owned(),
                                    format!("\"{}\"", path.display()),
                                );
                                LiveOutcome::Close
                            }
                            Err(error) => {
                                view.message =
                                    Some(loc::t(local_widgets::file_drop_path_error_key(&error)));
                                LiveOutcome::Update(
                                    if let Ok(store) = self.local_widget_store.lock() {
                                        local_widgets::file_drop_spec(&store, &view, is_dark)
                                    } else {
                                        init.clone()
                                    },
                                )
                            }
                        }
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::FILE_DROP_REMOVE_BASE
                            ..local_widgets::FILE_DROP_REMOVE_BASE + 32)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::FILE_DROP_REMOVE_BASE) as usize;
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                let file_id = store
                                    .data()
                                    .and_then(|data| {
                                        local_widgets::ordered_file_drop_entries(data)
                                            .get(index)
                                            .map(|entry| entry.id)
                                    })
                                    .ok_or_else(|| {
                                        std::io::Error::new(
                                            std::io::ErrorKind::NotFound,
                                            "file reference not found",
                                        )
                                    })?;
                                store.transact(|data| data.delete_file_reference(file_id))
                            });
                        view.message = result.map_or_else(
                            |error| Some(loc::t(local_widgets::error_key(&error))),
                            |()| Some(loc::t("FileDropRemoved")),
                        );
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::file_drop_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::FILE_DROP_ROW_BASE
                            ..local_widgets::FILE_DROP_ROW_BASE + 32)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::FILE_DROP_ROW_BASE) as usize;
                        let path = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|store| local_widgets::file_drop_path_at(&store, index));
                        match path.and_then(|path| std::fs::metadata(&path).map(|_| path)) {
                            Ok(path) => {
                                pins::launch(path);
                                LiveOutcome::Close
                            }
                            Err(error) => {
                                view.message =
                                    Some(loc::t(local_widgets::file_drop_path_error_key(&error)));
                                LiveOutcome::Update(
                                    if let Ok(store) = self.local_widget_store.lock() {
                                        local_widgets::file_drop_spec(&store, &view, is_dark)
                                    } else {
                                        init.clone()
                                    },
                                )
                            }
                        }
                    }
                    LiveEvent::Click(local_widgets::FILE_DROP_RETRY_ID) => {
                        if let Ok(mut store) = self.local_widget_store.lock() {
                            store.retry();
                            LiveOutcome::Update(local_widgets::file_drop_spec(
                                &store, &view, is_dark,
                            ))
                        } else {
                            LiveOutcome::Update(init.clone())
                        }
                    }
                    _ => LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                        local_widgets::file_drop_spec(&store, &view, is_dark)
                    } else {
                        init.clone()
                    }),
                });
            }
            // System stats flyout: uptime, memory, GPU, charts and top processes (union).
            "stats" => {
                // Opening the flyout refreshes the top-process rows immediately and arms the
                // live handle so `stats_flyout_open` keeps the fast 5 s sweep while it is up
                // (the idle dock otherwise backs the background sweep off to 60 s).
                let live_handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.stats_live_update.lock() {
                    *slot = Some(live_handle.clone());
                }
                flyout::set_next_live_update_handle(Some(live_handle));
                self.ensure_system_info_async();
                self.invalidate_top_processes();
                let init = self.build_stats_spec(settings, is_dark);
                show_live!("stats", init, |ev| match ev {
                    // Process-table header sorts (ids from build_stats_spec).
                    LiveEvent::Click(10) => {
                        self.stats_process_sort = StatsProcessSort::Cpu;
                        LiveOutcome::Update(self.build_stats_spec(settings, is_dark))
                    }
                    LiveEvent::Click(11) => {
                        self.stats_process_sort = StatsProcessSort::Memory;
                        LiveOutcome::Update(self.build_stats_spec(settings, is_dark))
                    }
                    LiveEvent::Click(12) => {
                        self.stats_process_sort = StatsProcessSort::Name;
                        LiveOutcome::Update(self.build_stats_spec(settings, is_dark))
                    }
                    LiveEvent::Click(1) => {
                        pins::launch("taskmgr.exe".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(2) => {
                        pins::launch("perfmon.exe".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(3) => {
                        self.sample_stats(settings, Instant::now());
                        self.invalidate_top_processes();
                        LiveOutcome::Update(self.build_stats_spec(settings, is_dark))
                    }
                    // WM_TIMER-driven LiveEvent::Update refreshes live values.
                    _ => {
                        let spec = self.live_spec("stats", settings, is_dark);
                        refresh_chip(&self.chip_spec("stats", settings, is_dark));
                        LiveOutcome::Update(spec)
                    }
                });
            }
            "worldclock" => {
                let init = self.build_worldclock_spec(id, settings, is_dark);
                show_live!("worldclock", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        crate::dock::spawn_settings_for_widget("worldclock");
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(id @ 100..200) => {
                        let tracked = telemetry::tracked_world_cities(settings);
                        if let Some(city) = tracked.get((id - 100) as usize) {
                            self.set_worldclock_active_city(city.id);
                        }
                        LiveOutcome::Update(self.build_worldclock_spec(
                            "worldclock",
                            settings,
                            is_dark,
                        ))
                    }
                    _ => LiveOutcome::Update(self.build_worldclock_spec(id, settings, is_dark)),
                });
            }
            "prayer" => {
                let handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.prayer_live_update.lock() {
                    *slot = Some(handle.clone());
                }
                flyout::set_next_live_update_handle(Some(handle));
                let init = self.prayer_flyout_for(background_id, settings);
                show_live!("prayer", init, |ev| match ev {
                    LiveEvent::Click(2) => {
                        crate::dock::spawn_settings_for_widget("prayer");
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(1) => {
                        self.request_prayer_manual_refresh_for(background_id, settings);
                        LiveOutcome::Update(self.prayer_flyout_for(background_id, settings))
                    }
                    _ => LiveOutcome::Update(self.prayer_flyout_for(background_id, settings)),
                });
                if let Ok(mut slot) = self.prayer_live_update.lock() {
                    *slot = None;
                }
            }
            "social_youtube" => {
                let live_handle = flyout::LiveUpdateHandle::new();
                flyout::set_next_live_update_handle(Some(live_handle.clone()));
                let init = self.social_youtube_flyout(settings);
                show_live!("social_youtube", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        let notify_handle = live_handle.clone();
                        telemetry::refresh_youtube_with_notify(
                            &self.social,
                            &settings.youtube_channel_id,
                            true,
                            Some(Box::new(move || notify_handle.notify())),
                        );
                        LiveOutcome::Update(self.social_youtube_flyout(settings))
                    }
                    LiveEvent::Click(2) => {
                        crate::dock::spawn_settings_for_widget("social_youtube");
                        LiveOutcome::Close
                    }
                    _ => LiveOutcome::Update(self.social_youtube_flyout(settings)),
                });
            }
            "social_twitch" | "social_kick" | "social_instagram" | "social_x" => {
                if let Some(platform) = telemetry::SocialFollowerPlatform::from_widget_id(id) {
                    let handle = match platform {
                        telemetry::SocialFollowerPlatform::Twitch => {
                            settings.social_twitch_handle.as_str()
                        }
                        telemetry::SocialFollowerPlatform::Kick => {
                            settings.social_kick_handle.as_str()
                        }
                        telemetry::SocialFollowerPlatform::Instagram => {
                            settings.social_instagram_handle.as_str()
                        }
                        telemetry::SocialFollowerPlatform::X => settings.social_x_handle.as_str(),
                        telemetry::SocialFollowerPlatform::YouTube => {
                            settings.youtube_channel_id.as_str()
                        }
                    };
                    let init = self.social_follower_flyout(platform, settings);
                    show_live!(platform.widget_id(), init, |ev| match ev {
                        LiveEvent::Click(1) => {
                            telemetry::refresh_social_follower(
                                &self.social,
                                platform,
                                handle,
                                true,
                            );
                            LiveOutcome::Update(self.social_follower_flyout(platform, settings))
                        }
                        LiveEvent::Click(2) => {
                            crate::dock::spawn_settings_for_widget(platform.widget_id());
                            LiveOutcome::Close
                        }
                        _ => LiveOutcome::Update(self.social_follower_flyout(platform, settings)),
                    });
                }
            }
            sticky_notes::WIDGET_ID => {
                let mut panel = sticky_notes::NotesPanel::default();
                let init = panel.spec(self.sticky_notes.book(), is_dark);
                show_live!(sticky_notes::WIDGET_ID, init, |ev| {
                    match ev {
                        LiveEvent::Click(id) => panel.click(id, &mut self.sticky_notes),
                        LiveEvent::TextCommit { text, .. } => {
                            panel.commit(&text, &mut self.sticky_notes);
                        }
                        LiveEvent::Reorder { group, from, to } => {
                            panel.reorder(group, from, to, &mut self.sticky_notes);
                        }
                        _ => {}
                    }
                    LiveOutcome::Update(panel.spec(self.sticky_notes.book(), is_dark))
                });
            }
            "markets" => {
                let handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.markets_live_update.lock() {
                    *slot = Some(handle.clone());
                }
                flyout::set_next_live_update_handle(Some(handle));
                let symbol = self.market_symbol_for_widget(background_id, settings);
                let symbols = settings.markets_symbols();
                if self.markets_snapshot().quote(&symbol).is_none() {
                    telemetry::request_markets_refresh(
                        &self.markets,
                        &symbols,
                        false,
                        &self.markets_live_update,
                    );
                }
                let build = |runtime: &Self| {
                    let snap = runtime.markets_snapshot();
                    Self::markets_spec(&snap, &symbol, is_dark)
                };
                let init = build(self);
                show_live!("markets", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        self.request_markets_manual_refresh(settings);
                        LiveOutcome::Update(build(self))
                    }
                    _ => LiveOutcome::Update(build(self)),
                });
                if let Ok(mut slot) = self.markets_live_update.lock() {
                    *slot = None;
                }
            }
            // Interactive Calendar flyout with Days/Months/Years drill-up + day notes & reminders
            "clock" => {
                let info = telemetry::local_clock_info();
                let (mut shown_y, mut shown_m) = (info.year, info.month);
                let mut selected: Option<(i32, u32, u32)> = Some((info.year, info.month, info.day));
                let mut view = flyout::CalendarView::Days;
                let mut panel = reminders::ReminderPanel::default();
                let init = self.calendar_spec(
                    (shown_y, shown_m),
                    selected,
                    view,
                    &panel,
                    settings,
                    is_dark,
                );
                show_live!("clock", init, |ev| {
                    match ev {
                        LiveEvent::Click(btn @ (1..=5 | 100..=141)) => match btn {
                            1 => {
                                let step = match view {
                                    flyout::CalendarView::Days => 1,
                                    flyout::CalendarView::Months => 10,
                                    flyout::CalendarView::Years => 100,
                                };
                                shown_y = (shown_y - step).max(1970);
                            }
                            2 => match view {
                                flyout::CalendarView::Days => {
                                    if shown_m == 1 {
                                        shown_m = 12;
                                        shown_y = (shown_y - 1).max(1970);
                                    } else {
                                        shown_m -= 1;
                                    }
                                }
                                flyout::CalendarView::Months => {
                                    shown_y = (shown_y - 1).max(1970);
                                }
                                flyout::CalendarView::Years => {
                                    shown_y = (shown_y - 10).max(1970);
                                }
                            },
                            3 => match view {
                                flyout::CalendarView::Days => {
                                    view = flyout::CalendarView::Months;
                                }
                                flyout::CalendarView::Months => {
                                    view = flyout::CalendarView::Years;
                                }
                                flyout::CalendarView::Years => {
                                    let now = telemetry::local_clock_info();
                                    shown_y = now.year;
                                    shown_m = now.month;
                                    selected = Some((now.year, now.month, now.day));
                                    view = flyout::CalendarView::Days;
                                    panel.reset();
                                }
                            },
                            4 => match view {
                                flyout::CalendarView::Days => {
                                    if shown_m == 12 {
                                        shown_m = 1;
                                        shown_y = (shown_y + 1).min(2100);
                                    } else {
                                        shown_m += 1;
                                    }
                                }
                                flyout::CalendarView::Months => {
                                    shown_y = (shown_y + 1).min(2100);
                                }
                                flyout::CalendarView::Years => {
                                    shown_y = (shown_y + 10).min(2100);
                                }
                            },
                            5 => {
                                let step = match view {
                                    flyout::CalendarView::Days => 1,
                                    flyout::CalendarView::Months => 10,
                                    flyout::CalendarView::Years => 100,
                                };
                                shown_y = (shown_y + step).min(2100);
                            }
                            cell_id => {
                                let idx = (cell_id - 100) as i32;
                                match view {
                                    flyout::CalendarView::Days => {
                                        let picked = Self::calendar_cell_date(
                                            shown_y,
                                            shown_m,
                                            idx,
                                            telemetry::first_day_of_week(),
                                        );
                                        selected = Some(picked);
                                        shown_y = picked.0;
                                        shown_m = picked.1;
                                        panel.reset();
                                    }
                                    flyout::CalendarView::Months if (0..12).contains(&idx) => {
                                        shown_m = (idx + 1) as u32;
                                        view = flyout::CalendarView::Days;
                                    }
                                    flyout::CalendarView::Years if (0..12).contains(&idx) => {
                                        let decade_start = (shown_y / 10) * 10;
                                        shown_y = (decade_start - 1 + idx).clamp(1970, 2100);
                                        view = flyout::CalendarView::Months;
                                    }
                                    _ => {}
                                }
                            }
                        },
                        LiveEvent::Click(id) if reminders::owns(id) => {
                            if let Some(day) = selected {
                                let (now, _) = reminders::LocalMoment::now();
                                panel.click(id, day, &mut self.reminders, now);
                            }
                        }
                        LiveEvent::TextCommit { id, text } => panel.commit(id, &text),
                        // Live tick: the header clock moves and a reminder may come due.
                        // The dock's own seconds timer waits while this flyout runs, so
                        // the dock clock is repainted from here.
                        _ => {
                            self.tick_timers(settings);
                            self.show_due_reminders(settings);
                            refresh_chip(&self.chip_spec("clock", settings, is_dark));
                        }
                    }
                    LiveOutcome::Update(self.calendar_spec(
                        (shown_y, shown_m),
                        selected,
                        view,
                        &panel,
                        settings,
                        is_dark,
                    ))
                });
            }
            // Multi-monitor Brightness flyout (Monitorian-style per-monitor sliders + Unison toggle)
            "brightness" => {
                let mut settings_changed = false;
                let live_handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.brightness_live_update.lock() {
                    *slot = Some(live_handle.clone());
                }
                flyout::set_next_live_update_handle(Some(live_handle));
                let snap = self.brightness.snapshot();
                if !snap.initialized
                    || self
                        .last_brightness_poll
                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
                {
                    self.last_brightness_poll = Some(Instant::now());
                    self.brightness
                        .refresh_async(false, Some(self.brightness_live_notify_cb()));
                }
                let (init, mut monitor_ids) = self.build_brightness_spec(settings, is_dark);
                show_live!("brightness", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        let next = !settings.brightness_unison();
                        settings.set_brightness_unison(next);
                        self.tooltip_text = None;
                        settings_changed = true;
                        let (spec, ids) = self.build_brightness_spec(settings, is_dark);
                        monitor_ids = ids;
                        LiveOutcome::Update(spec)
                    }
                    LiveEvent::Click(2) => {
                        self.refresh_brightness_forced();
                        let (spec, ids) = self.build_brightness_spec(settings, is_dark);
                        monitor_ids = ids;
                        LiveOutcome::Update(spec)
                    }
                    LiveEvent::Click(3) => {
                        pins::launch("ms-settings:display".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Slider { id, ratio } if (100..=115).contains(&id) => {
                        let idx = (id - 100) as usize;
                        if let Some(mon_id) = monitor_ids.get(idx).cloned() {
                            let level = (ratio.clamp(0.0, 1.0) * 100.0).round() as u8;
                            let _ = self.brightness.set_monitor_brightness(
                                &mon_id,
                                level,
                                settings.brightness_unison(),
                            );
                            self.tooltip_text = None;
                        }
                        let (spec, ids) = self.build_brightness_spec(settings, is_dark);
                        monitor_ids = ids;
                        LiveOutcome::Update(spec)
                    }
                    LiveEvent::Wheel { id, step, delta } if (100..=115).contains(&id) => {
                        let idx = (id - 100) as usize;
                        if let Some(mon_id) = monitor_ids.get(idx).cloned() {
                            let raw = step * 100.0 * f32::from(delta) / 120.0;
                            let delta_pct = if raw.abs() < 1.0 && delta != 0 {
                                delta.signum()
                            } else {
                                raw.round().clamp(-100.0, 100.0) as i16
                            };
                            if delta_pct != 0 {
                                let _ = self.brightness.step_brightness(
                                    Some(&mon_id),
                                    delta_pct,
                                    settings.brightness_unison(),
                                );
                                self.tooltip_text = None;
                            }
                        }
                        let (spec, ids) = self.build_brightness_spec(settings, is_dark);
                        monitor_ids = ids;
                        LiveOutcome::Update(spec)
                    }
                    LiveEvent::Update => {
                        let (spec, ids) = self.build_brightness_spec(settings, is_dark);
                        monitor_ids = ids;
                        LiveOutcome::Update(spec)
                    }
                    _ => LiveOutcome::Close,
                });
                if let Ok(mut slot) = self.brightness_live_update.lock() {
                    *slot = None;
                }
                return Self::flyout_settings_changed("brightness", settings_changed);
            }
            // Exact `AudioWidget.PopulateFlyout` (live interactive Output + Input mixer!)
            "audio" => {
                let mut picker = None;
                let init = self.build_audio_mixer_spec();
                show_live!("audio", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        toggle_audio_mute();
                        (self.audio_vol, self.audio_muted) = get_audio_state();
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    LiveEvent::Slider { id: 2, ratio } => {
                        set_audio_volume((ratio * 100.0).round() as u32);
                        (self.audio_vol, self.audio_muted) = get_audio_state();
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    LiveEvent::SliderEnd { id: 2 } => {
                        play_volume_feedback();
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    LiveEvent::Click(3) => {
                        telemetry::toggle_mic_mute();
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    LiveEvent::Slider { id: 4, ratio } => {
                        telemetry::set_mic_volume((ratio * 100.0).round() as u32);
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    LiveEvent::Click(id @ (6 | 7)) => {
                        let input = id == 7;
                        picker = if picker == Some(input) {
                            None
                        } else {
                            Some(input)
                        };
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    LiveEvent::Click(5) => {
                        pins::launch("ms-settings:sound".to_owned());
                        LiveOutcome::Close
                    }
                    // Per-app mixers from diagnostics (ids 100..199).
                    LiveEvent::Click(id) if (100..200).contains(&id) && id % 2 == 0 => {
                        toggle_app_mute(((id - 100) / 2) as usize);
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    LiveEvent::Slider { id, ratio } if (101..200).contains(&id) && id % 2 == 1 => {
                        set_app_vol(((id - 101) / 2) as usize, ratio);
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    // C4 `platform::core_audio::set_default_device` — output (200..=299) & input (300..=399).
                    LiveEvent::Click(id @ 200..=399) => {
                        let (devices, base) = if id < 300 {
                            (audio_output_devices(), 200)
                        } else {
                            (audio_input_devices(), 300)
                        };
                        if let Some((device_id, _)) = devices.get((id - base) as usize) {
                            crate::platform::core_audio::set_default_device(device_id);
                        }
                        picker = None;
                        LiveOutcome::Update(self.build_audio_mixer_spec_with_picker(picker))
                    }
                    _ => LiveOutcome::Close,
                });
                (self.audio_vol, self.audio_muted) = get_audio_state();
            }
            // Tokenless Twitch Live: live and offline channel rows open the channel in the browser.
            "twitch" => {
                let (spec, row_logins) = self.twitch_flyout_with_logins(settings);
                match show_primary!(spec) {
                    Some(1) => {
                        telemetry::refresh_twitch(&self.twitch, &twitch_channels(settings), true);
                    }
                    Some(2) => crate::dock::spawn_settings_for_widget("twitch"),
                    Some(id @ 100..=199) => {
                        if let Some(login) = row_logins.get((id - 100) as usize) {
                            pins::launch(format!("https://twitch.tv/{login}"));
                        }
                    }
                    _ => {}
                }
            }
            // Zero-login Kick widget: both live and offline channel rows open kick.com/{slug}.
            "kick" => {
                let handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.kick_live_update.lock() {
                    *slot = Some(handle.clone());
                }
                flyout::set_next_live_update_handle(Some(handle.clone()));
                let channels = kick_channels(settings);
                if !channels.is_empty() {
                    let notify = handle.clone();
                    telemetry::refresh_kick_with_notify(
                        &self.kick,
                        &channels,
                        false,
                        Some(move || notify.notify()),
                    );
                }
                let (init, mut row_slugs) = self.kick_flyout_with_logins(settings, is_dark);
                show_live!("kick", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        let notify = handle.clone();
                        telemetry::refresh_kick_with_notify(
                            &self.kick,
                            &kick_channels(settings),
                            true,
                            Some(move || notify.notify()),
                        );
                        let (spec, slugs) = self.kick_flyout_with_logins(settings, is_dark);
                        row_slugs = slugs;
                        LiveOutcome::Update(spec)
                    }
                    LiveEvent::Click(2) => {
                        crate::dock::spawn_settings_for_widget("kick");
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(id @ 100..=199) => {
                        if let Some(slug) = row_slugs.get((id - 100) as usize) {
                            pins::launch(format!("https://kick.com/{slug}"));
                        }
                        LiveOutcome::Close
                    }
                    _ => {
                        let (spec, slugs) = self.kick_flyout_with_logins(settings, is_dark);
                        row_slugs = slugs;
                        LiveOutcome::Update(spec)
                    }
                });
                if let Ok(mut slot) = self.kick_live_update.lock() {
                    *slot = None;
                }
            }
            // Exact `WeatherWidget.BuildFlyoutContent`
            "weather" => {
                let snap = self.weather_snapshot_for_widget(background_id, settings);
                let spec = Self::weather_spec(&snap, settings, is_dark);
                if show_primary!(spec) == Some(1) {
                    let city = settings
                        .weather_city_for_widget(background_id)
                        .unwrap_or_default();
                    let place = if city.eq_ignore_ascii_case(settings.weather_city.trim()) {
                        settings.weather_place.as_ref()
                    } else {
                        None
                    };
                    telemetry::refresh_weather(
                        &self.weather_cache_for_widget(background_id, settings),
                        &city,
                        place,
                        true,
                    );
                    self.weather_retry_at =
                        Some(Instant::now() + std::time::Duration::from_secs(30 * 60));
                }
            }
            "currency" => {
                let init = Self::currency_spec(
                    &self.currency_widget_display(background_id, settings),
                    is_dark,
                );
                show_live!("currency", init, |event| match event {
                    LiveEvent::Click(1) => {
                        self.refresh_currency_pairs(settings, true);
                        LiveOutcome::Update(Self::currency_spec(
                            &self.currency_widget_display(background_id, settings),
                            is_dark,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(Self::currency_spec(
                        &self.currency_widget_display(background_id, settings),
                        is_dark,
                    )),
                    _ => LiveOutcome::Close,
                });
            }
            "crypto" => {
                let init = Self::crypto_spec(
                    &crypto_display_for_widget_from_shared(
                        &self.crypto,
                        background_id,
                        settings,
                        true,
                    ),
                    is_dark,
                );
                let cache = Arc::clone(&self.crypto);
                show_live!("crypto", init, |event| match event {
                    LiveEvent::Click(1) => {
                        telemetry::refresh_crypto(
                            &cache,
                            &settings.crypto_watchlist(),
                            &settings.crypto_quote(),
                            settings.crypto_refresh_minutes(),
                            settings.crypto_period_hours(),
                            true,
                            crate::widgets::island_quotes::island_quote_enabled(settings, "crypto"),
                        );
                        LiveOutcome::Update(Self::crypto_spec(
                            &crypto_display_for_widget_from_shared(
                                &cache,
                                background_id,
                                settings,
                                true,
                            ),
                            is_dark,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(Self::crypto_spec(
                        &crypto_display_for_widget_from_shared(
                            &cache,
                            background_id,
                            settings,
                            true,
                        ),
                        is_dark,
                    )),
                    _ => LiveOutcome::Close,
                });
            }
            "stockmarket" => {
                let symbol = settings
                    .stock_market_symbol_for_widget(background_id)
                    .unwrap_or_else(|| settings.stock_market_symbol());
                let cache = self.stock_market_cache_for(background_id);
                let display = self.stock_market_widget_display(background_id, settings, true);
                let init = Self::stock_market_spec(&display, is_dark);
                let mut settings_changed = false;
                show_live!("stockmarket", init, |event| match event {
                    LiveEvent::Click(action_id @ 10..=13) => {
                        let period = match action_id {
                            10 => opentaskbar_core::settings::StockMarketPeriod::Day,
                            11 => opentaskbar_core::settings::StockMarketPeriod::Week,
                            12 => opentaskbar_core::settings::StockMarketPeriod::Month,
                            _ => opentaskbar_core::settings::StockMarketPeriod::Year,
                        };
                        if settings.stock_market_period() != period {
                            settings.set_stock_market_period(period);
                            settings_changed = true;
                        }
                        telemetry::refresh_stock_market(
                            &cache,
                            &symbol,
                            settings.stock_market_credential_revision(),
                            settings.stock_market_refresh_minutes(),
                            period,
                            true,
                            false,
                        );
                        LiveOutcome::Update(Self::stock_market_spec(
                            &self.stock_market_widget_display(background_id, settings, true),
                            is_dark,
                        ))
                    }
                    LiveEvent::Click(1) => {
                        let period = settings.stock_market_period();
                        telemetry::refresh_stock_market(
                            &cache,
                            &symbol,
                            settings.stock_market_credential_revision(),
                            settings.stock_market_refresh_minutes(),
                            period,
                            true,
                            false,
                        );
                        LiveOutcome::Update(Self::stock_market_spec(
                            &self.stock_market_widget_display(background_id, settings, true),
                            is_dark,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(Self::stock_market_spec(
                        &self.stock_market_widget_display(background_id, settings, true),
                        is_dark,
                    )),
                    _ => LiveOutcome::Update(Self::stock_market_spec(
                        &self.stock_market_widget_display(background_id, settings, true),
                        is_dark,
                    )),
                });
                return Self::flyout_settings_changed("stockmarket", settings_changed);
            }
            "gitstatus" => {
                let init = self.git_status_spec(
                    &self.git_status_display_for_id(raw_id),
                    settings,
                    is_dark,
                );
                let cache = self
                    .git_status_cache_for_id(raw_id)
                    .unwrap_or_else(|| Arc::clone(&self.git_status));
                let instance_path = Self::git_status_path_for_id(settings, raw_id);
                show_live!("gitstatus", init, |event| match event {
                    LiveEvent::Click(1) => {
                        if !instance_path.is_empty() {
                            pins::launch(instance_path.clone());
                        }
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(2) => {
                        // Flyout refresh targets this chip's repository only.
                        telemetry::refresh_git_status(
                            &cache,
                            &instance_path,
                            settings.git_status_refresh_seconds(),
                            true,
                        );
                        LiveOutcome::Update(self.git_status_spec(
                            &git_status_display_from_shared(&cache),
                            settings,
                            is_dark,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(self.git_status_spec(
                        &git_status_display_from_shared(&cache),
                        settings,
                        is_dark,
                    )),
                    _ => LiveOutcome::Close,
                });
            }
            "githubactivity" => {
                let init = self.github_activity_spec(
                    &self.github_activity_display_for_id(raw_id),
                    settings,
                    is_dark,
                );
                let cache = self
                    .github_activity_cache_for_id(raw_id)
                    .unwrap_or_else(|| Arc::clone(&self.github_activity));
                let instance_username = match github_activity_instance_index(raw_id) {
                    Some(index @ 1..) => settings
                        .github_activity_extra_usernames()
                        .get(index - 1)
                        .cloned(),
                    _ => None,
                };
                show_live!("githubactivity", init, |event| match event {
                    LiveEvent::Click(1) => {
                        if let Some(username) = &instance_username {
                            pins::launch(format!("https://github.com/{username}"));
                        } else if let Some(repository) =
                            opentaskbar_core::settings::normalized_github_repository(
                                &settings.github_activity_repository(),
                            )
                        {
                            pins::launch(format!("https://github.com/{repository}"));
                        }
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(2) => {
                        // Flyout refresh targets this chip's user only.
                        if let Some(username) = &instance_username {
                            telemetry::refresh_github_activity_user(
                                &cache,
                                username,
                                settings.github_activity_credential_revision(),
                                settings.github_activity_refresh_minutes(),
                                true,
                            );
                        } else {
                            telemetry::refresh_github_activity(
                                &cache,
                                &settings.github_activity_repositories(),
                                settings.github_activity_credential_revision(),
                                settings.github_activity_refresh_minutes(),
                                true,
                            );
                        }
                        LiveOutcome::Update(self.github_activity_spec(
                            &github_activity_display_from_shared(&cache),
                            settings,
                            is_dark,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(self.github_activity_spec(
                        &github_activity_display_from_shared(&cache),
                        settings,
                        is_dark,
                    )),
                    _ => LiveOutcome::Close,
                });
            }
            "email" => {
                let init = self.email_activity_spec(
                    id,
                    &email_activity_display_from_shared(&self.email_activity),
                    settings,
                    is_dark,
                );
                let cache = Arc::clone(&self.email_activity);
                show_live!("email", init, |event| match event {
                    LiveEvent::Click(1) => {
                        let display = email_activity_display_from_shared(&cache);
                        let account = email::email_account_for_page(&display, id);
                        if settings.email_client_id().is_empty()
                            && settings.google_email_client_id().is_empty()
                        {
                            crate::dock::spawn_settings_for_widget("email");
                        } else if let Some(account) = account {
                            let gmail_index = display
                                .accounts
                                .iter()
                                .take_while(|a| !std::ptr::eq(*a, account))
                                .filter(|a| a.provider == telemetry::EmailProvider::Gmail)
                                .count();
                            pins::launch(telemetry::email_inbox_url_for_account(
                                account.provider,
                                &account.address,
                                gmail_index,
                            ));
                        } else {
                            pins::launch("https://outlook.office.com/mail/inbox".to_owned());
                        }
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(2) => {
                        telemetry::refresh_email_activity(
                            &cache,
                            &settings.email_client_id(),
                            &settings.google_email_client_id(),
                            settings.email_credential_revision(),
                            settings.email_refresh_minutes(),
                            true,
                        );
                        LiveOutcome::Update(self.email_activity_spec(
                            id,
                            &email_activity_display_from_shared(&cache),
                            settings,
                            is_dark,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(self.email_activity_spec(
                        id,
                        &email_activity_display_from_shared(&cache),
                        settings,
                        is_dark,
                    )),
                    _ => LiveOutcome::Close,
                });
            }
            // `NetSpeedWidget`: live throughput and top-10 per-app list.
            "netspeed" => {
                // Check/poll an already-installed helper without prompting UAC;
                // installing still requires clicking the explicit Enable action.
                self.net_monitor.poll(Instant::now());
                let build =
                    |runtime: &Self, cfg: &DockSettings| runtime.netspeed_flyout(cfg, is_dark);
                let init = build(self, settings);
                show_live!("netspeed", init, |ev| match ev {
                    LiveEvent::Click(NETWORK_SETTINGS_ID) => {
                        pins::launch("ms-settings:network".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(NET_APPS_ENABLE_ID) => {
                        self.net_monitor.enable(Instant::now());
                        LiveOutcome::Update(build(self, settings))
                    }
                    _ => {
                        let now = Instant::now();
                        // The widget tick waits while this flyout is open.
                        self.sample_net_speed();
                        self.net_monitor.poll(now);
                        refresh_chip(&self.chip_spec("netspeed", settings, is_dark));
                        LiveOutcome::Update(build(self, settings))
                    }
                });
                return Self::flyout_settings_changed("netspeed", false);
            }
            // `BluetoothBatteryWidget.PopulateHoverFlyoutPanel` + device management.
            "bluetoothbattery" => {
                // only a real live-event click/commit may request a settings save.
                // Hover-generated flyouts must leave this `false`.
                let mut settings_changed = false;
                // Selection, rename and hide bind to the stable physical device id: a list
                // that re-sorts between clicks never retargets the action to another device.
                let mut selected_id: Option<String> = None;
                let mut feedback: Option<String> = None;
                // Snapshot of rendered ActionRow ids (100 + idx) so a background re-sort
                // between render and click still resolves the exact row the user clicked.
                let rendered_row_ids: std::cell::RefCell<Vec<String>> =
                    std::cell::RefCell::new(Vec::new());
                // Holds its own handle to the cache, so the flyout's handler is the
                // only borrow of the runtime (see `show_live!`).
                let bt_battery = Arc::clone(&self.bt_battery);
                let visible = |cfg: &DockSettings| -> Vec<BluetoothBatteryDevice> {
                    let ignored = setting_string_list(cfg, "IgnoredWirelessDevices");
                    bt_battery
                        .lock()
                        .map(|g| {
                            g.devices
                                .iter()
                                .filter(|d| !bt_is_ignored(&ignored, d))
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let selected_device = |cfg: &DockSettings, id: Option<&str>| {
                    let devices = visible(cfg);
                    id.and_then(|id| devices.iter().find(|d| d.id == id).cloned())
                        .or_else(|| devices.first().cloned())
                };
                // Aliases are keyed by device id (legacy name keys are still honoured).
                let alias_for = |cfg: &DockSettings, d: &BluetoothBatteryDevice| -> String {
                    setting_value(cfg, "WirelessDeviceAliases")
                        .and_then(|v| {
                            let map = v.as_object()?.clone();
                            map.iter()
                                .find(|(key, _)| key.eq_ignore_ascii_case(&d.id))
                                .or_else(|| map.iter().find(|(key, _)| key.as_str() == d.name))
                                .and_then(|(_, alias)| alias.as_str().map(str::to_owned))
                        })
                        .unwrap_or_else(|| d.name.clone())
                };
                let prefill_for = |cfg: &DockSettings, id: Option<&str>| -> String {
                    selected_device(cfg, id)
                        .map(|d| alias_for(cfg, &d))
                        .unwrap_or_default()
                };
                let build = |runtime: &Self,
                             cfg: &DockSettings,
                             selected: Option<&str>,
                             rename_value: String,
                             feedback: Option<&str>| {
                    let devices = visible(cfg);
                    *rendered_row_ids.borrow_mut() = devices.iter().map(|d| d.id.clone()).collect();
                    runtime.build_bluetooth_battery_spec(
                        cfg,
                        &devices,
                        selected,
                        rename_value,
                        feedback,
                        is_dark,
                    )
                };
                let init = build(self, settings, None, prefill_for(settings, None), None);
                let live_handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.wb_live_update.lock() {
                    *slot = Some(live_handle.clone());
                }
                flyout::set_next_live_update_handle(Some(live_handle.clone()));
                show_live!("bluetoothbattery", init, |ev| match ev {
                    // Per-device kind cycle button (Auto / Mouse / Headset) persisted in
                    // `WirelessBatteryKindOverrides`, also selecting the row for rename/hide.
                    LiveEvent::Click(id @ 200..=299) => {
                        let idx = (id - 200) as usize;
                        let clicked_id = rendered_row_ids.borrow().get(idx).cloned();
                        if let Some(target_id) = clicked_id
                            && let Some(d) =
                                visible(settings).into_iter().find(|d| d.id == target_id)
                        {
                            let overrides = telemetry::parse_bluetooth_kind_overrides(
                                setting_value(settings, "WirelessBatteryKindOverrides").as_ref(),
                            );
                            let current = telemetry::lookup_bluetooth_kind_override(&d, &overrides);
                            let next = telemetry::next_bluetooth_kind_override(current);
                            let mut map: serde_json::Map<String, serde_json::Value> = overrides
                                .into_iter()
                                .map(|(k, v)| {
                                    (
                                        k,
                                        serde_json::json!(
                                            telemetry::bluetooth_kind_override_token(v)
                                        ),
                                    )
                                })
                                .collect();
                            let id_lower = d.id.trim().to_ascii_lowercase();
                            let name_lower = d.name.trim().to_ascii_lowercase();
                            map.remove(&name_lower);
                            if let Some(canon) = telemetry::canonical_bt_id(&d.id) {
                                map.remove(&canon.to_ascii_lowercase());
                            }
                            if let Some(kind) = next {
                                map.insert(
                                    id_lower,
                                    serde_json::json!(telemetry::bluetooth_kind_override_token(
                                        kind
                                    )),
                                );
                            } else {
                                map.remove(&id_lower);
                            }
                            set_setting(
                                settings,
                                "WirelessBatteryKindOverrides",
                                serde_json::Value::Object(map),
                            );
                            settings_changed = true;
                            selected_id = Some(d.id.clone());
                            feedback = None;
                            LiveOutcome::Update(build(
                                self,
                                settings,
                                selected_id.as_deref(),
                                alias_for(settings, &d),
                                feedback.as_deref(),
                            ))
                        } else {
                            LiveOutcome::Update(build(
                                self,
                                settings,
                                selected_id.as_deref(),
                                prefill_for(settings, selected_id.as_deref()),
                                feedback.as_deref(),
                            ))
                        }
                    }
                    // Device row selection: resolve via the rendered row snapshot so live
                    // re-sorts never select the wrong device or abruptly close the flyout.
                    LiveEvent::Click(id @ 100..=199) => {
                        let idx = (id - 100) as usize;
                        let clicked_id = rendered_row_ids.borrow().get(idx).cloned();
                        if let Some(target_id) = clicked_id
                            && let Some(d) =
                                visible(settings).into_iter().find(|d| d.id == target_id)
                        {
                            selected_id = Some(d.id.clone());
                            feedback = None;
                            LiveOutcome::Update(build(
                                self,
                                settings,
                                selected_id.as_deref(),
                                alias_for(settings, &d),
                                feedback.as_deref(),
                            ))
                        } else {
                            LiveOutcome::Update(build(
                                self,
                                settings,
                                selected_id.as_deref(),
                                prefill_for(settings, selected_id.as_deref()),
                                feedback.as_deref(),
                            ))
                        }
                    }
                    LiveEvent::Click(1) => {
                        // Forced: bypasses the poll-interval reuse; queued if a poll is running.
                        // Listen-only devices are still refreshed passively by the provider.
                        self.refresh_bluetooth_devices_forced(settings);
                        feedback = Some(loc::t("WirelessBatteryRefresh"));
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            selected_id.as_deref(),
                            prefill_for(settings, selected_id.as_deref()),
                            feedback.as_deref(),
                        ))
                    }
                    LiveEvent::Click(2) => {
                        // Hide the *selected* device by its stable id (not the first row and
                        // not every device that happens to share its name).
                        if let Some(d) = selected_device(settings, selected_id.as_deref()) {
                            // Typed field is the single authority for the ignored list.
                            if !settings
                                .ignored_wireless_devices
                                .iter()
                                .any(|n| n.eq_ignore_ascii_case(&d.id))
                            {
                                settings.ignored_wireless_devices.push(d.id.clone());
                                settings_changed = true;
                            }
                            selected_id = None;
                        }
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            selected_id.as_deref(),
                            prefill_for(settings, selected_id.as_deref()),
                            feedback.as_deref(),
                        ))
                    }
                    LiveEvent::Click(3) => {
                        settings.ignored_wireless_devices.clear();
                        settings_changed = true;
                        selected_id = None;
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            None,
                            prefill_for(settings, None),
                            feedback.as_deref(),
                        ))
                    }
                    LiveEvent::Click(4) => {
                        const STEPS: [i32; 5] = [15, 30, 60, 120, 300];
                        let cur = settings.wireless_battery_poll_seconds;
                        settings.wireless_battery_poll_seconds = STEPS
                            .iter()
                            .find(|&&s| s > cur)
                            .copied()
                            .unwrap_or(STEPS[0]);
                        settings_changed = true;
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            selected_id.as_deref(),
                            prefill_for(settings, selected_id.as_deref()),
                            feedback.as_deref(),
                        ))
                    }
                    LiveEvent::Click(5) => {
                        // reference cycles 0 / 10 / 20 / 30 percent (0 disables the low alert).
                        let cur = i64::from(settings.wireless_battery_low_threshold);
                        settings.wireless_battery_low_threshold = bt_next_threshold(cur) as i32;
                        settings_changed = true;
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            selected_id.as_deref(),
                            prefill_for(settings, selected_id.as_deref()),
                            feedback.as_deref(),
                        ))
                    }
                    LiveEvent::Click(6) => {
                        let diag = self
                            .bt_battery
                            .lock()
                            .map(|g| {
                                g.devices
                                    .iter()
                                    .map(|d| {
                                        format!(
                                            "{}|{}|{}%|{}|{}|{}",
                                            d.name,
                                            d.id,
                                            d.percent,
                                            d.source_label,
                                            if d.charging {
                                                "charging"
                                            } else {
                                                "discharging"
                                            },
                                            if d.is_live() { "live" } else { "cached" }
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                            .unwrap_or_default();
                        copy_to_clipboard(&diag);
                        // Visible feedback instead of a silent clipboard write.
                        feedback = Some(loc::t("WirelessBatteryDiagnosticsCopied"));
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            selected_id.as_deref(),
                            prefill_for(settings, selected_id.as_deref()),
                            feedback.as_deref(),
                        ))
                    }
                    LiveEvent::Click(7) => {
                        // Typed field is the single authority; the Settings switch
                        // and this flyout switch now write the same source.
                        settings.wireless_battery_listen_only =
                            !settings.wireless_battery_listen_only;
                        settings_changed = true;
                        self.refresh_bluetooth_devices_forced(settings);
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            selected_id.as_deref(),
                            prefill_for(settings, selected_id.as_deref()),
                            feedback.as_deref(),
                        ))
                    }
                    LiveEvent::Click(8) => {
                        pins::launch("ms-settings:bluetooth".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::TextCommit { id: 50, text } => {
                        if (1..=64).contains(&text.len())
                            && let Some(d) = selected_device(settings, selected_id.as_deref())
                        {
                            let mut map = setting_value(settings, "WirelessDeviceAliases")
                                .and_then(|v| v.as_object().cloned())
                                .unwrap_or_default();
                            // Re-key a legacy name alias onto the stable id.
                            map.remove(&d.name);
                            map.insert(d.id.clone(), serde_json::json!(text));
                            set_setting(settings, "WirelessDeviceAliases", serde_json::json!(map));
                            settings_changed = true;
                            selected_id = Some(d.id.clone());
                        }
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            selected_id.as_deref(),
                            text,
                            feedback.as_deref(),
                        ))
                    }
                    LiveEvent::Update => {
                        let still_loading = self.bt_battery.lock().is_ok_and(|g| g.loading);
                        if !still_loading
                            && feedback.as_deref()
                                == Some(loc::t("WirelessBatteryRefresh").as_str())
                        {
                            feedback = None;
                        }
                        LiveOutcome::Update(build(
                            self,
                            settings,
                            selected_id.as_deref(),
                            prefill_for(settings, selected_id.as_deref()),
                            feedback.as_deref(),
                        ))
                    }
                    _ => LiveOutcome::Close,
                });
                live_handle.detach();
                if let Ok(mut slot) = self.wb_live_update.lock() {
                    *slot = None;
                }
                // no unconditional `true` — a hover-opened flyout must not
                // trigger settings save + live reload on the hook-owning UI thread.
                return Self::flyout_settings_changed("bluetoothbattery", settings_changed);
            }
            // `StorageWidget` expanded drives flyout (DriveType.Fixed && IsReady).
            "storage" => {
                let drives = self.poll_snapshot.fixed_drives();
                let mut blocks: Vec<FlyoutBlock> = drives
                    .iter()
                    .take(6)
                    .map(|d| {
                        let used = (d.total_gb - d.free_gb).max(0.0);
                        FlyoutBlock::ProgressBar {
                            label: format!("{}:", d.letter),
                            value_text: d.format_capacity_pair(),
                            ratio: (used / d.total_gb.max(1.0)) as f32,
                            tone: BarTone::Usage,
                        }
                    })
                    .collect();
                if drives.len() > 6 {
                    blocks.push(FlyoutBlock::Note(format!("+{}", drives.len() - 6)));
                }
                if blocks.is_empty() {
                    blocks.push(FlyoutBlock::Note(loc::t("StorageNoFixedDrives")));
                }
                blocks.push(FlyoutBlock::Separator);
                blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
                    1,
                    loc::t("OpenFileExplorer"),
                    false,
                )]));
                let peak_ratio = drives
                    .iter()
                    .map(|d| ((d.total_gb - d.free_gb).max(0.0)) / d.total_gb.max(1.0))
                    .fold(0.0_f64, f64::max);
                let spec = FlyoutSpec {
                    atmosphere: Some(crate::dock::dynamic_island::SurfaceAtmosphere::Storage(
                        crate::dock::dynamic_island::StorageMood::from_usage(peak_ratio),
                    )),
                    title: loc::t("WidgetStorage"),
                    subtitle: None,
                    width_dips: 286.0,
                    blocks,
                };
                if show_primary!(spec) == Some(1) {
                    pins::launch("explorer.exe".to_owned());
                }
            }
            // Exact `KeyboardLayoutWidget.BuildFlyoutContent` (`BadgeRow` with code pill + full name)
            "keyboard" => {
                let layouts = telemetry::installed_keyboard_layouts();
                let spec = FlyoutSpec {
                    atmosphere: None,
                    title: loc::t("WidgetKeyboardLayout"),
                    subtitle: None,
                    width_dips: 268.0,
                    blocks: self.keyboard_layout_rows(&layouts, KEYBOARD_ROW_BASE),
                };
                if let Some(act) = show_primary!(spec)
                    && act >= KEYBOARD_ROW_BASE
                {
                    self.activate_keyboard_layout_choice(
                        &layouts,
                        (act - KEYBOARD_ROW_BASE) as usize,
                    );
                }
            }
            "dayprogress" => {
                let spec = Self::build_day_progress_spec();
                let _ = show_primary!(spec);
            }
            "screenshot" => {
                let spec = widget_screenshot::build_screenshot_flyout(is_dark);
                if let Some(act) = show_primary!(spec) {
                    widget_screenshot::handle_screenshot_flyout_action(act);
                }
            }
            // `FocusWidget.BuildFocusFlyout` — Break phase + session number + pulse.
            "awake" => {
                self.tick_timers(settings);
                let mut settings_changed = false;
                let build = |runtime: &Self, settings: &DockSettings| {
                    awake::build_awake_flyout(
                        &runtime.awake.snapshot(settings, Instant::now()),
                        is_dark,
                    )
                };
                let init = build(self, settings);
                show_live!("awake", init, |ev| {
                    self.tick_timers(settings);
                    let now = Instant::now();
                    match ev {
                        LiveEvent::Click(awake::AWAKE_ACTION_TOGGLE) => {
                            self.awake.toggle(settings, now);
                        }
                        LiveEvent::Click(awake::AWAKE_ACTION_EXTEND) => {
                            self.awake.extend(
                                awake::AWAKE_EXTEND_MINUTES,
                                settings.awake_keep_display,
                                now,
                            );
                        }
                        LiveEvent::Click(
                            id @ (awake::AWAKE_ACTION_KEEP_DISPLAY
                            | awake::AWAKE_ACTION_SYSTEM_ONLY),
                        ) => {
                            let keep = id == awake::AWAKE_ACTION_KEEP_DISPLAY;
                            if settings.awake_keep_display != keep {
                                settings.awake_keep_display = keep;
                                settings_changed = true;
                                // Apply the new scope to a running session right away.
                                let _ = self.awake.tick(settings, now);
                            }
                        }
                        LiveEvent::Click(id) => {
                            if let Some(minutes) = awake::preset_for_action(id) {
                                // The picked preset also becomes the middle-click default.
                                if settings.awake_default_minutes != minutes {
                                    settings.awake_default_minutes = minutes;
                                    settings_changed = true;
                                }
                                self.awake
                                    .activate(minutes, settings.awake_keep_display, now);
                            }
                        }
                        _ => {}
                    }
                    self.tooltip_text = None;
                    LiveOutcome::Update(build(self, settings))
                });
                return Self::flyout_settings_changed("awake", settings_changed);
            }
            "focus" => {
                self.tick_timers(settings);
                self.focus.with_mut(|s| s.sync_from_settings(settings));
                self.sync_focus_mirrors();
                let build = |runtime: &Self| {
                    focus_break::build_focus_flyout(&runtime.focus.snapshot(), is_dark)
                };
                let init = build(self);
                show_live!("focus", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        self.tick_timers(settings);
                        self.focus.with_mut(|s| s.toggle());
                        self.sync_focus_mirrors();
                        LiveOutcome::Update(build(self))
                    }
                    LiveEvent::Click(2) => {
                        self.tick_timers(settings);
                        self.focus.with_mut(|s| s.reset());
                        self.sync_focus_mirrors();
                        LiveOutcome::Update(build(self))
                    }
                    LiveEvent::Click(4) => {
                        self.tick_timers(settings);
                        let event = self.focus.with_mut(|s| {
                            s.skip_phase();
                            FocusEvent::PhaseEnded(s.phase)
                        });
                        if matches!(event, Some(FocusEvent::PhaseEnded(_))) {
                            play_break_chime();
                        }
                        self.sync_focus_mirrors();
                        LiveOutcome::Update(build(self))
                    }
                    LiveEvent::Click(mins @ (15 | 25 | 50)) => {
                        self.tick_timers(settings);
                        self.focus
                            .with_mut(|s| s.set_focus_minutes(u64::from(mins)));
                        self.sync_focus_mirrors();
                        LiveOutcome::Update(build(self))
                    }
                    LiveEvent::Update => {
                        self.tick_timers(settings);
                        LiveOutcome::Update(build(self))
                    }
                    _ => LiveOutcome::Update(build(self)),
                });
            }
            // Exact `TimedWidgetPanel.xaml` Stopwatch (live Lap / Start / Pause / Reset)
            "stopwatch" => {
                self.tick_timers(settings);
                let init = self.build_stopwatch_spec();
                show_live!("stopwatch", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        self.tick_timers(settings);
                        self.stopwatch_running = !self.stopwatch_running;
                        LiveOutcome::Update(self.build_stopwatch_spec())
                    }
                    LiveEvent::Click(2) => {
                        self.tick_timers(settings);
                        self.stopwatch_running = false;
                        self.stopwatch_secs = 0;
                        self.stopwatch_cs = 0;
                        self.stopwatch_debt_secs = 0.0;
                        self.stopwatch_laps.clear();
                        LiveOutcome::Update(self.build_stopwatch_spec())
                    }
                    LiveEvent::Click(3) => {
                        self.tick_timers(settings);
                        self.stopwatch_laps
                            .push((self.stopwatch_secs, self.stopwatch_cs));
                        LiveOutcome::Update(self.build_stopwatch_spec())
                    }
                    LiveEvent::Update => {
                        self.tick_timers(settings);
                        LiveOutcome::Update(self.live_spec("stopwatch", settings, is_dark))
                    }
                    _ => LiveOutcome::Update(self.live_spec("stopwatch", settings, is_dark)),
                });
            }
            // Exact `TimedWidgetPanel.xaml` Countdown (live 5/10/15/30 presets + Start/Pause/Reset)
            "countdown" => {
                self.tick_timers(settings);
                let init = self.build_countdown_spec();
                show_live!("countdown", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        self.tick_timers(settings);
                        if self.countdown_remaining_secs == 0 {
                            self.countdown_remaining_secs = self.countdown_total_secs;
                        }
                        self.countdown_running = !self.countdown_running;
                        LiveOutcome::Update(self.build_countdown_spec())
                    }
                    LiveEvent::Click(2) => {
                        self.tick_timers(settings);
                        self.countdown_running = false;
                        self.countdown_remaining_secs = self.countdown_total_secs;
                        LiveOutcome::Update(self.build_countdown_spec())
                    }
                    LiveEvent::Click(mins @ (5 | 10 | 15 | 30)) => {
                        self.tick_timers(settings);
                        self.countdown_total_secs = u64::from(mins) * 60;
                        self.countdown_remaining_secs = self.countdown_total_secs;
                        self.countdown_running = false;
                        LiveOutcome::Update(self.build_countdown_spec())
                    }
                    // C2 TextCommit — custom duration with 1-1440 minute validation.
                    LiveEvent::TextCommit { id: 50, text } => {
                        self.tick_timers(settings);
                        if let Ok(mins) = text.trim().parse::<u64>()
                            && (1..=1440).contains(&mins)
                        {
                            self.countdown_total_secs = mins * 60;
                            self.countdown_remaining_secs = self.countdown_total_secs;
                            self.countdown_running = false;
                        }
                        LiveOutcome::Update(self.build_countdown_spec())
                    }
                    LiveEvent::Update => {
                        self.tick_timers(settings);
                        LiveOutcome::Update(self.live_spec("countdown", settings, is_dark))
                    }
                    _ => LiveOutcome::Update(self.live_spec("countdown", settings, is_dark)),
                });
            }
            // `MediaWidget` live flyout: multi-session SMTC switcher + seek anchor + per-app mixer + N6 lyrics.
            "media" => {
                let mut settings_changed = false;
                let rendered_smtc_ids: std::cell::RefCell<Vec<String>> =
                    std::cell::RefCell::new(Vec::new());
                telemetry::refresh_media_session(&self.media_session, true);
                let build = |runtime: &mut Self, cfg: &DockSettings| {
                    let snap = runtime.media_snapshot();
                    let details =
                        media_ext::get_details(&snap, runtime.audio_vol, runtime.audio_muted);
                    let sessions = media_ext::list_app_sessions();
                    let mut spec = media_ext::build_media_flyout(&details, &sessions, cfg);
                    spec.atmosphere = media_ext::media_cover_atmosphere(
                        runtime.media_ambient_palette().as_ref(),
                        &details,
                        cfg,
                    );
                    // Multi-session SMTC switcher when 2+ media players are active/paused.
                    let smtc_sessions = snap.active_sessions.clone();
                    *rendered_smtc_ids.borrow_mut() = smtc_sessions
                        .iter()
                        .take(6)
                        .map(|s| s.source_app_id.clone())
                        .collect();
                    if smtc_sessions.len() >= 2 {
                        let pal = design::palette(is_dark);
                        let mut session_blocks = Vec::with_capacity(smtc_sessions.len().min(6) + 2);
                        session_blocks.push(FlyoutBlock::Separator);
                        session_blocks.push(FlyoutBlock::StatRow {
                            label: loc::t("MediaSwitchSource"),
                            value: smtc_sessions.len().to_string(),
                        });
                        for (idx, s) in smtc_sessions.iter().take(6).enumerate() {
                            let is_active =
                                s.source_app_id.eq_ignore_ascii_case(&snap.source_app_id);
                            let track_line = if s.artist.trim().is_empty() {
                                s.title.clone()
                            } else {
                                format!("{} — {}", s.title, s.artist)
                            };
                            let status = if s.playing {
                                loc::t("MediaPlay")
                            } else {
                                loc::t("FocusPause")
                            };
                            session_blocks.push(FlyoutBlock::GlyphActionRow {
                                id: 200 + idx as u32,
                                glyph: if s.playing { 0xE768 } else { 0xE769 },
                                glyph_color: if is_active {
                                    pal.accent
                                } else {
                                    pal.text_secondary
                                },
                                title: s.app_name.clone(),
                                subtitle: Some(track_line),
                                badge: Some(if is_active { loc::t("Active") } else { status }),
                            });
                        }
                        // Insert directly after transport controls (before volume separator)
                        // so active players are immediately visible without scrolling.
                        let insert_at = spec
                            .blocks
                            .iter()
                            .position(|b| matches!(b, FlyoutBlock::Separator))
                            .unwrap_or(spec.blocks.len());
                        spec.blocks.splice(insert_at..insert_at, session_blocks);
                    }
                    if cfg.media_lyrics_enabled() && !snap.title.trim().is_empty() {
                        let pos_secs = snap.effective_position_secs_f64();
                        let dur_f64 = snap.effective_duration_secs_f64();
                        let dur = (dur_f64 > 0.0).then_some(dur_f64.round() as u64);
                        let cache = runtime
                            .lyrics
                            .get_or_insert_with(|| Box::new(lyrics::LyricsCache::new()));
                        if let Some(synced) =
                            cache.poll_for_track(true, &snap.title, &snap.artist, dur)
                        {
                            let window = synced.window_around_secs(pos_secs, 1, 1);
                            if !window.is_empty() {
                                let pal = design::palette(is_dark);
                                spec.blocks.push(FlyoutBlock::Separator);
                                for (line_idx, line, is_current) in window {
                                    spec.blocks.push(FlyoutBlock::GlyphActionRow {
                                        id: 1000 + line_idx as u32,
                                        glyph: if is_current { 0xE768 } else { 0xE8D2 },
                                        glyph_color: if is_current {
                                            pal.accent
                                        } else {
                                            pal.text_secondary
                                        },
                                        title: line.text.clone(),
                                        subtitle: None,
                                        badge: Some(media_ext::format_time(line.time_ms / 1000)),
                                    });
                                }
                            }
                        }
                    }
                    let lyrics_on = cfg.media_lyrics_enabled();
                    let lyrics_label = format!(
                        "{}: {}",
                        loc::t("WidgetLyrics"),
                        loc::t(if lyrics_on { "QuickOn" } else { "QuickOff" })
                    );
                    spec.blocks.push(FlyoutBlock::Separator);
                    spec.blocks.push(FlyoutBlock::ButtonBar(vec![
                        FlyoutButton::new(6, lyrics_label, lyrics_on),
                        FlyoutButton::new(5, loc::t("MediaSwitchSource"), false).with_glyph(0xE8AB),
                    ]));
                    spec.blocks
                        .push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
                            4,
                            loc::t_fmt("RadioSettings", &[&loc::t("LauncherSound")]),
                            false,
                        )]));
                    spec
                };
                let init = build(self, settings);
                show_live!("media", init, |ev| match ev {
                    LiveEvent::Click(btn @ 1..=3) => {
                        let vk = match btn {
                            1 => VK_MEDIA_PREV_TRACK,
                            2 => VK_MEDIA_PLAY_PAUSE,
                            _ => VK_MEDIA_NEXT_TRACK,
                        };
                        self.dispatch_media_command(vk);
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Click(4) => {
                        pins::launch("ms-settings:sound".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(5) => {
                        self.cancel_media_drag();
                        self.media_seek.reset();
                        media_ext::cycle_media_session();
                        telemetry::schedule_fast_media_refresh(&self.media_session);
                        telemetry::refresh_media_session(&self.media_session, true);
                        refresh_chip(&self.chip_spec("media", settings, is_dark));
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Click(6) => {
                        let next = !settings.media_lyrics_enabled();
                        settings.set_media_lyrics_enabled(next);
                        self.sync_lazy_subsystems(settings);
                        settings_changed = true;
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Click(id @ 200..=209) => {
                        let idx = (id - 200) as usize;
                        if let Some(source_id) = rendered_smtc_ids.borrow().get(idx).cloned() {
                            self.cancel_media_drag();
                            // Show the picked player's listed track before SMTC answers.
                            self.media_seek.reset();
                            telemetry::preview_media_source(&self.media_session, &source_id);
                            media_ext::select_media_source_id(Some(source_id));
                            telemetry::refresh_media_session(&self.media_session, true);
                            telemetry::schedule_fast_media_refresh(&self.media_session);
                        }
                        // The dock waits while this flyout runs: repaint its chip here.
                        refresh_chip(&self.chip_spec("media", settings, is_dark));
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Click(60) => {
                        toggle_audio_mute();
                        (self.audio_vol, self.audio_muted) = get_audio_state();
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Click(id) if id >= 1000 => {
                        let snap = self.media_snapshot();
                        let dur_f64 = snap.effective_duration_secs_f64();
                        let dur = (dur_f64 > 0.0).then_some(dur_f64.round() as u64);
                        let line_idx = (id - 1000) as usize;
                        let target_ms = self.lyrics.as_mut().and_then(|cache| {
                            cache
                                .poll_for_track(true, &snap.title, &snap.artist, dur)
                                .and_then(|synced| synced.lines.get(line_idx))
                                .map(|line| line.time_ms)
                        });
                        if let Some(ms) = target_ms
                            && snap.can_seek
                            && snap.timeline_status.is_ready()
                            && dur_f64 > 0.0
                        {
                            let target_secs = (ms as f64 / 1000.0).clamp(0.0, dur_f64);
                            let now = self.now_secs();
                            confirm_seek(&mut self.media_timeline, target_secs, now);
                            self.seek_media_coalesced(target_secs);
                            telemetry::schedule_fast_media_refresh(&self.media_session);
                        }
                        LiveOutcome::Update(build(self, settings))
                    }
                    // C2 LiveEvent::SeekStart/Seek/SeekEnd — the drag owns the displayed position; provider
                    // samples cannot move it, and seeks are coalesced onto a worker thread.
                    LiveEvent::SeekStart { id: 50, ratio } => {
                        self.begin_media_drag(ratio);
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Seek { id: 50, ratio } => {
                        if self.media_drag.is_some() && ratio.is_finite() {
                            self.update_media_drag(ratio);
                        } else {
                            let (can_seek, dur) =
                                self.media_session.lock().ok().map_or((false, 0.0), |g| {
                                    (
                                        g.can_seek && g.timeline_status.is_ready(),
                                        g.effective_duration_secs_f64(),
                                    )
                                });
                            if can_seek && dur > 0.0 {
                                let target = media_ext::seek_position_secs(ratio, dur);
                                let now = self.now_secs();
                                confirm_seek(&mut self.media_timeline, target, now);
                                self.seek_media_coalesced(target);
                                telemetry::schedule_fast_media_refresh(&self.media_session);
                            }
                        }
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::SeekEnd { id: 50, ratio } => {
                        self.finish_media_drag(ratio);
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Slider { id: 51, ratio } => {
                        set_audio_volume((ratio * 100.0).round() as u32);
                        (self.audio_vol, self.audio_muted) = get_audio_state();
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::SliderEnd { id: 51 } => {
                        play_volume_feedback();
                        LiveOutcome::Update(build(self, settings))
                    }
                    // Per-app mixer rows (ids 120..=131) from `media_ext::list_app_sessions`.
                    LiveEvent::Click(id) if (120..132).contains(&id) && id % 2 == 0 => {
                        toggle_app_mute(((id - 120) / 2) as usize);
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Slider { id, ratio } if (121..132).contains(&id) && id % 2 == 1 => {
                        set_app_vol(((id - 121) / 2) as usize, ratio);
                        LiveOutcome::Update(build(self, settings))
                    }
                    LiveEvent::Update => {
                        telemetry::refresh_media_session(&self.media_session, false);
                        if let Ok(guard) = self.media_session.lock() {
                            let now = self.now_secs();
                            let sample =
                                media_ext::timeline_from_snapshot(&guard, self.timeline_epoch);
                            let rate = guard.effective_playback_rate();
                            self.media_timeline.update(sample, rate, now, now);
                        }
                        // Clear a drag whose track/session went away (no seek is sent).
                        self.clear_stale_media_drag();
                        // Source switches, track changes and play/pause also show on the
                        // dock chip, which cannot repaint itself while this flyout runs.
                        refresh_chip(&self.chip_spec("media", settings, is_dark));
                        LiveOutcome::Update(build(self, settings))
                    }
                    _ => LiveOutcome::Close,
                });
                return Self::flyout_settings_changed("media", settings_changed);
            }
            "quicknetwork" | "quicknetworkwifi" | "quicknetworkbt" => {
                let focus = if id == "quicknetworkbt" {
                    NetworkPickerFocus::Bluetooth
                } else {
                    NetworkPickerFocus::Wifi
                };
                let update = flyout::LiveUpdateHandle::new();
                flyout::set_next_live_update_handle(Some(update.clone()));
                // Live Wireless Battery widget rows travel with the scan so the worker
                // can prefer them over its own snapshots; the lock is only held here,
                // never on the worker.
                let bt_live_battery = self.bt_battery.lock().map_or_else(
                    |poisoned| poisoned.into_inner().devices.clone(),
                    |cache| cache.devices.clone(),
                );
                start_quick_network_scan(
                    update.clone(),
                    self.wifi_on,
                    self.bluetooth_on,
                    bt_live_battery,
                );
                let init = self.build_quick_network_spec(is_dark, focus);
                let connect_update = update.clone();
                show_live!(id, init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        self.toggle_radio("wifi");
                        {
                            let mut state = quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            state.wifi_password_target = None;
                            state.wifi_password_value.clear();
                            state.wifi_hidden_ssid_value.clear();
                        }
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                    }
                    LiveEvent::Click(2) => {
                        self.toggle_radio("bluetooth");
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                    }
                    LiveEvent::Click(id @ 100..=199) => {
                        let network = quick_network_snapshot()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .wifi
                            .get((id - 100) as usize)
                            .cloned();
                        match network {
                            Some(network) if network.connected => {
                                LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                            }
                            Some(network) if network.hidden || network.secured => {
                                // Expand the inline prompt under this row: password
                                // entry (plus SSID entry for hidden networks).
                                {
                                    let mut state = quick_network_snapshot()
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    if state.wifi_password_target.as_deref()
                                        != Some(network.ssid.as_str())
                                    {
                                        state.wifi_password_value.clear();
                                        state.wifi_hidden_ssid_value.clear();
                                    }
                                    state.wifi_password_target = Some(network.ssid);
                                }
                                LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                            }
                            Some(network) => {
                                start_quick_wifi_connect(
                                    network.ssid,
                                    None,
                                    false,
                                    connect_update.clone(),
                                    self.wifi_on,
                                    self.bluetooth_on,
                                );
                                LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                            }
                            None => {
                                LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                            }
                        }
                    }
                    LiveEvent::Click(200..=299) => {
                        pins::launch("ms-settings:bluetooth".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(300) => {
                        pins::launch("ms-settings:network".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(301) => {
                        pins::launch("ms-settings:privacy-location".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(302) => {
                        pins::launch("ms-settings:bluetooth".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(303) => {
                        let (target, password, hidden_ssid) = {
                            let mut state = quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            (
                                state.wifi_password_target.take(),
                                std::mem::take(&mut state.wifi_password_value),
                                std::mem::take(&mut state.wifi_hidden_ssid_value),
                            )
                        };
                        if let Some(target) = target {
                            if target.is_empty() {
                                // Hidden network: join by the entered SSID.
                                if !hidden_ssid.is_empty() && !password.is_empty() {
                                    start_quick_wifi_connect(
                                        hidden_ssid,
                                        Some(password),
                                        true,
                                        connect_update.clone(),
                                        self.wifi_on,
                                        self.bluetooth_on,
                                    );
                                }
                            } else if !password.is_empty() {
                                start_quick_wifi_connect(
                                    target,
                                    Some(password),
                                    false,
                                    connect_update.clone(),
                                    self.wifi_on,
                                    self.bluetooth_on,
                                );
                            }
                        }
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                    }
                    LiveEvent::Click(304) => {
                        {
                            let mut state = quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            state.wifi_password_target = None;
                            state.wifi_password_value.clear();
                            state.wifi_hidden_ssid_value.clear();
                        }
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                    }
                    // Enter / click-away only stores the typed text; the inline
                    // Bağlan button performs the connect (so Vazgeç can discard).
                    LiveEvent::TextCommit { id: 400, text } => {
                        quick_network_snapshot()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .wifi_password_value = text;
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                    }
                    LiveEvent::TextCommit { id: 401, text } => {
                        quick_network_snapshot()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .wifi_hidden_ssid_value = text;
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                    }
                    LiveEvent::Update => {
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus))
                    }
                    _ => LiveOutcome::Close,
                });
                return false;
            }
            "quicksettings" => {
                let build_qs_spec =
                    |runtime: &Self, qs_settings: &DockSettings, output_picker_open: bool| {
                        let mic_muted = telemetry::get_mic_state().is_some_and(|(_, muted)| muted);
                        let (out_vol, out_muted) = get_audio_state();
                        let out_name = telemetry::default_audio_device_name(false)
                            .unwrap_or_else(|| loc::t("Speakers"));
                        let mut blocks = vec![
                            FlyoutBlock::IconBar {
                                // One compact 3x3 grid: each control appears exactly once.
                                buttons: vec![
                                    (100, loc::t("WiFi"), 0xE701, runtime.wifi_on),
                                    (101, loc::t("Bluetooth"), 0xE702, runtime.bluetooth_on),
                                    (102, loc::t("NightLight"), 0xE708, runtime.night_light_on),
                                    (103, loc::t("QuickAirplaneMode"), 0xF71D, false),
                                    (110, loc::t("Focus"), 0xE7ED, false),
                                    (114, loc::t("QuickMobileHotspot"), 0xE704, false),
                                    (113, loc::t("QuickProject"), 0xEC15, false),
                                    (115, loc::t("QuickAccessibility"), 0xE776, false),
                                    (120, loc::t("Microphone"), 0xE720, mic_muted),
                                ],
                                columns: 3,
                            },
                            FlyoutBlock::Separator,
                            FlyoutBlock::AudioSliderSection {
                                label: loc::t("AudioOutput"),
                                device_name: out_name.clone(),
                                value_text: if out_muted {
                                    format_percent(0)
                                } else {
                                    format_percent(out_vol)
                                },
                                ratio: out_vol.min(100) as f32 / 100.0,
                                muted: out_muted,
                                mute_id: 1,
                                slider_id: 2,
                                icon: None,
                                compact: false,
                            },
                        ];
                        let devices = audio_output_devices();
                        if output_picker_open && devices.len() > 1 {
                            blocks.push(FlyoutBlock::StatRow {
                                label: loc::t("AudioOutputDevices"),
                                value: String::new(),
                            });
                            for (index, (_, name)) in devices.iter().take(6).enumerate() {
                                blocks.push(FlyoutBlock::BadgeRow {
                                    id: 200 + index as u32,
                                    code: "\u{E7F5}".to_owned(),
                                    title: name.clone(),
                                    active: name.eq_ignore_ascii_case(&out_name),
                                });
                            }
                        }
                        if qs_settings.quick_power_actions_enabled()
                            && runtime
                                .shutdown_timer
                                .show_in_quick_settings(Instant::now())
                        {
                            blocks.push(FlyoutBlock::Separator);
                            blocks.extend(runtime.shutdown_timer.blocks(
                                telemetry::local_seconds_of_day(),
                                Instant::now(),
                                qs_settings.clock_24_hour,
                                is_dark,
                            ));
                        }
                        FlyoutSpec {
                            atmosphere: Some(
                                crate::dock::dynamic_island::SurfaceAtmosphere::ControlCenter {
                                    night_light: runtime.night_light_on,
                                    focus: qs_settings.focus_mode,
                                },
                            ),
                            title: loc::t("WidgetQuickSettings"),
                            subtitle: runtime.radio_loading.then(|| loc::t("QuickLoading")),
                            width_dips: 320.0,
                            blocks,
                        }
                    };
                let mut output_picker_open = false;
                let init = build_qs_spec(self, settings, output_picker_open);
                let qs_options = options.with_wheel_slider(2, 0.05).with_background_events();
                flyout::show_flyout_live_with_options(
                    "quicksettings",
                    owner_hwnd,
                    is_dark,
                    anchor_x,
                    anchor_y,
                    init,
                    border,
                    qs_options,
                    |ev| match ev {
                        LiveEvent::Background => {
                            self.background_refresh(background_id, settings, is_dark, refresh_all);
                            LiveOutcome::Unchanged
                        }
                        LiveEvent::Click(1) => {
                            toggle_audio_mute();
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::Click(6) => {
                            if audio_output_devices().len() > 1 {
                                output_picker_open = !output_picker_open;
                            }
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::Slider { id: 2, ratio } => {
                            set_audio_volume((ratio * 100.0).round() as u32);
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::Click(id @ 200..=299) => {
                            let devices = audio_output_devices();
                            if let Some((device_id, _)) = devices.get((id - 200) as usize) {
                                crate::platform::core_audio::set_default_device(device_id);
                            }
                            output_picker_open = false;
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::SliderEnd { id: 2 } => {
                            play_volume_feedback();
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::Wheel { id: 2, step, delta } => {
                            let (volume, _) = get_audio_state();
                            if let Some(next) = crate::ui::flyout::wheel_next_ratio(
                                volume as f32 / 100.0,
                                step,
                                delta,
                            ) {
                                set_audio_volume((next * 100.0).round() as u32);
                            }
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::Click(102) => {
                            if telemetry::toggle_night_light() {
                                self.night_light_on =
                                    telemetry::read_night_light().unwrap_or(!self.night_light_on);
                                self.last_night_light_check = Some(Instant::now());
                            } else {
                                pins::launch("ms-settings:nightlight".to_owned());
                            }
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::Click(120) => {
                            telemetry::toggle_mic_mute();
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::Click(id @ 100..=116) => {
                            pins::launch(shortcut_uri(id).to_owned());
                            LiveOutcome::Close
                        }
                        LiveEvent::TextCommit {
                            id: super::shutdown_timer::SHUTDOWN_TIME_ID,
                            text,
                        } => {
                            self.shutdown_timer.commit_time(&text);
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        LiveEvent::Click(id)
                            if super::shutdown_timer::SHUTDOWN_IDS.contains(&id) =>
                        {
                            self.shutdown_timer.click(
                                id,
                                telemetry::local_seconds_of_day(),
                                Instant::now(),
                                super::shutdown_timer::run_shutdown_exe,
                            );
                            LiveOutcome::Update(build_qs_spec(self, settings, output_picker_open))
                        }
                        _ => LiveOutcome::Close,
                    },
                );
                return false;
            }
            "stacks" => {
                let mut blocks: Vec<FlyoutBlock> = settings
                    .stack_folders
                    .iter()
                    .enumerate()
                    .map(|(i, path)| {
                        let name = std::path::Path::new(path)
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or(path);
                        action_row(100 + i as u32, name, Some(loc::t("FolderLabel")))
                    })
                    .collect();
                if blocks.is_empty() {
                    blocks.push(FlyoutBlock::Note(loc::t("WidgetStacksHint")));
                }
                let spec = FlyoutSpec {
                    atmosphere: None,
                    title: loc::t("FolderStacks"),
                    subtitle: None,
                    width_dips: 276.0,
                    blocks,
                };
                if let Some(act) = show_primary!(spec)
                    && act >= 100
                    && let Some(path) = settings.stack_folders.get((act - 100) as usize)
                {
                    pins::launch(path.clone());
                }
            }
            "groups" => {
                let running_windows = if settings.app_groups.is_empty() {
                    Vec::new()
                } else {
                    opentaskbar_shell::tracker::enumerate_windows()
                };
                let (spec, actions) = build_app_groups_flyout_spec(
                    &settings.app_groups,
                    &running_windows,
                    is_dark,
                    resolve_app_group_member_icon,
                );
                if let Some(act) = show_primary!(spec)
                    && act >= GROUPS_FLYOUT_ACTION_BASE
                    && let Some(action) = actions.get((act - GROUPS_FLYOUT_ACTION_BASE) as usize)
                {
                    match action {
                        GroupFlyoutAction::LaunchGroup(group_idx) => {
                            if let Some(group) = settings.app_groups.get(*group_idx) {
                                for member in &group.executable_paths {
                                    pins::launch_app(member.clone(), None, false);
                                }
                            }
                        }
                        GroupFlyoutAction::LaunchMember(path) => {
                            if let Some(win) = running_windows
                                .iter()
                                .find(|w| group_member_matches_running_window(path, w))
                            {
                                if !crate::dock::post_genie_window_action(
                                    None,
                                    crate::dock::GenieWindowAction::Activate {
                                        hwnd: win.hwnd,
                                        pid: win.pid,
                                    },
                                ) {
                                    opentaskbar_shell::tracker::activate_window(win.hwnd);
                                }
                            } else {
                                pins::launch_app(path.clone(), None, false);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod quick_bluetooth_tests {
    use super::*;

    fn peer(name: &str, instance_id: &str) -> quick_network::BluetoothPeer {
        quick_network::BluetoothPeer {
            name: name.to_owned(),
            instance_id: instance_id.to_owned(),
        }
    }

    fn live_row(id: &str, name: &str, percent: u32) -> telemetry::BluetoothBatteryDevice {
        telemetry::BluetoothBatteryDevice::new(
            id.to_owned(),
            name.to_owned(),
            percent,
            telemetry::BluetoothDeviceKind::Headphones,
        )
    }

    #[test]
    fn mac_identity_matches_even_when_names_differ() {
        // Dual-mode devices report different friendly names per PnP function; the
        // canonical `bt:<MAC12>` identity must still pair the peer with its battery.
        let rows = quick_bluetooth_rows(
            vec![peer("Studio Cans", r"BTHENUM\DEV_AABBCCDDEEFF\7&1&0")],
            &[live_row("bt:AABBCCDDEEFF", "Completely Different Name", 77)],
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].battery, Some(77));
        assert_eq!(
            rows[0].glyph,
            telemetry::BluetoothDeviceKind::Headphones.fluent_glyph_u16()
        );

        // A different MAC (and unrelated name) on the battery row is not this peer's
        // battery: MAC-first must not fall through to a foreign device.
        let rows = quick_bluetooth_rows(
            vec![peer("Studio Cans", r"BTHENUM\DEV_AABBCCDDEEFF\7&1&0")],
            &[live_row("bt:112233445566", "Other Cans", 30)],
        );
        assert_eq!(rows[0].battery, None);
    }

    #[test]
    fn name_fallback_matches_cleaned_names_and_drops_unrelated() {
        // No MAC in the peer instance: the cleaned-name exact -> substring fallback
        // pairs "Buds Pro" with its "Hands-Free AG" battery row.
        let rows = quick_bluetooth_rows(
            vec![peer("Buds Pro", r"BTHHFENUM\BthHFPAudio\8&3A2B&0&97")],
            &[live_row("bt-pnp:LEGACY", "Buds Pro Hands-Free AG", 55)],
        );
        assert_eq!(rows[0].battery, Some(55));

        // Unrelated names never borrow a battery.
        let rows = quick_bluetooth_rows(
            vec![peer("Car Kit", r"BTHHFENUM\BthHFPAudio\8&3A2B&0&97")],
            &[live_row("bt-pnp:LEGACY", "Buds Pro Hands-Free AG", 55)],
        );
        assert_eq!(rows[0].battery, None);
    }

    #[test]
    fn stale_or_disconnected_rows_never_show_a_battery() {
        let mut stale = live_row("bt:AABBCCDDEEFF", "Studio Cans", 0);
        stale.stale = true;
        stale.connected = false;
        let rows = quick_bluetooth_rows(
            vec![peer("Studio Cans", r"BTHENUM\DEV_AABBCCDDEEFF\7&1&0")],
            &[stale],
        );
        // Unknown / disconnected stale rows must stay `None`, never `Some(0)`.
        assert_eq!(rows[0].battery, None);

        let mut stale_known = live_row("bt:AABBCCDDEEFF", "Studio Cans", 50);
        stale_known.stale = true;
        stale_known.connected = false;
        let rows = quick_bluetooth_rows(
            vec![peer("Studio Cans", r"BTHENUM\DEV_AABBCCDDEEFF\7&1&0")],
            &[stale_known],
        );
        assert_eq!(rows[0].battery, None);

        // A genuine live 0% is still a real reading and stays visible.
        let rows = quick_bluetooth_rows(
            vec![peer("Studio Cans", r"BTHENUM\DEV_AABBCCDDEEFF\7&1&0")],
            &[live_row("bt:AABBCCDDEEFF", "Studio Cans", 0)],
        );
        assert_eq!(rows[0].battery, Some(0));
    }
}
