//! N1: system HUD (volume, brightness, Caps/Num Lock, keyboard layout, power, network,
//! Bluetooth) change detection for the Dynamic Island.
//!
//! Design rules:
//! - No global keyboard hooks. [`HudMonitor::poll`] is driven by the existing UI timer and
//!   only samples the HUD kinds the user enabled; every probe it runs inline is a cheap
//!   value query, so a poll stays in the tens of microseconds.
//! - DDC/CI brightness (`GetMonitorBrightness`, 40-200 ms on external monitors) never runs
//!   on the UI thread: a single lazily spawned worker answers at most one request at a time
//!   (`AtomicBool` in-flight guard) and publishes the result through atomics. The network
//!   sampler (`GetIfTable2`) shares that worker, which serves network requests first.
//! - With every HUD disabled `poll` returns `None` after a handful of settings lookups and
//!   drops all cached baselines, so a disabled feature keeps no state alive.
//! - The first sample of each kind only seeds a baseline; nothing is emitted at startup or
//!   right after a kind is switched on.
//! - Expensive probes are throttled: brightness (DDC/CI) keeps a fast 2.5 s cadence only
//!   for a short window after a change and backs off to 30 s otherwise (60 s back-off on
//!   monitors that do not answer); network interfaces are probed on `NotifyIpInterfaceChange`
//!   events with a 30 s safety-net poll (2 s while notifications are unavailable).
//!
//! The flags come from the typed `DockSettings::hud_*_enabled` accessors through
//! [`HudFlags::from_settings`]; callers that already have flags use
//! [`HudMonitor::poll_with_flags`].
#![allow(clippy::borrow_as_ptr)]
#![allow(
    clippy::checked_conversions,
    clippy::duration_suboptimal_units,
    clippy::option_option,
    clippy::redundant_closure_for_method_calls,
    clippy::struct_excessive_bools
)]

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use opentaskbar_core::settings::DockSettings;

/// Brightness is read over DDC/CI, which is slow; never request it more often than this
/// while a change is recent.
const BRIGHTNESS_POLL_INTERVAL: Duration = Duration::from_millis(2500);
/// Idle cadence: a DDC/CI transaction keeps the monitor MCU busy and an external
/// brightness change is not urgent, so probe rarely when nothing changed recently.
const BRIGHTNESS_IDLE_INTERVAL: Duration = Duration::from_secs(30);
/// How long the fast brightness cadence holds after a detected change.
const BRIGHTNESS_ACTIVE_HOLD: Duration = Duration::from_secs(30);
/// Back-off after a monitor fails to report brightness (internal panels, no DDC/CI).
const BRIGHTNESS_FAILURE_BACKOFF: Duration = Duration::from_secs(60);
/// `GetIfTable2` allocates a table per call; keep it off the hot path.
const NETWORK_POLL_INTERVAL: Duration = Duration::from_millis(2000);
/// Safety-net network poll while interface-change notifications are registered.
const NETWORK_FALLBACK_INTERVAL: Duration = Duration::from_secs(30);
/// Events produced in one tick are shown one after another; anything beyond this is dropped.
const MAX_PENDING_EVENTS: usize = 4;
/// Upper bound on tracked Bluetooth device keys.
const MAX_BT_KEYS: usize = 32;
/// Upper bound on any user-visible text built from device or adapter names.
const MAX_LABEL_CHARS: usize = 48;
/// Default on-screen time for a HUD.
const DEFAULT_DURATION_MS: u32 = 1600;

const ACCENT_GREEN: (u8, u8, u8) = (52, 199, 89);
const ACCENT_AMBER: (u8, u8, u8) = (255, 159, 10);
const ACCENT_RED: (u8, u8, u8) = (255, 69, 58);
const ACCENT_BLUE: (u8, u8, u8) = (10, 132, 255);

// Segoe Fluent Icons / Segoe MDL2 Assets glyphs.
const ICON_VOLUME_MUTE: &str = "\u{E74F}";
const ICON_VOLUME_LOW: &str = "\u{E993}";
const ICON_VOLUME_MID: &str = "\u{E994}";
const ICON_VOLUME_HIGH: &str = "\u{E995}";
const ICON_BRIGHTNESS: &str = "\u{E706}";
const ICON_KEYBOARD: &str = "\u{E765}";
const ICON_LANGUAGE: &str = "\u{E774}";
const ICON_BATTERY_CHARGING: &str = "\u{EBB5}";
const ICON_BATTERY: &str = "\u{EBAA}";
const ICON_WIFI: &str = "\u{E701}";
const ICON_ETHERNET: &str = "\u{E839}";
const ICON_NETWORK_OFF: &str = "\u{F384}";
const ICON_BLUETOOTH: &str = "\u{E702}";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudKind {
    Volume,
    Brightness,
    CapsLock,
    KeyboardLayout,
    Power,
    Network,
    Bluetooth,
    Custom,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HudEvent {
    pub kind: HudKind,
    pub icon: &'static str,
    pub title: String,
    pub subtitle: String,
    /// `0.0..=1.0` for level HUDs (volume, brightness, battery).
    pub progress: Option<f32>,
    pub accent_rgb: Option<(u8, u8, u8)>,
    pub duration_ms: u32,
}

/// Which HUD kinds the user enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HudFlags {
    pub volume: bool,
    pub brightness: bool,
    pub capslock: bool,
    pub keyboard_lang: bool,
    pub power: bool,
    pub network: bool,
    pub bluetooth: bool,
}

impl HudFlags {
    pub const ALL: Self = Self {
        volume: true,
        brightness: true,
        capslock: true,
        keyboard_lang: true,
        power: true,
        network: true,
        bluetooth: true,
    };

