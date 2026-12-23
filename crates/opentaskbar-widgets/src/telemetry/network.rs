#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
use std::sync::mpsc::{SyncSender, sync_channel};

use crate::telemetry::*;

#[derive(Clone, Copy)]
pub enum MediaCommand {
    TogglePlayback,
    Previous,
    Next,
}

// --- Network Speed ---

/// One adapter's cumulative octet counters, keyed by its stable `InterfaceLuid`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetInterfaceCounters {
    pub luid: u64,
    pub rx: u64,
    pub tx: u64,
}

/// A single `GetIfTable2` pass: the counted interfaces and the busiest adapter's alias.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetCountersReading {
    pub interfaces: Vec<NetInterfaceCounters>,
    pub adapter: String,
}

impl NetCountersReading {
    /// Single-interface reading (LUID 0), handy for tests and simple callers.
    #[must_use]
    pub fn single(rx: u64, tx: u64, adapter: impl Into<String>) -> Self {
        Self {
            interfaces: vec![NetInterfaceCounters { luid: 0, rx, tx }],
            adapter: adapter.into(),
        }
    }
}

/// Spacing between adapter reads requested by the UI: at most one `GetIfTable2`
/// per interval even when several dock runtimes share one sampler.
const NET_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// A worker read older than this is a discontinuity (sleep/resume or a stalled
/// worker), not a rate baseline: the counters may have jumped across the gap.
const MAX_SAMPLE_AGE: Duration = Duration::from_secs(5);

/// How far a sampling tick may drift past its interval before the read it finds waiting
/// counts as a discontinuity.
const SAMPLE_JITTER: Duration = Duration::from_secs(2);

/// Oldest worker read that still belongs to the current sampling run. A tick that only
/// fires once per `min_interval` finds the previous read exactly that old.
fn max_sample_age(min_interval: Duration) -> Duration {
    MAX_SAMPLE_AGE.max(min_interval.saturating_add(SAMPLE_JITTER))
}

/// The worker only calls `GetIfTable2` and stores the result: a 256 KiB stack is
/// plenty and saves the three quarters of a MiB Windows reserves per default thread.
const NET_WORKER_STACK_BYTES: usize = 256 * 1024;

/// Per-LUID adapter counters and the name of the busiest interface, or `None` when no
/// usable interface could be read.
type AdapterTotals = Option<NetCountersReading>;

/// One finished worker read: the counters (or `None` on failure) and when they were read.
type NetRead = (AdapterTotals, Instant);

/// Latest adapter counters read by the network worker.
#[derive(Default)]
struct NetTotalsSample {
    generation: u64,
    at: Option<Instant>,
    totals: AdapterTotals,
}

impl NetTotalsSample {
    /// Publishes one finished read; each consumer takes it once via [`Self::take`].
    fn publish(&mut self, totals: AdapterTotals, at: Instant) {
        self.totals = totals;
        self.at = Some(at);
        self.generation = self.generation.wrapping_add(1);
    }

    /// Newest finished read when `seen` is stale (`Some(None)` = the read failed).
    fn take(&mut self, seen: &mut u64) -> Option<NetRead> {
        let at = self.at?;
        if self.generation == *seen {
            return None;
        }
        *seen = self.generation;
        Some((self.totals.clone(), at))
    }
}

static NET_TOTALS: Mutex<NetTotalsSample> = Mutex::new(NetTotalsSample {
    generation: 0,
    at: None,
    totals: None,
});
static NET_TOTALS_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

/// Clears the in-flight flag on every exit path, including a panic in the probe.
struct NetInFlightGuard;

impl Drop for NetInFlightGuard {
    fn drop(&mut self) {
        NET_TOTALS_IN_FLIGHT.store(false, Ordering::Release);
    }
}

