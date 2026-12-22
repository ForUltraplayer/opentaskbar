//! Opt-in, bounded input tracing for the first-click investigation.
//!
//! Disabled unless `OPENTASKBAR_INPUT_TRACE` is set to a non-zero value.
//! Records only button, activation, capture and input-region transitions -
//! never pointer motion, window content or text - so a session stays a few
//! hundred lines. Every record is one `EVENT InputTrace action=...` line in
//! the shared log, next to the per-Dock state it was recorded with.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetCapture;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWLP_USERDATA, GetForegroundWindow, GetWindowLongPtrW, WM_APP, WindowFromPoint,
};

pub(crate) const WM_INPUT_TRACE_HOOK: u32 = WM_APP + 0x7C;

enum HookEvent {
    Click {
        down: bool,
        x: i32,
        y: i32,
        foreground: usize,
    },
    RoutedUp {
        hwnd: usize,
        generation: usize,
    },
}

struct HookQueue {
    sender: SyncSender<HookEvent>,
    receiver: Mutex<Receiver<HookEvent>>,
    dropped: AtomicUsize,
    pending: AtomicBool,
}

static HOOK_QUEUE: OnceLock<HookQueue> = OnceLock::new();

/// Allocate the bounded queue before installing the low-level hook.
pub(crate) fn initialize_hook_trace() {
    if enabled() {
        HOOK_QUEUE.get_or_init(|| {
            let (sender, receiver) = sync_channel(64);
            HookQueue {
                sender,
                receiver: Mutex::new(receiver),
                dropped: AtomicUsize::new(0),
                pending: AtomicBool::new(false),
            }
        });
    }
}

fn queue_hook_event(event: HookEvent) {
    let Some(queue) = HOOK_QUEUE.get() else {
        return;
    };
    if queue.sender.try_send(event).is_err() {
        queue.dropped.fetch_add(1, Ordering::Relaxed);
    }
    // The hook never waits for the UI or writes to disk.
    if !queue.pending.swap(true, Ordering::AcqRel) && !crate::dock::run::post_input_trace() {
        queue.pending.store(false, Ordering::Release);
    }
}

pub(crate) fn drain_hook_events() {
    let Some(queue) = HOOK_QUEUE.get() else {
        return;
    };
    queue.pending.store(false, Ordering::Release);
    let Ok(receiver) = queue.receiver.try_lock() else {
        return;
    };
    for _ in 0..64 {
        let Ok(record) = receiver.try_recv() else {
            break;
        };
        match record {
            HookEvent::Click {
                down,
                x,
                y,
                foreground,
            } => event(
                "hook-click",
                &[
                    ("phase", if down { "down" } else { "up" }.to_owned()),
                    ("point", format!("{x},{y}")),
                    ("fg", format!("{foreground:#x}")),
                ],
            ),
            HookEvent::RoutedUp { hwnd, generation } => hook("hook-route-up", hwnd, generation),
        }
    }
    let dropped = queue.dropped.swap(0, Ordering::Relaxed);
    if dropped != 0 {
        event("hook-dropped", &[("count", dropped.to_string())]);
    }
}

pub(crate) fn hook_routed_up(hwnd: usize, generation: usize) {
    queue_hook_event(HookEvent::RoutedUp { hwnd, generation });
}

/// Whether tracing was requested for this process. Read once; an unset or
/// zero value keeps every call site at one atomic load.
pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("OPENTASKBAR_INPUT_TRACE").is_ok_and(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0"
        })
    })
}

pub(crate) fn event(action: &str, fields: &[(&str, String)]) {
    if !enabled() {
        return;
    }
    let mut all: Vec<(&str, String)> = Vec::with_capacity(fields.len() + 1);
    all.push(("action", action.to_owned()));
    all.extend(fields.iter().cloned());
    opentaskbar_core::log::event("InputTrace", &all);
}

pub(crate) fn fmt_hwnd(hwnd: HWND) -> String {
    format!("{:#x}", hwnd as usize)
}

