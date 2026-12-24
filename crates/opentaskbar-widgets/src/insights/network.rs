//! Daily transfer totals and the latency check.

use std::collections::VecDeque;
use std::mem::{size_of, size_of_val};
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::time::{Duration, Instant};

use opentaskbar_core::days_from_civil;
use windows_sys::Win32::Foundation::{
    ERROR_BUFFER_OVERFLOW, HANDLE, INVALID_HANDLE_VALUE, NO_ERROR,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetAdaptersInfo, GetBestInterface, ICMP_ECHO_REPLY, IP_ADAPTER_INFO, IP_ADDR_STRING,
    IP_SUCCESS, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho,
};

use crate::telemetry::local_clock_info;

/// Maximum number of local days retained in [`DailyUsageLog`].
pub const USAGE_MAX_DAYS: usize = 90;

/// Rolling day count shown in the summary row of the Network flyout.
pub const USAGE_WINDOW_DAYS: usize = 7;

/// Maximum kept ping samples used to compute packet loss.
pub const LATENCY_HISTORY_CAP: usize = 20;

/// ICMP echo timeout in milliseconds.
pub const LATENCY_TIMEOUT_MS: u32 = 1_000;

/// Minimum spacing between outgoing ICMP probes.
pub const LATENCY_MIN_INTERVAL: Duration = Duration::from_secs(2);

const USAGE_FORMAT_VERSION: u64 = 1;
const MAX_ADAPTER_INFO_BYTES: u32 = 1024 * 1024;
const MAX_ADAPTER_LIST_WALK: usize = 256;

/// Fixed 32-byte ICMP echo payload that names neither the user nor the app.
const PING_PAYLOAD: [u8; 32] = *b"abcdefghijklmnopqrstuvwabcdefghi";

/// Validated local calendar date (`YYYY-MM-DD`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalDay {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl LocalDay {
    /// Creates a validated local date, returning `None` for out-of-range fields.
    #[must_use]
    pub const fn new(year: i32, month: u32, day: u32) -> Option<Self> {
        if year < 1970 || year > 9999 || month < 1 || month > 12 {
            return None;
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Current local calendar date from Windows local time.
    #[must_use]
    pub fn today() -> Self {
        let info = local_clock_info();
        Self::new(info.year, info.month, info.day).unwrap_or(Self {
            year: 1970,
            month: 1,
            day: 1,
        })
    }

    /// Parses a strict `"YYYY-MM-DD"` date string.
    #[must_use]
    pub fn parse_iso(text: &str) -> Option<Self> {
        if text.len() != 10 || !text.is_ascii() {
            return None;
        }
        let bytes = text.as_bytes();
        if bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        let year: i32 = text[0..4].parse().ok()?;
        let month: u32 = text[5..7].parse().ok()?;
        let day: u32 = text[8..10].parse().ok()?;
        Self::new(year, month, day)
    }

    /// Formats this date as `"YYYY-MM-DD"`.
    #[must_use]
    pub fn to_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Days since 1970-01-01.
    #[must_use]
    pub fn days_since_epoch(self) -> i64 {
        days_from_civil(
            i64::from(self.year),
            i64::from(self.month),
            i64::from(self.day),
        )
    }
}

const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

const fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// One local day's accumulated received and sent byte totals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DailyUsageEntry {
    pub day: LocalDay,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// Bounded per-day local transfer log (at most [`USAGE_MAX_DAYS`] days).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DailyUsageLog {
    entries: Vec<DailyUsageEntry>,
}