    /// Reads the typed `hud_*_enabled` settings accessors.
    pub fn from_settings(settings: &DockSettings) -> Self {
        Self {
            volume: settings.hud_volume_enabled(),
            brightness: settings.hud_brightness_enabled(),
            capslock: settings.hud_capslock_enabled(),
            keyboard_lang: settings.hud_keyboard_lang_enabled(),
            power: settings.hud_power_enabled(),
            network: settings.hud_network_enabled(),
            bluetooth: settings.hud_bluetooth_enabled(),
        }
    }

    pub fn any(&self) -> bool {
        self.volume
            || self.brightness
            || self.capslock
            || self.keyboard_lang
            || self.power
            || self.network
            || self.bluetooth
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KeyboardSample {
    hkl: isize,
    foreground: isize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PowerSample {
    ac_online: bool,
    battery_pct: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NetworkSample {
    connected: bool,
    wireless: bool,
    name: String,
}

/// One tick's worth of raw readings; `None` means "not sampled this tick".
#[derive(Debug, Clone, Default)]
struct HudSample<'a> {
    volume: Option<(u8, bool)>,
    brightness: Option<u8>,
    capslock: Option<bool>,
    numlock: Option<bool>,
    keyboard: Option<KeyboardSample>,
    power: Option<PowerSample>,
    network: Option<NetworkSample>,
    bluetooth: Option<&'a [(String, u8)]>,
}

#[derive(Debug, Default)]
pub struct HudMonitor {
    last_volume: Option<(u8, bool)>,
    last_brightness: Option<u8>,
    last_capslock: Option<bool>,
    last_numlock: Option<bool>,
    last_hkl: Option<isize>,
    last_foreground: Option<isize>,
    last_ac_online: Option<bool>,
    last_wifi_connected: Option<bool>,
    last_network_name: String,
    last_bt_keys: HashSet<String>,
    /// Reused scratch set for `bluetooth_delta`: cleared and refilled in place instead
    /// of allocating a fresh `HashSet<String>` on every poll tick.
    bt_current_keys: HashSet<String>,
    bt_seeded: bool,
    last_brightness_poll: Option<Instant>,
    brightness_backoff_until: Option<Instant>,
    /// Until when the DDC/CI probe keeps its fast cadence after a detected change.
    brightness_fast_until: Option<Instant>,
    /// Generation of the last brightness probe result consumed by this monitor.
    brightness_seen_generation: u32,
    last_network_poll: Option<Instant>,
    /// Whether IP Helper interface-change notifications drive the network probe.
    network_notified: bool,
    /// Last interface-change counter consumed by this monitor.
    network_change_seen: u32,
    /// Generation of the last network probe result consumed by this monitor.
    network_seen_generation: u32,
    pending: VecDeque<HudEvent>,
    active: bool,
}

impl HudMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Samples every enabled HUD kind and returns at most one event per call.
    ///
    /// `volume_pct` is `(percent, muted)` from the audio widget; `bt_devices` is
    /// `(device name, battery %)` for currently connected Bluetooth devices. System HUDs
    /// stay on screen for the user's `HudDurationMs`.
    pub fn poll(
        &mut self,
        settings: &DockSettings,
        volume_pct: Option<(u8, bool)>,
        bt_devices: &[(String, u8)],
    ) -> Option<HudEvent> {
        let mut event =
            self.poll_with_flags(HudFlags::from_settings(settings), volume_pct, bt_devices)?;
        if event.kind != HudKind::Custom {
            event.duration_ms = settings.hud_duration_ms();
        }
        Some(event)
    }

    /// Same as [`Self::poll`] with explicit flags.
    pub fn poll_with_flags(
        &mut self,
        flags: HudFlags,
        volume_pct: Option<(u8, bool)>,
        bt_devices: &[(String, u8)],
    ) -> Option<HudEvent> {
        if !flags.any() {
            if self.active {
                *self = Self::default();
            }
            return None;
        }
        self.active = true;
        let now = Instant::now();
        let sample = self.sample(flags, volume_pct, bt_devices, now);
        self.evaluate(flags, sample)
    }

    /// Drops every baseline so the next poll re-seeds silently (e.g. after resume).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn sample<'a>(
        &mut self,
        flags: HudFlags,
        volume_pct: Option<(u8, bool)>,
        bt_devices: &'a [(String, u8)],
        now: Instant,
    ) -> HudSample<'a> {
        let mut sample = HudSample {
            volume: volume_pct.filter(|_| flags.volume),
            bluetooth: flags.bluetooth.then_some(bt_devices),
            ..HudSample::default()
        };
        if flags.capslock {
            sample.capslock = Some(win::toggle_state(win::VK_CAPS_LOCK));
            sample.numlock = Some(win::toggle_state(win::VK_NUM_LOCK));
        }
        if flags.keyboard_lang {
            sample.keyboard = win::keyboard_sample();
        }
        if flags.power {
            sample.power = win::power_sample();
        }
        if flags.network {
            if self.last_network_poll.is_none() {
                // Fresh baseline: never consume a cached sample from before (re-)enabling.
                self.network_seen_generation = probe::network_generation();
                self.network_change_seen = probe::change_count();
                self.network_notified = probe::register();
            }
            // Consume a finished probe first: a lock + clone, never `GetIfTable2` on this thread.
            if let Some(result) = probe::take_network(&mut self.network_seen_generation) {
                sample.network = result;
            }
            let changes = probe::change_count();
            let changed = changes != self.network_change_seen;
            self.network_change_seen = changes;
            let interval = if self.network_notified {
                NETWORK_FALLBACK_INTERVAL
            } else {
                NETWORK_POLL_INTERVAL
            };
            if changed || is_due(self.last_network_poll, interval, now) {
                self.last_network_poll = Some(now);
                probe::request_network();
            }
        }
        if flags.brightness {
            // Consume a finished probe first: two atomic loads, never DDC/CI on this thread.
            match probe::take_brightness(&mut self.brightness_seen_generation) {
                Some(Some(pct)) => {
                    sample.brightness = Some(pct);
                    // Follow-up probes stay fast for a while after a real change.
                    if self
                        .last_brightness
                        .is_some_and(|last| last != pct.min(100))
                    {
                        self.brightness_fast_until = Some(now + BRIGHTNESS_ACTIVE_HOLD);
                    }
                }
                Some(None) => {
                    self.brightness_backoff_until = Some(now + BRIGHTNESS_FAILURE_BACKOFF);
                }
                None => {}
            }
            let interval = brightness_probe_interval(now, self.brightness_fast_until);
            if is_due(self.last_brightness_poll, interval, now)
                && self
                    .brightness_backoff_until
                    .is_none_or(|until| now >= until)
            {
                self.last_brightness_poll = Some(now);
                probe::request_brightness();
            }
        }
        sample
    }