fn capture() -> String {
    // SAFETY: returns the capture window of the calling (dock UI) thread.
    unsafe { fmt_hwnd(GetCapture()) }
}

fn foreground() -> String {
    // SAFETY: read-only foreground query.
    unsafe { fmt_hwnd(GetForegroundWindow()) }
}

/// One button transition on a Dock or Island window: where it landed, which
/// window the system considers topmost there, who owns foreground/capture and
/// what the Dock hit test said.
pub(crate) fn button(
    surface: &str,
    phase: &str,
    hwnd: HWND,
    lparam: LPARAM,
    over_content: Option<bool>,
    dock_state: Option<&crate::dock::DockState>,
) {
    if !enabled() {
        return;
    }
    let x = i32::from((lparam as u32 & 0xffff) as i16);
    let y = i32::from(((lparam as u32 >> 16) & 0xffff) as i16);
    let mut screen = POINT { x, y };
    // SAFETY: `hwnd` is the live window that received the message.
    unsafe { ClientToScreen(hwnd, &raw mut screen) };
    // SAFETY: read-only hit test at the click point.
    let target = unsafe { WindowFromPoint(screen) };
    event(
        phase,
        &[
            ("surface", surface.to_owned()),
            ("hwnd", fmt_hwnd(hwnd)),
            ("client", format!("{x},{y}")),
            ("screen", format!("{},{}", screen.x, screen.y)),
            ("target", fmt_hwnd(target)),
            ("fg", foreground()),
            ("capture", capture()),
            (
                "over_content",
                over_content.map_or_else(|| "-".to_owned(), |value| value.to_string()),
            ),
        ],
    );
    log_dock_states(dock_state);
}

/// The value a window procedure returned from `WM_MOUSEACTIVATE`.
pub(crate) fn mouse_activate(surface: &str, hwnd: HWND, result: isize) {
    event(
        "mouse-activate",
        &[
            ("surface", surface.to_owned()),
            ("hwnd", fmt_hwnd(hwnd)),
            ("result", format!("{result:#x}")),
            ("fg", foreground()),
            ("capture", capture()),
        ],
    );
}

/// Capture bookkeeping transition (per-button mask).
pub(crate) fn capture_change(op: &str, mask: u8) {
    event(
        "capture",
        &[
            ("op", op.to_owned()),
            ("mask", format!("{mask:#x}")),
            ("capture", capture()),
        ],
    );
}

/// One shell foreground activation, to correlate a lost click with the focus
/// sequence instead of assuming which side consumed it.
pub(crate) fn activation(target: usize) {
    event(
        "shell-activate",
        &[
            ("target", format!("{target:#x}")),
            ("fg", foreground()),
            ("capture", capture()),
        ],
    );
}

/// Raw left-button event as the low-level hook sees it, before any window
/// routing: the point and the foreground owner at that instant. Paired with
/// the UI-side records this separates a click Windows used for activation
/// from one OpenTaskbar consumed.
pub(crate) fn hook_click(down: bool, point: POINT) {
    if HOOK_QUEUE.get().is_some() {
        // SAFETY: read-only foreground query at the time of the hook event.
        let foreground = unsafe { GetForegroundWindow() } as usize;
        queue_hook_event(HookEvent::Click {
            down,
            x: point.x,
            y: point.y,
            foreground,
        });
    }
}

/// Low-level hook routing state: armed/cancelled source or a mirrored release.
pub(crate) fn hook(action: &str, source: usize, generation: usize) {
    event(
        action,
        &[
            ("source", format!("{source:#x}")),
            ("generation", generation.to_string()),
        ],
    );
}

/// Window-region transition of one Dock window.
pub(crate) fn region(
    hwnd: HWND,
    previous: Option<(i32, i32, i32, i32)>,
    band: Option<(i32, i32, i32, i32)>,
) {
    let render = |value: Option<(i32, i32, i32, i32)>| {
        value.map_or_else(
            || "full".to_owned(),
            |(l, t, r, b)| format!("{l},{t},{r},{b}"),
        )
    };
    event(
        "region",
        &[
            ("hwnd", fmt_hwnd(hwnd)),
            ("previous", render(previous)),
            ("band", render(band)),
        ],
    );
}