impl DailyUsageLog {
    /// Adds `(rx_delta, tx_delta)` to `day` using saturating arithmetic.
    /// Returns `true` when at least one byte was added.
    pub fn record_delta(&mut self, day: LocalDay, rx_delta: u64, tx_delta: u64) -> bool {
        if rx_delta == 0 && tx_delta == 0 {
            return false;
        }
        match self.entries.binary_search_by_key(&day, |e| e.day) {
            Ok(idx) => {
                self.entries[idx].rx_bytes = self.entries[idx].rx_bytes.saturating_add(rx_delta);
                self.entries[idx].tx_bytes = self.entries[idx].tx_bytes.saturating_add(tx_delta);
            }
            Err(idx) => {
                self.entries.insert(
                    idx,
                    DailyUsageEntry {
                        day,
                        rx_bytes: rx_delta,
                        tx_bytes: tx_delta,
                    },
                );
                self.trim_to_bound();
            }
        }
        true
    }

    /// Totals recorded for `day`, or `(0, 0)` when no traffic was logged that day.
    #[must_use]
    pub fn for_day(&self, day: LocalDay) -> (u64, u64) {
        self.entries
            .binary_search_by_key(&day, |e| e.day)
            .map_or((0, 0), |idx| {
                (self.entries[idx].rx_bytes, self.entries[idx].tx_bytes)
            })
    }

    /// Saturating sum over the `days` calendar days ending on `today` (inclusive).
    #[must_use]
    pub fn sum_last_days(&self, today: LocalDay, days: usize) -> (u64, u64) {
        if days == 0 {
            return (0, 0);
        }
        let end = today.days_since_epoch();
        let start = end.saturating_sub((days - 1) as i64);
        let mut rx = 0u64;
        let mut tx = 0u64;
        for entry in &self.entries {
            let d = entry.day.days_since_epoch();
            if (start..=end).contains(&d) {
                rx = rx.saturating_add(entry.rx_bytes);
                tx = tx.saturating_add(entry.tx_bytes);
            }
        }
        (rx, tx)
    }

    /// Chronologically sorted entries kept by the log.
    #[must_use]
    pub fn entries(&self) -> &[DailyUsageEntry] {
        &self.entries
    }

    /// Serializes the log to JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        let days: Vec<serde_json::Value> = self
            .entries
            .iter()
            .map(|entry| {
                serde_json::json!({
                    "date": entry.day.to_iso(),
                    "rx": entry.rx_bytes,
                    "tx": entry.tx_bytes,
                })
            })
            .collect();
        serde_json::json!({
            "version": USAGE_FORMAT_VERSION,
            "days": days,
        })
        .to_string()
    }

    /// Parses and validates a JSON log, rejecting corrupt or mismatched documents.
    #[must_use]
    pub fn from_json(text: &str) -> Option<Self> {
        let root: serde_json::Value = serde_json::from_str(text).ok()?;
        let obj = root.as_object()?;
        if obj.get("version").and_then(serde_json::Value::as_u64) != Some(USAGE_FORMAT_VERSION) {
            return None;
        }
        let raw_days = obj.get("days")?.as_array()?;
        let mut entries = Vec::with_capacity(raw_days.len().min(USAGE_MAX_DAYS));
        for item in raw_days {
            let entry_obj = item.as_object()?;
            let date_str = entry_obj.get("date")?.as_str()?;
            let day = LocalDay::parse_iso(date_str)?;
            let rx_bytes = entry_obj.get("rx")?.as_u64()?;
            let tx_bytes = entry_obj.get("tx")?.as_u64()?;
            entries.push(DailyUsageEntry {
                day,
                rx_bytes,
                tx_bytes,
            });
        }
        entries.sort_by_key(|e| e.day);
        if entries.windows(2).any(|w| w[0].day == w[1].day) {
            return None;
        }
        let mut log = Self { entries };
        log.trim_to_bound();
        Some(log)
    }

    fn trim_to_bound(&mut self) {
        if self.entries.len() > USAGE_MAX_DAYS {
            let drop_count = self.entries.len() - USAGE_MAX_DAYS;
            self.entries.drain(..drop_count);
        }
    }
}

