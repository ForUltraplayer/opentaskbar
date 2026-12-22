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

/// Spacing between adapter reads requested by the UI: at most one `GetIfTable2`
/// per interval even when several dock runtimes share one sampler.
const NET_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

/// A worker read older than this is a discontinuity (sleep/resume or a stalled
/// worker), not a rate baseline: the counters may have jumped across the gap.
const MAX_SAMPLE_AGE: Duration = Duration::from_secs(5);

/// The worker only calls `GetIfTable2` and stores the result: a 256 KiB stack is
/// plenty and saves the three quarters of a MiB Windows reserves per default thread.
const NET_WORKER_STACK_BYTES: usize = 256 * 1024;

/// Adapter byte totals and the name of the busiest interface, or `None` when no
/// usable interface could be read.
type AdapterTotals = Option<(u64, u64, String)>;

/// One finished worker read: the totals (or `None` on failure) and when they were read.
type NetRead = (AdapterTotals, Instant);

/// Latest adapter totals read by the network worker.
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
                    let totals = std::panic::catch_unwind(read_total_net_bytes)
                        .ok()
                        .flatten();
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

/// Consumes the newest finished worker read, if this sampler has not seen it yet.
fn take_net_totals(seen: &mut u64) -> Option<NetRead> {
    NET_TOTALS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take(seen)
}

#[derive(Default)]
pub struct NetSpeedSampler {
    pub(crate) prev_rx: u64,
    pub(crate) prev_tx: u64,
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
}

impl NetSpeedSampler {
    /// Samples at most once per second; the adapter is read on the network worker.
    pub fn sample(&mut self) -> Option<(u64, u64)> {
        let now = Instant::now();
        if !self.claim_attempt(now, NET_SAMPLE_INTERVAL) {
            return self.rx_bps.zip(self.tx_bps);
        }
        request_net_totals();
        let Some((totals, at)) = take_net_totals(&mut self.seen_generation) else {
            return self.rx_bps.zip(self.tx_bps);
        };
        self.apply_worker_sample(totals, at, now)
    }

    /// Samples at most once per `min_interval` across every dock sharing
    /// `shared`, then mirrors the shared fields into `self`. The adapter read
    /// runs on the network worker, so the lock only claims the attempt,
    /// consumes the newest published totals and copies the fields.
    pub fn sample_shared(
        &mut self,
        shared: &Mutex<NetSpeedSampler>,
        min_interval: Duration,
    ) -> Option<(u64, u64)> {
        let now = Instant::now();
        {
            let mut guard = shared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !guard.claim_attempt(now, min_interval) {
                mirror_fields(self, &guard);
                return guard.rx_bps.zip(guard.tx_bps);
            }
        }
        request_net_totals();
        let mut guard = shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some((totals, at)) = take_net_totals(&mut guard.seen_generation) else {
            mirror_fields(self, &guard);
            return guard.rx_bps.zip(guard.tx_bps);
        };
        let result = guard.apply_worker_sample(totals, at, now);
        mirror_fields(self, &guard);
        drop(guard);
        result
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

    /// Applies a worker read taken at `at`. A read older than [`MAX_SAMPLE_AGE`] is a
    /// discontinuity: after sleep/resume (or a stalled worker) the counters may have
    /// jumped, so it is dropped and the next read starts a fresh rate baseline.
    pub(crate) fn apply_worker_sample(
        &mut self,
        totals: Option<(u64, u64, String)>,
        at: Instant,
        now: Instant,
    ) -> Option<(u64, u64)> {
        if now.saturating_duration_since(at) > MAX_SAMPLE_AGE {
            self.prev_at = None;
            self.rx_bps = None;
            self.tx_bps = None;
            return None;
        }
        self.apply_sample(totals, at)
    }

    pub(crate) fn apply_sample(
        &mut self,
        sample: Option<(u64, u64, String)>,
        now: Instant,
    ) -> Option<(u64, u64)> {
        let Some((rx, tx, adapter)) = sample else {
            self.rx_bps = None;
            self.tx_bps = None;
            self.adapter_name.clear();
            return None;
        };
        self.adapter_name = adapter;
        let result = if let Some(prev) = self.prev_at
            && rx >= self.prev_rx
            && tx >= self.prev_tx
        {
            let dt = now.duration_since(prev).as_secs_f64().max(0.2);
            let drx = rx - self.prev_rx;
            let dtx = tx - self.prev_tx;
            let current = ((drx as f64 / dt) as u64, (dtx as f64 / dt) as u64);
            if !self.session_incomplete {
                self.session_rx = Some(self.session_rx.unwrap_or(0).saturating_add(drx));
                self.session_tx = Some(self.session_tx.unwrap_or(0).saturating_add(dtx));
            }
            Some(current)
        } else {
            if self.prev_at.is_some() {
                self.session_incomplete = true;
                self.session_rx = None;
                self.session_tx = None;
            }
            None
        };
        (self.prev_rx, self.prev_tx, self.prev_at) = (rx, tx, Some(now));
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
}

pub fn read_total_net_bytes() -> Option<(u64, u64, String)> {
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
        let mut hw_rx = 0u64;
        let mut hw_tx = 0u64;
        let mut hw_best_traffic = 0u64;
        let mut hw_best_name = String::new();
        let mut hw_count = 0usize;

        let mut fb_rx = 0u64;
        let mut fb_tx = 0u64;
        let mut fb_best_traffic = 0u64;
        let mut fb_best_name = String::new();
        let mut fb_count = 0usize;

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
            let total = r.InOctets.saturating_add(r.OutOctets);
            if is_hardware {
                hw_count += 1;
                hw_rx = hw_rx.saturating_add(r.InOctets);
                hw_tx = hw_tx.saturating_add(r.OutOctets);
                if total >= hw_best_traffic {
                    hw_best_traffic = total;
                    let alias = alias_of(r);
                    if !alias.is_empty() {
                        hw_best_name = alias;
                    }
                }
            } else {
                fb_count += 1;
                fb_rx = fb_rx.saturating_add(r.InOctets);
                fb_tx = fb_tx.saturating_add(r.OutOctets);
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
        if hw_count > 0 {
            Some((hw_rx, hw_tx, hw_best_name))
        } else if fb_count > 0 {
            Some((fb_rx, fb_tx, fb_best_name))
        } else {
            None
        }
    }
}

pub fn format_speed(bps: u64) -> String {
    if bps >= 1_048_576 {
        format!("{:.1} MB/s", bps as f64 / 1_048_576.0)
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

        slot.publish(Some((10, 20, "adapter".to_owned())), start);
        assert_eq!(
            slot.take(&mut seen),
            Some((Some((10, 20, "adapter".to_owned())), start))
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
}

// --- System & Bluetooth Battery ---