/// Queues one adapter read unless one is already running or queued. Never blocks and
/// never calls `GetIfTable2` on the caller's thread.
fn request_net_totals() {
    static WORKER: OnceLock<Option<SyncSender<()>>> = OnceLock::new();
    if NET_TOTALS_IN_FLIGHT
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = sync_channel::<()>(1);
        std::thread::Builder::new()
            .name("opentaskbar-net".to_owned())
            .stack_size(NET_WORKER_STACK_BYTES)
            .spawn(move || {
                while rx.recv().is_ok() {
                    let _guard = NetInFlightGuard;
                    let totals = std::panic::catch_unwind(read_net_counters).ok().flatten();
                    let at = Instant::now();
                    let mut latest = NET_TOTALS
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    latest.publish(totals, at);
                }
            })
            .ok()
            .map(|_| tx)
    });
    let queued = worker.as_ref().is_some_and(|tx| tx.try_send(()).is_ok());
    if !queued {
        NET_TOTALS_IN_FLIGHT.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub struct NetSpeedSampler {
    /// Previous counters per interface; a speed is the sum of per-LUID deltas, so an
    /// adapter appearing, disappearing or resetting never injects its lifetime total.
    pub(crate) prev: Vec<NetInterfaceCounters>,
    pub(crate) prev_at: Option<Instant>,
    /// Last time an adapter read was requested (shared-cache throttle).
    last_attempt: Option<Instant>,
    /// Generation of the last network worker result consumed by this sampler.
    seen_generation: u64,
    pub rx_bps: Option<u64>,
    pub tx_bps: Option<u64>,
    pub session_rx: Option<u64>,
    pub session_tx: Option<u64>,
    pub adapter_name: String,
    pub(crate) session_incomplete: bool,
    /// Bumped on every real adapter read, so readers can tell a fresh sample from a
    /// throttled (cached) one and record history once per measurement.
    pub sample_generation: u64,
}

impl NetSpeedSampler {
    /// Samples at most once per second; the adapter is read on the network worker.
    pub fn sample(&mut self) -> Option<(u64, u64)> {
        self.sample_with_interval(NET_SAMPLE_INTERVAL)
    }

    /// Samples at most once per `min_interval`, reusing cached readings between intervals.
    /// The adapter read runs on the network worker.
    pub fn sample_with_interval(&mut self, min_interval: Duration) -> Option<(u64, u64)> {
        let now = Instant::now();
        if self.poll(&NET_TOTALS, now, min_interval) {
            request_net_totals();
        }
        self.rx_bps.zip(self.tx_bps)
    }

    /// Applies a finished worker read, then reports whether the next one is due. The read
    /// is consumed on every tick: waiting for the next due attempt would age it by a whole
    /// interval and discard it as stale at the longest one.
    fn poll(
        &mut self,
        latest: &Mutex<NetTotalsSample>,
        now: Instant,
        min_interval: Duration,
    ) -> bool {
        let read = latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take(&mut self.seen_generation);
        if let Some((totals, at)) = read {
            self.apply_worker_sample(totals, at, now, min_interval);
        }
        self.claim_attempt(now, min_interval)
    }

    /// Samples at most once per `min_interval` across every dock sharing
    /// `shared`, then mirrors the shared fields into `self`. The adapter read
    /// runs on the network worker, so the lock only consumes the newest published
    /// totals, claims the attempt and copies the fields.
    pub fn sample_shared(
        &mut self,
        shared: &Mutex<NetSpeedSampler>,
        min_interval: Duration,
    ) -> Option<(u64, u64)> {
        let now = Instant::now();
        let mut guard = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let due = guard.poll(&NET_TOTALS, now, min_interval);
        mirror_fields(self, &guard);
        drop(guard);
        if due {
            request_net_totals();
        }
        self.rx_bps.zip(self.tx_bps)
    }

    /// Claims the shared attempt slot when `min_interval` has elapsed, so at most one
    /// adapter read is requested per interval.
    pub(crate) fn claim_attempt(&mut self, now: Instant, min_interval: Duration) -> bool {
        if self
            .last_attempt
            .is_some_and(|at| now.duration_since(at) < min_interval)
        {
            return false;
        }
        self.last_attempt = Some(now);
        true
    }

    /// Applies a worker read taken at `at`. A read older than [`max_sample_age`] is a
    /// discontinuity: after sleep/resume (or a stalled worker) the counters may have
    /// jumped, so it is dropped and the next read starts a fresh rate baseline. The same
    /// goes for a baseline that was already consumed before such a gap.
    pub(crate) fn apply_worker_sample(
        &mut self,
        totals: Option<NetCountersReading>,
        at: Instant,
        now: Instant,
        min_interval: Duration,
    ) -> Option<(u64, u64)> {
        let max_age = max_sample_age(min_interval);
        if now.saturating_duration_since(at) > max_age {
            self.prev_at = None;
            self.rx_bps = None;
            self.tx_bps = None;
            return None;
        }
        // One interval on top of the age limit leaves room for a single failed read.
        if self.prev_at.is_some_and(|prev_at| {
            at.saturating_duration_since(prev_at) > max_age.saturating_add(min_interval)
        }) {
            self.prev_at = None;
        }
        self.apply_sample(totals, at)
    }

    pub(crate) fn apply_sample(
        &mut self,
        sample: Option<NetCountersReading>,
        now: Instant,
    ) -> Option<(u64, u64)> {
        self.sample_generation = self.sample_generation.wrapping_add(1);
        let Some(NetCountersReading {
            interfaces,
            adapter,
        }) = sample
        else {
            // Keep the per-LUID baseline: the next real read measures across the gap.
            self.rx_bps = None;
            self.tx_bps = None;
            self.adapter_name.clear();
            return None;
        };
        self.adapter_name = adapter;
        let result = self.prev_at.and_then(|prev_at| {
            // Only interfaces seen last time with non-decreasing counters contribute.
            // New interfaces start a baseline; reset ones re-baseline without a delta.
            let mut drx = 0u64;
            let mut dtx = 0u64;
            let mut matched = false;
            let mut counter_reset = false;
            for cur in &interfaces {
                if let Some(old) = self.prev.iter().find(|old| old.luid == cur.luid) {
                    if cur.rx >= old.rx && cur.tx >= old.tx {
                        matched = true;
                        drx = drx.saturating_add(cur.rx - old.rx);
                        dtx = dtx.saturating_add(cur.tx - old.tx);
                    } else {
                        counter_reset = true;
                    }
                }
            }
            if counter_reset {
                self.session_incomplete = true;
                self.session_rx = None;
                self.session_tx = None;
            }
            matched.then(|| {
                let dt = now.duration_since(prev_at).as_secs_f64().max(0.2);
                if !self.session_incomplete {
                    self.session_rx = Some(self.session_rx.unwrap_or(0).saturating_add(drx));
                    self.session_tx = Some(self.session_tx.unwrap_or(0).saturating_add(dtx));
                }
                ((drx as f64 / dt) as u64, (dtx as f64 / dt) as u64)
            })
        });
        self.prev = interfaces;
        self.prev_at = Some(now);
        (self.rx_bps, self.tx_bps) = result.map_or((None, None), |(rx, tx)| (Some(rx), Some(tx)));
        result
    }
}

/// Copies the shared sampler's published fields into a dock-local sampler.
fn mirror_fields(target: &mut NetSpeedSampler, source: &NetSpeedSampler) {
    target.rx_bps = source.rx_bps;
    target.tx_bps = source.tx_bps;
    target.session_rx = source.session_rx;
    target.session_tx = source.session_tx;
    target.adapter_name.clone_from(&source.adapter_name);
    target.sample_generation = source.sample_generation;
}

/// Reads per-LUID cumulative octet counters in a single `GetIfTable2` call.
pub fn read_net_counters() -> Option<NetCountersReading> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    unsafe {
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return None;
        }
        // GetIfTable2 returns a variable-length allocation, not a one-row Rust array.
        // Derive the row pointer from the allocation base to preserve its provenance.
        type Row = windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2;
        let count = std::ptr::addr_of!((*table).NumEntries).read() as usize;
        let offset = std::mem::offset_of!(MIB_IF_TABLE2, Table);
        if count > (isize::MAX as usize - offset) / std::mem::size_of::<Row>() {
            FreeMibTable(table.cast());
            return None;
        }
        let row_ptr = table.cast::<u8>().add(offset).cast::<Row>();
        let rows = std::slice::from_raw_parts(row_ptr, count);
        let alias_of = |r: &windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2| {
            let end = r
                .Alias
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(r.Alias.len());
            String::from_utf16_lossy(&r.Alias[..end]).trim().to_owned()
        };
        // Prefer physical hardware, non-filter interfaces so WFP/NDIS filter layers do not
        // double-count every packet. Fall back to non-filter non-loopback interfaces when a
        // VM/VPN-only host has no hardware NIC marked `HardwareInterface`.
        let mut hw_ifaces = Vec::new();
        let mut hw_best_traffic = 0u64;
        let mut hw_best_name = String::new();

        let mut fb_ifaces = Vec::new();
        let mut fb_best_traffic = 0u64;
        let mut fb_best_name = String::new();

        for r in rows {
            if r.OperStatus != IfOperStatusUp || r.Type == 24 || r.Type == 131 {
                continue;
            }
            let flags = r.InterfaceAndOperStatusFlags._bitfield;
            let is_hardware = (flags & 0x01) != 0;
            let is_filter = (flags & 0x02) != 0;
            if is_filter {
                continue;
            }
            let entry = NetInterfaceCounters {
                luid: r.InterfaceLuid.Value,
                rx: r.InOctets,
                tx: r.OutOctets,
            };
            let total = r.InOctets.saturating_add(r.OutOctets);
            if is_hardware {
                hw_ifaces.push(entry);
                if total >= hw_best_traffic {
                    hw_best_traffic = total;
                    let alias = alias_of(r);
                    if !alias.is_empty() {
                        hw_best_name = alias;
                    }
                }
            } else {
                fb_ifaces.push(entry);
                if total >= fb_best_traffic {
                    fb_best_traffic = total;
                    let alias = alias_of(r);
                    if !alias.is_empty() {
                        fb_best_name = alias;
                    }
                }
            }
        }
        FreeMibTable(table.cast());
        if !hw_ifaces.is_empty() {
            Some(NetCountersReading {
                interfaces: hw_ifaces,
                adapter: hw_best_name,
            })
        } else if !fb_ifaces.is_empty() {
            Some(NetCountersReading {
                interfaces: fb_ifaces,
                adapter: fb_best_name,
            })
        } else {
            None
        }
    }
}