/// Converts `NetSpeedSampler` session byte totals into once-per-generation deltas.
///
/// The first valid reading establishes a baseline without emitting a delta.
/// Repeated calls with the same `sample_generation` (from multiple docks sharing
/// state) emit `(0, 0)`. Counter resets (`None` or a smaller value) re-baseline
/// without emitting a spike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionDeltaTracker {
    generation: Option<u64>,
    rx_total: Option<u64>,
    tx_total: Option<u64>,
}

impl SessionDeltaTracker {
    /// Consumes one sampler snapshot and returns the `(rx_delta, tx_delta)` bytes
    /// since the previous accepted reading.
    pub fn update(
        &mut self,
        sample_generation: u64,
        session_rx: Option<u64>,
        session_tx: Option<u64>,
    ) -> (u64, u64) {
        if self.generation == Some(sample_generation) {
            return (0, 0);
        }
        self.generation = Some(sample_generation);

        let (Some(rx), Some(tx)) = (session_rx, session_tx) else {
            self.rx_total = None;
            self.tx_total = None;
            return (0, 0);
        };

        let delta = match (self.rx_total, self.tx_total) {
            (Some(prev_rx), Some(prev_tx)) if rx >= prev_rx && tx >= prev_tx => {
                (rx - prev_rx, tx - prev_tx)
            }
            _ => (0, 0),
        };
        self.rx_total = Some(rx);
        self.tx_total = Some(tx);
        delta
    }
}

/// Configured ping destination.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LatencyTarget {
    /// System default IPv4 gateway.
    #[default]
    DefaultGateway,
    /// User-supplied host name or IPv4 address.
    Host(String),
}

impl LatencyTarget {
    #[must_use]
    pub fn from_setting(setting: Option<String>) -> Self {
        setting.map_or(Self::DefaultGateway, Self::Host)
    }
}

/// Outcome of one ICMP echo probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PingProbeOutcome {
    /// Target replied with round-trip time in milliseconds.
    Reply { rtt_ms: u32 },
    /// Target resolved and echo was sent, but no reply arrived in time.
    NoReply,
    /// Default gateway was unavailable or host resolution failed (no echo sent).
    UnreachableTarget,
}

/// User-visible ping status distinguishing measuring, target resolution failure,
/// no reply, and a live RTT reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LatencyStatus {
    Measuring,
    TargetUnavailable,
    NoReply,
    Value { rtt_ms: u32 },
}

/// Rounded packet loss percentage (`0..=100`) over `results`, or `None` when no
/// probes were sent. `Some(_)` entries count as received; `None` entries as lost.
#[must_use]
pub fn packet_loss_percent(results: &VecDeque<Option<u32>>) -> Option<u32> {
    let sent = results.len();
    if sent == 0 {
        return None;
    }
    let lost = results.iter().filter(|entry| entry.is_none()).count();
    Some(((lost * 100 + sent / 2) / sent).min(100) as u32)
}

/// Pure state machine for single-flight, rate-limited latency checks with
/// generation-guarded target changes.
#[derive(Clone, Debug, Default)]
pub struct LatencyTracker {
    target: LatencyTarget,
    generation: u64,
    in_flight: bool,
    last_started: Option<Instant>,
    last_outcome: Option<PingProbeOutcome>,
    results: VecDeque<Option<u32>>,
}

impl LatencyTracker {
    /// Switches the active target, clearing kept results and bumping the
    /// generation so any in-flight probe for the old target is dropped.
    pub fn set_target(&mut self, target: LatencyTarget) {
        if self.target == target {
            return;
        }
        self.target = target;
        self.generation = self.generation.wrapping_add(1);
        self.last_started = None;
        self.last_outcome = None;
        self.results.clear();
    }

    /// Claims a probe slot when no probe is in flight and [`LATENCY_MIN_INTERVAL`]
    /// has elapsed since the previous start.
    pub fn begin_probe(&mut self, now: Instant) -> Option<(u64, LatencyTarget)> {
        if self.in_flight {
            return None;
        }
        if self
            .last_started
            .is_some_and(|at| now.saturating_duration_since(at) < LATENCY_MIN_INTERVAL)
        {
            return None;
        }
        self.in_flight = true;
        self.last_started = Some(now);
        Some((self.generation, self.target.clone()))
    }

