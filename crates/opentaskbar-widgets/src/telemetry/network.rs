#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
use crate::telemetry::*;

#[derive(Clone, Copy)]
pub enum MediaCommand {
    TogglePlayback,
    Previous,
    Next,
}

// --- Network Speed ---

#[derive(Default)]
pub struct NetSpeedSampler {
    pub(crate) prev_rx: u64,
    pub(crate) prev_tx: u64,
    pub(crate) prev_at: Option<Instant>,
    /// Last time a real adapter read was attempted (shared-cache throttle).
    last_attempt: Option<Instant>,
    pub rx_bps: Option<u64>,
    pub tx_bps: Option<u64>,
    pub session_rx: Option<u64>,
    pub session_tx: Option<u64>,
    pub adapter_name: String,
    pub(crate) session_incomplete: bool,
}

impl NetSpeedSampler {
    pub fn sample(&mut self) -> Option<(u64, u64)> {
        self.apply_sample(read_total_net_bytes(), Instant::now())
    }

    /// Samples at most once per `min_interval`; repeated calls in between reuse the
    /// last readings. Two dock runtimes sharing one sampler therefore read the
    /// adapter once per interval instead of once per dock tick.
    pub fn sample_shared(&mut self, min_interval: Duration) -> Option<(u64, u64)> {
        let now = Instant::now();
        if self
            .last_attempt
            .is_some_and(|at| now.duration_since(at) < min_interval)
        {
            return self.rx_bps.zip(self.tx_bps);
        }
        self.last_attempt = Some(now);
        self.apply_sample(read_total_net_bytes(), now)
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
        format!("{} MB/s", culture_number(bps as f64 / 1_048_576.0, 1))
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

// --- System & Bluetooth Battery ---