/// Sums the counted interfaces' totals (kept for callers that only need aggregate bytes).
pub fn read_total_net_bytes() -> Option<(u64, u64, String)> {
    let reading = read_net_counters()?;
    let (rx, tx) = reading.interfaces.iter().fold((0u64, 0u64), |(rx, tx), i| {
        (rx.saturating_add(i.rx), tx.saturating_add(i.tx))
    });
    Some((rx, tx, reading.adapter))
}

pub fn format_speed(bps: u64) -> String {
    format_speed_with(bps, false, true)
}

/// Formats a byte-per-second throughput reading using either bytes (`B/s`, `KB/s`, `MB/s`)
/// or bits (`bps`, `Kbps`, `Mbps`), optionally showing a decimal digit for megabyte/megabit values.
pub fn format_speed_with(bps: u64, bits: bool, decimals: bool) -> String {
    if bits {
        let bits_per_sec = bps.saturating_mul(8);
        if bits_per_sec >= 1_000_000 {
            let mbps = bits_per_sec as f64 / 1_000_000.0;
            if decimals {
                format!("{mbps:.1} Mbps")
            } else {
                format!("{} Mbps", mbps.round() as u64)
            }
        } else if bits_per_sec >= 1_000 {
            format!("{} Kbps", bits_per_sec / 1_000)
        } else {
            format!("{bits_per_sec} bps")
        }
    } else if bps >= 1_048_576 {
        let mb_per_sec = bps as f64 / 1_048_576.0;
        if decimals {
            format!("{mb_per_sec:.1} MB/s")
        } else {
            format!("{} MB/s", mb_per_sec.round() as u64)
        }
    } else if bps >= 1024 {
        format!("{} KB/s", bps / 1024)
    } else {
        format!("{bps} B/s")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const GB: f64 = 1_073_741_824.0;
    const MB: f64 = 1_048_576.0;
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{} GB", culture_number(b / GB, 2))
    } else if b >= MB {
        format!("{} MB", culture_number(b / MB, 1))
    } else if b >= KB {
        format!("{} KB", culture_number(b / KB, 0))
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_totals_are_taken_once_per_generation() {
        let mut slot = NetTotalsSample::default();
        let start = Instant::now();
        let mut seen = 0;

        assert_eq!(slot.take(&mut seen), None);

        slot.publish(Some(NetCountersReading::single(10, 20, "adapter")), start);
        assert_eq!(
            slot.take(&mut seen),
            Some((Some(NetCountersReading::single(10, 20, "adapter")), start))
        );
        // The same generation is never consumed twice.
        assert_eq!(slot.take(&mut seen), None);

        // A failed read is published as `None` and still advances the generation.
        slot.publish(None, start + Duration::from_secs(1));
        assert_eq!(
            slot.take(&mut seen),
            Some((None, start + Duration::from_secs(1)))
        );
    }

    /// Ticks once per `tick`, finishing every requested read `latency` later, and returns
    /// the rate shown after each tick together with the number of requested reads.
    fn run_ticks(
        sampler: &mut NetSpeedSampler,
        start: Instant,
        ticks: u32,
        tick: Duration,
        interval: Duration,
        latency: Duration,
    ) -> (Vec<Option<(u64, u64)>>, u32) {
        let latest = Mutex::new(NetTotalsSample::default());
        let mut pending: Option<Instant> = None;
        let mut requests = 0;
        let shown = (0..ticks)
            .map(|index| {
                let now = start + tick * index;
                if let Some(at) = pending.filter(|at| *at <= now) {
                    let bytes = (at.duration_since(start).as_millis() as u64) * 1_000;
                    latest.lock().expect("latest read").publish(
                        Some(NetCountersReading::single(bytes, bytes / 2, "adapter")),
                        at,
                    );
                    pending = None;
                }
                if sampler.poll(&latest, now, interval) && pending.is_none() {
                    pending = Some(now + latency);
                    requests += 1;
                }
                sampler.rx_bps.zip(sampler.tx_bps)
            })
            .collect();
        (shown, requests)
    }

    #[test]
    fn delayed_reads_show_a_rate_at_every_interval() {
        for secs in [1_u64, 2, 3, 5] {
            let interval = Duration::from_secs(secs);
            for latency in [15, 900].map(Duration::from_millis) {
                // The dock ticks every second, or only when the next read is due (late by a
                // scheduling delay).
                for tick in [
                    Duration::from_secs(1),
                    interval + Duration::from_millis(300),
                ] {
                    let mut sampler = NetSpeedSampler::default();
                    let (shown, requests) =
                        run_ticks(&mut sampler, Instant::now(), 26, tick, interval, latency);
                    let context = format!("{secs} s, tick {tick:?}, latency {latency:?}");
                    let warm = shown
                        .iter()
                        .position(Option::is_some)
                        .unwrap_or_else(|| panic!("{context}: no rate"));
                    assert!(tick * warm as u32 <= (interval + tick) * 2, "{context}");
                    for rate in &shown[warm..] {
                        assert_eq!(*rate, Some((1_000_000, 500_000)), "{context}");
                    }
                    let elapsed = tick * 25;
                    assert!(
                        u128::from(requests) <= elapsed.as_millis() / interval.as_millis() + 1,
                        "{context}: {requests} reads"
                    );
                }
            }
        }
    }

    #[test]
    fn a_ready_read_is_applied_before_the_next_attempt_is_due() {
        let latest = Mutex::new(NetTotalsSample::default());
        let interval = Duration::from_secs(5);
        let start = Instant::now();
        let mut sampler = NetSpeedSampler::default();
        assert!(sampler.poll(&latest, start, interval));
        latest
            .lock()
            .expect("latest read")
            .publish(Some(NetCountersReading::single(1, 1, "adapter")), start);
        assert!(!sampler.poll(&latest, start + Duration::from_secs(1), interval));
        assert_eq!(sampler.sample_generation, 1);
        assert_eq!(sampler.adapter_name, "adapter");
    }

    #[test]
    fn a_long_gap_starts_a_new_baseline_at_every_interval() {
        for secs in [1_u64, 2, 3, 5] {
            let interval = Duration::from_secs(secs);
            let start = Instant::now();
            let latest = Mutex::new(NetTotalsSample::default());
            let mut sampler = NetSpeedSampler::default();
            let read = |sampler: &mut NetSpeedSampler, bytes, at, now| {
                latest
                    .lock()
                    .expect("latest read")
                    .publish(Some(NetCountersReading::single(bytes, bytes, "a")), at);
                sampler.poll(&latest, now, interval);
                sampler.rx_bps
            };
            assert_eq!(read(&mut sampler, 0, start, start), None);
            let second = start + interval;
            assert_eq!(
                read(&mut sampler, 1_000 * secs, second, second),
                Some(1_000)
            );
            // The baseline was consumed before the gap; the counters jumped across it.
            let resumed = second + Duration::from_secs(60);
            assert_eq!(read(&mut sampler, 900_000_000, resumed, resumed), None);
            let next = resumed + interval;
            assert_eq!(
                read(&mut sampler, 900_000_000 + 2_000 * secs, next, next),
                Some(2_000)
            );
            // A read left waiting past the interval and its jitter is stale.
            let late = next + interval;
            let now = late + max_sample_age(interval) + Duration::from_millis(1);
            assert_eq!(read(&mut sampler, 910_000_000, late, now), None);
        }
    }
}

// --- System & Bluetooth Battery ---