    /// Releases the in-flight slot if submitting the probe to the worker pool failed.
    pub fn abort_probe(&mut self) {
        self.in_flight = false;
    }

    /// Records a finished probe for `generation`. Returns `false` and drops the
    /// result when the target changed while the probe was in flight.
    pub fn finish_probe(&mut self, generation: u64, outcome: PingProbeOutcome) -> bool {
        self.in_flight = false;
        if generation != self.generation {
            return false;
        }
        self.last_outcome = Some(outcome);
        match outcome {
            PingProbeOutcome::Reply { rtt_ms } => self.push_result(Some(rtt_ms)),
            PingProbeOutcome::NoReply => self.push_result(None),
            PingProbeOutcome::UnreachableTarget => {}
        }
        true
    }

    /// Current display status for the active target.
    #[must_use]
    pub const fn status(&self) -> LatencyStatus {
        match self.last_outcome {
            None => LatencyStatus::Measuring,
            Some(PingProbeOutcome::UnreachableTarget) => LatencyStatus::TargetUnavailable,
            Some(PingProbeOutcome::NoReply) => LatencyStatus::NoReply,
            Some(PingProbeOutcome::Reply { rtt_ms }) => LatencyStatus::Value { rtt_ms },
        }
    }

    /// Rounded packet loss percentage over the kept results, or `None` if no
    /// probes have been sent for the current target.
    #[must_use]
    pub fn packet_loss_percent(&self) -> Option<u32> {
        packet_loss_percent(&self.results)
    }

    /// Number of kept probe results (sent echoes) for the current target.
    #[must_use]
    pub fn sent_count(&self) -> usize {
        self.results.len()
    }

    fn push_result(&mut self, sample: Option<u32>) {
        if self.results.len() >= LATENCY_HISTORY_CAP {
            self.results.pop_front();
        }
        self.results.push_back(sample);
    }
}

/// RAII wrapper ensuring `IcmpCloseHandle` runs on every exit path.
struct IcmpHandle(HANDLE);

impl Drop for IcmpHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle returned by `IcmpCreateFile`.
        unsafe {
            IcmpCloseHandle(self.0);
        }
    }
}

/// Resolves `target` to an IPv4 address and sends one native ICMP echo probe.
/// Must be called on a background worker thread (performs routing/DNS/ICMP I/O).
#[must_use]
pub fn run_latency_probe(target: &LatencyTarget) -> PingProbeOutcome {
    let Some(addr) = resolve_target_ipv4(target) else {
        return PingProbeOutcome::UnreachableTarget;
    };
    icmp_ping_ipv4(addr, LATENCY_TIMEOUT_MS)
}

fn resolve_target_ipv4(target: &LatencyTarget) -> Option<Ipv4Addr> {
    match target {
        LatencyTarget::DefaultGateway => default_gateway_ipv4(),
        LatencyTarget::Host(host) => {
            if let Ok(ip) = host.parse::<Ipv4Addr>() {
                return Some(ip);
            }
            (host.as_str(), 0u16)
                .to_socket_addrs()
                .ok()?
                .find_map(|addr| match addr {
                    SocketAddr::V4(v4) => Some(*v4.ip()),
                    SocketAddr::V6(_) => None,
                })
        }
    }
}

fn parse_c_ipv4(raw: &[i8; 16]) -> Option<Ipv4Addr> {
    let mut bytes = [0u8; 16];
    let mut len = 0usize;
    for &ch in raw {
        if ch == 0 {
            break;
        }
        bytes[len] = ch as u8;
        len += 1;
    }
    let text = std::str::from_utf8(&bytes[..len]).ok()?.trim();
    let ip: Ipv4Addr = text.parse().ok()?;
    (!ip.is_unspecified()).then_some(ip)
}

