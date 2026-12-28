//! Real-time Microsoft-Windows-Kernel-Network trace that adds every TCP and UDP
//! payload to the sending or receiving process. Starting it needs an
//! administrator token; only the elevated helper calls [`Session::start`].

use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{ERROR_SUCCESS, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER,
    EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES,
    EVENT_TRACE_REAL_TIME_MODE, EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD,
    PROCESS_TRACE_MODE_REAL_TIME, PROCESSTRACE_HANDLE, ProcessTrace, StartTraceW,
    TRACE_LEVEL_INFORMATION, WNODE_FLAG_TRACED_GUID,
};
use windows_sys::core::GUID;

use super::{ProcessTraffic, wide};

/// Base ETW session name; suffixed with the Windows session id so concurrent
/// interactive/RDP helpers never stop or hijack each other's trace.
const SESSION_NAME: &str = "OpenTaskbar-NetMonitor";

fn current_session_id() -> Option<u32> {
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    unsafe extern "system" {
        fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
    }
    let mut session = 0u32;
    // SAFETY: `session` is a valid aligned out-parameter for the current process id.
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &raw mut session) };
    (ok != 0).then_some(session)
}

fn session_name_for(session_id: Option<u32>) -> String {
    match session_id {
        Some(id) => format!("{SESSION_NAME}-{id}"),
        None => SESSION_NAME.to_owned(),
    }
}
/// Microsoft-Windows-Kernel-Network.
static KERNEL_NETWORK: GUID = GUID::from_u128(0x7dd4_2a49_5329_4832_8dfd_43d9_7915_3a88);
/// `KERNEL_NETWORK_KEYWORD_IPV4 | KERNEL_NETWORK_KEYWORD_IPV6`.
const KEYWORDS_IP: u64 = 0x10 | 0x20;
/// Buffer size in KB and buffer counts: enough for sustained gigabit traffic
/// without lost events, a few hundred KB of nonpaged pool at most.
const BUFFER_KB: u32 = 64;
const MIN_BUFFERS: u32 = 4;
const MAX_BUFFERS: u32 = 16;
/// Seconds between buffer flushes, so a quiet link still reports promptly.
const FLUSH_SECONDS: u32 = 1;

/// Bytes received and sent per process id.
pub(crate) type Totals = HashMap<u32, (u64, u64)>;

/// Events buffered between the trace callback and the publisher: big enough
/// for a second of busy traffic, so the callback almost never blocks.
pub(crate) const EVENT_BUFFER: usize = 4096;

/// Single-producer/single-consumer ring of transfers. ETW invokes the callback
/// on the consumer thread that called `ProcessTrace` (the only producer), and
/// the helper's publish loop is the only consumer.
struct EventRing {
    slots: Vec<UnsafeCell<Transfer>>,
    /// Next slot the producer writes.
    head: AtomicUsize,
    /// Next slot the consumer reads.
    tail: AtomicUsize,
}

// SAFETY: the producer writes only the slot at its `head` and publishes it with
// a release store; the consumer reads only slots below a `head` it loaded with
// an acquire load and frees them with a release store of `tail`. A slot is
// therefore never read and written at the same time, and `Transfer` is `Copy`.
unsafe impl Sync for EventRing {}