/// One line per live Dock with the state the region decision depends on.
fn log_dock_states(current: Option<&crate::dock::DockState>) {
    for dock in crate::dock::run::active_dock_hwnds() {
        let hwnd = dock as HWND;
        // An active procedure already owns its mutable state. Reborrow the
        // caller's state for this Dock and skip any other active procedure.
        let state = if let Some(state) = current.filter(|state| state.hwnd == dock) {
            state
        } else {
            if crate::dock::messages::DockWndProcGuard::is_entered(dock) {
                continue;
            }
            // SAFETY: inactive Dock windows live on this UI thread. A null slot
            // means the window has not acquired or has released its state.
            let ptr =
                unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const crate::dock::DockState;
            let Some(state) = (unsafe { ptr.as_ref() }) else {
                continue;
            };
            state
        };
        event(
            "dock-state",
            &[
                ("hwnd", fmt_hwnd(hwnd)),
                ("dpi", format!("{:.3}", state.dpi)),
                (
                    "input_band",
                    state.input_band.map_or_else(
                        || "full".to_owned(),
                        |(l, t, r, b)| format!("{l},{t},{r},{b}"),
                    ),
                ),
                (
                    "pointer_over_content",
                    state.pointer_over_content.to_string(),
                ),
            ],
        );
    }
}

// ---- Opt-in hook latency histogram -----------------------------------------
//
// Measures how long each low-level hook callback takes and how long the event
// sat in the queue before the callback ran. Only durations and counts are kept
// - never the key, the text or any other event content. Disabled unless
// `OPENTASKBAR_INPUT_TRACE` is set, and then it costs two `Instant::now` calls
// and a few relaxed atomics per event with no allocation and no logging.
// The summary is written once per hook-thread lifetime, never per key.

/// Upper bounds of the callback-duration buckets, in microseconds. A sample
/// lands in the first bucket whose bound is >= the sample; the last bucket
/// collects everything above the final bound.
const HOOK_LATENCY_BOUNDS_US: [u64; 15] = [
    25, 50, 100, 250, 500, 1_000, 2_500, 5_000, 10_000, 25_000, 50_000, 100_000, 250_000, 500_000,
    1_000_000,
];

/// Upper bounds of the queue-delay buckets, in milliseconds. `GetTickCount`
/// and the hook event time share the same millisecond base.
const QUEUE_DELAY_BOUNDS_MS: [u64; 11] = [1, 2, 5, 10, 25, 50, 100, 250, 500, 1_000, 5_000];

/// The low-level hooks that are measured, each with its own histogram pair.
#[derive(Clone, Copy)]
pub(crate) enum HookKind {
    Keyboard,
    Escape,
    MouseWheel,
    EdgeReveal,
}

impl HookKind {
    const ALL: [Self; 4] = [
        Self::Keyboard,
        Self::Escape,
        Self::MouseWheel,
        Self::EdgeReveal,
    ];

    const fn index(self) -> usize {
        match self {
            Self::Keyboard => 0,
            Self::Escape => 1,
            Self::MouseWheel => 2,
            Self::EdgeReveal => 3,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Keyboard => "keyboard",
            Self::Escape => "escape",
            Self::MouseWheel => "mouse-wheel",
            Self::EdgeReveal => "edge-reveal",
        }
    }
}

/// One fixed histogram: an atomic counter per bucket plus the exact maximum.
/// Recording is lock-free and allocation-free, so it is safe in a hook.
struct Histogram<const N: usize> {
    buckets: [AtomicU64; N],
    max: AtomicU64,
}

impl<const N: usize> Histogram<N> {
    const fn new() -> Self {
        Self {
            buckets: [const { AtomicU64::new(0) }; N],
            max: AtomicU64::new(0),
        }
    }