    fn evaluate(&mut self, flags: HudFlags, sample: HudSample<'_>) -> Option<HudEvent> {
        let mut events: Vec<HudEvent> = Vec::new();

        if flags.capslock {
            if let Some(on) = sample.capslock
                && delta(&mut self.last_capslock, on)
            {
                events.push(lock_event(true, on));
            }
            if let Some(on) = sample.numlock
                && delta(&mut self.last_numlock, on)
            {
                events.push(lock_event(false, on));
            }
        } else {
            self.last_capslock = None;
            self.last_numlock = None;
        }

        if flags.volume {
            if let Some((pct, muted)) = sample.volume {
                let value = (pct.min(100), muted);
                if delta(&mut self.last_volume, value) {
                    events.push(volume_event(value.0, value.1, DEFAULT_DURATION_MS));
                }
            }
        } else {
            self.last_volume = None;
        }

        if flags.keyboard_lang {
            if let Some(keyboard) = sample.keyboard {
                let same_window = self.last_foreground == Some(keyboard.foreground);
                self.last_foreground = Some(keyboard.foreground);
                // A foreground change with a per-app layout is not a user switch: re-seed.
                if delta(&mut self.last_hkl, keyboard.hkl) && same_window {
                    events.push(keyboard_event(keyboard.hkl));
                }
            }
        } else {
            self.last_hkl = None;
            self.last_foreground = None;
        }

        if flags.brightness {
            if let Some(pct) = sample.brightness
                && delta(&mut self.last_brightness, pct.min(100))
            {
                events.push(brightness_event(pct.min(100), DEFAULT_DURATION_MS));
            }
        } else {
            self.last_brightness = None;
            self.last_brightness_poll = None;
            self.brightness_backoff_until = None;
            self.brightness_fast_until = None;
            self.brightness_seen_generation = probe::brightness_generation();
        }

        if flags.bluetooth {
            if let Some(devices) = sample.bluetooth
                && let Some(event) = self.bluetooth_delta(devices)
            {
                events.push(event);
            }
        } else if self.bt_seeded || !self.last_bt_keys.is_empty() {
            self.last_bt_keys.clear();
            self.bt_current_keys.clear();
            self.bt_seeded = false;
        }

        if flags.power {
            if let Some(power) = sample.power
                && delta(&mut self.last_ac_online, power.ac_online)
            {
                events.push(power_event(power));
            }
        } else {
            self.last_ac_online = None;
        }

        if flags.network {
            if let Some(network) = sample.network {
                let previous_name = std::mem::take(&mut self.last_network_name);
                self.last_network_name = if network.connected {
                    network.name.clone()
                } else {
                    previous_name.clone()
                };
                if delta(&mut self.last_wifi_connected, network.connected) {
                    let name = if network.connected {
                        network.name.as_str()
                    } else {
                        previous_name.as_str()
                    };
                    events.push(network_event(network.connected, network.wireless, name));
                }
            }
        } else {
            self.last_wifi_connected = None;
            self.last_network_name = String::new();
            self.last_network_poll = None;
        }

        // Keep arrival order; once the queue is full newer events of the same burst are dropped.
        for event in events {
            if self.pending.len() >= MAX_PENDING_EVENTS {
                break;
            }
            self.pending.push_back(event);
        }
        self.pending.pop_front()
    }

    fn bluetooth_delta(&mut self, devices: &[(String, u8)]) -> Option<HudEvent> {
        // Fast path: an unchanged device list neither allocates nor rebuilds the
        // key sets (this runs on every poll tick while the Bluetooth HUD is on).
        let unchanged = self.bt_seeded
            && devices.len() == self.last_bt_keys.len()
            && devices.iter().all(|(name, _)| {
                let key = name.trim();
                !key.is_empty() && self.last_bt_keys.contains(key)
            });
        if unchanged {
            return None;
        }
        let mut current = std::mem::take(&mut self.bt_current_keys);
        current.clear();
        let mut newcomer: Option<(&str, u8)> = None;
        for (name, battery) in devices {
            let key = name.trim();
            if key.is_empty() || current.len() >= MAX_BT_KEYS {
                continue;
            }
            if current.insert(key.to_owned())
                && newcomer.is_none()
                && self.bt_seeded
                && !self.last_bt_keys.contains(key)
            {
                newcomer = Some((key, *battery));
            }
        }
        std::mem::swap(&mut self.last_bt_keys, &mut current);
        self.bt_current_keys = current;
        self.bt_seeded = true;
        newcomer.map(|(name, battery)| bluetooth_event(name, battery))
    }
}