fn first_gateway_in_list(head: &IP_ADDR_STRING) -> Option<Ipv4Addr> {
    if let Some(ip) = parse_c_ipv4(&head.IpAddress.String) {
        return Some(ip);
    }
    let mut next = head.Next;
    for _ in 0..MAX_ADAPTER_LIST_WALK {
        if next.is_null() {
            break;
        }
        // SAFETY: `next` belongs to the `GetAdaptersInfo` buffer that outlives this function.
        let node = unsafe { &*next };
        if let Some(ip) = parse_c_ipv4(&node.IpAddress.String) {
            return Some(ip);
        }
        next = node.Next;
    }
    None
}

/// Finds the default IPv4 gateway from the active routing table and adapter list.
fn default_gateway_ipv4() -> Option<Ipv4Addr> {
    let mut best_if_index = 0u32;
    let probe_dest = u32::from_ne_bytes([1, 1, 1, 1]);
    // SAFETY: `GetBestInterface` only inspects the local routing table and writes to `best_if_index`.
    let has_best = unsafe { GetBestInterface(probe_dest, &raw mut best_if_index) } == NO_ERROR;

    let mut buf_len = 16 * 1024u32;
    let mut words: Vec<u64> = Vec::new();
    let mut ok = false;
    for _ in 0..2 {
        if buf_len == 0 || buf_len > MAX_ADAPTER_INFO_BYTES {
            return None;
        }
        let word_len = (buf_len as usize).div_ceil(size_of::<u64>());
        words.resize(word_len, 0);
        // SAFETY: `words` is 8-byte aligned (>= align_of::<IP_ADAPTER_INFO>()) and has at least `buf_len` bytes.
        let status = unsafe {
            GetAdaptersInfo(
                words.as_mut_ptr().cast::<IP_ADAPTER_INFO>(),
                &raw mut buf_len,
            )
        };
        if status == NO_ERROR {
            ok = true;
            break;
        }
        if status != ERROR_BUFFER_OVERFLOW {
            return None;
        }
    }
    if !ok || words.is_empty() {
        return None;
    }

    let mut fallback: Option<Ipv4Addr> = None;
    let mut current = words.as_ptr().cast::<IP_ADAPTER_INFO>();
    for _ in 0..MAX_ADAPTER_LIST_WALK {
        if current.is_null() {
            break;
        }
        // SAFETY: `current` points into the initialized `GetAdaptersInfo` linked list inside `words`.
        let adapter = unsafe { &*current };
        if let Some(gw) = first_gateway_in_list(&adapter.GatewayList) {
            if has_best && adapter.Index == best_if_index {
                return Some(gw);
            }
            if fallback.is_none() {
                fallback = Some(gw);
            }
        }
        current = adapter.Next;
    }
    fallback
}