    fn record(&self, value: u64, bounds: &[u64]) {
        let index = bounds.partition_point(|&bound| bound < value);
        if let Some(bucket) = self.buckets.get(index) {
            bucket.fetch_add(1, Ordering::Relaxed);
        }
        self.max.fetch_max(value, Ordering::Relaxed);
    }

    /// Takes the counts and resets the histogram, so repeated flushes never
    /// count the same sample twice.
    fn take(&self) -> (Vec<u64>, u64) {
        let counts = self
            .buckets
            .iter()
            .map(|bucket| bucket.swap(0, Ordering::Relaxed))
            .collect();
        (counts, self.max.swap(0, Ordering::Relaxed))
    }
}

static HOOK_LATENCY: [Histogram<16>; 4] = [const { Histogram::new() }; 4];
static QUEUE_DELAY: [Histogram<12>; 4] = [const { Histogram::new() }; 4];

/// Bucket-resolved percentiles: each value is the upper bound of the bucket
/// that holds the nearest-rank sample, so it is an upper estimate, not an exact
/// sample. The overflow bucket reports the exact recorded maximum.
#[derive(Debug, Default, PartialEq, Eq)]
struct LatencySummary {
    count: u64,
    p50: u64,
    p95: u64,
    p99: u64,
    max: u64,
}

fn summarize(bounds: &[u64], counts: &[u64], max: u64) -> LatencySummary {
    let count: u64 = counts.iter().sum();
    if count == 0 {
        return LatencySummary::default();
    }
    let percentile = |pct: u64| -> u64 {
        let rank = (count * pct).div_ceil(100).max(1);
        let mut seen = 0u64;
        for (index, &bucket) in counts.iter().enumerate() {
            seen += bucket;
            if seen >= rank {
                return bounds.get(index).copied().unwrap_or(max);
            }
        }
        max
    };
    LatencySummary {
        count,
        p50: percentile(50),
        p95: percentile(95),
        p99: percentile(99),
        max,
    }
}

/// Times one low-level hook callback. Dropping the guard records the duration
/// (and, when the event timestamp was noted, the queue delay). Construction is
/// free when tracing is disabled.
pub(crate) struct HookLatency {
    kind: usize,
    started: Option<Instant>,
    event_time: Cell<u32>,
}

pub(crate) fn hook_latency(kind: HookKind) -> HookLatency {
    HookLatency {
        kind: kind.index(),
        started: enabled().then(Instant::now),
        event_time: Cell::new(0),
    }
}

impl HookLatency {
    /// Remembers the hook event timestamp (`KBDLLHOOKSTRUCT::time` /
    /// `MSLLHOOKSTRUCT::time`) for the queue-delay sample. Only the timestamp
    /// is kept - never the key or any event content.
    pub(crate) fn note_event_time(&self, time: u32) {
        if self.started.is_some() {
            self.event_time.set(time);
        }
    }
}

impl Drop for HookLatency {
    fn drop(&mut self) {
        let Some(started) = self.started else {
            return;
        };
        let elapsed_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        HOOK_LATENCY[self.kind].record(elapsed_us, &HOOK_LATENCY_BOUNDS_US);
        let event_time = self.event_time.get();
        if event_time != 0 {
            // SAFETY: GetTickCount reads a global counter; no pointers.
            let now = unsafe { GetTickCount() };
            let delay_ms = u64::from(now.wrapping_sub(event_time));
            QUEUE_DELAY[self.kind].record(delay_ms, &QUEUE_DELAY_BOUNDS_MS);
        }
    }
}