/// Off-thread system probes shared by the brightness and network HUDs.
///
/// `GetMonitorBrightness` talks to the monitor over I2C (40-200 ms on external
/// displays) and `GetIfTable2` allocates and walks every interface, so neither runs
/// on the UI thread. One worker thread is spawned the first time either HUD is
/// polled and then blocks on a typed request queue (no CPU between requests); the
/// UI thread only performs atomic loads/stores and a non-blocking request.
///
/// Network requests are served before queued brightness requests, so a DDC/CI
/// probe can only delay a network sample by the one probe already in flight;
/// both results are consumed on the next HUD tick anyway.
mod probe {
    use std::ffi::c_void;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
    use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
    use std::time::Duration;

    use opentaskbar_core::threads::join_with_deadline;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE, NotifyIpInterfaceChange,
    };
    use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;

    use super::NetworkSample;

    /// The two slow probes that share one worker.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Request {
        Brightness,
        Network,
    }

    #[derive(Default)]
    struct Pending {
        brightness: bool,
        network: bool,
    }

    struct Queue {
        pending: Mutex<Pending>,
        wake: Condvar,
    }

    /// The worker only calls `GetMonitorBrightness`/`GetIfTable2` and stores the
    /// result: a 256 KiB stack is plenty and saves the three quarters of a MiB that
    /// Windows reserves per default-stack thread.
    const WORKER_STACK_BYTES: usize = 256 * 1024;

    /// `0..=100` = last brightness reading, `-1` = the last probe failed (no DDC/CI).
    static LAST_BRIGHTNESS: AtomicI32 = AtomicI32::new(-1);
    /// Bumped after every finished probe so each monitor consumes a result exactly once.
    static BRIGHTNESS_GENERATION: AtomicU32 = AtomicU32::new(0);
    static BRIGHTNESS_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

    static LATEST_NETWORK: Mutex<Option<NetworkSample>> = Mutex::new(None);
    static NETWORK_GENERATION: AtomicU32 = AtomicU32::new(0);
    static NETWORK_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
    /// Set at teardown; the shared worker exits after its current probe.
    static SHUTDOWN: AtomicBool = AtomicBool::new(false);

    /// The shared probe worker: its queue plus the join handle teardown takes.
    struct Worker {
        queue: Arc<Queue>,
        join: Mutex<Option<std::thread::JoinHandle<()>>>,
    }

    static WORKER: OnceLock<Option<Worker>> = OnceLock::new();

    /// Clears an in-flight flag on every exit path, including a panic in the probe.
    struct InFlight(&'static AtomicBool);

    impl Drop for InFlight {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }

    fn pending(queue: &Queue) -> MutexGuard<'_, Pending> {
        // A poisoned slot only ever holds plain booleans; reuse it.
        queue
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn latest_network() -> MutexGuard<'static, Option<NetworkSample>> {
        // A poisoned slot only ever holds a whole `Option<NetworkSample>`; reuse it.
        LATEST_NETWORK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The shared worker, spawned on first use. `None` when it could not be spawned.
    fn worker_handle() -> Option<&'static Worker> {
        WORKER
            .get_or_init(|| {
                let queue = Arc::new(Queue {
                    pending: Mutex::new(Pending::default()),
                    wake: Condvar::new(),
                });
                let worker_queue = Arc::clone(&queue);
                let join = std::thread::Builder::new()
                    .name("hud-probe".to_owned())
                    .stack_size(WORKER_STACK_BYTES)
                    .spawn(move || worker(worker_queue))
                    .ok()?;
                Some(Worker {
                    queue,
                    join: Mutex::new(Some(join)),
                })
            })
            .as_ref()
    }

    /// The shared request queue; `None` when the worker could not be spawned.
    fn queue() -> Option<&'static Arc<Queue>> {
        worker_handle().map(|worker| &worker.queue)
    }

    fn worker(queue: Arc<Queue>) {
        loop {
            let request = {
                let mut pending = queue
                    .pending
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                loop {
                    if SHUTDOWN.load(Ordering::Acquire) {
                        return;
                    }
                    // Network first: `GetIfTable2` is short, DDC/CI is not.
                    if pending.network {
                        pending.network = false;
                        break Request::Network;
                    }
                    if pending.brightness {
                        pending.brightness = false;
                        break Request::Brightness;
                    }
                    pending = match queue.wake.wait(pending) {
                        Ok(pending) => pending,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                }
            };
            match request {
                Request::Brightness => run_brightness(),
                Request::Network => run_network(),
            }
        }
    }

    fn run_brightness() {
        let _in_flight = InFlight(&BRIGHTNESS_IN_FLIGHT);
        let value = catch_unwind(AssertUnwindSafe(super::win::brightness_percent))
            .ok()
            .flatten()
            .map_or(-1, i32::from);
        LAST_BRIGHTNESS.store(value, Ordering::Release);
        BRIGHTNESS_GENERATION.fetch_add(1, Ordering::AcqRel);
    }

    fn run_network() {
        let _in_flight = InFlight(&NETWORK_IN_FLIGHT);
        let result = catch_unwind(AssertUnwindSafe(super::win::network_sample))
            .ok()
            .flatten();
        *latest_network() = result;
        NETWORK_GENERATION.fetch_add(1, Ordering::AcqRel);
    }

    /// Queues one probe unless one of the same kind is already running. Never blocks.
    fn request(kind: Request) {
        let in_flight = match kind {
            Request::Brightness => &BRIGHTNESS_IN_FLIGHT,
            Request::Network => &NETWORK_IN_FLIGHT,
        };
        if in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let Some(queue) = queue() else {
            in_flight.store(false, Ordering::Release);
            return;
        };
        {
            let mut pending = pending(queue);
            match kind {
                Request::Brightness => pending.brightness = true,
                Request::Network => pending.network = true,
            }
        }
        queue.wake.notify_one();
    }

    pub(super) fn request_brightness() {
        request(Request::Brightness);
    }

    /// Stops and joins the shared worker within `timeout`. Idempotent and a
    /// no-op when the worker never started.
    pub(super) fn shutdown(timeout: Duration) -> bool {
        SHUTDOWN.store(true, Ordering::Release);
        let Some(worker) = WORKER.get().and_then(Option::as_ref) else {
            return true;
        };
        // Wake the worker so it observes the flag even with an empty queue.
        worker.queue.wake.notify_all();
        let join = worker
            .join
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        join.is_none_or(|join| join_with_deadline(join, timeout))
    }

    pub(super) fn request_network() {
        request(Request::Network);
    }

    /// Generation of the newest finished brightness probe.
    pub(super) fn brightness_generation() -> u32 {
        BRIGHTNESS_GENERATION.load(Ordering::Acquire)
    }

    /// Returns the newest finished brightness probe (`Some(None)` = it failed)
    /// when `seen` is stale.
    pub(super) fn take_brightness(seen: &mut u32) -> Option<Option<u8>> {
        let generation = brightness_generation();
        if generation == *seen {
            return None;
        }
        *seen = generation;
        let value = LAST_BRIGHTNESS.load(Ordering::Acquire);
        Some(u8::try_from(value).ok().map(|pct| pct.min(100)))
    }

    /// Generation of the newest finished network probe.
    pub(super) fn network_generation() -> u32 {
        NETWORK_GENERATION.load(Ordering::Acquire)
    }

    /// Interface-change notifications since start. The system callback only bumps
    /// this; the UI thread turns it into a probe request.
    static CHANGES: AtomicU32 = AtomicU32::new(0);

    /// Registers `NotifyIpInterfaceChange` once per process. Returns whether the
    /// notifications are active; `false` keeps the fixed-interval polling fallback.
    /// The registration lives for the process lifetime (one handle, never cancelled):
    /// the callback only touches statics, so there is nothing to unregister.
    pub(super) fn register() -> bool {
        static REGISTERED: OnceLock<bool> = OnceLock::new();
        *REGISTERED.get_or_init(|| {
            let mut handle: HANDLE = std::ptr::null_mut();
            // SAFETY: static callback with no captured state; `handle` is a valid out slot.
            unsafe {
                NotifyIpInterfaceChange(
                    AF_UNSPEC,
                    Some(interface_changed),
                    std::ptr::null(),
                    false,
                    &mut handle,
                ) == 0
                    && !handle.is_null()
            }
        })
    }

    /// Number of interface-change notifications seen so far.
    pub(super) fn change_count() -> u32 {
        CHANGES.load(Ordering::Acquire)
    }

    /// `NotifyIpInterfaceChange` callback, run on a system thread: record the change
    /// only (no allocation, no locks, no probe).
    unsafe extern "system" fn interface_changed(
        _context: *const c_void,
        _row: *const MIB_IPINTERFACE_ROW,
        _kind: MIB_NOTIFICATION_TYPE,
    ) {
        CHANGES.fetch_add(1, Ordering::AcqRel);
    }

    /// Returns the newest finished network probe when `seen` is stale.
    pub(super) fn take_network(seen: &mut u32) -> Option<Option<NetworkSample>> {
        let generation = network_generation();
        if generation == *seen {
            return None;
        }
        *seen = generation;
        Some(latest_network().clone())
    }
}