/// Sends a single native IPv4 ICMP echo request with a fixed 32-byte payload.
fn icmp_ping_ipv4(addr: Ipv4Addr, timeout_ms: u32) -> PingProbeOutcome {
    // SAFETY: `IcmpCreateFile` takes no pointers and returns a handle or `INVALID_HANDLE_VALUE`.
    let raw_handle = unsafe { IcmpCreateFile() };
    if raw_handle.is_null() || raw_handle == INVALID_HANDLE_VALUE {
        return PingProbeOutcome::UnreachableTarget;
    }
    let handle = IcmpHandle(raw_handle);

    const REPLY_WORDS: usize =
        (size_of::<ICMP_ECHO_REPLY>() + PING_PAYLOAD.len() + 8).div_ceil(size_of::<u64>());
    let mut reply_buf = [0u64; REPLY_WORDS];
    let dest = u32::from_ne_bytes(addr.octets());

    // SAFETY: `handle.0` is valid, `PING_PAYLOAD` is readable for 32 bytes, and `reply_buf`
    // is 8-byte aligned and large enough for `ICMP_ECHO_REPLY` + payload + 8-byte ICMP error.
    let replies = unsafe {
        IcmpSendEcho(
            handle.0,
            dest,
            PING_PAYLOAD.as_ptr().cast(),
            PING_PAYLOAD.len() as u16,
            std::ptr::null(),
            reply_buf.as_mut_ptr().cast(),
            size_of_val(&reply_buf) as u32,
            timeout_ms,
        )
    };
    if replies == 0 {
        return PingProbeOutcome::NoReply;
    }
    // SAFETY: `IcmpSendEcho` returned >= 1, so `reply_buf` starts with an initialized `ICMP_ECHO_REPLY`.
    let reply = unsafe { std::ptr::read_unaligned(reply_buf.as_ptr().cast::<ICMP_ECHO_REPLY>()) };
    if reply.Status == IP_SUCCESS {
        PingProbeOutcome::Reply {
            rtt_ms: reply.RoundTripTime,
        }
    } else {
        PingProbeOutcome::NoReply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> LocalDay {
        LocalDay::new(y, m, d).expect("valid test date")
    }

    #[test]
    fn session_delta_tracker_baselines_deduplicates_and_handles_resets() {
        let mut tracker = SessionDeltaTracker::default();
        // First reading is baseline only.
        assert_eq!(tracker.update(1, Some(1_000), Some(500)), (0, 0));
        // Repeated poll of the same generation (another dock) is counted once.
        assert_eq!(tracker.update(1, Some(1_000), Some(500)), (0, 0));
        // Normal increment.
        assert_eq!(tracker.update(2, Some(1_600), Some(750)), (600, 250));
        assert_eq!(tracker.update(2, Some(1_600), Some(750)), (0, 0));
        // Counter reset (smaller value) re-baselines without a spike.
        assert_eq!(tracker.update(3, Some(100), Some(50)), (0, 0));
        assert_eq!(tracker.update(4, Some(250), Some(90)), (150, 40));
        // Missing counters clear baseline; next valid reading re-baselines.
        assert_eq!(tracker.update(5, None, None), (0, 0));
        assert_eq!(tracker.update(6, Some(9_000), Some(4_000)), (0, 0));
        assert_eq!(tracker.update(7, Some(9_100), Some(4_050)), (100, 50));
    }

    #[test]
    fn daily_usage_log_tracks_day_changes_saturates_and_bounds_to_90_days() {
        let mut log = DailyUsageLog::default();
        let d1 = day(2026, 3, 1);
        let d2 = day(2026, 3, 2);
        assert!(!log.record_delta(d1, 0, 0));
        assert!(log.record_delta(d1, u64::MAX - 10, 50));
        assert!(log.record_delta(d1, 100, 25));
        assert_eq!(log.for_day(d1), (u64::MAX, 75));
        assert!(log.record_delta(d2, 200, 300));
        assert_eq!(log.for_day(d2), (200, 300));
        assert_eq!(log.sum_last_days(d2, 7), (u64::MAX, 375));

        // Fill more than 90 distinct days and verify oldest are evicted.
        let mut bounded = DailyUsageLog::default();
        let mut y = 2026;
        let mut m = 1;
        let mut d = 1;
        for i in 1..=105u64 {
            let cur = day(y, m, d);
            assert!(bounded.record_delta(cur, i, i * 2));
            d += 1;
            if d > days_in_month(y, m) {
                d = 1;
                m += 1;
                if m > 12 {
                    m = 1;
                    y += 1;
                }
            }
        }
        assert_eq!(bounded.entries().len(), USAGE_MAX_DAYS);
        assert_eq!(bounded.for_day(day(2026, 1, 1)), (0, 0));
        assert_eq!(bounded.entries().last().map(|e| e.rx_bytes), Some(105));
    }

    #[test]
    fn daily_usage_json_round_trips_and_rejects_corrupt_input() {
        let mut log = DailyUsageLog::default();
        log.record_delta(day(2026, 5, 10), 1234, 5678);
        log.record_delta(day(2026, 5, 11), 99, 0);
        let json = log.to_json();
        assert_eq!(DailyUsageLog::from_json(&json), Some(log));

        for corrupt in [
            "",
            "{}",
            r#"{"version":2,"days":[]}"#,
            r#"{"version":1,"days":"bad"}"#,
            r#"{"version":1,"days":[{"date":"2026-02-30","rx":1,"tx":1}]}"#,
            r#"{"version":1,"days":[{"date":"2026-05-01","rx":-1,"tx":1}]}"#,
            r#"{"version":1,"days":[{"date":"2026-05-01","rx":1,"tx":1},{"date":"2026-05-01","rx":2,"tx":2}]}"#,
            r#"{"version":1,"days":[{"date":"not-a-date","rx":1,"tx":1}]}"#,
        ] {
            assert_eq!(DailyUsageLog::from_json(corrupt), None, "{corrupt}");
        }
    }

    #[test]
    fn packet_loss_handles_zero_all_lost_and_mixed() {
        let mut results = VecDeque::new();
        assert_eq!(packet_loss_percent(&results), None);

        results.push_back(None);
        results.push_back(None);
        assert_eq!(packet_loss_percent(&results), Some(100));

        let mixed = VecDeque::from([Some(12), None, Some(15), Some(18)]);
        assert_eq!(packet_loss_percent(&mixed), Some(25));

        let all_ok = VecDeque::from([Some(8), Some(9)]);
        assert_eq!(packet_loss_percent(&all_ok), Some(0));
    }

    #[test]
    fn latency_tracker_drops_stale_target_results_and_caps_history() {
        let mut tracker = LatencyTracker::default();
        let t0 = Instant::now();
        assert_eq!(tracker.status(), LatencyStatus::Measuring);
        assert_eq!(tracker.packet_loss_percent(), None);

        let (gen_a, target_a) = tracker.begin_probe(t0).expect("first probe starts");
        assert_eq!(target_a, LatencyTarget::DefaultGateway);
        // Single-flight: cannot start a second while in flight.
        assert_eq!(tracker.begin_probe(t0 + Duration::from_secs(5)), None);

        // Target changes while the probe is in flight.
        tracker.set_target(LatencyTarget::Host("192.0.2.1".to_owned()));
        assert!(!tracker.finish_probe(gen_a, PingProbeOutcome::Reply { rtt_ms: 11 }));
        assert_eq!(tracker.status(), LatencyStatus::Measuring);
        assert_eq!(tracker.sent_count(), 0);

        // New probe for the new target succeeds; rate limit enforced within 2 s.
        let (gen_b, target_b) = tracker.begin_probe(t0).expect("new target starts");
        assert_eq!(target_b, LatencyTarget::Host("192.0.2.1".to_owned()));
        assert!(tracker.finish_probe(gen_b, PingProbeOutcome::Reply { rtt_ms: 14 }));
        assert_eq!(tracker.status(), LatencyStatus::Value { rtt_ms: 14 });
        assert_eq!(tracker.packet_loss_percent(), Some(0));
        assert_eq!(tracker.begin_probe(t0 + Duration::from_secs(1)), None);

        // History caps at 20 samples.
        for i in 1..=25u64 {
            let now = t0 + Duration::from_secs(i * 3);
            let (g, _) = tracker.begin_probe(now).expect("probe due");
            let outcome = if i <= 20 {
                PingProbeOutcome::NoReply
            } else {
                PingProbeOutcome::Reply { rtt_ms: 5 }
            };
            assert!(tracker.finish_probe(g, outcome));
        }
        assert_eq!(tracker.sent_count(), LATENCY_HISTORY_CAP);
        // Last 20 entries: 15 NoReply + 5 Reply = 75% loss.
        assert_eq!(tracker.packet_loss_percent(), Some(75));
    }
}