impl EventRing {
    fn new() -> Self {
        let slot = || {
            UnsafeCell::new(Transfer {
                pid: 0,
                direction: Direction::Sent,
                bytes: 0,
            })
        };
        Self {
            slots: (0..EVENT_BUFFER).map(|_| slot()).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Queues one transfer; gives it back when the ring is full.
    fn push(&self, transfer: Transfer) -> Result<(), Transfer> {
        let head = self.head.load(Ordering::Relaxed);
        let tail = self.tail.load(Ordering::Acquire);
        if head.wrapping_sub(tail) >= EVENT_BUFFER {
            return Err(transfer);
        }
        // SAFETY: fewer than EVENT_BUFFER entries are queued, so this slot is
        // not being read by the consumer; only the producer writes slots.
        unsafe { *self.slots[head % EVENT_BUFFER].get() = transfer };
        self.head.store(head.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    fn pop(&self) -> Option<Transfer> {
        let tail = self.tail.load(Ordering::Relaxed);
        let head = self.head.load(Ordering::Acquire);
        if tail == head {
            return None;
        }
        // SAFETY: the producer published this slot before storing `head`, and
        // it cannot reuse the slot until `tail` advances past it.
        let transfer = unsafe { *self.slots[tail % EVENT_BUFFER].get() };
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some(transfer)
    }
}

/// The shared counters the ETW callback and the helper both use.
pub(crate) struct Counters {
    totals: Mutex<Totals>,
    ring: EventRing,
}

impl Default for Counters {
    fn default() -> Self {
        Self {
            totals: Mutex::new(Totals::new()),
            ring: EventRing::new(),
        }
    }
}

impl Counters {
    /// Counts one transfer without taking the totals lock while the ring has
    /// room; only a full ring (the publisher fell behind) locks per event.
    pub(crate) fn record(&self, transfer: Transfer) {
        if let Err(transfer) = self.ring.push(transfer)
            && let Ok(mut totals) = self.totals.lock()
        {
            add_transfer(&mut totals, transfer);
        }
    }

    /// Per-process totals for publishing: buffered events are merged first, so
    /// no byte is lost or delayed past one publish.
    pub(crate) fn snapshot(&self) -> Vec<ProcessTraffic> {
        let mut batch = Totals::new();
        while let Some(transfer) = self.ring.pop() {
            add_transfer(&mut batch, transfer);
        }
        let Ok(mut totals) = self.totals.lock() else {
            return Vec::new();
        };
        for (pid, (received, sent)) in batch {
            let entry = totals.entry(pid).or_default();
            entry.0 = entry.0.saturating_add(received);
            entry.1 = entry.1.saturating_add(sent);
        }
        totals
            .iter()
            .map(|(&pid, &(received, sent))| ProcessTraffic {
                pid,
                received,
                sent,
            })
            .collect()
    }

    /// Runs `f` over the totals under their lock.
    pub(crate) fn with_totals<R>(&self, f: impl FnOnce(&mut Totals) -> R) -> Option<R> {
        self.totals.lock().ok().map(|mut totals| f(&mut totals))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Sent,
    Received,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    V4,
    V6,
}

/// One TCP or UDP payload attributed to a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Transfer {
    pub(crate) pid: u32,
    pub(crate) direction: Direction,
    pub(crate) bytes: u32,
}

/// Data-transfer events of the provider; connection and retransmit events are
/// ignored.
fn event_kind(id: u16) -> Option<(Direction, Family)> {
    Some(match id {
        10 | 42 => (Direction::Sent, Family::V4),
        11 | 43 => (Direction::Received, Family::V4),
        26 | 58 => (Direction::Sent, Family::V6),
        27 | 59 => (Direction::Received, Family::V6),
        _ => return None,
    })
}

fn is_loopback_v4(address: &[u8]) -> bool {
    address.first() == Some(&127)
}

fn is_loopback_v6(address: &[u8]) -> bool {
    const LOOPBACK: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    // IPv4-mapped (::ffff:127.x.x.x) loopback counts too.
    address == LOOPBACK
        || (address.len() == 16
            && address[..10].iter().all(|&b| b == 0)
            && address[10..12] == [0xff, 0xff]
            && address[12] == 127)
}

/// Parses a data event payload: `PID`, `size`, `daddr`, `saddr`, ... with the
/// addresses 4 or 16 bytes long. Loopback traffic never crosses the network,
/// so it is dropped like Task Manager does.
pub(crate) fn parse_transfer(id: u16, data: &[u8]) -> Option<Transfer> {
    let (direction, family) = event_kind(id)?;
    let pid = u32::from_le_bytes(data.get(0..4)?.try_into().ok()?);
    let bytes = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
    let loopback = match family {
        Family::V4 => is_loopback_v4(data.get(8..12)?) || is_loopback_v4(data.get(12..16)?),
        Family::V6 => is_loopback_v6(data.get(8..24)?) || is_loopback_v6(data.get(24..40)?),
    };
    (!loopback && bytes > 0).then_some(Transfer {
        pid,
        direction,
        bytes,
    })
}

pub(crate) fn add_transfer(counters: &mut HashMap<u32, (u64, u64)>, transfer: Transfer) {
    let entry = counters.entry(transfer.pid).or_default();
    let bytes = u64::from(transfer.bytes);
    match transfer.direction {
        Direction::Received => entry.0 = entry.0.saturating_add(bytes),
        Direction::Sent => entry.1 = entry.1.saturating_add(bytes),
    }
}

fn is_kernel_network(provider: &GUID) -> bool {
    (
        provider.data1,
        provider.data2,
        provider.data3,
        provider.data4,
    ) == (
        KERNEL_NETWORK.data1,
        KERNEL_NETWORK.data2,
        KERNEL_NETWORK.data3,
        KERNEL_NETWORK.data4,
    )
}

unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    // SAFETY: ETW passes a record valid for the duration of the callback.
    let Some(record) = (unsafe { record.as_ref() }) else {
        return;
    };
    if !is_kernel_network(&record.EventHeader.ProviderId) || record.UserData.is_null() {
        return;
    }
    // SAFETY: UserData points at UserDataLength bytes for this callback.
    let data = unsafe {
        std::slice::from_raw_parts(
            record.UserData.cast::<u8>(),
            usize::from(record.UserDataLength),
        )
    };
    let Some(transfer) = parse_transfer(record.EventHeader.EventDescriptor.Id, data) else {
        return;
    };
    // SAFETY: UserContext is the `Counters` the owning `Session` keeps alive
    // until its consumer thread has returned.
    let counters = unsafe { &*record.UserContext.cast::<Counters>() };
    counters.record(transfer);
}

/// `EVENT_TRACE_PROPERTIES` followed by room for the session name, 8-byte aligned.
fn trace_properties(session_name: &str) -> Vec<u64> {
    let name_bytes = (session_name.encode_utf16().count() + 1) * size_of::<u16>();
    let total = size_of::<EVENT_TRACE_PROPERTIES>() + name_bytes;
    let mut buffer = vec![0u64; total.div_ceil(8)];
    // SAFETY: the buffer is zeroed, aligned and large enough for the struct.
    let properties = unsafe { &mut *buffer.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>() };
    properties.Wnode.BufferSize = total as u32;
    properties.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    // Query performance counter timestamps.
    properties.Wnode.ClientContext = 1;
    properties.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    properties.BufferSize = BUFFER_KB;
    properties.MinimumBuffers = MIN_BUFFERS;
    properties.MaximumBuffers = MAX_BUFFERS;
    properties.FlushTimer = FLUSH_SECONDS;
    properties.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    buffer
}

/// Stops the named session, if any; its real-time consumer then returns.
fn stop_session(session_name: &str) {
    let mut properties = trace_properties(session_name);
    let name = wide(session_name);
    // SAFETY: properties sized for the struct plus the logger name.
    unsafe {
        ControlTraceW(
            CONTROLTRACE_HANDLE::default(),
            name.as_ptr(),
            properties.as_mut_ptr().cast(),
            EVENT_TRACE_CONTROL_STOP,
        );
    }
}

/// A running trace session and its consumer thread; stopped on drop.
pub(crate) struct Session {
    name: String,
    trace: PROCESSTRACE_HANDLE,
    consumer: Option<JoinHandle<()>>,
    _counters: Arc<Counters>,
}

impl Session {
    /// Starts the session and consumes it on a background thread. The error is
    /// the failing Win32 status (`ERROR_ACCESS_DENIED` without elevation).
    pub(crate) fn start(counters: Arc<Counters>) -> Result<Self, u32> {
        let session_name = session_name_for(current_session_id());
        stop_session(&session_name);
        let name = wide(&session_name);
        let mut properties = trace_properties(&session_name);
        let mut control = CONTROLTRACE_HANDLE::default();
        // SAFETY: properties sized for the struct plus the logger name.
        let status = unsafe {
            StartTraceW(
                &raw mut control,
                name.as_ptr(),
                properties.as_mut_ptr().cast(),
            )
        };
        if status != ERROR_SUCCESS {
            return Err(status);
        }
        // SAFETY: `control` is the session started above; the GUID outlives the call.
        let status = unsafe {
            EnableTraceEx2(
                control,
                &raw const KERNEL_NETWORK,
                EVENT_CONTROL_CODE_ENABLE_PROVIDER,
                TRACE_LEVEL_INFORMATION as u8,
                KEYWORDS_IP,
                0,
                0,
                std::ptr::null(),
            )
        };
        if status != ERROR_SUCCESS {
            stop_session(&session_name);
            return Err(status);
        }
        let mut name = name;
        // SAFETY: an all-zero EVENT_TRACE_LOGFILEW is a valid empty descriptor.
        let mut logfile: EVENT_TRACE_LOGFILEW = unsafe { std::mem::zeroed() };
        logfile.LoggerName = name.as_mut_ptr();
        logfile.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        logfile.Anonymous2.EventRecordCallback = Some(on_event);
        logfile.Context = Arc::as_ptr(&counters).cast_mut().cast();
        // SAFETY: the descriptor and its name are valid for the call; the
        // context stays alive in `Session::_counters` until the consumer ends.
        let trace = unsafe { OpenTraceW(&raw mut logfile) };
        if trace.Value == INVALID_HANDLE_VALUE as usize as u64 {
            stop_session(&session_name);
            return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32);
        }
        let consumer = std::thread::Builder::new()
            .name("opentaskbar-net-monitor-etw".to_owned())
            .spawn(move || {
                // SAFETY: `trace` stays open until `Session::drop` joins this thread.
                unsafe {
                    ProcessTrace(&raw const trace, 1, std::ptr::null(), std::ptr::null());
                }
            });
        let Ok(consumer) = consumer else {
            stop_session(&session_name);
            // SAFETY: opened above and not processed by any thread.
            unsafe { CloseTrace(trace) };
            return Err(windows_sys::Win32::Foundation::ERROR_NOT_ENOUGH_MEMORY);
        };
        Ok(Self {
            name: session_name,
            trace,
            consumer: Some(consumer),
            _counters: counters,
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Stopping the session ends ProcessTrace; join before the counters the
        // callback writes to are released.
        stop_session(&self.name);
        // SAFETY: the handle came from OpenTraceW and is closed once.
        unsafe { CloseTrace(self.trace) };
        if let Some(consumer) = self.consumer.take() {
            let _joined = consumer.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_names_are_scoped_per_windows_session() {
        assert_ne!(session_name_for(Some(1)), session_name_for(Some(2)));
        assert_eq!(session_name_for(Some(3)), "OpenTaskbar-NetMonitor-3");
        assert_eq!(session_name_for(None), "OpenTaskbar-NetMonitor");
    }
}