/// Writes one summary line per measured hook and resets the histograms. Called
/// once when the hook thread stops, never from a hook callback.
pub(crate) fn flush_hook_latency() {
    if !enabled() {
        return;
    }
    for kind in HookKind::ALL {
        let (counts, max) = HOOK_LATENCY[kind.index()].take();
        let summary = summarize(&HOOK_LATENCY_BOUNDS_US, &counts, max);
        if summary.count != 0 {
            event(
                "hook-latency",
                &[
                    ("hook", kind.label().to_owned()),
                    ("count", summary.count.to_string()),
                    ("p50_us", summary.p50.to_string()),
                    ("p95_us", summary.p95.to_string()),
                    ("p99_us", summary.p99.to_string()),
                    ("max_us", summary.max.to_string()),
                ],
            );
        }
        let (counts, max) = QUEUE_DELAY[kind.index()].take();
        let summary = summarize(&QUEUE_DELAY_BOUNDS_MS, &counts, max);
        if summary.count != 0 {
            event(
                "hook-queue-delay",
                &[
                    ("hook", kind.label().to_owned()),
                    ("count", summary.count.to_string()),
                    ("p50_ms", summary.p50.to_string()),
                    ("p95_ms", summary.p95.to_string()),
                    ("p99_ms", summary.p99.to_string()),
                    ("max_ms", summary.max.to_string()),
                ],
            );
        }
    }
}

#[cfg(test)]
mod latency_tests {
    use super::{
        HOOK_LATENCY_BOUNDS_US, Histogram, LatencySummary, QUEUE_DELAY_BOUNDS_MS, summarize,
    };

    fn record_all(histogram: &Histogram<16>, bounds: &[u64], samples: &[u64]) {
        for &sample in samples {
            histogram.record(sample, bounds);
        }
    }

    #[test]
    fn empty_histogram_summarizes_to_zero() {
        let histogram = Histogram::<16>::new();
        let (counts, max) = histogram.take();
        assert_eq!(
            summarize(&HOOK_LATENCY_BOUNDS_US, &counts, max),
            LatencySummary::default()
        );
    }

    #[test]
    fn nearest_rank_percentiles_use_the_bucket_upper_bound() {
        // 100 samples: 60 at 30 us, 30 at 80 us, 9 at 200 us, 1 at 700 us.
        let histogram = Histogram::<16>::new();
        let samples: Vec<u64> = std::iter::repeat_n(30, 60)
            .chain(std::iter::repeat_n(80, 30))
            .chain(std::iter::repeat_n(200, 9))
            .chain(std::iter::repeat_n(700, 1))
            .collect();
        record_all(&histogram, &HOOK_LATENCY_BOUNDS_US, &samples);
        let (counts, max) = histogram.take();
        let summary = summarize(&HOOK_LATENCY_BOUNDS_US, &counts, max);
        assert_eq!(
            summary,
            LatencySummary {
                count: 100,
                p50: 50,
                p95: 250,
                p99: 250,
                max: 700,
            }
        );
    }

    #[test]
    fn overflow_bucket_reports_the_exact_maximum() {
        let histogram = Histogram::<16>::new();
        record_all(&histogram, &HOOK_LATENCY_BOUNDS_US, &[2_000_000]);
        let (counts, max) = histogram.take();
        let summary = summarize(&HOOK_LATENCY_BOUNDS_US, &counts, max);
        assert_eq!(summary.count, 1);
        assert_eq!(summary.p99, 2_000_000);
        assert_eq!(summary.max, 2_000_000);
    }

    #[test]
    fn queue_delay_buckets_are_milliseconds() {
        let histogram = Histogram::<12>::new();
        histogram.record(0, &QUEUE_DELAY_BOUNDS_MS);
        histogram.record(3, &QUEUE_DELAY_BOUNDS_MS);
        histogram.record(9_000, &QUEUE_DELAY_BOUNDS_MS);
        let (counts, max) = histogram.take();
        let summary = summarize(&QUEUE_DELAY_BOUNDS_MS, &counts, max);
        assert_eq!(summary.count, 3);
        // The median sample (3 ms) falls in the (2, 5] bucket.
        assert_eq!(summary.p50, 5);
        // The 9 s sample overflows the last bound and reports the exact max.
        assert_eq!(summary.p99, 9_000);
        assert_eq!(summary.max, 9_000);
    }
}
