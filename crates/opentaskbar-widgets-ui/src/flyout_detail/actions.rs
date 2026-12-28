// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(
    clippy::duration_suboptimal_units,
    clippy::redundant_closure_for_method_calls
)]
use super::calendar::{CalendarPage, FIRST_CELL, LAST_CELL};
use super::spec::AnalyticsFlyoutView;
use crate::*;
use opentaskbar_platform::quick_network;
use opentaskbar_ui::flyout::{FlyoutButton, QuickTile};
use std::borrow::Cow;
use std::ops::{Range, RangeInclusive};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Latest-wins audio write operation dispatched off the UI thread so rapid
/// slider drags never stall on Core Audio / WASAPI COM IPC.
#[derive(Debug, Clone, PartialEq, Eq)]
enum AudioWriteOp {
    Master(u32),
    Mic(u32),
    App { session_id: String, pct: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum AudioWriteKey {
    Master,
    Mic,
    App(String),
}

#[derive(Default)]
struct AudioWriteQueueState {
    pending: std::collections::HashMap<AudioWriteKey, AudioWriteOp>,
}

impl AudioWriteQueueState {
    fn push(&mut self, op: AudioWriteOp) {
        let key = match &op {
            AudioWriteOp::Master(_) => AudioWriteKey::Master,
            AudioWriteOp::Mic(_) => AudioWriteKey::Mic,
            AudioWriteOp::App { session_id, .. } => AudioWriteKey::App(session_id.clone()),
        };
        self.pending.insert(key, op);
    }

    fn drain(&mut self) -> Vec<AudioWriteOp> {
        self.pending.drain().map(|(_, op)| op).collect()
    }
}

fn enqueue_audio_write(op: AudioWriteOp) {
    static QUEUE: OnceLock<Arc<(Mutex<AudioWriteQueueState>, std::sync::Condvar)>> =
        OnceLock::new();
    let shared = QUEUE.get_or_init(|| {
        let pair = Arc::new((
            Mutex::new(AudioWriteQueueState::default()),
            std::sync::Condvar::new(),
        ));
        let worker = Arc::clone(&pair);
        let _ = std::thread::Builder::new()
            .name("opentaskbar-audio-write".to_owned())
            .spawn(move || {
                loop {
                    let batch = {
                        let Ok(mut state) = worker.0.lock() else {
                            return;
                        };
                        while state.pending.is_empty() {
                            match worker.1.wait(state) {
                                Ok(next) => state = next,
                                Err(_) => return,
                            }
                        }
                        state.drain()
                    };
                    for item in batch {
                        match item {
                            AudioWriteOp::Master(pct) => set_audio_volume(pct),
                            AudioWriteOp::Mic(pct) => telemetry::set_mic_volume(pct),
                            AudioWriteOp::App { session_id, pct } => {
                                let _ = media_ext::set_app_volume(&session_id, pct);
                            }
                        }
                    }
                }
            });
        pair
    });
    if let Ok(mut state) = shared.0.lock() {
        state.push(op);
        shared.1.notify_one();
    }
}

#[cfg(test)]
#[test]
fn audio_write_queue_coalesces_bursts_and_preserves_final_value() {
    let mut q = AudioWriteQueueState::default();
    for pct in [10, 25, 48, 72, 100] {
        q.push(AudioWriteOp::Master(pct));
    }
    q.push(AudioWriteOp::Mic(20));
    q.push(AudioWriteOp::Mic(65));
    q.push(AudioWriteOp::App {
        session_id: "sess-a".to_owned(),
        pct: 15,
    });
    q.push(AudioWriteOp::App {
        session_id: "sess-a".to_owned(),
        pct: 80,
    });
    q.push(AudioWriteOp::App {
        session_id: "sess-b".to_owned(),
        pct: 40,
    });
    let ops = q.drain();
    assert_eq!(ops.len(), 4);
    assert!(ops.contains(&AudioWriteOp::Master(100)));
    assert!(ops.contains(&AudioWriteOp::Mic(65)));
    assert!(ops.contains(&AudioWriteOp::App {
        session_id: "sess-a".to_owned(),
        pct: 80,
    }));
    assert!(ops.contains(&AudioWriteOp::App {
        session_id: "sess-b".to_owned(),
        pct: 40,
    }));
    assert_eq!(q.drain(), []);
}

/// `MessageBeep` type for the "Default Beep" system sound (`MB_OK`).
const VOLUME_FEEDBACK_BEEP: u32 = 0;

/// Sound to play when a volume slider is released, as the Windows volume flyout does:
/// the "Default Beep" at the new level, or nothing while the output is muted. The user's
/// sound scheme decides what (if anything) is heard.
#[must_use]
pub const fn volume_feedback_beep(muted: bool) -> Option<u32> {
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
fn app_mixer_sliders_are_the_odd_ids_of_their_row_range() {
    assert!(is_app_slider(101, 101..200) && is_app_slider(199, 101..200));
    assert!(is_app_slider(121, 121..132) && is_app_slider(131, 121..132));
    for id in [2, 4, 100, 122, 132, 133] {
        assert!(!is_app_slider(id, 121..132), "{id}");
    }
}

#[cfg(test)]
#[test]
fn releasing_a_volume_slider_beeps_unless_the_output_is_muted() {
    // MB_OK = the "Default Beep" sound the Windows volume flyout plays.
    assert_eq!(volume_feedback_beep(false), Some(0));
    assert_eq!(volume_feedback_beep(true), None);
}
/// Slider ids of the Brightness flyout, one per session monitor slot.
pub(crate) const BRIGHTNESS_SLIDERS: RangeInclusive<u32> = 100..=115;

/// Odd ids in an app-mixer row range are its volume sliders (even ids mute).
fn is_app_slider(id: u32, rows: Range<u32>) -> bool {
    rows.contains(&id) && id % 2 == 1
}

/// State of one open Brightness flyout.
#[derive(Default)]
pub(crate) struct BrightnessSession {
    /// Monitor id bound to slider `BRIGHTNESS_SLIDERS.start() + index`.
    pub(crate) slots: Vec<String>,
    /// Slider under the wheel and its unspent wheel delta.
    wheel: (u32, i32),
}

impl BrightnessSession {
    fn monitor(&self, slider_id: u32) -> Option<&str> {
        let slot = slider_id.checked_sub(*BRIGHTNESS_SLIDERS.start())?;
        self.slots.get(slot as usize).map(String::as_str)
    }
}

/// Pre-dispatch routing for widget flyout clicks so unavailable or unconfigured
/// widgets skip unnecessary intermediate popups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidgetFlyoutRoute {
    OpenFlyout,
    OpenSettings(&'static str),
    DirectScreenshot,
}

#[must_use]
pub(crate) fn resolve_widget_flyout_route(id: &str, settings: &DockSettings) -> WidgetFlyoutRoute {
    match canonical_widget_id(id) {
        "screenshot" => WidgetFlyoutRoute::DirectScreenshot,
        "social_youtube"
            if telemetry::normalize_social_handle(&settings.youtube_channel_id).is_none() =>
        {
            WidgetFlyoutRoute::OpenSettings("social_youtube")
        }
        "social_instagram"
            if telemetry::normalize_social_handle(&settings.social_instagram_handle).is_none() =>
        {
            WidgetFlyoutRoute::OpenSettings("social_instagram")
        }
        "social_x" if telemetry::normalize_social_handle(&settings.social_x_handle).is_none() => {
            WidgetFlyoutRoute::OpenSettings("social_x")
        }
        "twitch" if twitch_channels(settings).is_empty() => {
            WidgetFlyoutRoute::OpenSettings("twitch")
        }
        "kick" if kick_channels(settings).is_empty() => WidgetFlyoutRoute::OpenSettings("kick"),
        _ => WidgetFlyoutRoute::OpenFlyout,
    }
}

impl WidgetRuntime {
    /// Applies one Brightness flyout event. Releasing a slider keeps the flyout open.
    pub(crate) fn brightness_flyout_event(
        &mut self,
        session: &mut BrightnessSession,
        event: LiveEvent,
        settings: &mut DockSettings,
        is_dark: bool,
        settings_changed: &mut bool,
    ) -> LiveOutcome {
        match event {
            LiveEvent::Click(1) => {
                settings.set_brightness_unison(!settings.brightness_unison());
                self.tooltip_text = None;
                *settings_changed = true;
            }
            LiveEvent::Click(2) => self.refresh_brightness_forced(),
            LiveEvent::Click(3) => {
                pins::launch("ms-settings:display".to_owned());
                return LiveOutcome::Close;
            }
            LiveEvent::Slider { id, ratio } if BRIGHTNESS_SLIDERS.contains(&id) => {
                if let Some(monitor) = session.monitor(id) {
                    let level = (ratio.clamp(0.0, 1.0) * 100.0).round() as u8;
                    let _ = self.brightness.set_monitor_brightness(
                        monitor,
                        level,
                        settings.brightness_unison(),
                    );
                    self.tooltip_text = None;
                }
            }
            LiveEvent::SliderEnd { id } if BRIGHTNESS_SLIDERS.contains(&id) => {
                return LiveOutcome::KeepOpen;
            }
            LiveEvent::Wheel { id, delta, .. } if BRIGHTNESS_SLIDERS.contains(&id) => {
                if session.wheel.0 != id {
                    session.wheel = (id, 0);
                }
                let detents = wheel_detents(&mut session.wheel.1, i32::from(delta));
                if detents != 0
                    && let Some(monitor) = session.monitor(id)
                {
                    let step = i32::try_from(settings.brightness_wheel_step()).unwrap_or(5);
                    let _ = self.brightness.step_monitor_brightness(
                        monitor,
                        detents.saturating_mul(step).clamp(-100, 100) as i16,
                        settings.brightness_unison(),
                    );
                    self.tooltip_text = None;
                }
            }
            LiveEvent::Update => {}
            _ => return LiveOutcome::Close,
        }
        LiveOutcome::Update(self.build_brightness_spec(settings, is_dark, &mut session.slots))
    }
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
    device_type_key: &'static str,
    connected: bool,
}

const fn bluetooth_device_type_key(kind: telemetry::BluetoothDeviceKind) -> &'static str {
    match kind {
        telemetry::BluetoothDeviceKind::Headphones => "BluetoothTypeHeadphones",
        telemetry::BluetoothDeviceKind::Mouse => "BluetoothTypeMouse",
        telemetry::BluetoothDeviceKind::Keyboard => "BluetoothTypeKeyboard",
        telemetry::BluetoothDeviceKind::Speaker => "BluetoothTypeSpeaker",
        telemetry::BluetoothDeviceKind::Watch => "BluetoothTypeWatch",
        telemetry::BluetoothDeviceKind::Phone => "BluetoothTypePhone",
        telemetry::BluetoothDeviceKind::Gamepad => "BluetoothTypeGamepad",
        telemetry::BluetoothDeviceKind::Generic => "BluetoothTypeDevice",
    }
}

/// Resolve the visible session icons once per opening, outside the event loop.
fn load_mixer_icons(update: flyout::LiveUpdateHandle) {
    let _ = opentaskbar_core::threads::spawn_shared(move || {
        for session in media_ext::list_app_sessions().into_iter().take(6) {
            if update.is_closed() {
                return;
            }
            if let Some(path) = session.exe_path {
                let _ = opentaskbar_platform::icon_cache::extract_process_icon_cached(&path);
            }
        }
        update.notify();
    });
}

fn wifi_network_detail_label(network: &quick_network::WifiNetwork) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(3);
    if network.connected {
        parts.push(loc::t(loc::Key::QuickConnected).to_owned());
    }
    if let Some(band) = network.band {
        parts.push(band.label().to_owned());
    }
    match network.security.short_label() {
        Some(sec) => parts.push(sec.to_owned()),
        None => parts.push(loc::t(loc::Key::QuickWifiOpen).to_owned()),
    }
    parts.join(" · ")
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
    /// Currently expanded Wi-Fi row key (`ssid` or `"__hidden__"`).
    expanded_wifi: Option<String>,
    /// Currently expanded Bluetooth row name.
    expanded_bluetooth: Option<String>,
    /// SSID awaiting a password entry in the picker (secured-network click).
    wifi_password_target: Option<String>,
    /// Last committed password text for `wifi_password_target`; the inline
    /// Connect button connects with it (Enter/click-away only store it).
    wifi_password_value: quick_network::WifiPassword,
    /// Progress or result of the last join, shown on the row it belongs to.
    wifi_status: Option<QuickWifiStatus>,
    /// Committed SSID text for a hidden-network prompt (empty-SSID target).
    wifi_hidden_ssid_value: String,
    refreshed: Option<Instant>,
    bluetooth_refreshed: Option<Instant>,
    /// Radio state when the cached list was produced; a toggle invalidates it.
    radios: (bool, bool),
}

struct QuickWifiStatus {
    /// Key of the row that was joined, like `expanded_wifi`.
    row: String,
    text: loc::Key,
}

impl QuickNetworkSnapshot {
    /// Closes the open Wi-Fi row and wipes what was typed there. A running join
    /// keeps its status.
    fn collapse_wifi(&mut self) {
        self.expanded_wifi = None;
        self.wifi_password_target = None;
        self.wifi_password_value.clear();
        self.wifi_hidden_ssid_value.clear();
        self.wifi_status
            .take_if(|status| status.text != loc::Key::EmailConnecting);
    }

    fn toggle_wifi_row(&mut self, index: usize) {
        let Some(network) = self.wifi.get(index).cloned() else {
            return;
        };
        let was_expanded = self.expanded_wifi.as_deref() == Some(network.ssid.as_str());
        self.collapse_wifi();
        if was_expanded {
            return;
        }
        let asks_password = !network.connected
            && (network.hidden || network.sign_in == quick_network::WifiSignIn::Password);
        self.wifi_password_target = asks_password.then(|| network.ssid.clone());
        self.expanded_wifi = Some(network.ssid);
    }

    /// Reopens the prompt of a failed join with what the user typed, unless they
    /// have moved on to another row or typed something new since.
    fn reopen_wifi_prompt(
        &mut self,
        row: String,
        password: quick_network::WifiPassword,
        hidden_ssid: Option<String>,
    ) {
        if self.expanded_wifi.as_ref().is_some_and(|open| *open != row)
            || !self.wifi_password_value.is_empty()
        {
            return;
        }
        self.wifi_password_target = Some(row.clone());
        self.expanded_wifi = Some(row);
        self.wifi_password_value = password;
        self.wifi_hidden_ssid_value = hidden_ssid.unwrap_or_default();
    }

    fn store_wifi_scan(&mut self, scan: quick_network::WifiScan, radios: (bool, bool)) {
        // The list can come back empty right after a join; keep the known one.
        let denied = scan.access == quick_network::WifiAccess::Denied;
        if !scan.networks.is_empty() || denied || !radios.0 {
            self.wifi = scan.networks;
        }
        self.wifi_access_denied = denied;
        self.loading = false;
        self.scanned = true;
        self.refreshed = Some(Instant::now());
        self.radios = radios;
    }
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
/// level) leaves `battery: None`, never a made-up `0`.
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
            let live_battery = meta
                .filter(|device| device.is_live())
                .map(|device| device.percent.min(100) as u8);
            QuickBluetoothRow {
                name: peer.name,
                battery: live_battery,
                glyph: kind.fluent_glyph_u16(),
                device_type_key: bluetooth_device_type_key(kind),
                connected: peer.connected || live_battery.is_some(),
            }
        })
        .collect()
}

static QUICK_NETWORK_SCANNING: AtomicBool = AtomicBool::new(false);
static QUICK_BLUETOOTH_SCANNING: AtomicBool = AtomicBool::new(false);
/// Hard cap on quick-Bluetooth scan threads alive at once. A scan stuck in
/// WinRT is abandoned after the 12 s supervision window, so the scanning flag
/// alone does not bound threads; each live thread holds WinRT objects.
const QUICK_BLUETOOTH_LIVE_MAX: usize = 3;
/// Scan threads that hold a [`QuickBluetoothLive`] and have not exited yet.
static QUICK_BLUETOOTH_LIVE: AtomicUsize = AtomicUsize::new(0);
/// Spawns refused because [`QUICK_BLUETOOTH_LIVE`] was at the hard cap (diagnostics).
static QUICK_BLUETOOTH_LIMIT_HITS: AtomicU64 = AtomicU64::new(0);

/// One live quick-Bluetooth scan thread slot, released on drop (normal exit,
/// panic or a failed spawn).
struct QuickBluetoothLive;