/// Stops and joins the lazily started HUD probe workers (brightness and
/// network) within `timeout`. Idempotent; a worker that does not exit in time
/// is detached instead of delaying shutdown.
pub fn shutdown_hud_workers(timeout: std::time::Duration) -> bool {
    probe::shutdown(timeout)
}

/// Plain toast-style HUD for Smart OCR, screenshots, reminders and similar one-shot messages.
pub fn make_toast_hud(
    icon: &'static str,
    title: String,
    subtitle: String,
    duration_ms: u32,
) -> HudEvent {
    HudEvent {
        kind: HudKind::Custom,
        icon,
        title: truncate_chars(&title, 96),
        subtitle: truncate_chars(&subtitle, 160),
        progress: None,
        accent_rgb: None,
        duration_ms: duration_ms.clamp(500, 15_000),
    }
}

/// Seeds `slot` silently on first use; afterwards reports whether `value` differs.
fn delta<T: PartialEq + Copy>(slot: &mut Option<T>, value: T) -> bool {
    match slot.replace(value) {
        Some(previous) => previous != value,
        None => false,
    }
}

fn is_due(last: Option<Instant>, interval: Duration, now: Instant) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= interval)
}

/// Fast DDC/CI cadence for a short window after a change, the idle cadence otherwise.
fn brightness_probe_interval(now: Instant, fast_until: Option<Instant>) -> Duration {
    if fast_until.is_some_and(|until| now < until) {
        BRIGHTNESS_POLL_INTERVAL
    } else {
        BRIGHTNESS_IDLE_INTERVAL
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    let text = text.trim();
    if opentaskbar_core::text::grapheme_count(text) <= max {
        return text.to_owned();
    }
    let mut out =
        opentaskbar_core::text::truncate_graphemes(text, max.saturating_sub(1)).to_owned();
    out.push('\u{2026}');
    out
}

fn pct_progress(pct: u8) -> Option<f32> {
    Some(f32::from(pct.min(100)) / 100.0)
}

pub fn volume_event(pct: u8, muted: bool, duration_ms: u32) -> HudEvent {
    let (icon, title, progress) = if muted || pct == 0 {
        (
            ICON_VOLUME_MUTE,
            opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::AudioMuted).to_owned(),
            Some(0.0),
        )
    } else {
        let icon = match pct {
            0..=33 => ICON_VOLUME_LOW,
            34..=66 => ICON_VOLUME_MID,
            _ => ICON_VOLUME_HIGH,
        };
        (
            icon,
            opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::Volume).to_owned(),
            pct_progress(pct),
        )
    };
    HudEvent {
        kind: HudKind::Volume,
        icon,
        title,
        subtitle: opentaskbar_core::i18n::t(
            opentaskbar_core::i18n::Key::Percent.args(&[&pct.to_string()]),
        ),
        progress,
        accent_rgb: None,
        duration_ms,
    }
}

pub fn brightness_event(pct: u8, duration_ms: u32) -> HudEvent {
    HudEvent {
        kind: HudKind::Brightness,
        icon: ICON_BRIGHTNESS,
        title: opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::QuickBrightness).to_owned(),
        subtitle: opentaskbar_core::i18n::t(
            opentaskbar_core::i18n::Key::Percent.args(&[&pct.to_string()]),
        ),
        progress: pct_progress(pct),
        accent_rgb: None,
        duration_ms,
    }
}

fn lock_event(caps: bool, on: bool) -> HudEvent {
    let title = match (caps, on) {
        (true, true) => opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::HudCapsLockOn),
        (true, false) => opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::HudCapsLockOff),
        (false, true) => opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::HudNumLockOn),
        (false, false) => opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::HudNumLockOff),
    };
    HudEvent {
        kind: HudKind::CapsLock,
        icon: ICON_KEYBOARD,
        title: title.to_owned(),
        subtitle: String::new(),
        progress: None,
        accent_rgb: on.then_some(ACCENT_GREEN),
        duration_ms: 1200,
    }
}

fn keyboard_event(hkl: isize) -> HudEvent {
    let locale = win::locale_name_for_hkl(hkl);
    let tag = short_layout_tag(&locale);
    HudEvent {
        kind: HudKind::KeyboardLayout,
        icon: ICON_LANGUAGE,
        title: if tag.is_empty() {
            opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::WidgetKeyboardLayout).to_owned()
        } else {
            tag
        },
        subtitle: locale,
        progress: None,
        accent_rgb: Some(ACCENT_BLUE),
        duration_ms: 1200,
    }
}

/// `"tr-TR"` -> `"TR"`, `"en-US"` -> `"EN"`, `"zh-Hans-CN"` -> `"ZH"`.
fn short_layout_tag(locale: &str) -> String {
    locale
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(3)
        .collect::<String>()
        .to_ascii_uppercase()
}

fn power_event(power: PowerSample) -> HudEvent {
    let pct_text = power
        .battery_pct
        .map(|pct| {
            opentaskbar_core::i18n::t(
                opentaskbar_core::i18n::Key::Percent.args(&[&pct.to_string()]),
            )
        })
        .unwrap_or_default();
    let (icon, title, accent) = if power.ac_online {
        (
            ICON_BATTERY_CHARGING,
            opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::Charging).to_owned(),
            ACCENT_GREEN,
        )
    } else {
        (
            ICON_BATTERY,
            opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::WidgetDetailOnBattery)
                .to_owned(),
            ACCENT_AMBER,
        )
    };
    HudEvent {
        kind: HudKind::Power,
        icon,
        title,
        subtitle: pct_text,
        progress: power.battery_pct.and_then(pct_progress),
        accent_rgb: Some(accent),
        duration_ms: DEFAULT_DURATION_MS,
    }
}

fn network_event(connected: bool, wireless: bool, name: &str) -> HudEvent {
    let (icon, title, accent) = if connected {
        (
            if wireless { ICON_WIFI } else { ICON_ETHERNET },
            opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::BluetoothConnected).to_owned(),
            ACCENT_GREEN,
        )
    } else {
        (
            ICON_NETWORK_OFF,
            opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::BluetoothDisconnected)
                .to_owned(),
            ACCENT_RED,
        )
    };
    HudEvent {
        kind: HudKind::Network,
        icon,
        title,
        subtitle: truncate_chars(name, MAX_LABEL_CHARS),
        progress: None,
        accent_rgb: Some(accent),
        duration_ms: DEFAULT_DURATION_MS,
    }
}

fn bluetooth_event(name: &str, battery: u8) -> HudEvent {
    let connected = opentaskbar_core::i18n::t(opentaskbar_core::i18n::Key::BluetoothConnected);
    let known_battery = (1..=100).contains(&battery);
    HudEvent {
        kind: HudKind::Bluetooth,
        icon: ICON_BLUETOOTH,
        title: truncate_chars(name, MAX_LABEL_CHARS),
        subtitle: if known_battery {
            format!(
                "{connected} \u{00B7} {}",
                opentaskbar_core::i18n::t(
                    opentaskbar_core::i18n::Key::Percent.args(&[&battery.to_string()])
                )
            )
        } else {
            connected.to_owned()
        },
        progress: if known_battery {
            pct_progress(battery)
        } else {
            None
        },
        accent_rgb: Some(ACCENT_BLUE),
        duration_ms: DEFAULT_DURATION_MS,
    }
}

/// Raw Win32 probes. Every function is synchronous and leaks no handles; all are cheap except
/// [`win::brightness_percent`], which only runs on the brightness probe worker.
mod win {
    use std::ffi::{CStr, c_void};
    use std::mem::{offset_of, size_of};
    use std::ptr::NonNull;
    use std::sync::OnceLock;