impl QuickBluetoothLive {
    fn try_acquire() -> Option<Self> {
        QUICK_BLUETOOTH_LIVE
            .try_update(Ordering::AcqRel, Ordering::Acquire, |live| {
                (live < QUICK_BLUETOOTH_LIVE_MAX).then_some(live + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for QuickBluetoothLive {
    fn drop(&mut self) {
        QUICK_BLUETOOTH_LIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Logs the first few refusals and then powers of two so repeated clicks cannot
/// flood the log while still leaving a trail of how many were refused.
fn note_quick_bluetooth_limit() {
    let total = QUICK_BLUETOOTH_LIMIT_HITS.fetch_add(1, Ordering::Relaxed) + 1;
    if total <= 4 || total.is_power_of_two() {
        opentaskbar_core::log::warn(format!(
            "Quick Bluetooth: live scan thread limit reached (live={}, total={total})",
            QUICK_BLUETOOTH_LIVE.load(Ordering::Relaxed)
        ));
    }
}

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
        state.collapse_wifi();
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
                state.message = Some(loc::t(loc::Key::QuickUnavailable).to_owned());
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
                let live = QuickBluetoothLive::try_acquire();
                if live.is_none() {
                    note_quick_bluetooth_limit();
                }
                let inner = live.and_then(|live| {
                    std::thread::Builder::new()
                        .name("opentaskbar-quick-bluetooth-scan".to_owned())
                        .spawn(move || {
                            let _live = live;
                            let battery = telemetry::query_bluetooth_battery_unified(
                                &worker_cancel,
                                &bt_live_battery,
                            );
                            let rows =
                                quick_bluetooth_rows(quick_network::bluetooth_peers(), &battery);
                            let _ = tx.send(rows);
                        })
                        .ok()
                });
                let rows = match inner {
                    Some(_) => {
                        let rows = rx.recv_timeout(Duration::from_secs(12)).ok();
                        if rows.is_none() {
                            cancel.store(true, Ordering::SeqCst);
                        }
                        rows
                    }
                    None => None,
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

/// Bumped under the snapshot lock by every connect, disconnect and radio toggle,
/// so only the newest request may finish and report.
static QUICK_WIFI_REQUEST: AtomicU64 = AtomicU64::new(0);
/// Held while the system is asked to join or leave, so requests cannot overlap.
static QUICK_WIFI_TURN: Mutex<()> = Mutex::new(());

fn next_quick_wifi_request() -> u64 {
    QUICK_WIFI_REQUEST.fetch_add(1, Ordering::AcqRel) + 1
}

/// What a click on Connect does with the open Wi-Fi row.
#[derive(Debug, PartialEq, Eq)]
enum QuickWifiClick<'a> {
    Nothing,
    /// A hidden network cannot be joined without its name.
    NameRequired,
    Connect {
        ssid: &'a str,
        hidden: bool,
    },
}

/// An empty password is not a reason to do nothing: the network may be saved on
/// this PC, and otherwise the join reports that a password is needed.
fn quick_wifi_click<'a>(row: Option<&'a str>, hidden_ssid: &'a str) -> QuickWifiClick<'a> {
    match row {
        None => QuickWifiClick::Nothing,
        Some(row) if !row.trim().is_empty() => QuickWifiClick::Connect {
            ssid: row,
            hidden: false,
        },
        Some(_) if hidden_ssid.trim().is_empty() => QuickWifiClick::NameRequired,
        Some(_) => QuickWifiClick::Connect {
            ssid: hidden_ssid,
            hidden: true,
        },
    }
}

/// How the picker answers a finished join.
#[derive(Debug, PartialEq, Eq)]
struct QuickWifiFeedback {
    text: Option<loc::Key>,
    /// Reopen the prompt under the row.
    prompt: bool,
    /// Hand over to the system network list, which has every sign-in method.
    system_picker: bool,
}

/// `typed` means the user entered a password or a hidden network name.
const fn quick_wifi_feedback(
    outcome: quick_network::WifiConnectOutcome,
    typed: bool,
) -> QuickWifiFeedback {
    use quick_network::WifiConnectOutcome;
    let (text, prompt, system_picker) = match outcome {
        WifiConnectOutcome::Connected | WifiConnectOutcome::Superseded => (None, false, false),
        WifiConnectOutcome::WrongPassword => (Some(loc::Key::QuickWiFiWrongPassword), true, false),
        WifiConnectOutcome::PasswordRequired => {
            (Some(loc::Key::QuickWiFiPasswordRequired), true, false)
        }
        WifiConnectOutcome::NotFound => (Some(loc::Key::QuickWiFiNotInRange), typed, false),
        WifiConnectOutcome::TimedOut => (Some(loc::Key::QuickWiFiTimedOut), typed, false),
        WifiConnectOutcome::LocationDenied => {
            (Some(loc::Key::QuickWifiLocationRequired), false, false)
        }
        WifiConnectOutcome::Unsupported => {
            (Some(loc::Key::QuickWiFiSignInUnsupported), false, true)
        }
        WifiConnectOutcome::Unavailable => (Some(loc::Key::QuickUnavailable), typed, !typed),
        WifiConnectOutcome::Blocked | WifiConnectOutcome::Failed => {
            (Some(loc::Key::QuickWiFiConnectFailed), typed, !typed)
        }
    };
    QuickWifiFeedback {
        text,
        prompt,
        system_picker,
    }
}

/// Handles the inline Connect button of the open Wi-Fi row.
fn quick_wifi_connect_clicked(update: &flyout::LiveUpdateHandle, radios: (bool, bool)) {
    let mut state = quick_network_snapshot()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let row = state
        .wifi_password_target
        .clone()
        .or_else(|| state.expanded_wifi.clone());
    let (ssid, hidden) = match quick_wifi_click(row.as_deref(), &state.wifi_hidden_ssid_value) {
        QuickWifiClick::Nothing => return,
        QuickWifiClick::NameRequired => {
            state.wifi_status = row.map(|row| QuickWifiStatus {
                row,
                text: loc::Key::QuickWiFiNameRequired,
            });
            return;
        }
        QuickWifiClick::Connect { ssid, hidden } => (ssid.to_owned(), hidden),
    };
    let password = std::mem::take(&mut state.wifi_password_value);
    state.collapse_wifi();
    drop(state);
    start_quick_wifi_connect(
        row.unwrap_or_default(),
        ssid,
        password,
        hidden,
        update.clone(),
        radios,
    );
}

fn start_quick_wifi_connect(
    row: String,
    ssid: String,
    password: quick_network::WifiPassword,
    hidden: bool,
    update: flyout::LiveUpdateHandle,
    radios: (bool, bool),
) {
    let request = {
        let mut state = quick_network_snapshot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Under the lock, so an older request cannot replace this status.
        let request = next_quick_wifi_request();
        state.message = None;
        state.update = Some(update);
        state.wifi_status = Some(QuickWifiStatus {
            row: row.clone(),
            text: loc::Key::EmailConnecting,
        });
        drop(state);
        request
    };
    let spawned = std::thread::Builder::new()
        .name("opentaskbar-quick-wifi".to_owned())
        .spawn(move || {
            let superseded = move || QUICK_WIFI_REQUEST.load(Ordering::Acquire) != request;
            let outcome = {
                let _turn = QUICK_WIFI_TURN
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if superseded() {
                    return;
                }
                quick_network::connect_wifi(
                    &quick_network::WifiConnectRequest {
                        ssid: &ssid,
                        password: &password,
                        hidden,
                    },
                    &superseded,
                )
            };
            let connected = outcome == quick_network::WifiConnectOutcome::Connected;
            let joined = connected.then(|| ssid.clone());
            let feedback = quick_wifi_feedback(outcome, hidden || !password.is_empty());
            let update = {
                let mut state = quick_network_snapshot()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if superseded() {
                    return;
                }
                state.wifi_status = feedback.text.map(|text| QuickWifiStatus {
                    row: row.clone(),
                    text,
                });
                if let Some(joined) = &joined {
                    mark_joined(&mut state.wifi, joined);
                }
                let update = state.update.clone().filter(|update| !update.is_closed());
                // A closed flyout must not keep the password around.
                if feedback.prompt && update.is_some() {
                    state.reopen_wifi_prompt(row, password, hidden.then_some(ssid));
                } else {
                    drop(password);
                }
                drop(state);
                update
            };
            if let Some(update) = update {
                update.notify();
                if feedback.system_picker {
                    pins::launch("ms-availablenetworks:".to_owned());
                }
            }
            if let Some(joined) = joined {
                let mut scan = quick_network::scan_wifi();
                // The connection profile can lag behind a join that just ended.
                mark_joined(&mut scan.networks, &joined);
                refresh_quick_wifi(scan, radios, request);
            }
        });
    if spawned.is_err() {
        let mut state = quick_network_snapshot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(status) = &mut state.wifi_status {
            status.text = loc::Key::QuickWiFiConnectFailed;
        }
    }
}

/// Shows `ssid` as the connected network, if it is listed.
fn mark_joined(networks: &mut [quick_network::WifiNetwork], ssid: &str) {
    if !networks
        .iter()
        .any(|network| !network.hidden && network.ssid == ssid)
    {
        return;
    }
    for network in networks {
        network.connected = !network.hidden && network.ssid == ssid;
    }
}

/// Stores a scan that followed `request` and repaints, unless a newer request
/// has changed the connection since.
fn refresh_quick_wifi(scan: quick_network::WifiScan, radios: (bool, bool), request: u64) {
    let update = {
        let mut state = quick_network_snapshot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if QUICK_WIFI_REQUEST.load(Ordering::Acquire) != request {
            return;
        }
        state.store_wifi_scan(scan, radios);
        state.update.clone()
    };
    if let Some(update) = update {
        update.notify();
    }
}

fn start_quick_wifi_disconnect(update: flyout::LiveUpdateHandle, radios: (bool, bool)) {
    let request = {
        let mut state = quick_network_snapshot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let request = next_quick_wifi_request();
        state.message = None;
        state.expanded_wifi = None;
        state.wifi_status = None;
        state.update = Some(update);
        drop(state);
        request
    };
    std::thread::Builder::new()
        .name("opentaskbar-quick-wifi-disc".to_owned())
        .spawn(move || {
            let disconnected = {
                let _turn = QUICK_WIFI_TURN
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if QUICK_WIFI_REQUEST.load(Ordering::Acquire) != request {
                    return;
                }
                quick_network::disconnect_wifi()
            };
            let scan = quick_network::scan_wifi();
            if !disconnected {
                let mut state = quick_network_snapshot()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if QUICK_WIFI_REQUEST.load(Ordering::Acquire) == request {
                    state.message = Some(loc::t(loc::Key::QuickChangeFailed).to_owned());
                }
            }
            refresh_quick_wifi(scan, radios, request);
        })
        .ok();
}

const WIFI_REFRESH: u32 = 306;

impl WidgetRuntime {
    fn retry_empty_wifi_scan(&self, update: &flyout::LiveUpdateHandle) {
        {
            let mut state = quick_network_snapshot()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !self.wifi_on || state.loading || state.wifi_access_denied || !state.wifi.is_empty()
            {
                return;
            }
            state.refreshed = None;
        }
        let battery = self
            .bt_battery
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .devices
            .clone();
        start_quick_network_scan(update.clone(), self.wifi_on, self.bluetooth_on, battery);
    }

    fn build_quick_network_spec(
        &self,
        is_dark: bool,
        focus: NetworkPickerFocus,
        show_back: bool,
    ) -> FlyoutSpec {
        let state = quick_network_snapshot()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.network_picker_spec(&state, is_dark, focus, show_back)
    }

    fn network_picker_spec(
        &self,
        state: &QuickNetworkSnapshot,
        is_dark: bool,
        focus: NetworkPickerFocus,
        show_back: bool,
    ) -> FlyoutSpec {
        let wifi_focus = focus == NetworkPickerFocus::Wifi;
        let password_target = state.wifi_password_target.clone();
        let expanded_wifi = state.expanded_wifi.clone();
        let expanded_bt = state.expanded_bluetooth.clone();
        let pal = opentaskbar_design::active_palette(is_dark);
        let tone_rgb = pal.accent;
        let mut blocks = vec![FlyoutBlock::RadioHeader {
            back_id: show_back.then_some(10),
            glyph: if wifi_focus { 0xE701 } else { 0xE702 },
            glyph_color: tone_rgb,
            title: loc::t(if wifi_focus { "WiFi" } else { "Bluetooth" }).to_owned(),
            toggle_id: if wifi_focus { 1 } else { 2 },
            enabled: if wifi_focus {
                self.wifi_on
            } else {
                self.bluetooth_on
            },
            accent: tone_rgb,
        }];
        // A join can also be refused for this reason while the list is still shown.
        let mut location_button = wifi_focus
            && state
                .wifi_status
                .as_ref()
                .is_some_and(|status| status.text == loc::Key::QuickWifiLocationRequired);
        // Taken by the row it belongs to; without that row it ends the list.
        let mut status = state.wifi_status.as_ref().filter(|_| wifi_focus);
        let mut wifi_row_detail = |network: &quick_network::WifiNetwork| match status
            .take_if(|s| s.row == network.ssid)
        {
            Some(status) => loc::t(status.text).to_owned(),
            None => wifi_network_detail_label(network),
        };
        if wifi_focus {
            if !self.wifi_on {
                blocks.push(FlyoutBlock::EmptyState {
                    glyph: 0xE701,
                    label: Cow::Borrowed(loc::t(loc::Key::QuickWifiOff)),
                    detail: None,
                });
            } else if state.loading && state.wifi.is_empty() {
                blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::QuickLoading,
                ))));
            } else if state.wifi.is_empty() {
                if state.wifi_access_denied {
                    blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                        loc::Key::QuickWifiLocationRequired,
                    ))));
                    location_button = true;
                } else {
                    blocks.push(FlyoutBlock::EmptyState {
                        glyph: 0xE701,
                        label: Cow::Borrowed(loc::t(loc::Key::QuickNoNetworks)),
                        detail: None,
                    });
                    blocks.push(FlyoutBlock::FullWidthButton {
                        id: WIFI_REFRESH,
                        label: Cow::Borrowed(loc::t(loc::Key::AiUsageRefresh)),
                        primary: false,
                    });
                }
            } else {
                let connected_indices: Vec<usize> = state
                    .wifi
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| n.connected.then_some(i))
                    .collect();
                let other_indices: Vec<usize> = state
                    .wifi
                    .iter()
                    .enumerate()
                    .filter_map(|(i, n)| (!n.connected).then_some(i))
                    .collect();
                for index in connected_indices {
                    let network = &state.wifi[index];
                    let row_key = network.ssid.as_str();
                    let is_expanded = expanded_wifi.as_deref() == Some(row_key);
                    blocks.push(FlyoutBlock::WifiNetworkRow {
                        id: 100 + index as u32,
                        ssid: network.ssid.clone(),
                        signal_bars: network.signal_bars,
                        secured: network.secured,
                        connected: true,
                        detail: Some(wifi_row_detail(network)),
                        expanded: is_expanded,
                    });
                    if is_expanded {
                        blocks.push(FlyoutBlock::Spacer(8.0));
                        blocks.push(FlyoutBlock::ButtonBar(vec![
                            FlyoutButton::new(304, loc::t(loc::Key::QuickCancel), false),
                            FlyoutButton::new(305, loc::t(loc::Key::QuickDisconnect), true)
                                .with_tone(super::team_a_panels::gallery_tones(is_dark).blue),
                        ]));
                    }
                }
                if !other_indices.is_empty() {
                    blocks.push(FlyoutBlock::Spacer(12.0));
                    blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                        loc::Key::QuickAvailableNetworks,
                    ))));
                    blocks.push(FlyoutBlock::Spacer(6.0));
                    let mut prompt_shown = false;
                    for index in other_indices {
                        let network = &state.wifi[index];
                        let row_key = network.ssid.as_str();
                        let is_expanded = expanded_wifi.as_deref() == Some(row_key)
                            || password_target.as_deref() == Some(row_key);
                        blocks.push(FlyoutBlock::WifiNetworkRow {
                            id: 100 + index as u32,
                            ssid: if network.hidden {
                                loc::t(loc::Key::QuickHiddenNetwork).to_owned()
                            } else {
                                network.ssid.clone()
                            },
                            signal_bars: network.signal_bars,
                            secured: network.secured,
                            connected: false,
                            detail: Some(wifi_row_detail(network)),
                            expanded: is_expanded,
                        });
                        if !prompt_shown && is_expanded {
                            prompt_shown = true;
                            if network.hidden {
                                blocks.push(FlyoutBlock::TextInput {
                                    id: 401,
                                    label: Cow::Borrowed(loc::t(loc::Key::QuickWiFiSsidLabel)),
                                    value: state.wifi_hidden_ssid_value.clone(),
                                    numeric: false,
                                    password: false,
                                    min: 0.0,
                                    max: 0.0,
                                });
                            }
                            if password_target.as_deref() == Some(row_key) {
                                blocks.push(FlyoutBlock::TextInput {
                                    id: 400,
                                    label: Cow::Borrowed(""),
                                    value: state.wifi_password_value.as_str().to_owned(),
                                    numeric: false,
                                    password: true,
                                    min: 0.0,
                                    max: 0.0,
                                });
                            }
                            blocks.push(FlyoutBlock::Spacer(8.0));
                            blocks.push(FlyoutBlock::ButtonBar(vec![
                                FlyoutButton::new(304, loc::t(loc::Key::QuickCancel), false),
                                FlyoutButton::new(303, loc::t(loc::Key::QuickWiFiConnect), true)
                                    .with_tone(super::team_a_panels::gallery_tones(is_dark).accent),
                            ]));
                        }
                    }
                }
            }
        } else if !self.bluetooth_on {
            blocks.push(FlyoutBlock::EmptyState {
                glyph: 0xE702,
                label: Cow::Borrowed(loc::t(loc::Key::QuickBluetoothOff)),
                detail: None,
            });
        } else if state.bluetooth_loading && state.bluetooth.is_empty() {
            blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::QuickLoading,
            ))));
        } else if state.bluetooth.is_empty() {
            blocks.push(FlyoutBlock::EmptyState {
                glyph: 0xE702,
                label: Cow::Borrowed(loc::t(loc::Key::BluetoothNoDevices)),
                detail: None,
            });
        } else {
            let connected: Vec<(usize, &QuickBluetoothRow)> = state
                .bluetooth
                .iter()
                .enumerate()
                .filter(|(_, p)| p.connected)
                .collect();
            let paired: Vec<(usize, &QuickBluetoothRow)> = state
                .bluetooth
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.connected)
                .collect();
            if !connected.is_empty() {
                blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::QuickBluetoothConnectedDevices,
                ))));
                blocks.push(FlyoutBlock::Spacer(7.0));
                for (index, peer) in connected {
                    let is_expanded = expanded_bt.as_deref() == Some(peer.name.as_str());
                    blocks.push(FlyoutBlock::BluetoothPeerRow {
                        id: 200 + index as u32,
                        name: peer.name.clone(),
                        battery: peer.battery,
                        glyph: peer.glyph,
                        device_type: Some(loc::t(peer.device_type_key).to_owned()),
                        connected: true,
                        expanded: is_expanded,
                    });
                    if is_expanded {
                        blocks.push(FlyoutBlock::Spacer(8.0));
                        blocks.push(FlyoutBlock::ButtonBar(vec![
                            FlyoutButton::new(304, loc::t(loc::Key::QuickCancel), false),
                            FlyoutButton::new(302, loc::t(loc::Key::QuickBluetoothSettings), true)
                                .with_tone(super::team_a_panels::gallery_tones(is_dark).accent),
                        ]));
                    }
                }
            }
            if !paired.is_empty() {
                if !blocks.is_empty() {
                    blocks.push(FlyoutBlock::Spacer(9.0));
                }
                blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::BluetoothDevices,
                ))));
                blocks.push(FlyoutBlock::Spacer(7.0));
                for (index, peer) in paired {
                    let is_expanded = expanded_bt.as_deref() == Some(peer.name.as_str());
                    blocks.push(FlyoutBlock::BluetoothPeerRow {
                        id: 200 + index as u32,
                        name: peer.name.clone(),
                        battery: None,
                        glyph: peer.glyph,
                        device_type: Some(loc::t(peer.device_type_key).to_owned()),
                        connected: false,
                        expanded: is_expanded,
                    });
                    if is_expanded {
                        blocks.push(FlyoutBlock::Spacer(8.0));
                        blocks.push(FlyoutBlock::ButtonBar(vec![
                            FlyoutButton::new(304, loc::t(loc::Key::QuickCancel), false),
                            FlyoutButton::new(302, loc::t(loc::Key::QuickBluetoothSettings), true)
                                .with_tone(super::team_a_panels::gallery_tones(is_dark).accent),
                        ]));
                    }
                }
            }
        }
        if let Some(status) = status {
            blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(status.text))));
        }
        if let Some(message) = &state.message {
            blocks.push(FlyoutBlock::Note(Cow::Owned(message.clone())));
        }
        if location_button {
            blocks.push(FlyoutBlock::Spacer(12.0));
            blocks.push(FlyoutBlock::FullWidthButton {
                id: 301,
                label: Cow::Borrowed(loc::t(loc::Key::QuickOpenLocationSettings)),
                primary: true,
            });
        } else if !wifi_focus && self.bluetooth_on {
            blocks.push(FlyoutBlock::Spacer(12.0));
            blocks.push(FlyoutBlock::FullWidthButton {
                id: 302,
                label: Cow::Borrowed(loc::t(loc::Key::QuickBluetoothAddDevice)),
                primary: false,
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

    pub(crate) fn keyboard_flyout_spec(
        &self,
        layouts: &[(isize, String, String)],
        is_dark: bool,
    ) -> FlyoutSpec {
        use opentaskbar_ui::flyout::{GalleryItem, GallerySurface};
        let gallery = crate::flyout_detail::gallery;
        let tones = crate::flyout_detail::gallery_tones(is_dark);
        let mut spec = crate::flyout_detail::gallery_spec(GallerySurface::Neutral, 360.0);
        spec.blocks.push(gallery(
            GalleryItem::Head {
                glyph: 0xe765,
                tone: tones.blue,
                title: loc::t(loc::Key::WidgetKeyboardLayout).to_owned(),
                right: None,
                select: None,
            },
            16.0,
        ));
        if layouts.is_empty() {
            spec.blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Empty,
                title: Cow::Borrowed(loc::t(loc::Key::KeyboardNoLayouts)),
                detail: None,
                action_id: None,
                action_label: None,
            });
        }
        let rows = self.keyboard_layout_rows(layouts, KEYBOARD_ROW_BASE);
        let count = rows.len();
        for (index, row) in rows.into_iter().enumerate() {
            if let FlyoutBlock::BadgeRow {
                id,
                code,
                title,
                active,
            } = row
            {
                spec.blocks.push(gallery(
                    GalleryItem::Button {
                        id,
                        label: format!("{code} · {title}"),
                        pressed: active,
                    },
                    if index + 1 == count { 0.0 } else { 9.0 },
                ));
            }
        }
        spec
    }

    /// One selectable row per installed keyboard layout, the active one highlighted.
    fn keyboard_layout_rows(
        &self,
        layouts: &[(isize, String, String)],
        id_base: u32,
    ) -> Vec<FlyoutBlock> {
        let active_hkl = active_keyboard_hkl(self.keyboard_target_hwnd);
        let active_code = active_keyboard_code();
        let active_lookup_code = telemetry::keyboard_layout_lookup_code(&active_code);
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
                    code == active_lookup_code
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
        refresh_all: &mut dyn FnMut(&crate::ChipSpecSource<'_>),
    ) -> bool {
        if self.is_preview() {
            return false;
        }
        let background_id = id;
        let canonical = canonical_widget_id(id);
        match resolve_widget_flyout_route(canonical, settings) {
            WidgetFlyoutRoute::OpenSettings(widget_id) => {
                self.open_settings_for_widget(widget_id);
                return false;
            }
            WidgetFlyoutRoute::DirectScreenshot => {
                let _ = widget_screenshot::handle_screenshot_flyout_action(
                    widget_screenshot::SCREENSHOT_ACTION_INSTANT,
                );
                return false;
            }
            WidgetFlyoutRoute::OpenFlyout => {}
        }
        let has_flyout = matches!(id, "quicknetwork" | "quicknetworkwifi" | "quicknetworkbt")
            || widget_has_flyout(id);
        if !has_flyout {
            return false;
        }
        let border = BorderStyle::from_widget_settings(is_dark, settings);
        let mut options = flyout::FlyoutOptions::default().with_edge(edge);
        if canonical_widget_id(id) == "brightness" && settings.brightness_wheel_enabled() {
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
            ($wid:expr, $init:expr, $handler:expr) => {{
                let init: FlyoutSpec = $init;
                let init = self.decorate_flyout(background_id, settings, is_dark, init);
                flyout::show_flyout_live_with_options(
                    $wid,
                    owner_hwnd,
                    is_dark,
                    anchor_x,
                    anchor_y,
                    init,
                    border,
                    options.with_background_events(),
                    |ev| match ev {
                        LiveEvent::Background => {
                            self.background_refresh(background_id, settings, is_dark, refresh_all);
                            LiveOutcome::Unchanged
                        }
                        // A fresh handler per event: it borrows the runtime only
                        // while it runs, which leaves the arm above free to.
                        ev => {
                            let outcome: LiveOutcome = ($handler)(ev);
                            self.decorate_outcome(background_id, settings, is_dark, outcome)
                        }
                    },
                )
            }};
        }
        let toggle_app_mute = |idx: usize| {
            let audio = telemetry::audio_snapshot(telemetry::AudioFetch::Full, None);
            if let Some(session) = audio.sessions.get(idx) {
                let _ = media_ext::set_app_mute(&session.session_id, !session.muted);
                telemetry::invalidate_audio_cache();
            }
        };
        let set_app_vol = |idx: usize, ratio: f32| {
            let audio = telemetry::audio_snapshot(telemetry::AudioFetch::Full, None);
            if let Some(session) = audio.sessions.get(idx) {
                let pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u32;
                enqueue_audio_write(AudioWriteOp::App {
                    session_id: session.session_id.clone(),
                    pct,
                });
            }
        };

        if let Some(widget) = telemetry::DeveloperWidget::from_id(id) {
            let mut state = crate::developer::DeveloperFlyoutState::default();
            let init = crate::developer::flyout_with_state(widget, settings, state, is_dark);
            show_live!(id, init, |ev| match ev {
                LiveEvent::Click(action_id) => {
                    match crate::developer::handle_flyout_click(
                        widget, settings, &mut state, action_id,
                    ) {
                        crate::developer::DeveloperClickOutcome::OpenUrl(url) => {
                            pins::launch(url);
                            LiveOutcome::Close
                        }
                        crate::developer::DeveloperClickOutcome::RefreshFeed => {
                            crate::developer::request_refresh(widget);
                            LiveOutcome::Update(crate::developer::flyout_with_state(
                                widget, settings, state, is_dark,
                            ))
                        }
                        crate::developer::DeveloperClickOutcome::Refresh
                        | crate::developer::DeveloperClickOutcome::None => LiveOutcome::Update(
                            crate::developer::flyout_with_state(widget, settings, state, is_dark),
                        ),
                    }
                }
                _ => LiveOutcome::Update(crate::developer::flyout_with_state(
                    widget, settings, state, is_dark,
                )),
            });
            return false;
        }

        if custom_widgets::is_custom(id) {
            let init = custom_widgets::flyout(id).unwrap_or_else(|| FlyoutSpec {
                atmosphere: None,
                title: Cow::Owned(widget_name(id)),
                subtitle: None,
                width_dips: 280.0,
                blocks: vec![FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::AiUsageStatusLoading,
                )))],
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
        if matches!(
            id,
            "quicknotes" | sticky_notes::WIDGET_ID | "todo" | "filedrop" | "clipboardhistory"
        ) && let Ok(mut store) = self.local_widget_store.lock()
        {
            store.ensure_loaded();
        }

        if let Some(analytics) = telemetry::analytics_provider_meta(id) {
            let handle = flyout::LiveUpdateHandle::new();
            if let Ok(mut slot) = self.analytics_live_update.lock() {
                *slot = Some(handle.clone());
            }
            flyout::set_next_live_update_handle(Some(handle));
            let mut view = AnalyticsFlyoutView::default();
            self.refresh_analytics_period(analytics.id, view.period, settings, false);
            let init = self.build_analytics_spec_for(analytics.id, settings, view, is_dark);
            show_live!(analytics.id, init, |ev| match ev {
                LiveEvent::Click(1) => {
                    self.refresh_analytics_provider(analytics.id, settings, true);
                    self.refresh_analytics_period(analytics.id, view.period, settings, true);
                    LiveOutcome::Update(self.build_analytics_spec_for(
                        analytics.id,
                        settings,
                        view,
                        is_dark,
                    ))
                }
                LiveEvent::Click(action_id) if view.click(action_id) => {
                    self.refresh_analytics_period(analytics.id, view.period, settings, false);
                    LiveOutcome::Update(self.build_analytics_spec_for(
                        analytics.id,
                        settings,
                        view,
                        is_dark,
                    ))
                }
                LiveEvent::Click(2) => {
                    let url = telemetry::analytics_dashboard_url(analytics.id, settings);
                    if !url.is_empty() {
                        pins::launch(url);
                    }
                    LiveOutcome::Close
                }
                LiveEvent::Click(3) => {
                    self.open_settings_for_widget(analytics.id);
                    LiveOutcome::Close
                }
                _ => LiveOutcome::Update(self.build_analytics_spec_for(
                    analytics.id,
                    settings,
                    view,
                    is_dark
                )),
            });
            if let Ok(mut slot) = self.analytics_live_update.lock() {
                *slot = None;
            }
            return false;
        }

        match id {
            "quicknotes" | sticky_notes::WIDGET_ID => {
                // Existing pinned checklist chips retain their initial view and backing store.
                let mut checklist = id == sticky_notes::WIDGET_ID;
                let mut panel = sticky_notes::NotesPanel::default();
                let mut view = local_widgets::QuickNotesView::default();
                let init = if let Ok(store) = self.local_widget_store.lock() {
                    local_widgets::restore_note_draft(&store, &mut view);
                    local_widgets::quick_notes_spec(&store, &view, is_dark)
                } else {
                    FlyoutSpec {
                        atmosphere: None,
                        title: Cow::Borrowed(loc::t(loc::Key::WidgetQuickNotes)),
                        subtitle: None,
                        width_dips: 320.0,
                        blocks: vec![FlyoutBlock::Note(Cow::Borrowed(loc::t(
                            loc::Key::LocalWidgetDataError,
                        )))],
                    }
                };
                // The draft was persisted once per second while editing; the
                // debounce writes on a pause instead, with a bounded maximum
                // delay and a forced flush when the flyout closes.
                let mut draft_save = local_widgets::NoteDraftSave::default();
                let initial = if checklist {
                    panel.spec(self.sticky_notes.book(), is_dark)
                } else {
                    init.clone()
                };
                show_live!(id, initial, |ev| match ev {
                    LiveEvent::Click(local_widgets::TEXT_NOTES_TAB) => {
                        checklist = false;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::CHECKLIST_TAB) => {
                        if view.dirty && !checklist {
                            let Ok(mut store) = self.local_widget_store.lock() else {
                                return LiveOutcome::Update(init.clone());
                            };
                            if let Err(error) = local_widgets::persist_note_draft(&mut store, &view)
                            {
                                view.message_key = Some(local_widgets::error_key(&error));
                                return LiveOutcome::Update(local_widgets::quick_notes_spec(
                                    &store, &view, is_dark,
                                ));
                            }
                            draft_save.saved();
                        }
                        checklist = true;
                        LiveOutcome::Update(panel.spec(self.sticky_notes.book(), is_dark))
                    }
                    event if checklist => {
                        panel.handle_event(event, &mut self.sticky_notes);
                        LiveOutcome::Update(panel.spec(self.sticky_notes.book(), is_dark))
                    }
                    LiveEvent::TextChange { id, text } => {
                        match id {
                            local_widgets::NOTE_TITLE_ID => {
                                view.title = text;
                                view.editor_text =
                                    local_widgets::join_note_text(&view.title, &view.body);
                                view.dirty = true;
                                view.message_key = None;
                            }
                            local_widgets::NOTE_BODY_ID => {
                                let saved_text =
                                    self.local_widget_store.lock().ok().and_then(|s| {
                                        let sel = view.selected_id?;
                                        s.data()?.notes().iter().find(|n| n.id == sel).map(|n| {
                                            local_widgets::join_note_text(&n.title, &n.body)
                                        })
                                    });
                                view.set_editor_text(text, saved_text.as_deref());
                            }
                            _ => {}
                        }
                        draft_save.mark_dirty(std::time::Instant::now());
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Update => {
                        if view.dirty && draft_save.due(std::time::Instant::now()) {
                            let saved = self
                                .local_widget_store
                                .lock()
                                .map_err(|_| {
                                    std::io::Error::other("local widget data lock poisoned")
                                })
                                .and_then(|mut store| {
                                    local_widgets::persist_note_draft(&mut store, &view)
                                });
                            match saved {
                                Ok(()) => draft_save.saved(),
                                Err(error) => {
                                    view.message_key = Some(local_widgets::error_key(&error));
                                }
                            }
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Closing => {
                        // Never lose the last keystrokes: flush the pending
                        // draft when the flyout closes or loses focus.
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
                            match saved {
                                Ok(()) => draft_save.saved(),
                                Err(error) => {
                                    view.message_key = Some(local_widgets::error_key(&error));
                                }
                            }
                        }
                        LiveOutcome::Unchanged
                    }
                    LiveEvent::Click(local_widgets::NOTE_NEW_ID) => {
                        if view.dirty {
                            view.confirm_discard = true;
                            view.confirm_delete_id = None;
                            view.message_key = None;
                        } else {
                            view.selected_id = None;
                            view.creating = true;
                            view.title.clear();
                            view.body.clear();
                            view.editor_text.clear();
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
                        view.editor_text = local_widgets::join_note_text(&view.title, &view.body);
                        view.dirty = true;
                        view.message_key = None;
                        let saved = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                local_widgets::persist_note_draft(&mut store, &view)
                            });
                        match saved {
                            Ok(()) => draft_save.saved(),
                            Err(error) => {
                                view.message_key = Some(local_widgets::error_key(&error));
                            }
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
                        let (title, body) = local_widgets::split_note_text(&text);
                        view.editor_text = text;
                        view.title = title;
                        view.body = body;
                        if !view.title.is_empty() {
                            let save_result = self
                                .local_widget_store
                                .lock()
                                .map_err(|_| {
                                    std::io::Error::other("local widget data lock poisoned")
                                })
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
                                    view.editor_text =
                                        local_widgets::join_note_text(&view.title, &view.body);
                                    view.confirm_discard = false;
                                    view.confirm_delete_id = None;
                                    view.message_key = None;
                                    draft_save.saved();
                                }
                                Err(error) => {
                                    view.message_key = Some(local_widgets::error_key(&error));
                                }
                            }
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::NOTE_SAVE_ID) => {
                        let (title, body) = local_widgets::split_note_text(&view.editor_text);
                        view.title = title;
                        view.body = body;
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
                                view.editor_text =
                                    local_widgets::join_note_text(&view.title, &view.body);
                                view.confirm_discard = false;
                                view.confirm_delete_id = None;
                                view.message_key = None;
                                draft_save.saved();
                            }
                            Err(error) => view.message_key = Some(local_widgets::error_key(&error)),
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::quick_notes_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::NOTE_PIN_ROW_BASE
                            ..local_widgets::NOTE_PIN_ROW_BASE + 200)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::NOTE_PIN_ROW_BASE) as usize;
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                let target = store
                                    .data()
                                    .and_then(|data| {
                                        local_widgets::ordered_notes(data).get(index).copied()
                                    })
                                    .map(|note| (note.id, !note.pinned));
                                match target {
                                    Some((note_id, pin)) => {
                                        store.transact(|data| data.set_note_pinned(note_id, pin))
                                    }
                                    None => Ok(()),
                                }
                            });
                        if let Err(error) = result {
                            view.message_key = Some(local_widgets::error_key(&error));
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
                                draft_save.saved();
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
                                draft_save.saved();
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
                        title: Cow::Borrowed(loc::t(loc::Key::WidgetTodo)),
                        subtitle: None,
                        width_dips: 320.0,
                        blocks: vec![FlyoutBlock::Note(Cow::Borrowed(loc::t(
                            loc::Key::LocalWidgetDataError,
                        )))],
                    }
                };
                show_live!("todo", init.clone(), |ev| match ev {
                    LiveEvent::TextChange {
                        id: local_widgets::TASK_ADD_ID,
                        text,
                    } => {
                        view.draft_text = text;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    event @ (LiveEvent::TextCommit {
                        id: local_widgets::TASK_ADD_ID,
                        ..
                    }
                    | LiveEvent::Click(local_widgets::TASK_ADD_BTN_ID)) => {
                        if let LiveEvent::TextCommit { text, .. } = event {
                            view.draft_text = text;
                        }
                        if !view.draft_text.trim().is_empty() {
                            match self.local_widget_store.lock() {
                                Ok(mut store) => view.submit(&mut store),
                                Err(_) => view.message_key = Some("LocalWidgetDataSaveError"),
                            }
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(local_widgets::TASK_TOGGLE_COMPLETED_ID) => {
                        view.show_completed = !view.show_completed;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::todo_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::TASK_DELETE_ROW_BASE
                            ..local_widgets::TASK_DELETE_ROW_BASE + 500)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::TASK_DELETE_ROW_BASE) as usize;
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                let target = store
                                    .data()
                                    .and_then(|data| {
                                        local_widgets::ordered_tasks(data).get(index).copied()
                                    })
                                    .map(|task| task.id);
                                match target {
                                    Some(task_id) => {
                                        store.transact(|data| data.delete_task(task_id))
                                    }
                                    None => Ok(()),
                                }
                            });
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
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                let target = store
                                    .data()
                                    .and_then(|data| {
                                        local_widgets::ordered_tasks(data).get(index).copied()
                                    })
                                    .map(|task| (task.id, !task.completed));
                                match target {
                                    Some((task_id, completed)) => {
                                        view.selected_id = Some(task_id);
                                        view.confirm_delete_id = None;
                                        store.transact(|data| {
                                            data.set_task_completed(task_id, completed)
                                        })
                                    }
                                    None => Ok(()),
                                }
                            });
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
                let update = flyout::LiveUpdateHandle::new();
                flyout::set_next_live_update_handle(Some(update.clone()));
                let mut view = local_widgets::ClipboardHistoryView::default();
                view.enable_async_thumbnails(update.clone());
                let unavailable = || FlyoutSpec {
                    atmosphere: None,
                    title: Cow::Borrowed(loc::t(loc::Key::WidgetClipboard)),
                    subtitle: None,
                    width_dips: 440.0,
                    blocks: vec![FlyoutBlock::Note(Cow::Borrowed(loc::t(
                        loc::Key::LocalWidgetDataError,
                    )))],
                };
                let init = if let Ok(mut store) = self.local_widget_store.lock() {
                    local_widgets::open_clipboard_history_spec(
                        &mut store,
                        &view,
                        settings.clipboard_history_enabled(),
                        settings.clipboard_retention_days(),
                        is_dark,
                    )
                } else {
                    unavailable()
                };
                let mut feedback_until = None;
                show_live!("clipboardhistory", init, |ev| match ev {
                    LiveEvent::Update => {
                        if feedback_until.is_some_and(|deadline| Instant::now() >= deadline) {
                            feedback_until = None;
                            view.copy_feedback = None;
                            view.message_key = None;
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
                        })
                    }
                    LiveEvent::TextChange { id, text }
                        if id == local_widgets::CLIPBOARD_SEARCH_ID =>
                    {
                        view.search = text.chars().take(120).collect();
                        view.enlarged_image_id = None;
                        view.copy_feedback = None;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
                        })
                    }
                    LiveEvent::TextCommit { id, text }
                        if id == local_widgets::CLIPBOARD_SEARCH_ID =>
                    {
                        view.search = text.chars().take(120).collect();
                        view.enlarged_image_id = None;
                        view.copy_feedback = None;
                        view.message_key = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
                        })
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_TAB_TEXT_ID) => {
                        view.active_tab = local_widgets::ClipboardTab::Text;
                        view.enlarged_image_id = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
                        })
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_TAB_MEDIA_ID) => {
                        view.active_tab = local_widgets::ClipboardTab::Media;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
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
                            unavailable()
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
                            unavailable()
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
                        if result.is_ok() {
                            view.clear_cache();
                        }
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
                            unavailable()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::CLIPBOARD_PIN_BASE
                            ..local_widgets::CLIPBOARD_PIN_BASE
                                + local_widgets::CLIPBOARD_ACTION_STRIDE)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::CLIPBOARD_PIN_BASE) as usize;
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                let (entry_id, _, pinned) = local_widgets::clipboard_text_entry_at(
                                    &store,
                                    index,
                                    &view.search,
                                )?;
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
                            unavailable()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::CLIPBOARD_DELETE_BASE
                            ..local_widgets::CLIPBOARD_DELETE_BASE
                                + local_widgets::CLIPBOARD_ACTION_STRIDE)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::CLIPBOARD_DELETE_BASE) as usize;
                        let result = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                let (entry_id, _, _) = local_widgets::clipboard_text_entry_at(
                                    &store,
                                    index,
                                    &view.search,
                                )?;
                                store.transact(|data| data.delete_clipboard_entry(entry_id))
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
                            unavailable()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::CLIPBOARD_IMAGE_DELETE_BASE
                            ..local_widgets::CLIPBOARD_IMAGE_DELETE_BASE
                                + local_widgets::CLIPBOARD_ACTION_STRIDE)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::CLIPBOARD_IMAGE_DELETE_BASE) as usize;
                        let deleted_id = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|mut store| {
                                let (entry_id, _, _) = local_widgets::clipboard_image_entry_at(
                                    &store,
                                    index,
                                    &view.search,
                                )?;
                                store.transact(|data| data.delete_clipboard_entry(entry_id))?;
                                Ok(entry_id)
                            });
                        if let Ok(entry_id) = deleted_id {
                            view.evict_cached_image(entry_id);
                            view.message_key = None;
                        } else {
                            view.message_key = Some("LocalWidgetDataError");
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
                        })
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::CLIPBOARD_IMAGE_COPY_BASE
                            ..local_widgets::CLIPBOARD_IMAGE_COPY_BASE
                                + local_widgets::CLIPBOARD_ACTION_STRIDE)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::CLIPBOARD_IMAGE_COPY_BASE) as usize;
                        let clicked_id = self.local_widget_store.lock().ok().and_then(|store| {
                            local_widgets::clipboard_image_entry_at(&store, index, &view.search)
                                .ok()
                                .map(|(entry_id, _, _)| entry_id)
                        });
                        if let Some(entry_id) = clicked_id {
                            view.enlarged_image_id = if view.enlarged_image_id == Some(entry_id) {
                                None
                            } else {
                                Some(entry_id)
                            };
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
                        })
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_ENLARGED_CLOSE_ID) => {
                        view.enlarged_image_id = None;
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
                        })
                    }
                    LiveEvent::Click(local_widgets::CLIPBOARD_ENLARGED_COPY_ID) => {
                        let content = view.enlarged_image_id.and_then(|entry_id| {
                            self.local_widget_store.lock().ok().and_then(|store| {
                                local_widgets::clipboard_entry_by_id(&store, entry_id).ok()
                            })
                        });
                        let owner = owner_hwnd as _;
                        if content.is_some_and(|content| {
                            // SAFETY: `owner` is the live flyout window on this UI thread.
                            unsafe {
                                opentaskbar_platform::clipboard_history::write_clipboard_entry(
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
                                unavailable()
                            })
                        }
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::CLIPBOARD_OPEN_BASE
                            ..local_widgets::CLIPBOARD_OPEN_BASE
                                + local_widgets::CLIPBOARD_ACTION_STRIDE)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::CLIPBOARD_OPEN_BASE) as usize;
                        let target = self.local_widget_store.lock().ok().and_then(|store| {
                            let (_, content, _) =
                                local_widgets::clipboard_text_entry_at(&store, index, &view.search)
                                    .ok()?;
                            match content {
                                opentaskbar_core::local_widget_data::ClipboardEntryContent::Text(
                                    t,
                                ) => Some(t),
                                opentaskbar_core::local_widget_data::ClipboardEntryContent::PngBase64(_) => {
                                    None
                                }
                            }
                        });
                        if let Some(raw) = target {
                            let trimmed = raw.trim().trim_matches('"');
                            if trimmed.starts_with("https://")
                                || trimmed.starts_with("http://")
                                || std::fs::metadata(trimmed).is_ok()
                            {
                                pins::launch(trimmed.to_owned());
                                return LiveOutcome::Close;
                            }
                        }
                        LiveOutcome::KeepOpen
                    }
                    LiveEvent::Click(id)
                        if (local_widgets::CLIPBOARD_COPY_BASE
                            ..local_widgets::CLIPBOARD_COPY_BASE
                                + local_widgets::CLIPBOARD_ACTION_STRIDE)
                            .contains(&id) =>
                    {
                        let index = (id - local_widgets::CLIPBOARD_COPY_BASE) as usize;
                        let content = self
                            .local_widget_store
                            .lock()
                            .map_err(|_| std::io::Error::other("local widget data lock poisoned"))
                            .and_then(|store| {
                                local_widgets::clipboard_text_entry_at(&store, index, &view.search)
                            });
                        let owner = owner_hwnd as _;
                        view.copy_feedback = content.ok().map(|(entry, content, _)| {
                            // SAFETY: the owner window is live on this thread.
                            let copied = unsafe {
                                opentaskbar_platform::clipboard_history::write_clipboard_entry(
                                    owner, &content,
                                )
                            };
                            (entry, copied)
                        });
                        view.message_key = view
                            .copy_feedback
                            .is_none()
                            .then_some("ClipboardCopyFailed");
                        let delay = Duration::from_millis(1800);
                        feedback_until = Some(Instant::now() + delay);
                        let notify = update.clone();
                        let _ = opentaskbar_core::threads::spawn_shared(move || {
                            std::thread::sleep(delay);
                            notify.notify();
                        });
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::clipboard_history_spec(
                                &store,
                                &view,
                                settings.clipboard_history_enabled(),
                                is_dark,
                            )
                        } else {
                            unavailable()
                        })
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
                            LiveOutcome::Update(unavailable())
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
                        unavailable()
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
                        title: Cow::Borrowed(loc::t(loc::Key::WidgetFileDrop)),
                        subtitle: None,
                        width_dips: 320.0,
                        blocks: vec![FlyoutBlock::Note(Cow::Borrowed(loc::t(
                            loc::Key::LocalWidgetDataError,
                        )))],
                    }
                };
                show_live!("filedrop", init.clone(), |ev| match ev {
                    LiveEvent::Click(local_widgets::FILE_DROP_ZONE_ID) => {
                        let paths = opentaskbar_platform::file_dialog::pick_files(owner_hwnd);
                        if !paths.is_empty() {
                            let result = self
                                .local_widget_store
                                .lock()
                                .map_err(|_| {
                                    std::io::Error::other("local widget data lock poisoned")
                                })
                                .and_then(|mut store| {
                                    local_widgets::add_file_drop_references(
                                        &mut store,
                                        &paths,
                                        settings.shelf_max_items(),
                                    )
                                });
                            view.message = match result {
                                Ok(summary) if summary.limit_reached => {
                                    Some(loc::t(loc::Key::FileDropLimitReached).to_owned())
                                }
                                Ok(summary) if summary.added > 0 => None,
                                Ok(summary) if summary.duplicates > 0 => {
                                    Some(loc::t(loc::Key::FileDropAlreadyPresent).to_owned())
                                }
                                Ok(_) => Some(loc::t(loc::Key::FileDropNothingToAdd).to_owned()),
                                Err(error) => Some(
                                    loc::t(local_widgets::file_drop_data_error_key(&error))
                                        .to_owned(),
                                ),
                            };
                        }
                        LiveOutcome::Update(if let Ok(store) = self.local_widget_store.lock() {
                            local_widgets::file_drop_spec(&store, &view, is_dark)
                        } else {
                            init.clone()
                        })
                    }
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
                                Some(loc::t(loc::Key::FileDropLimitReached).to_owned())
                            }
                            Ok(summary) if summary.added > 0 => None,
                            Ok(summary) if summary.duplicates > 0 => {
                                Some(loc::t(loc::Key::FileDropAlreadyPresent).to_owned())
                            }
                            Ok(_) => Some(loc::t(loc::Key::FileDropNothingToAdd).to_owned()),
                            Err(error) => Some(
                                loc::t(local_widgets::file_drop_data_error_key(&error)).to_owned(),
                            ),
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
                                |error| Some(loc::t(local_widgets::error_key(&error)).to_owned()),
                                |()| Some(loc::t(loc::Key::FileDropCleared).to_owned()),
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
                            |error| Some(loc::t(local_widgets::error_key(&error)).to_owned()),
                            |()| Some(loc::t(loc::Key::FileDropCleared).to_owned()),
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
                                view.message = Some(
                                    loc::t(local_widgets::file_drop_path_error_key(&error))
                                        .to_owned(),
                                );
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
                            |error| Some(loc::t(local_widgets::error_key(&error)).to_owned()),
                            |()| None,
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
                                view.message = Some(
                                    loc::t(local_widgets::file_drop_path_error_key(&error))
                                        .to_owned(),
                                );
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
            // System stats flyout: tabbed CPU/GPU/RAM 60 s interactive chart and sortable process table.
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
                let reduced_motion = !resolve_motion_policy(
                    settings.animations_enabled,
                    settings.focus_mode,
                    opentaskbar_platform::win32_helpers::client_area_animations_enabled(),
                )
                .allows_motion();
                let mut session = StatsFlyoutSession::new(reduced_motion, self.stats_process_sort);
                if session.paused {
                    session.frozen_samples = Some(self.active_stats_samples(session.active_tab));
                }
                let init = self.build_stats_spec_with_session(&session, settings, is_dark);
                show_live!("stats", init, |ev| {
                    let is_update = matches!(ev, LiveEvent::Update);
                    let outcome =
                        handle_stats_flyout_event(self, &mut session, ev, settings, is_dark);
                    if is_update {
                        refresh_chip(&self.chip_spec("stats", settings, is_dark));
                    }
                    outcome
                });
                if let Ok(mut slot) = self.stats_live_update.lock() {
                    *slot = None;
                }
            }
            "prayer" => {
                let handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.prayer_live_update.lock() {
                    *slot = Some(handle.clone());
                }
                flyout::set_next_live_update_handle(Some(handle));
                let init = self.prayer_flyout_for(background_id, settings, is_dark);
                show_live!("prayer", init, |ev| match ev {
                    LiveEvent::Click(2) => {
                        self.open_settings_for_widget("prayer");
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(1) => {
                        self.request_prayer_manual_refresh_for(background_id, settings);
                        LiveOutcome::Update(self.prayer_flyout_for(
                            background_id,
                            settings,
                            is_dark,
                        ))
                    }
                    _ => LiveOutcome::Update(self.prayer_flyout_for(
                        background_id,
                        settings,
                        is_dark
                    )),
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
                        self.open_settings_for_widget("social_youtube");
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
                            self.open_settings_for_widget(platform.widget_id());
                            LiveOutcome::Close
                        }
                        _ => LiveOutcome::Update(self.social_follower_flyout(platform, settings)),
                    });
                }
            }
            // Vertical navigation and the note selection are independent.
            "clock" => {
                telemetry::holidays::poll(settings.calendar, true, || false);
                let info = telemetry::local_clock_info();
                let mut page = CalendarPage::today((info.year, info.month, info.day));
                let mut panel = reminders::ReminderPanel::default();
                let init = self.clock_page_spec(page, &mut panel, settings, is_dark);
                show_live!("clock", init, |ev| {
                    match ev {
                        LiveEvent::CalendarScroll(weeks) => page.weeks = weeks,
                        LiveEvent::Click(btn @ (1..=6 | FIRST_CELL..=LAST_CELL)) => {
                            let info = telemetry::local_clock_info();
                            if page.click(btn, (info.year, info.month, info.day)) {
                                panel.reset();
                            }
                        }
                        LiveEvent::Click(id) if reminders::owns(id) => {
                            if let Some(day) = page.selected {
                                let (now, _) = reminders::LocalMoment::now();
                                panel.click(id, day, &mut self.reminders, now);
                            }
                        }
                        LiveEvent::TextChange {
                            id: reminders::QUICK_NOTE_INPUT_ID,
                            text,
                        } => panel.set_quick_note_draft(text),
                        LiveEvent::TextCommit {
                            id: reminders::QUICK_NOTE_INPUT_ID,
                            text,
                        } => {
                            if let Some(day) = page.selected {
                                panel.submit_quick_note(day, &text, &mut self.reminders);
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
                    LiveOutcome::Update(self.clock_page_spec(page, &mut panel, settings, is_dark))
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
                let stale = {
                    let last_poll = self
                        .last_brightness_poll
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    last_poll.is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
                };
                if !snap.initialized || stale {
                    *self
                        .last_brightness_poll
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Instant::now());
                    self.brightness
                        .refresh_async(false, Some(self.brightness_live_notify_cb()));
                }
                let mut session = BrightnessSession::default();
                let init = self.build_brightness_spec(settings, is_dark, &mut session.slots);
                show_live!("brightness", init, |ev| self.brightness_flyout_event(
                    &mut session,
                    ev,
                    settings,
                    is_dark,
                    &mut settings_changed,
                ));
                if let Ok(mut slot) = self.brightness_live_update.lock() {
                    *slot = None;
                }
                return Self::flyout_settings_changed("brightness", settings_changed);
            }
            // Power Mode & Power Plan switcher (event-driven, animated gauge + gliding highlight)
            "powermode" => {
                let _ = self.refresh_power_mode();
                let mut session = power_mode::PowerModeFlyoutSession::default();
                let init = {
                    let Ok(mut ctrl) = self.power_mode.lock() else {
                        return false;
                    };
                    session.last_live_source = Some(ctrl.ensure_snapshot().source);
                    ctrl.panel(&mut session)
                };
                let live_handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.power_mode_live_update.lock() {
                    *slot = Some(live_handle.clone());
                }
                flyout::set_next_live_update_handle(Some(live_handle));
                flyout::show_flyout_live_with_options(
                    "powermode",
                    owner_hwnd,
                    is_dark,
                    anchor_x,
                    anchor_y,
                    init,
                    border,
                    options,
                    |ev| {
                        let outcome = self
                            .power_mode
                            .lock()
                            .map(|mut ctrl| {
                                power_mode::handle_power_mode_flyout_event(
                                    &mut ctrl,
                                    &mut session,
                                    ev,
                                    |uri| pins::launch(uri.to_owned()),
                                )
                            })
                            .unwrap_or(LiveOutcome::Close);
                        if matches!(outcome, LiveOutcome::Update(_)) {
                            self.tooltip_text = None;
                        }
                        outcome
                    },
                );
                if let Ok(mut slot) = self.power_mode_live_update.lock() {
                    *slot = None;
                }
                self.tooltip_text = None;
                return false;
            }
            // Exact `AudioWidget.PopulateFlyout` (live interactive Output + Input mixer!)
            "audio" => {
                let mut picker = None;
                let update = flyout::LiveUpdateHandle::new();
                flyout::set_next_live_update_handle(Some(update.clone()));
                load_mixer_icons(update.clone());
                let notify_update = update.clone();
                let audio_notify: telemetry::AudioNotify = Arc::new(move || notify_update.notify());
                // Serve the last background snapshot immediately and claim a
                // worker refresh so opening or refreshing the mixer never walks
                // WASAPI endpoints and sessions on the UI thread.
                let mut sessions = telemetry::audio_snapshot(
                    telemetry::AudioFetch::Full,
                    Some(audio_notify.clone()),
                )
                .sessions
                .clone();
                let mut active_drag_id: Option<u32> = None;
                let init = self.build_audio_mixer_spec_with_sessions(is_dark, None, &sessions);
                let audio_options = options.with_wheel_any_slider(0.05).with_background_events();
                flyout::show_flyout_live_with_options(
                    "audio",
                    owner_hwnd,
                    is_dark,
                    anchor_x,
                    anchor_y,
                    init,
                    border,
                    audio_options,
                    |ev| {
                        macro_rules! mixer {
                            () => {
                                self.build_audio_mixer_spec_with_sessions(
                                    is_dark, picker, &sessions,
                                )
                            };
                        }
                        macro_rules! refresh_mixer {
                            () => {{
                                sessions.clone_from(
                                    &telemetry::audio_snapshot(
                                        telemetry::AudioFetch::Full,
                                        Some(audio_notify.clone()),
                                    )
                                    .sessions,
                                );
                                LiveOutcome::Update(mixer!())
                            }};
                        }
                        match ev {
                            LiveEvent::Update => {
                                if active_drag_id.is_some() {
                                    // Preserve optimistic in-flight slider state during drag;
                                    // the final snapshot refreshes cleanly on SliderEnd.
                                    LiveOutcome::Unchanged
                                } else {
                                    refresh_mixer!()
                                }
                            }
                            LiveEvent::Background => {
                                self.background_refresh(
                                    background_id,
                                    settings,
                                    is_dark,
                                    refresh_all,
                                );
                                LiveOutcome::Unchanged
                            }
                            LiveEvent::Click(1) => {
                                toggle_audio_mute();
                                (self.audio_vol, self.audio_muted) =
                                    telemetry::audio_snapshot_peek().audio;
                                LiveOutcome::Update(mixer!())
                            }
                            LiveEvent::Slider { id: 2, ratio } => {
                                let pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u32;
                                active_drag_id = Some(2);
                                self.audio_vol = pct;
                                self.audio_muted = if pct > 0 { false } else { self.audio_muted };
                                telemetry::note_audio_volume_optimistic(pct);
                                enqueue_audio_write(AudioWriteOp::Master(pct));
                                LiveOutcome::Update(mixer!())
                            }
                            LiveEvent::SliderEnd { id: 2 } => {
                                active_drag_id = None;
                                play_volume_feedback();
                                refresh_mixer!()
                            }
                            LiveEvent::Click(3) => {
                                telemetry::toggle_mic_mute();
                                LiveOutcome::Update(mixer!())
                            }
                            LiveEvent::Slider { id: 4, ratio } => {
                                let pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u32;
                                active_drag_id = Some(4);
                                telemetry::note_mic_volume_optimistic(pct);
                                enqueue_audio_write(AudioWriteOp::Mic(pct));
                                LiveOutcome::Update(mixer!())
                            }
                            LiveEvent::Wheel { id, step, delta } => {
                                if id == 2 {
                                    let (volume, _) = telemetry::audio_snapshot_peek().audio;
                                    if let Some(next) = opentaskbar_ui::flyout::wheel_next_ratio(
                                        volume as f32 / 100.0,
                                        step,
                                        delta,
                                    ) {
                                        let pct = (next.clamp(0.0, 1.0) * 100.0).round() as u32;
                                        self.audio_vol = pct;
                                        enqueue_audio_write(AudioWriteOp::Master(pct));
                                        return LiveOutcome::Update(mixer!());
                                    }
                                } else if id == 4 {
                                    if let Some((volume, _)) = telemetry::audio_snapshot_peek().mic
                                        && let Some(next) = opentaskbar_ui::flyout::wheel_next_ratio(
                                            volume as f32 / 100.0,
                                            step,
                                            delta,
                                        )
                                    {
                                        enqueue_audio_write(AudioWriteOp::Mic(
                                            (next.clamp(0.0, 1.0) * 100.0).round() as u32,
                                        ));
                                        return LiveOutcome::Update(mixer!());
                                    }
                                } else if is_app_slider(id, 101..200) {
                                    let idx = ((id - 101) / 2) as usize;
                                    if let Some(session) = sessions.get_mut(idx)
                                        && let Some(next) = opentaskbar_ui::flyout::wheel_next_ratio(
                                            session.volume as f32 / 100.0,
                                            step,
                                            delta,
                                        )
                                    {
                                        let pct = (next.clamp(0.0, 1.0) * 100.0).round() as u32;
                                        session.volume = pct;
                                        if pct > 0 {
                                            session.muted = false;
                                        }
                                        enqueue_audio_write(AudioWriteOp::App {
                                            session_id: session.session_id.clone(),
                                            pct,
                                        });
                                        return LiveOutcome::Update(mixer!());
                                    }
                                }
                                refresh_mixer!()
                            }
                            LiveEvent::Click(id @ (6 | 7)) => {
                                let input = id == 7;
                                picker = if picker == Some(input) {
                                    None
                                } else {
                                    Some(input)
                                };
                                LiveOutcome::Update(mixer!())
                            }
                            LiveEvent::Click(5) => {
                                pins::launch("ms-settings:sound".to_owned());
                                LiveOutcome::Close
                            }
                            // Per-app mixers from diagnostics (ids 100..199).
                            LiveEvent::Click(id) if (100..200).contains(&id) && id % 2 == 0 => {
                                toggle_app_mute(((id - 100) / 2) as usize);
                                refresh_mixer!()
                            }
                            LiveEvent::Slider { id, ratio } if is_app_slider(id, 101..200) => {
                                let idx = ((id - 101) / 2) as usize;
                                active_drag_id = Some(id);
                                if let Some(session) = sessions.get_mut(idx) {
                                    let pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u32;
                                    session.volume = pct;
                                    if pct > 0 {
                                        session.muted = false;
                                    }
                                    enqueue_audio_write(AudioWriteOp::App {
                                        session_id: session.session_id.clone(),
                                        pct,
                                    });
                                }
                                LiveOutcome::Update(mixer!())
                            }
                            LiveEvent::SliderEnd { id }
                                if id == 4 || is_app_slider(id, 101..200) =>
                            {
                                active_drag_id = None;
                                // Schedule a background refresh once the drag ends
                                // so the rows settle on the exact written values.
                                telemetry::invalidate_audio_cache();
                                sessions.clone_from(
                                    &telemetry::audio_snapshot(
                                        telemetry::AudioFetch::Full,
                                        Some(audio_notify.clone()),
                                    )
                                    .sessions,
                                );
                                LiveOutcome::KeepOpen
                            }
                            // C4 `platform::core_audio::set_default_device`, output (200..=299) & input (300..=399).
                            LiveEvent::Click(id @ 200..=399) => {
                                let (devices, base) = if id < 300 {
                                    (audio_output_devices(), 200)
                                } else {
                                    (audio_input_devices(), 300)
                                };
                                if let Some((device_id, _)) = devices.get((id - base) as usize) {
                                    opentaskbar_platform::core_audio::set_default_device(device_id);
                                    telemetry::invalidate_audio_cache();
                                }
                                picker = None;
                                refresh_mixer!()
                            }
                            _ => LiveOutcome::Close,
                        }
                    },
                );
                (self.audio_vol, self.audio_muted) = telemetry::audio_snapshot_peek().audio;
            }
            // Tokenless Twitch Live: live and offline channel rows open the channel in the browser.
            "twitch" => {
                let (spec, row_logins) = self.twitch_flyout_with_logins(settings);
                match show_primary!(spec) {
                    Some(1) => {
                        telemetry::refresh_twitch(&self.twitch, &twitch_channels(settings), true);
                    }
                    Some(2) => self.open_settings_for_widget("twitch"),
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
                        self.open_settings_for_widget("kick");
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
            // Live Weather flyout: in-place refresh + open-only precipitation atmosphere cues.
            "weather" => {
                let init = Self::weather_spec(
                    &self.weather_snapshot_for_widget(background_id, settings),
                    settings,
                    is_dark,
                );
                show_live!("weather", init, |event| match event {
                    LiveEvent::Click(2) => {
                        self.open_settings_for_widget("weather");
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(1) => {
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
                        LiveOutcome::Update(Self::weather_spec(
                            &self.weather_snapshot_for_widget(background_id, settings),
                            settings,
                            is_dark,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(Self::weather_spec(
                        &self.weather_snapshot_for_widget(background_id, settings),
                        settings,
                        is_dark,
                    )),
                    _ => LiveOutcome::Close,
                });
            }
            "currency" => {
                let mut amount_text = "1".to_owned();
                let init = Self::currency_spec_with_converter(
                    &self.currency_widget_display(background_id, settings),
                    is_dark,
                    &amount_text,
                );
                show_live!("currency", init, |event| match event {
                    LiveEvent::Click(CURRENCY_ACTION_REFRESH) => {
                        self.refresh_currency_pairs(settings, true);
                        LiveOutcome::Update(Self::currency_spec_with_converter(
                            &self.currency_widget_display(background_id, settings),
                            is_dark,
                            &amount_text,
                        ))
                    }
                    LiveEvent::TextCommit {
                        id: CURRENCY_INPUT_AMOUNT,
                        text,
                    }
                    | LiveEvent::TextChange {
                        id: CURRENCY_INPUT_AMOUNT,
                        text,
                    } => {
                        amount_text = text;
                        LiveOutcome::Update(Self::currency_spec_with_converter(
                            &self.currency_widget_display(background_id, settings),
                            is_dark,
                            &amount_text,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(Self::currency_spec_with_converter(
                        &self.currency_widget_display(background_id, settings),
                        is_dark,
                        &amount_text,
                    )),
                    _ => LiveOutcome::Close,
                });
            }
            "crypto" => {
                let mut selected_symbol = settings.crypto_symbol_for_widget(background_id);
                let mut settings_changed = false;
                let init = Self::crypto_spec_with_period(
                    &crypto_display_for_symbol_from_shared(
                        &self.crypto,
                        selected_symbol.as_deref(),
                        settings,
                        true,
                    ),
                    is_dark,
                    settings.crypto_period_hours(),
                );
                let cache = Arc::clone(&self.crypto);
                show_live!("crypto", init, |event| match event {
                    LiveEvent::Click(CRYPTO_ACTION_REFRESH) => {
                        telemetry::refresh_crypto(
                            &cache,
                            &settings.crypto_watchlist(),
                            &settings.crypto_quote(),
                            settings.crypto_refresh_minutes(),
                            settings.crypto_period_hours(),
                            true,
                            crate::island_quotes::island_quote_enabled(settings, "crypto"),
                        );
                        LiveOutcome::Update(Self::crypto_spec_with_period(
                            &crypto_display_for_symbol_from_shared(
                                &cache,
                                selected_symbol.as_deref(),
                                settings,
                                true,
                            ),
                            is_dark,
                            settings.crypto_period_hours(),
                        ))
                    }
                    LiveEvent::Click(action_id @ 10..=12) => {
                        let hours = match action_id {
                            10 => 1,
                            12 => 168,
                            _ => 24,
                        };
                        if settings.crypto_period_hours() != hours {
                            settings.set_crypto_period_hours(hours);
                            settings_changed = true;
                        }
                        telemetry::refresh_crypto(
                            &cache,
                            &settings.crypto_watchlist(),
                            &settings.crypto_quote(),
                            settings.crypto_refresh_minutes(),
                            hours,
                            true,
                            crate::island_quotes::island_quote_enabled(settings, "crypto"),
                        );
                        LiveOutcome::Update(Self::crypto_spec_with_period(
                            &crypto_display_for_symbol_from_shared(
                                &cache,
                                selected_symbol.as_deref(),
                                settings,
                                true,
                            ),
                            is_dark,
                            hours,
                        ))
                    }
                    LiveEvent::Click(action_id)
                        if (CRYPTO_ROW_ID_BASE..CRYPTO_PIN_ID_BASE).contains(&action_id) =>
                    {
                        let idx = (action_id - CRYPTO_ROW_ID_BASE) as usize;
                        if let Some(symbol) = settings.crypto_watchlist().get(idx).cloned() {
                            selected_symbol = Some(symbol);
                        }
                        LiveOutcome::Update(Self::crypto_spec_with_period(
                            &crypto_display_for_symbol_from_shared(
                                &cache,
                                selected_symbol.as_deref(),
                                settings,
                                true,
                            ),
                            is_dark,
                            settings.crypto_period_hours(),
                        ))
                    }
                    LiveEvent::Click(action_id) if action_id >= CRYPTO_PIN_ID_BASE => {
                        let idx = (action_id - CRYPTO_PIN_ID_BASE) as usize;
                        if let Some(symbol) = settings.crypto_watchlist().get(idx).cloned() {
                            if settings.crypto_pinned_symbol().as_deref() != Some(symbol.as_str()) {
                                settings.set_crypto_pinned(&symbol);
                                settings_changed = true;
                            }
                            selected_symbol = Some(symbol);
                        }
                        LiveOutcome::Update(Self::crypto_spec_with_period(
                            &crypto_display_for_symbol_from_shared(
                                &cache,
                                selected_symbol.as_deref(),
                                settings,
                                true,
                            ),
                            is_dark,
                            settings.crypto_period_hours(),
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(Self::crypto_spec_with_period(
                        &crypto_display_for_symbol_from_shared(
                            &cache,
                            selected_symbol.as_deref(),
                            settings,
                            true,
                        ),
                        is_dark,
                        settings.crypto_period_hours(),
                    )),
                    _ => LiveOutcome::Close,
                });
                return Self::flyout_settings_changed("crypto", settings_changed);
            }
            "stockmarket" => {
                let symbol = settings
                    .stock_market_symbol_for_widget(background_id)
                    .unwrap_or_else(|| settings.stock_market_symbol());
                let cache = self.stock_market_cache_for(background_id);
                let display = self.stock_market_widget_display(background_id, settings, true);
                let mut show_candles = false;
                let init = Self::stock_market_spec_with_mode(&display, is_dark, show_candles);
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
                            &settings.stock_market_exchange(),
                            settings.stock_market_credential_revision(),
                            settings.stock_market_refresh_minutes(),
                            period,
                            true,
                            false,
                        );
                        LiveOutcome::Update(Self::stock_market_spec_with_mode(
                            &self.stock_market_widget_display(background_id, settings, true),
                            is_dark,
                            show_candles,
                        ))
                    }
                    LiveEvent::Click(14) => {
                        show_candles = !show_candles;
                        LiveOutcome::Update(Self::stock_market_spec_with_mode(
                            &self.stock_market_widget_display(background_id, settings, true),
                            is_dark,
                            show_candles,
                        ))
                    }
                    LiveEvent::Click(2) => {
                        self.open_settings_for_widget("stockmarket");
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(1) => {
                        let period = settings.stock_market_period();
                        telemetry::refresh_stock_market(
                            &cache,
                            &symbol,
                            &settings.stock_market_exchange(),
                            settings.stock_market_credential_revision(),
                            settings.stock_market_refresh_minutes(),
                            period,
                            true,
                            false,
                        );
                        LiveOutcome::Update(Self::stock_market_spec_with_mode(
                            &self.stock_market_widget_display(background_id, settings, true),
                            is_dark,
                            show_candles,
                        ))
                    }
                    LiveEvent::Update => LiveOutcome::Update(Self::stock_market_spec_with_mode(
                        &self.stock_market_widget_display(background_id, settings, true),
                        is_dark,
                        show_candles,
                    )),
                    _ => LiveOutcome::Update(Self::stock_market_spec_with_mode(
                        &self.stock_market_widget_display(background_id, settings, true),
                        is_dark,
                        show_candles,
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
                    LiveEvent::Click(id @ 100..115) => {
                        let display = github_activity_display_from_shared(&cache);
                        if let Some(url) = display.item_url_for_flyout_id(id)
                            && telemetry::is_safe_github_html_url(url)
                        {
                            pins::launch(url.to_owned());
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
                let mut expanded_index: Option<usize> = None;
                let init = self.email_activity_spec_with_expanded(
                    id,
                    &email_activity_display_from_shared(&self.email_activity),
                    settings,
                    is_dark,
                    expanded_index,
                );
                let cache = Arc::clone(&self.email_activity);
                show_live!("email", init, |event| match event {
                    LiveEvent::Click(1) => {
                        let display = email_activity_display_from_shared(&cache);
                        let account = email::email_account_for_page(&display, id);
                        if settings.email_client_id().is_empty()
                            && settings.google_email_client_id().is_empty()
                        {
                            self.open_settings_for_widget("email");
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
                        LiveOutcome::Update(self.email_activity_spec_with_expanded(
                            id,
                            &email_activity_display_from_shared(&cache),
                            settings,
                            is_dark,
                            expanded_index,
                        ))
                    }
                    LiveEvent::Click(row_id) if row_id >= EMAIL_ROW_ID_BASE => {
                        let idx = (row_id - EMAIL_ROW_ID_BASE) as usize;
                        expanded_index = if expanded_index == Some(idx) {
                            None
                        } else {
                            Some(idx)
                        };
                        LiveOutcome::Update(self.email_activity_spec_with_expanded(
                            id,
                            &email_activity_display_from_shared(&cache),
                            settings,
                            is_dark,
                            expanded_index,
                        ))
                    }
                    LiveEvent::Update =>
                        LiveOutcome::Update(self.email_activity_spec_with_expanded(
                            id,
                            &email_activity_display_from_shared(&cache),
                            settings,
                            is_dark,
                            expanded_index,
                        )),
                    _ => LiveOutcome::Close,
                });
            }
            // `NetSpeedWidget`: live 2-column download/upload area sparklines and connection row.
            "netspeed" => {
                let build = |runtime: &Self| runtime.build_netspeed_gallery_spec(settings, is_dark);
                let init = build(self);
                show_live!("netspeed", init, |ev| match ev {
                    LiveEvent::Update => {
                        // The widget tick waits while this flyout is open.
                        self.sample_net_speed();
                        refresh_chip(&self.chip_spec("netspeed", settings, is_dark));
                        LiveOutcome::Update(build(self))
                    }
                    _ => LiveOutcome::KeepOpen,
                });
                return false;
            }
            // `StorageWidget` expanded drives flyout with inline safe Disk Cleanup workflow.
            "storage" => {
                let drives = self.poll_snapshot().fixed_drives().to_vec();
                let letters: Vec<char> = drives.iter().map(|d| d.letter).collect();
                let live_handle = flyout::LiveUpdateHandle::new();
                flyout::set_next_live_update_handle(Some(live_handle.clone()));
                crate::insights::storage::attach_live_handle(self, live_handle.clone());
                let shared = Arc::new(Mutex::new(StorageFlyoutState::new(drives)));
                if !letters.is_empty() {
                    spawn_drive_media_probe(Arc::clone(&shared), letters, live_handle.clone());
                }
                let init = {
                    let guard = shared
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    build_storage_gallery_spec(&guard, is_dark)
                };
                show_live!("storage", init, |ev| match ev {
                    LiveEvent::Click(click_id) => {
                        let (effect, next_spec) = {
                            let mut guard = shared
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            let effect = apply_storage_click(&mut guard, click_id);
                            let spec = build_storage_gallery_spec(&guard, is_dark);
                            drop(guard);
                            (effect, spec)
                        };
                        match effect {
                            StorageEffect::None => LiveOutcome::Update(next_spec),
                            StorageEffect::OpenDrive(letter) => {
                                pins::launch(format!("{letter}:\\"));
                                LiveOutcome::Close
                            }
                            StorageEffect::ScanDrive(letter) => {
                                spawn_drive_cleanup_scan(
                                    Arc::clone(&shared),
                                    letter,
                                    live_handle.clone(),
                                );
                                LiveOutcome::Update(next_spec)
                            }
                            StorageEffect::CleanDrive(letter, kinds) => {
                                spawn_drive_cleanup_execute(
                                    Arc::clone(&shared),
                                    letter,
                                    kinds,
                                    live_handle.clone(),
                                    Arc::clone(&self.poll_snapshot),
                                );
                                LiveOutcome::Update(next_spec)
                            }
                        }
                    }
                    LiveEvent::Update => {
                        let guard = shared
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        LiveOutcome::Update(build_storage_gallery_spec(&guard, is_dark))
                    }
                    _ => LiveOutcome::KeepOpen,
                });
                return false;
            }
            // Keyboard layout switcher (`GalleryHeader` + selectable `BadgeRow` list with active checkmark)
            "keyboard" => {
                let layouts = telemetry::installed_keyboard_layouts();
                let spec = self.keyboard_flyout_spec(&layouts, is_dark);
                if let Some(act) = show_primary!(spec)
                    && act >= KEYBOARD_ROW_BASE
                {
                    self.activate_keyboard_layout_choice(
                        &layouts,
                        (act - KEYBOARD_ROW_BASE) as usize,
                    );
                }
            }
            "dayprogress" | "weekprogress" | "monthprogress" | "yearprogress" => {
                let init = Self::build_period_progress_spec(id, is_dark);
                show_live!(id, init, |_ev| LiveOutcome::Update(
                    Self::build_period_progress_spec(id, is_dark)
                ));
            }
            // `FocusWidget.BuildFocusFlyout`, Break phase + session number + pulse.
            "awake" => {
                self.tick_timers(settings);
                let mut settings_changed = false;
                let mut menu_open = false;
                let build = |runtime: &Self, settings: &DockSettings, menu_open: bool| {
                    awake::build_awake_flyout(
                        &runtime.awake.snapshot(settings, Instant::now()),
                        menu_open,
                        is_dark,
                    )
                };
                let init = build(self, settings, menu_open);
                show_live!("awake", init, |ev| {
                    self.tick_timers(settings);
                    let now = Instant::now();
                    match ev {
                        LiveEvent::Click(awake::AWAKE_ACTION_TOGGLE) => {
                            menu_open = false;
                            self.awake.toggle(settings, now);
                        }
                        LiveEvent::Click(awake::AWAKE_ACTION_SELECT) => {
                            menu_open = !menu_open;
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
                                menu_open = false;
                                // The picked duration is also the middle-click default.
                                if settings.awake_default_minutes != minutes {
                                    settings.awake_default_minutes = minutes;
                                    settings_changed = true;
                                }
                                let snapshot = self.awake.snapshot(settings, now);
                                if snapshot.mood.is_active() {
                                    self.awake
                                        .activate(minutes, settings.awake_keep_display, now);
                                }
                            }
                        }
                        _ => {}
                    }
                    self.tooltip_text = None;
                    LiveOutcome::Update(build(self, settings, menu_open))
                });
                return Self::flyout_settings_changed("awake", settings_changed);
            }
            "screentime" => {
                self.ensure_screen_time_loaded();
                let tracking_enabled = settings.screen_time_tracking_enabled();
                if tracking_enabled {
                    self.observe_screen_time_now();
                }
                let live_handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.screen_time_live_update.lock() {
                    *slot = Some(live_handle.clone());
                }
                flyout::set_next_live_update_handle(Some(live_handle));
                let mut selected_day = 6usize;
                let build = |runtime: &Self, day: usize, tracking: bool| {
                    let today = opentaskbar_widgets::screen_time::local_now().0;
                    let guard = runtime
                        .screen_time
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(tracker) = guard.as_ref() {
                        screen_time::build_screen_time_flyout(tracker.store(), today, day, tracking)
                    } else {
                        screen_time::build_screen_time_flyout(
                            &opentaskbar_widgets::screen_time::ScreenTimeStore::default(),
                            today,
                            day,
                            tracking,
                        )
                    }
                };
                let today = opentaskbar_widgets::screen_time::local_now().0;
                self.prefetch_screen_time_icons(today, 5);
                let init = build(self, selected_day, tracking_enabled);
                show_live!("screentime", init, |ev| match ev {
                    LiveEvent::Click(id)
                        if (flyout::SCREEN_TIME_DAY_BASE..flyout::SCREEN_TIME_DAY_BASE + 7)
                            .contains(&id) =>
                    {
                        let next_day = (id - flyout::SCREEN_TIME_DAY_BASE) as usize;
                        selected_day = next_day.min(6);
                        let now_today = opentaskbar_widgets::screen_time::local_now().0;
                        let target_date = now_today.add_days(selected_day as i64 - 6);
                        self.prefetch_screen_time_icons(target_date, 5);
                        LiveOutcome::Update(build(
                            self,
                            selected_day,
                            settings.screen_time_tracking_enabled(),
                        ))
                    }
                    LiveEvent::Click(id)
                        if (flyout::SCREEN_TIME_ROW_BASE..flyout::SCREEN_TIME_ROW_BASE + 5)
                            .contains(&id) =>
                    {
                        LiveOutcome::KeepOpen
                    }
                    LiveEvent::Update => {
                        let tracking = settings.screen_time_tracking_enabled();
                        if tracking {
                            self.observe_screen_time_now();
                        }
                        LiveOutcome::Update(build(self, selected_day, tracking))
                    }
                    _ => LiveOutcome::KeepOpen,
                });
                if let Ok(mut slot) = self.screen_time_live_update.lock() {
                    *slot = None;
                }
                return false;
            }
            "bluetoothbattery" => {
                wireless_battery_flyout::ensure_wireless_history_loaded();
                let live_handle = flyout::LiveUpdateHandle::new();
                if let Ok(mut slot) = self.wb_live_update.lock() {
                    *slot = Some(live_handle.clone());
                }
                flyout::set_next_live_update_handle(Some(live_handle));
                let mut session = wireless_battery_flyout::WirelessFlyoutSession::default();
                let mut settings_changed = false;
                let build = |runtime: &Self,
                             cur_settings: &DockSettings,
                             cur_session: &wireless_battery_flyout::WirelessFlyoutSession|
                 -> FlyoutSpec {
                    let (raw, loading) = runtime
                        .bt_battery
                        .lock()
                        .map(|c| (c.devices.clone(), c.loading))
                        .unwrap_or_default();
                    let history_slot = wireless_battery_flyout::shared_wireless_history();
                    let guard = history_slot
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let now_unix = wireless_battery_flyout::now_unix_secs();
                    if let Some(tracker) = guard.as_ref() {
                        wireless_battery_flyout::build_wireless_battery_flyout(
                            &raw,
                            loading,
                            tracker.store(),
                            now_unix,
                            cur_settings,
                            cur_session,
                        )
                    } else {
                        wireless_battery_flyout::build_wireless_battery_flyout(
                            &raw,
                            loading,
                            &opentaskbar_widgets::wireless_history::WirelessBatteryHistoryStore::default(),
                            now_unix,
                            cur_settings,
                            cur_session,
                        )
                    }
                };
                let init = build(self, settings, &session);
                show_live!("bluetoothbattery", init, |ev| match ev {
                    LiveEvent::Click(flyout::WIRELESS_BATTERY_BACK_ID) => {
                        session.selected_device_key = None;
                        session.selected_earbud_part = 0;
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    LiveEvent::Click(
                        flyout::WIRELESS_BATTERY_BT_SETTINGS_ID
                        | flyout::WIRELESS_BATTERY_EMPTY_BT_SETTINGS_ID,
                    ) => {
                        pins::launch("ms-settings:bluetooth".to_owned());
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(flyout::WIRELESS_BATTERY_SETTINGS_ID) => {
                        self.open_settings_for_widget("bluetoothbattery");
                        LiveOutcome::Close
                    }
                    LiveEvent::Click(flyout::WIRELESS_BATTERY_REFRESH_ID) => {
                        self.refresh_bluetooth_devices_forced(settings);
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    LiveEvent::Click(flyout::WIRELESS_BATTERY_EMPTY_ACTION_ID) => {
                        if !settings.ignored_wireless_devices.is_empty() {
                            settings.ignored_wireless_devices.clear();
                            session.last_hidden = None;
                            settings_changed = true;
                            self.tooltip_text = None;
                            refresh_chip(&self.chip_spec("bluetoothbattery", settings, is_dark));
                        } else {
                            self.refresh_bluetooth_devices_forced(settings);
                        }
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    LiveEvent::Click(flyout::WIRELESS_BATTERY_UNDO_HIDE_ID) => {
                        if let Some((_, ids)) = session.last_hidden.take() {
                            settings
                                .ignored_wireless_devices
                                .retain(|entry| !ids.iter().any(|x| x.eq_ignore_ascii_case(entry)));
                            settings_changed = true;
                            self.tooltip_text = None;
                            refresh_chip(&self.chip_spec("bluetoothbattery", settings, is_dark));
                        }
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    LiveEvent::Click(flyout::WIRELESS_BATTERY_DETAIL_HIDE_ID) => {
                        if let Some(key) = session.selected_device_key.take() {
                            let raw = self
                                .bt_battery
                                .lock()
                                .map(|c| c.devices.clone())
                                .unwrap_or_default();
                            let member_ids =
                                wireless_battery_flyout::member_ids_for_group_key(&raw, &key);
                            let dev_name = raw
                                .iter()
                                .find(|d| member_ids.iter().any(|id| id == &d.id))
                                .map_or_else(|| key.clone(), |d| d.name.clone());
                            for mid in &member_ids {
                                if !settings
                                    .ignored_wireless_devices
                                    .iter()
                                    .any(|e| e.eq_ignore_ascii_case(mid))
                                {
                                    settings.ignored_wireless_devices.push(mid.clone());
                                }
                            }
                            session.selected_earbud_part = 0;
                            session.last_hidden = Some((dev_name, member_ids));
                            settings_changed = true;
                            self.tooltip_text = None;
                            refresh_chip(&self.chip_spec("bluetoothbattery", settings, is_dark));
                        }
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    LiveEvent::Click(id)
                        if (flyout::WIRELESS_BATTERY_BUD_TAB_BASE
                            ..flyout::WIRELESS_BATTERY_BUD_TAB_BASE + 3)
                            .contains(&id) =>
                    {
                        session.selected_earbud_part =
                            (id - flyout::WIRELESS_BATTERY_BUD_TAB_BASE) as usize;
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    LiveEvent::Click(id)
                        if (flyout::WIRELESS_BATTERY_CARD_BASE
                            ..flyout::WIRELESS_BATTERY_CARD_BASE + 32)
                            .contains(&id) =>
                    {
                        let idx = (id - flyout::WIRELESS_BATTERY_CARD_BASE) as usize;
                        let current = build(self, settings, &session);
                        if let Some(flyout::FlyoutBlock::WirelessBatteryPanel(panel)) =
                            current.blocks.first()
                            && let Some(dev) = panel.devices.get(idx)
                        {
                            session.selected_device_key = Some(dev.key.clone());
                            session.selected_earbud_part = 0;
                        }
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    LiveEvent::Click(id)
                        if (flyout::WIRELESS_BATTERY_HIDE_BASE
                            ..flyout::WIRELESS_BATTERY_HIDE_BASE + 32)
                            .contains(&id) =>
                    {
                        let idx = (id - flyout::WIRELESS_BATTERY_HIDE_BASE) as usize;
                        let current = build(self, settings, &session);
                        if let Some(flyout::FlyoutBlock::WirelessBatteryPanel(panel)) =
                            current.blocks.first()
                            && let Some(dev) = panel.devices.get(idx)
                        {
                            let raw = self
                                .bt_battery
                                .lock()
                                .map(|c| c.devices.clone())
                                .unwrap_or_default();
                            let member_ids =
                                wireless_battery_flyout::member_ids_for_group_key(&raw, &dev.key);
                            for mid in &member_ids {
                                if !settings
                                    .ignored_wireless_devices
                                    .iter()
                                    .any(|e| e.eq_ignore_ascii_case(mid))
                                {
                                    settings.ignored_wireless_devices.push(mid.clone());
                                }
                            }
                            session.last_hidden = Some((dev.name.clone(), member_ids));
                            settings_changed = true;
                            self.tooltip_text = None;
                            refresh_chip(&self.chip_spec("bluetoothbattery", settings, is_dark));
                        }
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    LiveEvent::Update => {
                        refresh_chip(&self.chip_spec("bluetoothbattery", settings, is_dark));
                        LiveOutcome::Update(build(self, settings, &session))
                    }
                    _ => LiveOutcome::KeepOpen,
                });
                if let Ok(mut slot) = self.wb_live_update.lock() {
                    *slot = None;
                }
                return Self::flyout_settings_changed("bluetoothbattery", settings_changed);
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
                        self.focus.with_mut(|s| {
                            if !s.duration_invalid {
                                s.toggle();
                            }
                        });
                        self.sync_focus_mirrors();
                        LiveOutcome::Update(build(self))
                    }
                    LiveEvent::Click(2) => {
                        self.tick_timers(settings);
                        self.focus.with_mut(|s| s.reset_current_mode());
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
                    LiveEvent::Click(
                        tab @ (focus_break::FOCUS_TAB_FOCUS_ID
                        | focus_break::FOCUS_TAB_SHORT_BREAK_ID
                        | focus_break::FOCUS_TAB_LONG_BREAK_ID),
                    ) => {
                        self.tick_timers(settings);
                        let mode = (tab - focus_break::FOCUS_TAB_FOCUS_ID) as usize;
                        self.focus.with_mut(|s| {
                            if !s.running {
                                s.select_mode(mode);
                            }
                        });
                        self.sync_focus_mirrors();
                        LiveOutcome::Update(build(self))
                    }
                    LiveEvent::TextChange {
                        id: focus_break::FOCUS_DURATION_INPUT_ID,
                        text,
                    }
                    | LiveEvent::TextCommit {
                        id: focus_break::FOCUS_DURATION_INPUT_ID,
                        text,
                    } => {
                        self.tick_timers(settings);
                        self.focus.with_mut(|s| {
                            if !s.running {
                                s.apply_duration_input(&text);
                            }
                        });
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
                let init = self.build_stopwatch_spec(is_dark);
                show_live!("stopwatch", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        self.tick_timers(settings);
                        self.stopwatch_running = !self.stopwatch_running;
                        LiveOutcome::Update(self.build_stopwatch_spec(is_dark))
                    }
                    LiveEvent::Click(2) => {
                        self.tick_timers(settings);
                        if self.stopwatch_running
                            || self.stopwatch_secs > 0
                            || self.stopwatch_cs > 0
                        {
                            self.stopwatch_running = false;
                            self.stopwatch_secs = 0;
                            self.stopwatch_cs = 0;
                            self.stopwatch_debt_secs = 0.0;
                            self.stopwatch_laps.clear();
                        }
                        LiveOutcome::Update(self.build_stopwatch_spec(is_dark))
                    }
                    LiveEvent::Click(3) => {
                        self.tick_timers(settings);
                        if self.stopwatch_running {
                            let cur = self.stopwatch_secs.saturating_mul(100)
                                + u64::from(self.stopwatch_cs);
                            let prev = self
                                .stopwatch_laps
                                .last()
                                .map_or(0, |&(s, cs)| s.saturating_mul(100) + u64::from(cs));
                            if cur > prev {
                                crate::model::push_stopwatch_lap(
                                    &mut self.stopwatch_laps,
                                    self.stopwatch_secs,
                                    self.stopwatch_cs,
                                );
                            }
                        }
                        LiveOutcome::Update(self.build_stopwatch_spec(is_dark))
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
                let init = self.build_countdown_spec(is_dark);
                show_live!("countdown", init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        self.tick_timers(settings);
                        if !self.countdown_duration_invalid
                            && (self.countdown_running || self.countdown_remaining_secs > 0)
                        {
                            self.countdown_running = !self.countdown_running;
                        }
                        LiveOutcome::Update(self.build_countdown_spec(is_dark))
                    }
                    LiveEvent::Click(2) => {
                        self.tick_timers(settings);
                        self.countdown_running = false;
                        self.countdown_remaining_secs = self.countdown_total_secs;
                        self.countdown_duration_draft = None;
                        self.countdown_duration_invalid = false;
                        LiveOutcome::Update(self.build_countdown_spec(is_dark))
                    }
                    LiveEvent::Click(mins @ (5 | 10 | 15 | 30)) => {
                        self.tick_timers(settings);
                        self.countdown_total_secs = u64::from(mins) * 60;
                        self.countdown_remaining_secs = self.countdown_total_secs;
                        self.countdown_running = false;
                        self.countdown_duration_draft = None;
                        self.countdown_duration_invalid = false;
                        LiveOutcome::Update(self.build_countdown_spec(is_dark))
                    }
                    // Custom duration with 1-1440 minute validation.
                    LiveEvent::TextChange { id: 50, text }
                    | LiveEvent::TextCommit { id: 50, text } => {
                        self.tick_timers(settings);
                        if !self.countdown_running {
                            if let Ok(mins) = text.trim().parse::<u64>()
                                && (1..=1440).contains(&mins)
                            {
                                self.countdown_total_secs = mins * 60;
                                self.countdown_remaining_secs = self.countdown_total_secs;
                                self.countdown_duration_draft = None;
                                self.countdown_duration_invalid = false;
                            } else {
                                self.countdown_duration_draft = Some(text);
                                self.countdown_duration_invalid = true;
                            }
                        }
                        LiveOutcome::Update(self.build_countdown_spec(is_dark))
                    }
                    LiveEvent::Update => {
                        self.tick_timers(settings);
                        LiveOutcome::Update(self.live_spec("countdown", settings, is_dark))
                    }
                    _ => LiveOutcome::Update(self.live_spec("countdown", settings, is_dark)),
                });
            }
            "quicknetwork" | "quicknetworkwifi" | "quicknetworkbt" => {
                let focus = if id == "quicknetworkbt" {
                    NetworkPickerFocus::Bluetooth
                } else {
                    NetworkPickerFocus::Wifi
                };
                let update = flyout::LiveUpdateHandle::new();
                flyout::set_next_live_update_handle(Some(update.clone()));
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
                let init = self.build_quick_network_spec(is_dark, focus, false);
                let connect_update = update.clone();
                show_live!(id, init, |ev| match ev {
                    LiveEvent::Click(1) => {
                        self.toggle_radio("wifi");
                        {
                            let mut state = quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            next_quick_wifi_request();
                            state.wifi_status = None;
                            state.collapse_wifi();
                        }
                        if self.wifi_on {
                            let bt_live = self.bt_battery.lock().map_or_else(
                                |p| p.into_inner().devices.clone(),
                                |c| c.devices.clone(),
                            );
                            start_quick_network_scan(
                                connect_update.clone(),
                                self.wifi_on,
                                self.bluetooth_on,
                                bt_live,
                            );
                        }
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::Click(2) => {
                        self.toggle_radio("bluetooth");
                        {
                            let mut state = quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            state.expanded_bluetooth = None;
                        }
                        if self.bluetooth_on {
                            let bt_live = self.bt_battery.lock().map_or_else(
                                |p| p.into_inner().devices.clone(),
                                |c| c.devices.clone(),
                            );
                            start_quick_network_scan(
                                connect_update.clone(),
                                self.wifi_on,
                                self.bluetooth_on,
                                bt_live,
                            );
                        }
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::Click(id @ 100..=199) => {
                        quick_network_snapshot()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .toggle_wifi_row((id - 100) as usize);
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::Click(id @ 200..=299) => {
                        let mut state = quick_network_snapshot()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if let Some(peer) = state.bluetooth.get((id - 200) as usize) {
                            let name = peer.name.clone();
                            state.expanded_bluetooth =
                                if state.expanded_bluetooth.as_deref() == Some(name.as_str()) {
                                    None
                                } else {
                                    Some(name)
                                };
                        }
                        drop(state);
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::Click(WIFI_REFRESH) if focus == NetworkPickerFocus::Wifi => {
                        self.retry_empty_wifi_scan(&connect_update);
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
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
                        quick_wifi_connect_clicked(
                            &connect_update,
                            (self.wifi_on, self.bluetooth_on),
                        );
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::Click(304) => {
                        {
                            let mut state = quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            state.expanded_bluetooth = None;
                            state.collapse_wifi();
                        }
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::Click(305) => {
                        start_quick_wifi_disconnect(
                            connect_update.clone(),
                            (self.wifi_on, self.bluetooth_on),
                        );
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::TextCommit { id: 400, text } => {
                        quick_network_snapshot()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .wifi_password_value = text.into();
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::TextCommit { id: 401, text } => {
                        quick_network_snapshot()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .wifi_hidden_ssid_value = text;
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::Update => {
                        LiveOutcome::Update(self.build_quick_network_spec(is_dark, focus, false))
                    }
                    LiveEvent::Closing => {
                        quick_network_snapshot()
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .collapse_wifi();
                        LiveOutcome::Close
                    }
                    _ => LiveOutcome::Close,
                });
                return false;
            }
            "quicksettings" => {
                #[derive(Clone, Copy, PartialEq, Eq)]
                enum QsView {
                    Home,
                    Wifi,
                    Bluetooth,
                    Audio,
                }
                let update = flyout::LiveUpdateHandle::new();
                flyout::set_next_live_update_handle(Some(update.clone()));
                let brightness_update = update.clone();
                self.brightness.refresh_async(
                    false,
                    Some(std::sync::Arc::new(move || {
                        brightness_update.notify();
                    })),
                );
                let build_qs_home = |runtime: &Self, qs_settings: &DockSettings| {
                    let mic_muted = telemetry::audio_snapshot(telemetry::AudioFetch::Detail, None)
                        .mic
                        .is_some_and(|(_, muted)| muted);
                    quick_settings_panel(runtime, qs_settings, is_dark, mic_muted)
                };
                let mut mode = QsView::Home;
                let mut audio_picker: Option<bool> = None;
                let init = build_qs_home(self, settings);
                let qs_options = options.with_wheel_any_slider(0.05).with_background_events();
                let connect_update = update.clone();
                let build_for_mode =
                    |runtime: &Self,
                     qs_settings: &DockSettings,
                     current_mode: QsView,
                     picker: Option<bool>| match current_mode {
                        QsView::Home => build_qs_home(runtime, qs_settings),
                        QsView::Wifi => runtime.build_quick_network_spec(
                            is_dark,
                            NetworkPickerFocus::Wifi,
                            true,
                        ),
                        QsView::Bluetooth => runtime.build_quick_network_spec(
                            is_dark,
                            NetworkPickerFocus::Bluetooth,
                            true,
                        ),
                        QsView::Audio => {
                            runtime.build_audio_mixer_spec_with_picker(is_dark, picker)
                        }
                    };
                flyout::show_flyout_live_with_options(
                    "quicksettings",
                    owner_hwnd,
                    is_dark,
                    anchor_x,
                    anchor_y,
                    init,
                    border,
                    qs_options,
                    |ev| match (mode, ev) {
                        (_, LiveEvent::Background) => {
                            self.background_refresh(background_id, settings, is_dark, refresh_all);
                            LiveOutcome::Unchanged
                        }
                        (_, LiveEvent::Update) => {
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (_, LiveEvent::Closing) => {
                            quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .collapse_wifi();
                            LiveOutcome::Close
                        }
                        // Home view actions
                        (QsView::Home, LiveEvent::Click(100)) => {
                            self.toggle_radio("wifi");
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        (QsView::Home, LiveEvent::Click(101)) => {
                            self.toggle_radio("bluetooth");
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        (QsView::Home, LiveEvent::Click(150)) => {
                            mode = QsView::Wifi;
                            let bt_live = self.bt_battery.lock().map_or_else(
                                |p| p.into_inner().devices.clone(),
                                |c| c.devices.clone(),
                            );
                            start_quick_network_scan(
                                connect_update.clone(),
                                self.wifi_on,
                                self.bluetooth_on,
                                bt_live,
                            );
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Home, LiveEvent::Click(151)) => {
                            mode = QsView::Bluetooth;
                            let bt_live = self.bt_battery.lock().map_or_else(
                                |p| p.into_inner().devices.clone(),
                                |c| c.devices.clone(),
                            );
                            start_quick_network_scan(
                                connect_update.clone(),
                                self.wifi_on,
                                self.bluetooth_on,
                                bt_live,
                            );
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Home, LiveEvent::Click(30)) => {
                            mode = QsView::Audio;
                            load_mixer_icons(connect_update.clone());
                            audio_picker = None;
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Home, LiveEvent::Slider { id: 10, ratio }) => {
                            let snap = self.brightness.snapshot();
                            if let Some(mon) = snap
                                .monitors
                                .iter()
                                .find(|m| m.is_primary && m.is_supported())
                                .or_else(|| snap.monitors.iter().find(|m| m.is_supported()))
                            {
                                let level = (ratio.clamp(0.0, 1.0) * 100.0).round() as u8;
                                let _ = self.brightness.set_monitor_brightness(
                                    &mon.id,
                                    level,
                                    settings.brightness_unison(),
                                );
                            }
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        (QsView::Home, LiveEvent::SliderEnd { id: 10 }) => LiveOutcome::KeepOpen,
                        (
                            QsView::Home,
                            LiveEvent::Wheel {
                                id: 10,
                                step,
                                delta,
                            },
                        ) => {
                            let snap = self.brightness.snapshot();
                            if let Some(mon) = snap
                                .monitors
                                .iter()
                                .find(|m| m.is_primary && m.is_supported())
                                .or_else(|| snap.monitors.iter().find(|m| m.is_supported()))
                                && let Some(next) = opentaskbar_ui::flyout::wheel_next_ratio(
                                    f32::from(mon.level) / 100.0,
                                    step,
                                    delta,
                                )
                            {
                                let _ = self.brightness.set_monitor_brightness(
                                    &mon.id,
                                    (next * 100.0).round() as u8,
                                    settings.brightness_unison(),
                                );
                            }
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        (QsView::Home, LiveEvent::Click(102)) => {
                            if telemetry::toggle_night_light() {
                                self.night_light_on =
                                    telemetry::read_night_light().unwrap_or(!self.night_light_on);
                                self.last_night_light_check = Some(Instant::now());
                            } else {
                                pins::launch("ms-settings:nightlight".to_owned());
                            }
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        (QsView::Home, LiveEvent::Click(120)) => {
                            telemetry::toggle_mic_mute();
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        (QsView::Home, LiveEvent::Click(id @ 103..=116)) => {
                            pins::launch(shortcut_uri(id).to_owned());
                            LiveOutcome::Close
                        }
                        (
                            QsView::Home,
                            LiveEvent::TextCommit {
                                id: super::shutdown_timer::SHUTDOWN_TIME_ID,
                                text,
                            },
                        ) => {
                            self.shutdown_timer.commit_time(&text);
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        (QsView::Home, LiveEvent::Click(id))
                            if super::shutdown_timer::SHUTDOWN_IDS.contains(&id) =>
                        {
                            self.shutdown_timer.click(
                                id,
                                telemetry::local_seconds_of_day(),
                                Instant::now(),
                                super::shutdown_timer::run_shutdown_exe,
                            );
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        // Wi-Fi / Bluetooth detail view actions
                        (QsView::Wifi | QsView::Bluetooth, LiveEvent::Click(10)) => {
                            mode = QsView::Home;
                            LiveOutcome::Update(build_qs_home(self, settings))
                        }
                        (QsView::Wifi, LiveEvent::Click(1)) => {
                            self.toggle_radio("wifi");
                            if let Ok(mut state) = quick_network_snapshot().lock() {
                                next_quick_wifi_request();
                                state.wifi_status = None;
                                state.collapse_wifi();
                            }
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Bluetooth, LiveEvent::Click(2)) => {
                            self.toggle_radio("bluetooth");
                            if let Ok(mut state) = quick_network_snapshot().lock() {
                                state.expanded_bluetooth = None;
                            }
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Wifi, LiveEvent::Click(id @ 100..=199)) => {
                            quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .toggle_wifi_row((id - 100) as usize);
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Bluetooth, LiveEvent::Click(id @ 200..=299)) => {
                            let mut state = quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if let Some(peer) = state.bluetooth.get((id - 200) as usize) {
                                let name = peer.name.clone();
                                state.expanded_bluetooth =
                                    if state.expanded_bluetooth.as_deref() == Some(name.as_str()) {
                                        None
                                    } else {
                                        Some(name)
                                    };
                            }
                            drop(state);
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Wifi, LiveEvent::Click(WIFI_REFRESH)) => {
                            self.retry_empty_wifi_scan(&connect_update);
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Wifi | QsView::Bluetooth, LiveEvent::Click(300)) => {
                            pins::launch("ms-settings:network".to_owned());
                            LiveOutcome::Close
                        }
                        (QsView::Wifi | QsView::Bluetooth, LiveEvent::Click(301)) => {
                            pins::launch("ms-settings:privacy-location".to_owned());
                            LiveOutcome::Close
                        }
                        (QsView::Wifi | QsView::Bluetooth, LiveEvent::Click(302)) => {
                            pins::launch("ms-settings:bluetooth".to_owned());
                            LiveOutcome::Close
                        }
                        (QsView::Wifi, LiveEvent::Click(303)) => {
                            quick_wifi_connect_clicked(
                                &connect_update,
                                (self.wifi_on, self.bluetooth_on),
                            );
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Wifi | QsView::Bluetooth, LiveEvent::Click(304)) => {
                            if let Ok(mut state) = quick_network_snapshot().lock() {
                                state.expanded_bluetooth = None;
                                state.collapse_wifi();
                            }
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Wifi, LiveEvent::Click(305)) => {
                            start_quick_wifi_disconnect(
                                connect_update.clone(),
                                (self.wifi_on, self.bluetooth_on),
                            );
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Wifi, LiveEvent::TextCommit { id: 400, text }) => {
                            quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .wifi_password_value = text.into();
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        (QsView::Wifi, LiveEvent::TextCommit { id: 401, text }) => {
                            quick_network_snapshot()
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .wifi_hidden_ssid_value = text;
                            LiveOutcome::Update(build_for_mode(self, settings, mode, audio_picker))
                        }
                        // Audio view actions
                        (QsView::Audio, LiveEvent::Click(1)) => {
                            toggle_audio_mute();
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::Slider { id: 2, ratio }) => {
                            let pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u32;
                            self.audio_vol = pct;
                            self.audio_muted = if pct > 0 { false } else { self.audio_muted };
                            telemetry::note_audio_volume_optimistic(pct);
                            enqueue_audio_write(AudioWriteOp::Master(pct));
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::SliderEnd { id: 2 }) => {
                            play_volume_feedback();
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::Click(3)) => {
                            telemetry::toggle_mic_mute();
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::Slider { id: 4, ratio }) => {
                            let pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u32;
                            telemetry::note_mic_volume_optimistic(pct);
                            enqueue_audio_write(AudioWriteOp::Mic(pct));
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::Wheel { id, step, delta }) => {
                            if id == 2 {
                                let (volume, _) = telemetry::audio_snapshot_peek().audio;
                                if let Some(next) = opentaskbar_ui::flyout::wheel_next_ratio(
                                    volume as f32 / 100.0,
                                    step,
                                    delta,
                                ) {
                                    let pct = (next.clamp(0.0, 1.0) * 100.0).round() as u32;
                                    self.audio_vol = pct;
                                    enqueue_audio_write(AudioWriteOp::Master(pct));
                                }
                            } else if id == 4 {
                                if let Some((volume, _)) = telemetry::audio_snapshot_peek().mic
                                    && let Some(next) = opentaskbar_ui::flyout::wheel_next_ratio(
                                        volume as f32 / 100.0,
                                        step,
                                        delta,
                                    )
                                {
                                    enqueue_audio_write(AudioWriteOp::Mic(
                                        (next.clamp(0.0, 1.0) * 100.0).round() as u32,
                                    ));
                                }
                            } else if is_app_slider(id, 101..200) {
                                let idx = ((id - 101) / 2) as usize;
                                let audio =
                                    telemetry::audio_snapshot(telemetry::AudioFetch::Full, None);
                                if let Some(session) = audio.sessions.get(idx)
                                    && let Some(next) = opentaskbar_ui::flyout::wheel_next_ratio(
                                        session.volume as f32 / 100.0,
                                        step,
                                        delta,
                                    )
                                {
                                    enqueue_audio_write(AudioWriteOp::App {
                                        session_id: session.session_id.clone(),
                                        pct: (next.clamp(0.0, 1.0) * 100.0).round() as u32,
                                    });
                                }
                            }
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::Click(id @ (6 | 7))) => {
                            let input = id == 7;
                            audio_picker = if audio_picker == Some(input) {
                                None
                            } else {
                                Some(input)
                            };
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::Click(id))
                            if (100..200).contains(&id) && id % 2 == 0 =>
                        {
                            toggle_app_mute(((id - 100) / 2) as usize);
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::Slider { id, ratio })
                            if is_app_slider(id, 101..200) =>
                        {
                            set_app_vol(((id - 101) / 2) as usize, ratio);
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        (QsView::Audio, LiveEvent::SliderEnd { id })
                            if id == 4 || is_app_slider(id, 101..200) =>
                        {
                            telemetry::invalidate_audio_cache();
                            LiveOutcome::KeepOpen
                        }
                        (QsView::Audio, LiveEvent::Click(id @ 200..=399)) => {
                            let (devices, base) = if id < 300 {
                                (audio_output_devices(), 200)
                            } else {
                                (audio_input_devices(), 300)
                            };
                            if let Some((device_id, _)) = devices.get((id - base) as usize) {
                                opentaskbar_platform::core_audio::set_default_device(device_id);
                            }
                            audio_picker = None;
                            LiveOutcome::Update(
                                self.build_audio_mixer_spec_with_picker(is_dark, audio_picker),
                            )
                        }
                        _ => LiveOutcome::Close,
                    },
                );
                return false;
            }
            _ => {}
        }
        false
    }

    /// Pure in-memory Quick Settings flyout spec for Preview Studio.
    /// Does not query audio endpoints, start brightness refreshes, or call OS radio APIs.
    #[must_use]
    pub fn quick_settings_preview_spec(
        &self,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        quick_settings_panel(self, settings, is_dark, false)
    }
}

fn quick_settings_panel(
    runtime: &WidgetRuntime,
    qs_settings: &DockSettings,
    is_dark: bool,
    mic_muted: bool,
) -> FlyoutSpec {
    let blue = opentaskbar_design::active_palette(is_dark).widget_blue;
    let snap = runtime.brightness.snapshot();
    let primary_mon = snap
        .monitors
        .iter()
        .find(|m| m.is_primary && m.is_supported())
        .or_else(|| snap.monitors.iter().find(|m| m.is_supported()));
    let (br_enabled, br_level) = primary_mon.map_or((false, 100u8), |m| (true, m.level.min(100)));
    let mut blocks = vec![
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
                active: runtime.wifi_on,
            },
            QuickTile {
                id: 101,
                more_id: Some(151),
                glyph: 0xE702,
                label: Cow::Borrowed(loc::t(loc::Key::Bluetooth)),
                active: runtime.bluetooth_on,
            },
            QuickTile {
                id: 102,
                more_id: None,
                glyph: 0xE708,
                label: Cow::Borrowed(loc::t(loc::Key::NightLight)),
                active: runtime.night_light_on,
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
                active: qs_settings.focus_mode,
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
                active: mic_muted,
            },
        ]),
        FlyoutBlock::Spacer(12.0),
        FlyoutBlock::InlineSlider {
            id: 10,
            glyph: 0xE706,
            label: loc::t(loc::Key::QuickBrightness).to_owned(),
            value_text: if br_enabled {
                format_percent(u32::from(br_level))
            } else {
                "–".to_owned()
            },
            ratio: f32::from(br_level) / 100.0,
            enabled: br_enabled,
        },
        FlyoutBlock::Spacer(10.0),
        FlyoutBlock::FullWidthButton {
            id: 30,
            label: Cow::Borrowed(loc::t(loc::Key::QuickOpenAudioMixer)),
            primary: false,
        },
    ];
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
        atmosphere: None,
        title: Cow::Borrowed(""),
        subtitle: None,
        width_dips: 380.0,
        blocks,
    }
}

#[cfg(test)]
mod desktop_audit;

#[cfg(test)]
mod quick_wifi_tests {
    use super::*;
    use quick_network::{WifiConnectOutcome, WifiNetwork, WifiPassword, WifiSecurity, WifiSignIn};

    fn network(ssid: &str, sign_in: WifiSignIn) -> WifiNetwork {
        WifiNetwork {
            ssid: ssid.to_owned(),
            signal_bars: 3,
            secured: sign_in != WifiSignIn::Open,
            connected: false,
            hidden: ssid.is_empty(),
            band: None,
            security: WifiSecurity::Wpa2,
            sign_in,
        }
    }

    fn snapshot(networks: Vec<WifiNetwork>) -> QuickNetworkSnapshot {
        QuickNetworkSnapshot {
            wifi: networks,
            ..QuickNetworkSnapshot::default()
        }
    }

    #[test]
    fn refresh_is_available_only_for_an_empty_permitted_wifi_scan() {
        let mut runtime = WidgetRuntime {
            wifi_on: true,
            ..Default::default()
        };
        let has_refresh = |runtime: &WidgetRuntime, state: &QuickNetworkSnapshot| {
            runtime
                .network_picker_spec(state, true, NetworkPickerFocus::Wifi, false)
                .blocks
                .iter()
                .any(|block| {
                    matches!(
                        block,
                        FlyoutBlock::FullWidthButton {
                            id: WIFI_REFRESH,
                            ..
                        }
                    )
                })
        };
        let mut state = snapshot(vec![]);
        assert!(has_refresh(&runtime, &state));
        state.loading = true;
        assert!(!has_refresh(&runtime, &state));
        state.loading = false;
        state.wifi_access_denied = true;
        assert!(!has_refresh(&runtime, &state));
        state.wifi_access_denied = false;
        runtime.wifi_on = false;
        assert!(!has_refresh(&runtime, &state));
    }

    #[test]
    fn joined_network_is_shown_connected_when_the_scan_lags() {
        let mut networks = vec![
            network("Old", WifiSignIn::Saved),
            network("Home", WifiSignIn::Saved),
            network("", WifiSignIn::Password),
        ];
        networks[0].connected = true;
        // A network that is not listed changes nothing.
        mark_joined(&mut networks, "Attic");
        mark_joined(&mut networks, "");
        assert!(networks[0].connected);
        mark_joined(&mut networks, "Home");
        let connected: Vec<bool> = networks.iter().map(|network| network.connected).collect();
        assert_eq!(connected, [false, true, false]);
    }

    #[test]
    fn connect_is_never_a_silent_no_op_on_an_open_row() {
        // Regression: a secured row without a typed password did nothing at all,
        // which also blocked networks saved on this PC.
        assert_eq!(
            quick_wifi_click(Some("Home"), ""),
            QuickWifiClick::Connect {
                ssid: "Home",
                hidden: false
            }
        );
        assert_eq!(
            quick_wifi_click(Some(""), "Attic"),
            QuickWifiClick::Connect {
                ssid: "Attic",
                hidden: true
            }
        );
        assert_eq!(
            quick_wifi_click(Some(""), " "),
            QuickWifiClick::NameRequired
        );
        assert_eq!(quick_wifi_click(None, "Attic"), QuickWifiClick::Nothing);
    }

    #[test]
    fn prompt_opens_only_where_something_must_be_typed() {
        let mut state = snapshot(vec![
            network("Home", WifiSignIn::Saved),
            network("Cafe", WifiSignIn::Open),
            network("Office", WifiSignIn::Enterprise),
            network("Guest", WifiSignIn::Password),
            network("", WifiSignIn::Open),
        ]);
        for (index, target) in [None, None, None, Some("Guest"), Some("")]
            .into_iter()
            .enumerate()
        {
            state.toggle_wifi_row(index);
            assert_eq!(state.wifi_password_target.as_deref(), target);
            assert_eq!(
                state.expanded_wifi.as_deref(),
                Some(state.wifi[index].ssid.as_str())
            );
        }
        // The second click closes the row; an outdated index changes nothing.
        state.toggle_wifi_row(4);
        assert_eq!(state.expanded_wifi, None);
        state.toggle_wifi_row(9);
        assert_eq!(state.expanded_wifi, None);
    }

    #[test]
    fn closing_wipes_typed_text_but_keeps_a_running_join_visible() {
        let mut state = snapshot(vec![network("Guest", WifiSignIn::Password)]);
        state.toggle_wifi_row(0);
        state.wifi_password_value = WifiPassword::from("example-key".to_owned());
        state.wifi_status = Some(QuickWifiStatus {
            row: "Guest".to_owned(),
            text: loc::Key::EmailConnecting,
        });
        state.collapse_wifi();
        assert!(state.wifi_password_value.is_empty());
        assert_eq!(state.wifi_password_target, None);
        assert!(state.wifi_status.is_some());

        state.wifi_status = Some(QuickWifiStatus {
            row: "Guest".to_owned(),
            text: loc::Key::QuickWiFiWrongPassword,
        });
        state.collapse_wifi();
        assert!(state.wifi_status.is_none());
    }

    #[test]
    fn failed_join_reopens_its_prompt_without_stealing_another_row() {
        let mut state = snapshot(vec![
            network("Guest", WifiSignIn::Password),
            network("Home", WifiSignIn::Password),
        ]);
        let typed = || WifiPassword::from("example-key".to_owned());
        state.reopen_wifi_prompt("Guest".to_owned(), typed(), None);
        assert_eq!(state.wifi_password_target.as_deref(), Some("Guest"));
        assert_eq!(state.wifi_password_value.as_str(), "example-key");

        state.collapse_wifi();
        state.toggle_wifi_row(1);
        state.reopen_wifi_prompt("Guest".to_owned(), typed(), None);
        assert_eq!(state.wifi_password_target.as_deref(), Some("Home"));
        assert!(state.wifi_password_value.is_empty());
    }

    #[test]
    fn every_failure_is_explained_and_only_dead_ends_leave_the_picker() {
        for typed in [false, true] {
            for outcome in [
                WifiConnectOutcome::WrongPassword,
                WifiConnectOutcome::PasswordRequired,
                WifiConnectOutcome::NotFound,
                WifiConnectOutcome::TimedOut,
                WifiConnectOutcome::LocationDenied,
                WifiConnectOutcome::Blocked,
                WifiConnectOutcome::Unsupported,
                WifiConnectOutcome::Unavailable,
                WifiConnectOutcome::Failed,
            ] {
                let feedback = quick_wifi_feedback(outcome, typed);
                assert!(feedback.text.is_some(), "{outcome:?}");
                assert!(!(feedback.prompt && feedback.system_picker), "{outcome:?}");
            }
            assert!(quick_wifi_feedback(WifiConnectOutcome::PasswordRequired, typed).prompt);
            for outcome in [
                WifiConnectOutcome::Connected,
                WifiConnectOutcome::Superseded,
            ] {
                assert_eq!(quick_wifi_feedback(outcome, typed).text, None);
            }
        }
        assert!(quick_wifi_feedback(WifiConnectOutcome::Failed, true).prompt);
        assert!(quick_wifi_feedback(WifiConnectOutcome::Failed, false).system_picker);
        assert!(!quick_wifi_feedback(WifiConnectOutcome::NotFound, false).system_picker);
    }

    #[test]
    fn empty_scan_does_not_erase_the_list_unless_it_explains_itself() {
        let scan = |access| quick_network::WifiScan {
            access,
            networks: Vec::new(),
        };
        let mut state = snapshot(vec![network("Home", WifiSignIn::Saved)]);
        state.store_wifi_scan(scan(quick_network::WifiAccess::Allowed), (true, false));
        assert_eq!(state.wifi.len(), 1);
        state.store_wifi_scan(scan(quick_network::WifiAccess::Denied), (true, false));
        assert!(state.wifi.is_empty() && state.wifi_access_denied);
    }
}

#[cfg(test)]
mod quick_bluetooth_tests {
    use super::*;

    fn peer(name: &str, instance_id: &str) -> quick_network::BluetoothPeer {
        quick_network::BluetoothPeer {
            name: name.to_owned(),
            instance_id: instance_id.to_owned(),
            connected: false,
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

    #[test]
    fn flyout_route_skips_or_redirects_unconfigured_and_unavailable_widgets() {
        let mut settings = DockSettings::default();

        // 1. Screenshot always triggers direct capture, never a flyout.
        assert_eq!(
            resolve_widget_flyout_route("screenshot", &settings),
            WidgetFlyoutRoute::DirectScreenshot
        );
        assert!(!widget_has_flyout("screenshot"));

        // Social & stream widgets open settings when unconfigured.
        assert_eq!(
            resolve_widget_flyout_route("social_instagram", &settings),
            WidgetFlyoutRoute::OpenSettings("social_instagram")
        );
        assert_eq!(
            resolve_widget_flyout_route("social_x", &settings),
            WidgetFlyoutRoute::OpenSettings("social_x")
        );
        assert_eq!(
            resolve_widget_flyout_route("social_youtube", &settings),
            WidgetFlyoutRoute::OpenSettings("social_youtube")
        );
        assert_eq!(
            resolve_widget_flyout_route("twitch", &settings),
            WidgetFlyoutRoute::OpenSettings("twitch")
        );
        assert_eq!(
            resolve_widget_flyout_route("kick", &settings),
            WidgetFlyoutRoute::OpenSettings("kick")
        );

        // Once configured, all 5 open their flyouts normally.
        settings.social_instagram_handle = "@opentaskbar".to_owned();
        settings.social_x_handle = "@opentaskbar".to_owned();
        settings.youtube_channel_id = "@opentaskbar".to_owned();
        settings.extra.insert(
            TWITCH_CHANNELS_SETTING.to_owned(),
            serde_json::json!(["elraenn"]),
        );
        settings.extra.insert(
            KICK_CHANNELS_SETTING.to_owned(),
            serde_json::json!(["elraenn"]),
        );

        for id in [
            "social_instagram",
            "social_x",
            "social_youtube",
            "twitch",
            "kick",
        ] {
            assert_eq!(
                resolve_widget_flyout_route(id, &settings),
                WidgetFlyoutRoute::OpenFlyout,
                "configured {id} should open its flyout"
            );
        }
    }

    #[test]
    fn battery_preview_states_cover_all_8_required_modes_and_island_saver_label() {
        let settings = DockSettings::default();
        let mut runtime = WidgetRuntime::for_preview(&settings);
        // Default isolated preview runtime stays fail-closed AC (no host probe).
        assert!(!runtime.battery_info().has_battery);
        assert_eq!(BatteryPreviewState::ALL.len(), 8);
        for state in BatteryPreviewState::ALL {
            let info = state.to_battery_info();
            runtime.set_preview_battery(Some(info));
            let chip = runtime.original_chip_spec("battery", &settings, true);
            match state {
                BatteryPreviewState::Ac => {
                    assert!(matches!(
                        chip,
                        WidgetChipSpec::BatteryLiquid { present: false, .. }
                    ));
                }
                _ => {
                    assert!(matches!(
                        chip,
                        WidgetChipSpec::BatteryLiquid {
                            present: true,
                            percent,
                            charging,
                            ..
                        } if percent == info.percent && charging == info.charging
                    ));
                }
            }
            let detail = runtime.island_detail_spec("battery", &settings);
            if state == BatteryPreviewState::Saver {
                assert_eq!(detail.subtitle, loc::t(loc::Key::BatterySaver));
            }
        }
    }
}