    use super::{KeyboardSample, MAX_LABEL_CHARS, NetworkSample, PowerSample, truncate_chars};
    use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE, POINT};
    use windows_sys::Win32::Globalization::LCIDToLocaleName;
    use windows_sys::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, GetKeyboardLayout, VK_CAPITAL, VK_NUMLOCK,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };

    pub(super) const VK_CAPS_LOCK: i32 = VK_CAPITAL as i32;
    pub(super) const VK_NUM_LOCK: i32 = VK_NUMLOCK as i32;

    const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
    const IF_TYPE_IEEE80211: u32 = 71;
    const IF_OPER_STATUS_UP: i32 = 1;
    const MEDIA_CONNECT_STATE_CONNECTED: i32 = 1;
    const MAX_PHYSICAL_MONITORS: usize = 4;

    /// Low bit of `GetKeyState` is the toggle state for Caps/Num Lock.
    pub(super) fn toggle_state(vk: i32) -> bool {
        // SAFETY: plain value query, no pointers.
        (unsafe { GetKeyState(vk) } & 1) != 0
    }

    pub(super) fn keyboard_sample() -> Option<KeyboardSample> {
        // SAFETY: value queries; the process-id out pointer is optional and passed as null.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
            if thread == 0 {
                return None;
            }
            let hkl = GetKeyboardLayout(thread);
            (!hkl.is_null()).then_some(KeyboardSample {
                hkl: hkl as isize,
                foreground: hwnd as isize,
            })
        }
    }

    /// BCP 47 name of the HKL's input language (`LANGID` is the HKL low word).
    pub(super) fn locale_name_for_hkl(hkl: isize) -> String {
        let lcid = (hkl as usize & 0xFFFF) as u32;
        let mut buffer = [0u16; 85];
        // SAFETY: `buffer` is valid for `buffer.len()` UTF-16 units.
        let written =
            unsafe { LCIDToLocaleName(lcid, buffer.as_mut_ptr(), buffer.len() as i32, 0) };
        if written <= 1 {
            return String::new();
        }
        let len = (written as usize - 1).min(buffer.len());
        String::from_utf16_lossy(&buffer[..len])
    }

    pub(super) fn power_sample() -> Option<PowerSample> {
        let mut status = SYSTEM_POWER_STATUS {
            ACLineStatus: 0,
            BatteryFlag: 0,
            BatteryLifePercent: 0,
            SystemStatusFlag: 0,
            BatteryLifeTime: 0,
            BatteryFullLifeTime: 0,
        };
        // SAFETY: `status` is a valid out struct.
        if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
            return None;
        }
        // 128 = no system battery: AC never changes on desktops, so stay silent.
        if status.BatteryFlag & 128 != 0 || status.BatteryFlag == 255 {
            return None;
        }
        let ac_online = match status.ACLineStatus {
            0 => false,
            1 => true,
            _ => return None,
        };
        Some(PowerSample {
            ac_online,
            battery_pct: (status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent),
        })
    }

    /// Owns a table allocated by `GetIfTable2`; freed with `FreeMibTable` on drop.
    struct MibTable(NonNull<MIB_IF_TABLE2>);

    /// Whether `count` rows of `row_size` bytes starting `offset` bytes into an allocation fit
    /// in a Rust slice (total span at most `isize::MAX`).
    pub(super) fn rows_span_valid(count: usize, offset: usize, row_size: usize) -> bool {
        count
            .checked_mul(row_size)
            .and_then(|bytes| offset.checked_add(bytes))
            .is_some_and(|end| end <= isize::MAX as usize)
    }

    impl MibTable {
        fn query() -> Option<Self> {
            let mut raw: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            // SAFETY: `raw` receives a table allocated by iphlpapi, freed by `MibTable`.
            if unsafe { GetIfTable2(&mut raw) } != 0 {
                return None;
            }
            NonNull::new(raw).map(Self)
        }

        fn rows(&self) -> Option<&[MIB_IF_ROW2]> {
            let base = self.0.as_ptr().cast::<u8>();
            // SAFETY: the table header is valid for the table's lifetime; `NumEntries` is read
            // through a raw field offset without forming a reference to the flexible array.
            let count = unsafe {
                base.add(offset_of!(MIB_IF_TABLE2, NumEntries))
                    .cast::<u32>()
                    .read()
            } as usize;
            if count == 0 {
                return Some(&[]);
            }
            let offset = offset_of!(MIB_IF_TABLE2, Table);
            if !rows_span_valid(count, offset, size_of::<MIB_IF_ROW2>()) {
                return None;
            }
            // SAFETY: iphlpapi allocated `NumEntries` contiguous rows at `Table`; the span was
            // validated above and the slice borrows `self`, so the table outlives it.
            Some(unsafe {
                std::slice::from_raw_parts(base.add(offset).cast::<MIB_IF_ROW2>(), count)
            })
        }
    }

    impl Drop for MibTable {
        fn drop(&mut self) {
            // SAFETY: the pointer came from a successful `GetIfTable2`.
            unsafe { FreeMibTable(self.0.as_ptr().cast_const().cast::<c_void>()) };
        }
    }

    /// Any physical Ethernet/Wi-Fi adapter that is up and media-connected.
    pub(super) fn network_sample() -> Option<NetworkSample> {
        let table = MibTable::query()?;
        let rows: &[MIB_IF_ROW2] = table.rows()?;
        let mut sample = NetworkSample {
            connected: false,
            wireless: false,
            name: String::new(),
        };
        for row in rows {
            let hardware = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
            let kind_ok = row.Type == IF_TYPE_ETHERNET_CSMACD || row.Type == IF_TYPE_IEEE80211;
            if !hardware || !kind_ok {
                continue;
            }
            if row.OperStatus == IF_OPER_STATUS_UP
                && row.MediaConnectState == MEDIA_CONNECT_STATE_CONNECTED
            {
                let wireless = row.Type == IF_TYPE_IEEE80211;
                // Prefer reporting Wi-Fi when both are connected.
                if !sample.connected || (wireless && !sample.wireless) {
                    sample = NetworkSample {
                        connected: true,
                        wireless,
                        name: wide_to_string(&row.Alias, MAX_LABEL_CHARS),
                    };
                }
            }
        }
        drop(table);
        Some(sample)
    }

    fn wide_to_string(buffer: &[u16], max_chars: usize) -> String {
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        truncate_chars(&String::from_utf16_lossy(&buffer[..len]), max_chars)
    }

    // ---- dxva2 (Monitor Configuration API), loaded on first brightness probe ----

    /// `PHYSICAL_MONITOR` is declared under `#pragma pack(1)`, but `HANDLE` + 128 UTF-16 units
    /// is already 8-byte aligned (264 / 260 bytes), so the C layout is identical.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PhysicalMonitor {
        handle: HANDLE,
        description: [u16; 128],
    }

    type RawProc = unsafe extern "system" fn() -> isize;
    type GetCountFn = unsafe extern "system" fn(HMONITOR, *mut u32) -> i32;
    type GetMonitorsFn = unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitor) -> i32;
    type GetBrightnessFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u32, *mut u32) -> i32;
    type DestroyFn = unsafe extern "system" fn(u32, *const PhysicalMonitor) -> i32;

    struct Dxva2 {
        get_count: GetCountFn,
        get_monitors: GetMonitorsFn,
        get_brightness: GetBrightnessFn,
        destroy: DestroyFn,
    }

    fn dxva2() -> Option<&'static Dxva2> {
        static API: OnceLock<Option<Dxva2>> = OnceLock::new();
        API.get_or_init(load_dxva2).as_ref()
    }

    fn proc_address(module: HMODULE, name: &CStr) -> Option<RawProc> {
        // SAFETY: `module` is a loaded module and `name` is NUL-terminated.
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }
    }

    fn load_dxva2() -> Option<Dxva2> {
        let path = super::super::win32_helpers::wide("dxva2.dll");
        // SAFETY: NUL-terminated system DLL name; SYSTEM32-only search keeps
        // a planted dxva2.dll in the dock directory from being loaded.
        let module = unsafe {
            LoadLibraryExW(
                path.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return None;
        }
        let resolve = || -> Option<Dxva2> {
            let get_count = proc_address(module, c"GetNumberOfPhysicalMonitorsFromHMONITOR")?;
            let get_monitors = proc_address(module, c"GetPhysicalMonitorsFromHMONITOR")?;
            let get_brightness = proc_address(module, c"GetMonitorBrightness")?;
            let destroy = proc_address(module, c"DestroyPhysicalMonitors")?;
            // SAFETY: the signatures match the documented dxva2 exports.
            unsafe {
                Some(Dxva2 {
                    get_count: std::mem::transmute::<RawProc, GetCountFn>(get_count),
                    get_monitors: std::mem::transmute::<RawProc, GetMonitorsFn>(get_monitors),
                    get_brightness: std::mem::transmute::<RawProc, GetBrightnessFn>(get_brightness),
                    destroy: std::mem::transmute::<RawProc, DestroyFn>(destroy),
                })
            }
        };
        let api = resolve();
        if api.is_none() {
            // SAFETY: balances the `LoadLibraryExW` above; no pointers into it escaped.
            unsafe { FreeLibrary(module) };
        }
        // On success the module stays loaded for the process lifetime (fn pointers are cached).
        api
    }

    struct PhysicalMonitors<'a> {
        api: &'static Dxva2,
        monitors: &'a [PhysicalMonitor],
    }

    impl Drop for PhysicalMonitors<'_> {
        fn drop(&mut self) {
            // SAFETY: the handles came from `GetPhysicalMonitorsFromHMONITOR`.
            unsafe { (self.api.destroy)(self.monitors.len() as u32, self.monitors.as_ptr()) };
        }
    }

    /// Primary monitor brightness in percent via DDC/CI, or `None` when unsupported.
    ///
    /// Slow (40-200 ms on external monitors): call only from the brightness probe worker.
    pub(super) fn brightness_percent() -> Option<u8> {
        let api = dxva2()?;
        // SAFETY: value query.
        let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        if monitor.is_null() {
            return None;
        }
        let mut count = 0u32;
        // SAFETY: `count` is a valid out pointer.
        if unsafe { (api.get_count)(monitor, &mut count) } == 0
            || count == 0
            || count as usize > MAX_PHYSICAL_MONITORS
        {
            return None;
        }
        let mut storage = [PhysicalMonitor {
            handle: std::ptr::null_mut(),
            description: [0; 128],
        }; MAX_PHYSICAL_MONITORS];
        // SAFETY: `storage` has room for `count` entries.
        if unsafe { (api.get_monitors)(monitor, count, storage.as_mut_ptr()) } == 0 {
            return None;
        }
        let guard = PhysicalMonitors {
            api,
            monitors: &storage[..count as usize],
        };
        let mut result = None;
        for physical in guard.monitors {
            let (mut min, mut current, mut max) = (0u32, 0u32, 0u32);
            // SAFETY: valid physical monitor handle and out pointers.
            let ok =
                unsafe { (api.get_brightness)(physical.handle, &mut min, &mut current, &mut max) }
                    != 0;
            if ok && max > min {
                let pct = (current.clamp(min, max) - min) * 100 / (max - min);
                result = Some(pct.min(100) as u8);
                break;
            }
        }
        drop(guard);
        result
    }
}

#[cfg(test)]
#[path = "../tests/unit/hud_monitor_tests.rs"]
mod tests;
