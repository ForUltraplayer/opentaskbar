#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::redundant_closure_for_method_calls)]
use crate::wireless_battery::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, AtomicUsize};

pub struct Budget {
    pub(crate) deadline: Instant,
}

impl Budget {
    pub(crate) fn new(ms: u64) -> Self {
        Self {
            deadline: Instant::now() + Duration::from_millis(ms),
        }
    }

    pub(crate) fn expired(&self, cancel: &AtomicBool) -> bool {
        cancel.load(Ordering::Relaxed) || Instant::now() >= self.deadline
    }

    pub(crate) fn remaining_ms(&self) -> u32 {
        self.deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(u128::from(u32::MAX)) as u32
    }
}

// ---------------------------------------------------------------------------
// HID cihaz anlık görüntüsü
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct BatteryValueCap {
    pub(crate) is_feature: bool,
    pub(crate) report_id: u8,
    pub(crate) usage_page: u16,
    pub(crate) usage: u16,
    pub(crate) link_collection: u16,
    pub(crate) logical_min: i32,
    pub(crate) logical_max: i32,
    pub(crate) bit_size: u16,
}

#[derive(Clone)]
pub struct HidDevice {
    pub(crate) path: String,
    pub(crate) vid: u16,
    pub(crate) pid: u16,
    pub(crate) usage_page: u16,
    pub(crate) usage: u16,
    pub(crate) input_len: u16,
    pub(crate) output_len: u16,
    pub(crate) feature_len: u16,
    pub(crate) product: String,
    pub(crate) serial: String,
    /// `DEVPKEY_Device_ContainerId` of the owning physical device (empty when unknown or
    /// when it is the shared local-machine container).
    pub(crate) container: String,
    pub(crate) battery_caps: Vec<BatteryValueCap>,
}

impl HidDevice {
    /// Stable physical id: serial when the device reports one, otherwise the PnP container
    /// (shared by every HID collection of the same physical device), otherwise the path.
    /// Two distinct devices with the same VID/PID therefore never collapse, while the
    /// several top-level collections of one device do.
    pub(crate) fn id(&self, prefix: &str) -> String {
        let identity = if self.container.is_empty() {
            self.path.as_str()
        } else {
            self.container.as_str()
        };
        build_device_id(prefix, self.vid, self.pid, &self.serial, identity)
    }
}

/// Battery-related usages. `0x84:0x65` is the Power Device page's boolean **Overload**
/// flag and `0x85:0x66` RemainingCapacity is expressed in `CapacityMode` units (often mAh),
/// so neither is a percentage and both are deliberately excluded.
pub fn match_battery_usage(vc: &HidpValueCaps) -> Option<(u16, u16)> {
    let targets: &[u16] = match vc.usage_page {
        0x0006 => &[0x0020],
        0x0084 => &[0x00D0],
        0x0085 => &[0x0064, 0x0065, 0x0044],
        _ => &[],
    };
    for &target in targets {
        if vc.is_range == 0 {
            if vc.usage_or_usage_min == target {
                return Some((vc.usage_page, target));
            }
        } else if target >= vc.usage_or_usage_min && target <= vc.usage_max {
            return Some((vc.usage_page, target));
        }
    }
    None
}

pub fn extract_value_caps(
    pp: isize,
    report_type: u32,
    count: u16,
    is_feature: bool,
    out: &mut Vec<BatteryValueCap>,
) {
    if count == 0 || count > 256 {
        return;
    }
    let mut caps: Vec<HidpValueCaps> = std::iter::repeat_with(|| unsafe { std::mem::zeroed() })
        .take(count as usize)
        .collect();
    let mut length = count;
    let status = unsafe { HidP_GetValueCaps(report_type, caps.as_mut_ptr(), &mut length, pp) };
    if status != HIDP_STATUS_SUCCESS {
        return;
    }
    for cap in caps.iter().take(length as usize) {
        if let Some((usage_page, usage)) = match_battery_usage(cap) {
            out.push(BatteryValueCap {
                is_feature,
                report_id: cap.report_id,
                usage_page,
                usage,
                link_collection: cap.link_collection,
                logical_min: cap.logical_min,
                logical_max: cap.logical_max,
                bit_size: cap.bit_size,
            });
        }
    }
}

pub fn read_hid_string(handle: Handle, is_serial: bool) -> String {
    let mut buffer = vec![0u8; 512];
    let ok = unsafe {
        if is_serial {
            HidD_GetSerialNumberString(handle, buffer.as_mut_ptr(), buffer.len() as u32)
        } else {
            HidD_GetProductString(handle, buffer.as_mut_ptr(), buffer.len() as u32)
        }
    };
    if ok == 0 {
        String::new()
    } else {
        utf16_from_bytes(&buffer).trim().to_owned()
    }
}

pub fn enumerate_hid_devices() -> Vec<HidDevice> {
    enumerate_collections(false)
}

pub(super) fn enumerate_collection_metadata() -> Vec<HidDevice> {
    enumerate_collections(true)
}

fn enumerate_collections(metadata_only: bool) -> Vec<HidDevice> {
    let mut guid = HID_CLASS_GUID;
    unsafe { HidD_GetHidGuid(&mut guid) };
    let set = unsafe {
        SetupDiGetClassDevsW(
            &guid,
            std::ptr::null(),
            0,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if invalid(set) {
        return Vec::new();
    }
    let mut result = Vec::new();
    for index in 0..256u32 {
        let mut interface_data: SpDeviceInterfaceData = unsafe { std::mem::zeroed() };
        interface_data.cb_size = size_of::<SpDeviceInterfaceData>() as u32;
        if unsafe {
            SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &guid, index, &mut interface_data)
        } == 0
        {
            break;
        }
        let mut required = 0u32;
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &interface_data,
                std::ptr::null_mut(),
                0,
                &mut required,
                std::ptr::null_mut(),
            );
        }
        if required == 0 || required > 4096 {
            continue;
        }
        let mut detail = vec![0u8; required as usize];
        let cb_size = if size_of::<isize>() == 8 { 8u32 } else { 6u32 };
        detail[..4].copy_from_slice(&cb_size.to_le_bytes());
        let mut devinfo: SpDevinfoData = unsafe { std::mem::zeroed() };
        devinfo.cb_size = size_of::<SpDevinfoData>() as u32;
        if unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &interface_data,
                detail.as_mut_ptr(),
                required,
                std::ptr::null_mut(),
                (&mut devinfo as *mut SpDevinfoData).cast::<c_void>(),
            )
        } == 0
        {
            continue;
        }
        let path = utf16_from_detail(&detail);
        if path.is_empty() {
            continue;
        }
        let container = if metadata_only {
            String::new()
        } else {
            setupdi_prop_container(set, &devinfo)
                .filter(|c| !c.eq_ignore_ascii_case(LOCAL_MACHINE_CONTAINER))
                .unwrap_or_default()
        };
        let path_wide = wide(&path);
        let meta = unsafe {
            OwnedHandle::new(CreateFileW(
                path_wide.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                0,
            ))
        };
        let Some(meta) = meta else { continue };
        let mut attrs = HiddAttributes {
            size: size_of::<HiddAttributes>() as u32,
            ..Default::default()
        };
        if unsafe { HidD_GetAttributes(meta.raw(), &mut attrs) } == 0 {
            continue;
        }
        let mut pp = 0isize;
        if unsafe { HidD_GetPreparsedData(meta.raw(), &mut pp) } == 0 || pp == 0 {
            continue;
        }
        let mut caps: HidpCaps = unsafe { std::mem::zeroed() };
        let mut battery_caps = Vec::new();
        let valid_caps = unsafe { HidP_GetCaps(pp, &mut caps) } == HIDP_STATUS_SUCCESS;
        if valid_caps && !metadata_only {
            extract_value_caps(
                pp,
                HIDP_FEATURE,
                caps.number_feature_value_caps,
                true,
                &mut battery_caps,
            );
            extract_value_caps(
                pp,
                HIDP_INPUT,
                caps.number_input_value_caps,
                false,
                &mut battery_caps,
            );
        }
        unsafe { HidD_FreePreparsedData(pp) };
        if metadata_only && !valid_caps {
            continue;
        }
        result.push(HidDevice {
            path,
            vid: attrs.vendor_id,
            pid: attrs.product_id,
            usage_page: caps.usage_page,
            usage: caps.usage,
            input_len: caps.input_report_byte_length,
            output_len: caps.output_report_byte_length,
            feature_len: caps.feature_report_byte_length,
            product: read_hid_string(meta.raw(), false),
            serial: if metadata_only {
                String::new()
            } else {
                read_hid_string(meta.raw(), true)
            },
            container,
            battery_caps,
        });
        if result.len() >= 256 {
            break;
        }
    }
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    result
}

// ---------------------------------------------------------------------------
// Güvenli HID oturumu (sınırlı overlapped I/O + feature/output report)
// ---------------------------------------------------------------------------

struct OwnedHandleInner(Handle);

impl Drop for OwnedHandleInner {
    fn drop(&mut self) {
        // SAFETY: the inner handle is closed exactly once when the last owner drops.
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone)]
pub struct OwnedHandle(Arc<OwnedHandleInner>);

impl OwnedHandle {
    pub(crate) fn new(handle: Handle) -> Option<Self> {
        if invalid(handle) {
            None
        } else {
            Some(Self(Arc::new(OwnedHandleInner(handle))))
        }
    }

    pub(crate) fn raw(&self) -> Handle {
        self.0.0
    }
}

pub struct HidSession {
    pub(crate) handle: OwnedHandle,
}

impl HidSession {
    pub(crate) fn open(path: &str, feature_only: bool) -> Option<Self> {
        let access = if feature_only {
            0
        } else {
            GENERIC_READ | GENERIC_WRITE
        };
        let flags = if feature_only {
            0
        } else {
            FILE_FLAG_OVERLAPPED
        };
        let wide_path = wide(path);
        let handle = unsafe {
            CreateFileW(
                wide_path.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                flags,
                0,
            )
        };
        let handle = OwnedHandle::new(handle)?;
        if !feature_only && is_system_mouse_or_keyboard(handle.raw()) {
            return None;
        }
        Some(Self { handle })
    }

    /// Opens an overlapped read-only HID session (`GENERIC_READ`, no write access).
    /// Used by passive input-report readers such as `GamepadHid`.
    pub(crate) fn open_read_only(path: &str) -> Option<Self> {
        let wide_path = wide(path);
        let handle = unsafe {
            CreateFileW(
                wide_path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                0,
            )
        };
        let handle = OwnedHandle::new(handle)?;
        if is_system_mouse_or_keyboard(handle.raw()) {
            return None;
        }
        Some(Self { handle })
    }

    pub(super) fn flush_mouse_input(&self) -> Option<()> {
        // SAFETY: the session owns a live HID handle for this entire call.
        (unsafe { HidD_FlushQueue(self.handle.raw()) } != 0).then_some(())
    }
    pub(crate) fn get_feature(&self, buffer: &mut [u8]) -> bool {
        (unsafe { HidD_GetFeature(self.handle.raw(), buffer.as_mut_ptr(), buffer.len() as u32) })
            != 0
    }

    pub(crate) fn set_feature(&self, buffer: &[u8]) -> bool {
        (unsafe { HidD_SetFeature(self.handle.raw(), buffer.as_ptr(), buffer.len() as u32) }) != 0
    }

    pub(crate) fn get_input_report(&self, buffer: &mut [u8]) -> bool {
        (unsafe {
            HidD_GetInputReport(self.handle.raw(), buffer.as_mut_ptr(), buffer.len() as u32)
        }) != 0
    }

    pub(crate) fn set_output_report(&self, buffer: &[u8]) -> bool {
        // Do not turn process-wide pending-I/O saturation into an unbounded
        // synchronous fallback. The source worker will back off after the
        // current probe and retry on a later poll.
        if PendingIoPermit::admission_is_full() {
            return false;
        }
        (unsafe { HidD_SetOutputReport(self.handle.raw(), buffer.as_ptr(), buffer.len() as u32) })
            != 0
    }

    pub(crate) fn extract_usage_value(
        &self,
        is_feature: bool,
        usage_page: u16,
        link_collection: u16,
        usage: u16,
        report: &[u8],
    ) -> Option<u32> {
        let mut pp = 0isize;
        if unsafe { HidD_GetPreparsedData(self.handle.raw(), &mut pp) } == 0 || pp == 0 {
            return None;
        }
        let mut value = 0u32;
        let ok = unsafe {
            HidP_GetUsageValue(
                if is_feature { HIDP_FEATURE } else { HIDP_INPUT },
                usage_page,
                link_collection,
                usage,
                &mut value,
                pp,
                report.as_ptr(),
                report.len() as u32,
            )
        } == HIDP_STATUS_SUCCESS;
        unsafe { HidD_FreePreparsedData(pp) };
        if ok { Some(value) } else { None }
    }

    pub(crate) fn write_report(&self, report: &[u8], timeout_ms: u32) -> bool {
        if report.is_empty() {
            return false;
        }
        overlapped_io(&self.handle, true, timeout_ms, report, None).is_some_and(|n| n > 0)
    }

    pub(crate) fn read_report(&self, destination: &mut [u8], timeout_ms: u32) -> Option<usize> {
        if destination.is_empty() {
            return None;
        }
        overlapped_io(&self.handle, false, timeout_ms, &[], Some(destination))
    }

    /// Vendor write -> read exchange, skipping up to `4` unrelated packets within `timeout_ms`.
    pub(crate) fn transact(
        &self,
        request: &[u8],
        response: &mut [u8],
        timeout_ms: u32,
        validator: impl Fn(&[u8]) -> bool,
        cancel: &AtomicBool,
    ) -> Option<usize> {
        self.transact_bounded(request, response, timeout_ms, 4, validator, cancel)
    }

    /// Vendor write -> read exchange, skipping up to `max_reads` unrelated packets within
    /// `timeout_ms` so concurrent vendor software cannot hide the reply.
    pub(crate) fn transact_bounded(
        &self,
        request: &[u8],
        response: &mut [u8],
        timeout_ms: u32,
        max_reads: usize,
        validator: impl Fn(&[u8]) -> bool,
        cancel: &AtomicBool,
    ) -> Option<usize> {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if !self.write_report(request, timeout_ms) && !self.set_output_report(request) {
            return None;
        }
        read_until_valid(
            response,
            timeout_ms,
            max_reads,
            |buf, remaining| self.read_report(buf, remaining),
            validator,
            cancel,
        )
    }
}

/// Reads input reports until `validator` accepts one, skipping unrelated packets within
/// `timeout_ms` and at most `max_reads` reads. Exits immediately on `cancel` or a fast
/// non-timeout I/O failure (`None` returned in under 40 ms).
pub fn read_until_valid(
    response: &mut [u8],
    timeout_ms: u32,
    max_reads: usize,
    mut read_next: impl FnMut(&mut [u8], u32) -> Option<usize>,
    validator: impl Fn(&[u8]) -> bool,
    cancel: &AtomicBool,
) -> Option<usize> {
    let start = Instant::now();
    let mut reads = 0usize;
    while reads < max_reads {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let elapsed = start.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
        let remaining = timeout_ms.saturating_sub(elapsed);
        if remaining < 40 {
            break;
        }
        let read_start = Instant::now();
        match read_next(response, remaining) {
            Some(bytes) => {
                reads += 1;
                if validator(&response[..bytes]) {
                    return Some(bytes);
                }
            }
            None => {
                // `overlapped_io` clamps each wait slice to 300 ms; retry only when a slice
                // genuinely timed out and budget remains, never spinning on a fast I/O error.
                if read_start.elapsed().as_millis() < 40 || remaining <= 300 {
                    break;
                }
            }
        }
    }
    None
}

pub fn is_system_mouse_or_keyboard(handle: Handle) -> bool {
    let mut pp = 0isize;
    if unsafe { HidD_GetPreparsedData(handle, &mut pp) } == 0 || pp == 0 {
        return false;
    }
    let mut caps: HidpCaps = unsafe { std::mem::zeroed() };
    let status = unsafe { HidP_GetCaps(pp, &mut caps) };
    unsafe { HidD_FreePreparsedData(pp) };
    status == HIDP_STATUS_SUCCESS
        && caps.usage_page == 0x0001
        && matches!(caps.usage, 0x0002 | 0x0006)
}

const MAX_PENDING_IO: usize = 8;
const SOURCE_BACKOFF_MS: u64 = 5_000;

static PENDING_IO_COUNT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static PENDING_IO_ADMISSION_FULL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct PendingIoPermit;

fn try_acquire_pending_slot(counter: &AtomicUsize) -> bool {
    loop {
        let current = counter.load(Ordering::Acquire);
        if current >= MAX_PENDING_IO {
            return false;
        }
        if counter
            .compare_exchange(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return true;
        }
    }
}

impl PendingIoPermit {
    fn try_acquire() -> Option<Self> {
        if try_acquire_pending_slot(&PENDING_IO_COUNT) {
            Some(Self)
        } else {
            PENDING_IO_ADMISSION_FULL.with(|full| full.set(true));
            None
        }
    }

    fn admission_was_full() -> bool {
        PENDING_IO_ADMISSION_FULL.with(|full| full.replace(false))
    }

    fn admission_is_full() -> bool {
        if PENDING_IO_COUNT.load(Ordering::Acquire) >= MAX_PENDING_IO {
            PENDING_IO_ADMISSION_FULL.with(|full| full.set(true));
            true
        } else {
            PENDING_IO_ADMISSION_FULL.with(|full| full.get())
        }
    }
}

impl Drop for PendingIoPermit {
    fn drop(&mut self) {
        PENDING_IO_COUNT.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Heap-owned state of one overlapped transfer. The operation owns the original
/// device handle until completion, so the reaper never calls `GetOverlappedResult`
/// with a handle that the session has already closed.
pub(crate) struct PendingIoOperation {
    pub(crate) handle: OwnedHandle,
    pub(crate) overlapped: Overlapped,
    pub(crate) buffer: Box<[u8]>,
    pub(crate) event: Handle,
    _permit: PendingIoPermit,
}

impl Drop for PendingIoOperation {
    fn drop(&mut self) {
        // SAFETY: `event` is owned solely by this operation and is closed only
        // after the kernel has reported completion or cancellation.
        unsafe { CloseHandle(self.event) };
    }
}

pub(crate) struct PendingIoReaper {
    queue: Mutex<VecDeque<Box<PendingIoOperation>>>,
    wake_event: OnceLock<OwnedReaperEvent>,
    worker_state: AtomicU8,
}

const REAPER_NOT_STARTED: u8 = 0;
const REAPER_STARTING: u8 = 1;
const REAPER_READY: u8 = 2;
const REAPER_START_FAILED: u8 = 3;

struct OwnedReaperEvent(Handle);

impl OwnedReaperEvent {
    fn new(handle: Handle) -> Option<Self> {
        (!invalid(handle)).then_some(Self(handle))
    }

    fn raw(&self) -> Handle {
        self.0
    }
}

impl Drop for OwnedReaperEvent {
    fn drop(&mut self) {
        // SAFETY: the reaper owns this wake event for its process lifetime.
        unsafe { CloseHandle(self.0) };
    }
}

static PENDING_IO_REAPER: OnceLock<Arc<PendingIoReaper>> = OnceLock::new();
static PENDING_REAPER_START_FAILURES: AtomicU64 = AtomicU64::new(0);
static PENDING_REAPER_EVENT_FAILURES: AtomicU64 = AtomicU64::new(0);
static PENDING_REAPER_WAIT_FAILURES: AtomicU64 = AtomicU64::new(0);
static PENDING_REAPER_CONTROL_FAILURES: AtomicU64 = AtomicU64::new(0);

/// `CreateEventW` attempts made by one [`PendingIoReaper::ensure_ready`] call.
/// A later call retries, so a transient failure never disables the reaper for
/// the rest of the process lifetime.
const WAKE_EVENT_INIT_ATTEMPTS: usize = 3;

fn note_reaper_start_failure(error: &std::io::Error) {
    let total = PENDING_REAPER_START_FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
    if total <= 4 || total.is_power_of_two() {
        opentaskbar_core::log::event(
            "WirelessHidReaperStartFailed",
            &[("total", total.to_string()), ("error", error.to_string())],
        );
    }
}

fn note_reaper_event_create_failure(error: &std::io::Error) {
    let total = PENDING_REAPER_EVENT_FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
    // A failed creation is retried on a later call; log only the first one so
    // a persistently unavailable event cannot spam the diagnostics.
    if total == 1 {
        opentaskbar_core::log::event(
            "WirelessHidReaperEventCreateFailed",
            &[("error", error.to_string())],
        );
    }
}

fn note_reaper_wait_failure(error: &std::io::Error) {
    let total = PENDING_REAPER_WAIT_FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
    if total <= 4 || total.is_power_of_two() {
        opentaskbar_core::log::event(
            "WirelessHidReaperWaitFailed",
            &[("total", total.to_string()), ("error", error.to_string())],
        );
    }
}

fn note_reaper_control_failure(operation: &str, error: &std::io::Error) {
    let total = PENDING_REAPER_CONTROL_FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
    if total <= 4 || total.is_power_of_two() {
        opentaskbar_core::log::event(
            "WirelessHidReaperEventControlFailed",
            &[
                ("operation", operation.to_owned()),
                ("total", total.to_string()),
                ("error", error.to_string()),
            ],
        );
    }
}

fn create_reaper_event() -> Result<OwnedReaperEvent, std::io::Error> {
    // SAFETY: unnamed manual-reset event with default security attributes; the
    // returned handle is adopted by `OwnedReaperEvent` immediately.
    let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    OwnedReaperEvent::new(handle).ok_or_else(std::io::Error::last_os_error)
}

/// Publishes the reaper wake event if it is still missing. At most
/// [`WAKE_EVENT_INIT_ATTEMPTS`] creations are attempted per call and a failure
/// is never stored, so the next call retries after a transient error.
fn ensure_wake_event_with(
    wake_event: &OnceLock<OwnedReaperEvent>,
    mut create: impl FnMut() -> Result<OwnedReaperEvent, std::io::Error>,
) -> bool {
    if wake_event.get().is_some() {
        return true;
    }
    for _ in 0..WAKE_EVENT_INIT_ATTEMPTS {
        match create() {
            Ok(event) => {
                // A concurrent caller may have published first; its event is
                // kept and ours is closed by `OwnedReaperEvent::drop`.
                let _ = wake_event.set(event);
                return true;
            }
            Err(error) => note_reaper_event_create_failure(&error),
        }
    }
    wake_event.get().is_some()
}

impl PendingIoReaper {
    fn get() -> &'static Arc<Self> {
        PENDING_IO_REAPER.get_or_init(|| {
            Arc::new(Self {
                queue: Mutex::new(VecDeque::with_capacity(MAX_PENDING_IO)),
                wake_event: OnceLock::new(),
                worker_state: AtomicU8::new(REAPER_NOT_STARTED),
            })
        })
    }

    fn start_worker(self: &Arc<Self>) {
        if self.wake_event.get().is_none() {
            return;
        }
        let state = self.worker_state.load(Ordering::Acquire);
        if state == REAPER_READY || state == REAPER_STARTING {
            return;
        }
        if self
            .worker_state
            .compare_exchange(state, REAPER_STARTING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let worker = Arc::clone(self);
        if let Err(error) = std::thread::Builder::new()
            .name("hid-overlapped-reaper".to_owned())
            .spawn(move || worker.run())
        {
            self.worker_state
                .store(REAPER_START_FAILED, Ordering::Release);
            note_reaper_start_failure(&error);
        } else {
            self.worker_state.store(REAPER_READY, Ordering::Release);
        }
    }

    fn ensure_ready() -> bool {
        let reaper = Arc::clone(Self::get());
        if !ensure_wake_event_with(&reaper.wake_event, create_reaper_event) {
            return false;
        }
        reaper.start_worker();
        reaper.worker_state.load(Ordering::Acquire) == REAPER_READY
    }

    pub(crate) fn enqueue(operation: Box<PendingIoOperation>) {
        // A reaper transfer is also an unavailable-path signal for the source
        // worker: do not fall back to synchronous report I/O in this probe.
        PENDING_IO_ADMISSION_FULL.with(|full| full.set(true));
        let reaper = Arc::clone(Self::get());
        reaper.start_worker();
        let mut queue = reaper
            .queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Every queued operation already holds one of the `MAX_PENDING_IO`
        // permits, so this queue cannot exceed the same bound. Never drop an
        // operation defensively here: its IRP may still own the buffer.
        debug_assert!(queue.len() < MAX_PENDING_IO);
        queue.push_back(operation);
        drop(queue);
        if let Some(wake_event) = reaper.wake_event.get() {
            // SAFETY: the event is valid and owned by `reaper`; it is signalled
            // only to wake the reaper, never used as an I/O completion event.
            if unsafe { SetEvent(wake_event.raw()) } == 0 {
                note_reaper_control_failure("SetEvent", &std::io::Error::last_os_error());
            }
        }
    }

    fn run(self: Arc<Self>) {
        loop {
            let (wake_event, operation_events) = {
                let queue = self
                    .queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let Some(wake_event) = self.wake_event.get().map(OwnedReaperEvent::raw) else {
                    return;
                };
                let operation_events: Vec<Handle> =
                    queue.iter().map(|operation| operation.event).collect();
                drop(queue);
                (wake_event, operation_events)
            };
            let mut events = Vec::with_capacity(operation_events.len() + 1);
            events.push(wake_event);
            events.extend(operation_events);
            let wait = unsafe {
                WaitForMultipleObjects(events.len() as u32, events.as_ptr(), 0, u32::MAX)
            };
            if wait == WAIT_FAILED {
                note_reaper_wait_failure(&std::io::Error::last_os_error());
                // Keep the operation owners intact while avoiding a hot loop
                // if the OS rejects the wait set (for example during teardown).
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            if wait == WAIT_OBJECT_0 {
                // The wake event is manual-reset so multiple enqueues coalesce.
                // Reset after observing it; the next queue snapshot contains
                // every operation enqueued before the reset.
                if unsafe { ResetEvent(wake_event) } == 0 {
                    note_reaper_control_failure("ResetEvent", &std::io::Error::last_os_error());
                }
                continue;
            }
            if wait < WAIT_OBJECT_0 + 1 || wait >= WAIT_OBJECT_0 + events.len() as u32 {
                continue;
            }
            let index = (wait - WAIT_OBJECT_0 - 1) as usize;
            let mut queue = self
                .queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut transferred = 0u32;
            let completed = {
                let Some(operation) = queue.get(index) else {
                    continue;
                };
                let result = unsafe {
                    GetOverlappedResult(
                        operation.handle.raw(),
                        &raw const operation.overlapped,
                        &raw mut transferred,
                        0,
                    )
                };
                result != 0
            };
            let incomplete = !completed && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE;
            if incomplete {
                // A manual-reset event can remain signalled while a driver
                // transiently reports `ERROR_IO_INCOMPLETE`. Do not reset it,
                // because that could lose the eventual completion signal; use
                // a bounded exceptional-path backoff instead of a hot loop.
                drop(queue);
                std::thread::sleep(Duration::from_millis(50));
            } else {
                queue.remove(index);
            }
        }
    }
}

/// Allocates every kernel-visible owner of a pending overlapped transfer before
/// the IRP is started. Callers must keep the returned box until completion or
/// hand it to [`PendingIoReaper`].
pub(crate) fn new_pending_io_operation(
    handle: &OwnedHandle,
    length: usize,
) -> Option<Box<PendingIoOperation>> {
    if length > u32::MAX as usize {
        return None;
    }
    // Do not start a kernel IRP until a wake event and reaper worker are ready
    // to own an undrained cancellation path.
    if !PendingIoReaper::ensure_ready() {
        PENDING_IO_ADMISSION_FULL.with(|full| full.set(true));
        return None;
    }
    let permit = PendingIoPermit::try_acquire()?;
    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if invalid(event) {
        drop(permit);
        return None;
    }
    // SAFETY: an all-zero `OVERLAPPED` is valid before the operation is
    // submitted; the event is a live, operation-owned completion event.
    let mut overlapped: Overlapped = unsafe { std::mem::zeroed() };
    overlapped.h_event = event;
    Some(Box::new(PendingIoOperation {
        handle: handle.clone(),
        overlapped,
        buffer: vec![0u8; length].into_boxed_slice(),
        event,
        _permit: permit,
    }))
}

/// Runs an overlapped operation with no output payload, such as a zero-buffer
/// `DeviceIoControl`. The caller supplies only the start call; this helper owns
/// bounded waiting, cancellation, and delayed completion transfer so an
/// incomplete IRP never loses its kernel-visible owners.
pub(crate) fn run_pending_io_without_output(
    handle: &OwnedHandle,
    mut operation: Box<PendingIoOperation>,
    timeout_ms: u32,
    start: impl FnOnce(&mut PendingIoOperation) -> i32,
) -> bool {
    let clamped = timeout_ms.clamp(50, 300);
    let started = start(&mut operation) != 0;
    let mut transferred = 0u32;
    let mut completed = false;
    if started {
        completed = unsafe {
            GetOverlappedResult(
                handle.raw(),
                &raw const operation.overlapped,
                &raw mut transferred,
                0,
            )
        } != 0;
        if !completed && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
            PendingIoReaper::enqueue(operation);
            return false;
        }
    } else if unsafe { GetLastError() } == ERROR_IO_PENDING {
        if unsafe { WaitForSingleObject(operation.event, clamped) } == WAIT_OBJECT_0 {
            completed = unsafe {
                GetOverlappedResult(
                    handle.raw(),
                    &raw const operation.overlapped,
                    &raw mut transferred,
                    0,
                )
            } != 0;
            if !completed && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
                PendingIoReaper::enqueue(operation);
                return false;
            }
        } else {
            let _ = unsafe { CancelIoEx(handle.raw(), &raw const operation.overlapped) };
            let drained = unsafe { WaitForSingleObject(operation.event, 250) } == WAIT_OBJECT_0;
            if !drained {
                PendingIoReaper::enqueue(operation);
                return false;
            }
            completed = unsafe {
                GetOverlappedResult(
                    handle.raw(),
                    &raw const operation.overlapped,
                    &raw mut transferred,
                    0,
                )
            } != 0;
            if !completed && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
                PendingIoReaper::enqueue(operation);
                return false;
            }
        }
    }
    completed
}

/// Overlapped ReadFile/WriteFile. A timed-out IRP is cancelled and drained when
/// possible. If cancellation does not provide a completion guarantee, the
/// complete operation is retained by the bounded reaper until the kernel reaches
/// a terminal state.
pub fn overlapped_io(
    handle: &OwnedHandle,
    write: bool,
    timeout_ms: u32,
    request: &[u8],
    destination: Option<&mut [u8]>,
) -> Option<usize> {
    let length = if write {
        request.len()
    } else {
        destination.as_ref().map_or(0, |d| d.len())
    };
    if length == 0 || length > u32::MAX as usize {
        return None;
    }
    let clamped = timeout_ms.clamp(50, 300);
    let mut operation = new_pending_io_operation(handle, length)?;
    if write {
        operation.buffer.copy_from_slice(request);
    }
    let ptr = operation.buffer.as_mut_ptr();
    let ok = unsafe {
        if write {
            WriteFile(
                handle.raw(),
                ptr,
                length as u32,
                std::ptr::null_mut(),
                &mut operation.overlapped,
            )
        } else {
            ReadFile(
                handle.raw(),
                ptr,
                length as u32,
                std::ptr::null_mut(),
                &mut operation.overlapped,
            )
        }
    } != 0;
    let mut transferred = 0u32;
    let mut success = false;
    if ok {
        success = unsafe {
            GetOverlappedResult(handle.raw(), &operation.overlapped, &mut transferred, 0)
        } != 0;
        if !success && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
            // Preserve the operation even though ReadFile/WriteFile reported
            // synchronous success: an incomplete result is not a free-to-drop
            // state for the kernel-visible owners.
            PendingIoReaper::enqueue(operation);
            return None;
        }
    } else if unsafe { GetLastError() } == ERROR_IO_PENDING {
        if unsafe { WaitForSingleObject(operation.event, clamped) } == WAIT_OBJECT_0 {
            success = unsafe {
                GetOverlappedResult(handle.raw(), &operation.overlapped, &mut transferred, 0)
            } != 0;
            if !success && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
                PendingIoReaper::enqueue(operation);
                return None;
            }
        } else {
            let _ = unsafe { CancelIoEx(handle.raw(), &operation.overlapped) };
            let drained = unsafe { WaitForSingleObject(operation.event, 250) } == WAIT_OBJECT_0;
            if !drained {
                // No completion guarantee: keep every kernel-visible owner in a
                // bounded process-wide reaper until the IRP reaches a terminal state.
                PendingIoReaper::enqueue(operation);
                return None;
            }
            let completed = unsafe {
                GetOverlappedResult(handle.raw(), &operation.overlapped, &mut transferred, 0)
            } != 0;
            if !completed && unsafe { GetLastError() } == ERROR_IO_INCOMPLETE {
                PendingIoReaper::enqueue(operation);
                return None;
            }
        }
    }
    if !success {
        return None;
    }
    if write {
        return Some(transferred as usize);
    }
    let count = (transferred as usize).min(length);
    if let Some(destination) = destination {
        destination[..count].copy_from_slice(&operation.buffer[..count]);
    }
    Some(count)
}

// ---------------------------------------------------------------------------
// Saf protokol yardımcıları
// ---------------------------------------------------------------------------

pub struct CachedReading {
    pub(crate) reading: WirelessReading,
    pub(crate) sampled_at: Instant,
}

pub static CACHE: OnceLock<Mutex<HashMap<String, CachedReading>>> = OnceLock::new();
pub static POLL_GATE: OnceLock<Mutex<()>> = OnceLock::new();

pub fn cache() -> &'static Mutex<HashMap<String, CachedReading>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn lock_cache() -> std::sync::MutexGuard<'static, HashMap<String, CachedReading>> {
    cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Physical keys whose retained last-known entry already expired (30 min without a live
/// sample). A stale / disconnected re-report of such a key (registry snapshot, cached PnP
/// value) must not resurrect it with a fresh age; only a live reading clears the mark.
pub static STALE_TOMBSTONES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

pub fn lock_tombstones() -> MutexGuard<'static, HashSet<String>> {
    STALE_TOMBSTONES
        .get_or_init(|| Mutex::new(HashSet::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Applies tombstone changes under one lock. `CACHE` and `STALE_TOMBSTONES` are
/// never held together: callers collect the keys while holding the cache and
/// pass them here after releasing it.
fn update_tombstones(expired: Vec<String>, cleared: Vec<String>) {
    if expired.is_empty() && cleared.is_empty() {
        return;
    }
    let mut tombstones = lock_tombstones();
    for key in expired {
        if tombstones.len() >= 256 {
            break;
        }
        tombstones.insert(key);
    }
    for key in cleared {
        tombstones.remove(&key);
    }
}

/// Drops entries older than [`STALE_WINDOW`], appends retained stale readings to
/// `out`, and returns the evicted keys in `expired` so the caller can tombstone
/// them after releasing the cache lock.
pub(crate) fn evict_and_collect_stale(
    guard: &mut HashMap<String, CachedReading>,
    now: Instant,
    active: Option<&HashSet<String>>,
    out: &mut Vec<WirelessReading>,
    expired: &mut Vec<String>,
) {
    let mut evicted = Vec::new();
    for (key, cached) in guard.iter() {
        if now.saturating_duration_since(cached.sampled_at) > STALE_WINDOW {
            evicted.push(key.clone());
            continue;
        }
        if active.is_some_and(|set| set.contains(key)) {
            continue;
        }
        let mut item = cached.reading.clone();
        // Retained entries keep their original sample time and are never "connected".
        item.sampled_at = cached.sampled_at;
        item.stale = true;
        item.is_connected = false;
        item.is_charging = false;
        out.push(item);
    }
    for key in &evicted {
        guard.remove(key);
    }
    expired.append(&mut evicted);
}

pub fn cached_snapshot() -> Vec<WirelessReading> {
    let mut entries = Vec::new();
    let mut expired = Vec::new();
    {
        let mut guard = lock_cache();
        evict_and_collect_stale(&mut guard, Instant::now(), None, &mut entries, &mut expired);
    }
    update_tombstones(expired, Vec::new());
    sort_readings(&mut entries);
    entries
}

pub fn sort_readings(readings: &mut [WirelessReading]) {
    readings.sort_by(|a, b| {
        a.stale
            .cmp(&b.stale)
            .then_with(|| a.is_charging.cmp(&b.is_charging))
            .then_with(|| {
                a.level_01
                    .partial_cmp(&b.level_01)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| source_priority(a.source).cmp(&source_priority(b.source)))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.id.cmp(&b.id))
    });
}

pub fn finalize(fresh: Vec<WirelessReading>) -> Vec<WirelessReading> {
    let now = Instant::now();
    let mut deduplicated: HashMap<String, WirelessReading> = HashMap::new();
    for item in fresh {
        if is_ignored_wired_reading(&item) {
            continue;
        }
        let key = canonical_key(&item);
        match deduplicated.get_mut(&key) {
            Some(existing) if prefer(&item, existing) => {
                let mut preferred = item;
                if preferred.secondary_level.is_none() {
                    preferred.secondary_level = existing.secondary_level;
                }
                if preferred.device_kind == WirelessDeviceKind::Other
                    && existing.device_kind != WirelessDeviceKind::Other
                {
                    preferred.device_kind = existing.device_kind;
                }
                *existing = preferred;
            }
            Some(existing) => {
                if existing.secondary_level.is_none() {
                    existing.secondary_level = item.secondary_level;
                }
                if existing.device_kind == WirelessDeviceKind::Other
                    && item.device_kind != WirelessDeviceKind::Other
                {
                    existing.device_kind = item.device_kind;
                }
            }
            None => {
                deduplicated.insert(key, item);
            }
        }
    }
    let mut active: HashSet<String> = HashSet::new();
    let mut output = Vec::new();
    // One snapshot of the tombstones: the cache pass decides from it and the
    // changes are applied in one batch afterwards, so the two locks are never
    // held together. The set is bounded (256), so the copy is small.
    let mut tombstones = {
        let guard = lock_tombstones();
        guard.clone()
    };
    let mut cleared = Vec::new();
    let mut expired = Vec::new();
    {
        let mut guard = lock_cache();
        for (key, item) in deduplicated {
            if now.saturating_duration_since(item.sampled_at) > STALE_WINDOW {
                continue;
            }
            let live = item.is_connected && !item.stale;
            let live_spare = !item.stale && item.secondary_level.is_some();
            if !live && !live_spare {
                // Last-known provenance: never overwrite (and renew) a retained entry, and
                // never resurrect one that already expired.
                if guard.contains_key(&key) || tombstones.contains(&key) {
                    continue;
                }
            } else {
                if tombstones.remove(&key) {
                    cleared.push(key.clone());
                }
                active.insert(key.clone());
            }
            guard.insert(
                key,
                CachedReading {
                    reading: item.clone(),
                    sampled_at: item.sampled_at,
                },
            );
            if live || live_spare {
                output.push(item);
            }
        }
        // An XInput slot that stopped answering was disconnected or reassigned to another
        // controller: its coarse state must not linger as a "last known" row.
        guard.retain(|key, cached| {
            cached.reading.source != BatterySource::XInput || active.contains(key)
        });
        evict_and_collect_stale(&mut guard, now, Some(&active), &mut output, &mut expired);
        drop(guard);
    }
    update_tombstones(expired, cleared);
    sort_readings(&mut output);
    output
}

pub fn run_probe(
    source: BatterySource,
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) -> Vec<WirelessReading> {
    if !policy.allows_source(source) {
        return Vec::new();
    }
    match source {
        BatterySource::XInput => probe_xinput(cancel),
        BatterySource::StandardHid => {
            for reading in probe_standard_hid(devices, cancel, BatterySource::StandardHid, |d| {
                usb_audio_diagnostic_match(d).is_none()
                    && !(d.vid == XBOX_AUDIO_VID && d.pid == XBOX_WIRELESS_HEADSET_PID)
            }) {
                emit(reading);
            }
            probe_usb_audio_headsets_with_emit(devices, cancel, policy, emit);
            Vec::new()
        }
        BatterySource::LogitechHidPlusPlus => {
            let budget = Budget::new(1000);
            for reading in probe_logitech_with_budget(devices, &budget, cancel) {
                emit(reading);
            }
            probe_logitech_extended_headsets_with_budget(devices, &budget, cancel, emit);
            Vec::new()
        }
        BatterySource::RazerHid => {
            let budget = Budget::new(1000);
            for reading in probe_razer_with_budget(devices, &budget, cancel) {
                emit(reading);
            }
            probe_razer_audio_with_budget(devices, &budget, cancel, emit);
            Vec::new()
        }
        BatterySource::SteelSeriesHid => probe_steelseries(devices, cancel),
        BatterySource::BluetoothGatt => probe_ble_gatt_with_hid(cancel, devices, emit),
        BatterySource::AsusRogHid
        | BatterySource::CorsairHid
        | BatterySource::HyperXHid
        | BatterySource::CompxAtkVxe
        | BatterySource::GamepadHid
        | BatterySource::Keyboard24gHid => probe_vendor_hid(devices, cancel, source, policy),
        // real passive transports (SetupDi PnP + AEP + loopback JSON) feed live readings.
        BatterySource::Bluetooth => bluetooth_pnp_readings_with_hid(cancel, devices),
        BatterySource::LogitechGHub => probe_ghub_loopback(cancel),
        BatterySource::SteelSeriesGg => probe_steelseries_loopback(cancel),
    }
}

/// Per-source claim: `0` = free, otherwise the claim time in ms since [`claim_epoch`].
/// A claim older than [`STUCK_CLAIM_MS`] belongs to a provider thread that is wedged in a
/// non-cancellable OS call; it is reclaimed so that one stuck device cannot block its
/// source forever (the wedged thread can no longer release the newer claim).
pub static SOURCE_IN_FLIGHT: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
/// A source that observed pending-I/O admission saturation is held out of the
/// next few polls. This prevents a wedged HID provider from repeatedly
/// consuming the same global pending-I/O budget while other sources recover.
static SOURCE_BACKOFF_UNTIL: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];
pub const STUCK_CLAIM_MS: u64 = 60_000;

pub fn claim_epoch() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = *START.get_or_init(Instant::now);
    // `+ 1` keeps every live claim non-zero.
    start.elapsed().as_millis().min(u128::from(u64::MAX - 1)) as u64 + 1
}

/// Probe threads per poll. Every worker drains sources from one shared queue,
/// so a poll runs at most this many probe threads instead of one per source.
/// Four keeps several slow providers (BLE GATT, vendor HID) in flight while
/// the poll deadline still bounds the whole fan-out.
const PROBE_WORKERS: usize = 4;

/// Hard cap on probe threads alive at once, independent of per-source claims.
/// A wedged provider's claim is reclaimed after [`STUCK_CLAIM_MS`] while its
/// thread may still be inside a non-cancellable OS call, so claims alone do not
/// bound threads; every live thread holds HID/WinRT objects and a COM apartment.
/// Kept at the historical value so a wedged driver cannot lose the whole poll
/// budget sooner than before; a normal poll now uses only [`PROBE_WORKERS`].
const MAX_ABANDONED_PROBE_THREADS: usize = 4;
const MAX_LIVE_PROBE_THREADS: usize = ALL_SOURCES.len() + MAX_ABANDONED_PROBE_THREADS;

/// Threads that hold a [`LiveProbeGuard`] and have not exited yet. Unlike
/// [`SOURCE_IN_FLIGHT`], this is never reclaimed: a wedged thread keeps its slot
/// until it really exits, so it is a true live-thread bound.
static LIVE_PROBE_THREADS: AtomicUsize = AtomicUsize::new(0);
/// Spawns refused because [`LIVE_PROBE_THREADS`] was at the hard cap (diagnostics).
static PROBE_LIMIT_HITS: AtomicU64 = AtomicU64::new(0);
/// Probes still running after the grace window whose `JoinHandle` was detached
/// (diagnostics). They keep counting as live until they really exit.
static PROBES_ABANDONED: AtomicU64 = AtomicU64::new(0);

/// One live probe thread slot, released on drop (normal exit, panic or a failed
/// spawn). Spawned probes hold it until the thread really exits.
struct LiveProbeGuard;

impl LiveProbeGuard {
    fn try_acquire() -> Option<Self> {
        LIVE_PROBE_THREADS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |live| {
                (live < MAX_LIVE_PROBE_THREADS).then_some(live + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for LiveProbeGuard {
    fn drop(&mut self) {
        LIVE_PROBE_THREADS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Probe worker diagnostics: `(live_threads, hard_limit_refusals, abandoned_threads)`.
/// Abandoned threads are wedged providers whose claim was reclaimed but that never
/// exited; they stay counted in `live_threads` until they really return.
pub fn probe_thread_diagnostics() -> (usize, u64, u64) {
    (
        LIVE_PROBE_THREADS.load(Ordering::Relaxed),
        PROBE_LIMIT_HITS.load(Ordering::Relaxed),
        PROBES_ABANDONED.load(Ordering::Relaxed),
    )
}

/// Logs the first few lifecycle anomalies and then powers of two so a wedged
/// device cannot flood the log while still leaving a trail of how many occurred.
fn note_probe_thread_event(counter: &AtomicU64, event: &str, source: Option<BatterySource>) {
    let total = counter.fetch_add(1, Ordering::Relaxed) + 1;
    if total <= 4 || total.is_power_of_two() {
        let mut fields = vec![
            ("total", total.to_string()),
            (
                "live",
                LIVE_PROBE_THREADS.load(Ordering::Relaxed).to_string(),
            ),
        ];
        if let Some(source) = source {
            fields.insert(0, ("source", format!("{source:?}")));
        }
        opentaskbar_core::log::event(event, &fields);
    }
}

/// Counts probe threads that have not exited yet; replaces sleep-polling `is_finished`.
#[derive(Default)]
pub struct ProbeCompletion {
    pub(crate) pending: Mutex<usize>,
    pub(crate) exited: std::sync::Condvar,
}

impl ProbeCompletion {
    pub(crate) fn lock(&self) -> MutexGuard<'_, usize> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn register(&self) {
        *self.lock() += 1;
    }

    /// Blocks until every registered probe exited or `deadline` passes; `true` = all exited.
    pub(crate) fn wait_all(&self, deadline: Instant) -> bool {
        let mut pending = self.lock();
        while *pending > 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            pending = match self.exited.wait_timeout(pending, remaining) {
                Ok((guard, _)) => guard,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        drop(pending);
        true
    }
}

/// Reports one probe exit on drop (normal return, panic or failed spawn).
pub struct ProbeDone(pub Arc<ProbeCompletion>);

impl Drop for ProbeDone {
    fn drop(&mut self) {
        let mut pending = self.0.lock();
        *pending = pending.saturating_sub(1);
        drop(pending);
        self.0.exited.notify_all();
    }
}

/// Drops every retained last-known reading (cache, expiry tombstones, aggregate snapshot).
/// Used when every source is disabled so nothing lingers in RAM or on screen.
pub fn clear_retained_readings() {
    clear_ble_notify_state();
    clear_razer_audio_state();
    clear_g435_state();
    clear_usb_audio_state();
    lock_cache().clear();
    lock_tombstones().clear();
    *LAST_AGGREGATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

pub fn source_slot(source: BatterySource) -> usize {
    let slot = source as usize;
    debug_assert!(slot < SOURCE_IN_FLIGHT.len());
    slot
}

fn note_source_backoff(source: BatterySource) {
    let slot = source_slot(source);
    SOURCE_BACKOFF_UNTIL[slot].store(
        claim_epoch().saturating_add(SOURCE_BACKOFF_MS),
        Ordering::Release,
    );
}

fn source_backed_off(slot: usize, now: u64) -> bool {
    source_backoff_is_active(SOURCE_BACKOFF_UNTIL[slot].load(Ordering::Acquire), now)
}

fn source_backoff_is_active(until: u64, now: u64) -> bool {
    until > now
}

#[cfg(test)]
mod pending_io_tests {
    use super::*;

    #[test]
    fn pending_admission_has_a_hard_bound_and_releases_capacity() {
        let counter = AtomicUsize::new(0);
        for _ in 0..MAX_PENDING_IO {
            assert!(try_acquire_pending_slot(&counter));
        }
        assert!(!try_acquire_pending_slot(&counter));
        assert_eq!(counter.load(Ordering::Acquire), MAX_PENDING_IO);

        counter.store(0, Ordering::Release);
        assert!(try_acquire_pending_slot(&counter));
    }

    #[test]
    fn source_backoff_deadline_is_exclusive() {
        assert!(source_backoff_is_active(5_000, 4_999));
        assert!(!source_backoff_is_active(5_000, 5_000));
        assert!(!source_backoff_is_active(0, 1));
    }

    #[test]
    fn wake_event_init_retries_within_one_call() {
        let wake_event = OnceLock::new();
        let attempts = AtomicUsize::new(0);
        let created = ensure_wake_event_with(&wake_event, || {
            if attempts.fetch_add(1, Ordering::Relaxed) == 0 {
                Err(std::io::Error::from_raw_os_error(8))
            } else {
                create_reaper_event()
            }
        });
        assert!(created);
        assert_eq!(attempts.load(Ordering::Relaxed), 2);
        assert!(wake_event.get().is_some());
    }

    #[test]
    fn wake_event_failure_is_bounded_and_not_cached() {
        let wake_event = OnceLock::new();
        let attempts = AtomicUsize::new(0);
        let created = ensure_wake_event_with(&wake_event, || {
            attempts.fetch_add(1, Ordering::Relaxed);
            Err(std::io::Error::from_raw_os_error(8))
        });
        assert!(!created);
        assert_eq!(attempts.load(Ordering::Relaxed), WAKE_EVENT_INIT_ATTEMPTS);
        assert!(
            wake_event.get().is_none(),
            "a failed creation must not be cached"
        );

        // A later call retries instead of observing a permanent failure.
        assert!(ensure_wake_event_with(&wake_event, create_reaper_event));
        assert!(wake_event.get().is_some());

        // Once published, the event is reused instead of recreated.
        assert!(ensure_wake_event_with(&wake_event, || panic!(
            "must not create a second event"
        )));
    }
}

#[cfg(test)]
#[path = "pending_io_windows_tests.rs"]
mod pending_io_windows_tests;

pub struct SourceInFlightGuard {
    pub(crate) slot: usize,
    pub(crate) claim: u64,
}

impl Drop for SourceInFlightGuard {
    fn drop(&mut self) {
        // Only the current owner releases; a reclaimed slot is left to its new owner.
        let _ = SOURCE_IN_FLIGHT[self.slot].compare_exchange(
            self.claim,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

pub fn try_claim_source(source: BatterySource) -> Option<SourceInFlightGuard> {
    let slot = source_slot(source);
    let now = claim_epoch();
    if source_backed_off(slot, now) {
        return None;
    }
    let current = SOURCE_IN_FLIGHT[slot].load(Ordering::Acquire);
    if current != 0 && now.saturating_sub(current) < STUCK_CLAIM_MS {
        return None;
    }
    SOURCE_IN_FLIGHT[slot]
        .compare_exchange(current, now, Ordering::AcqRel, Ordering::Acquire)
        .ok()
        .map(|_| SourceInFlightGuard { slot, claim: now })
}

/// Shared cursor over the policy-allowed sources of one poll.
///
/// Every probe worker pops from the same queue, so a poll starts at most
/// [`PROBE_WORKERS`] threads however many sources are enabled. A source is
/// claimed only when a worker picks it up, and [`Self::cancel`] stops the
/// queue: a source no worker reached before the deadline keeps no claim.
pub(crate) struct ProbeQueue {
    sources: Vec<BatterySource>,
    next: AtomicUsize,
    cancel: AtomicBool,
}

impl ProbeQueue {
    pub(crate) fn new(sources: Vec<BatterySource>) -> Self {
        Self {
            sources,
            next: AtomicUsize::new(0),
            cancel: AtomicBool::new(false),
        }
    }

    /// Next source to probe; `None` once every source was handed out or the
    /// poll was cancelled.
    pub(crate) fn pop(&self) -> Option<BatterySource> {
        if self.cancel.load(Ordering::Relaxed) {
            return None;
        }
        self.sources
            .get(self.next.fetch_add(1, Ordering::Relaxed))
            .copied()
    }

    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// Runs only the policy-permitted providers inside the bounded `ALL_SOURCES` slots
/// and returns raw fresh readings before aggregation. Providers that read several devices
/// over slow transports (BLE GATT) publish each completed device immediately, so a provider
/// still stuck on one peripheral at the deadline never discards the others.
///
/// The sources are drained by at most [`PROBE_WORKERS`] worker threads, not one
/// thread per source; each worker runs a source's probe to completion so per-device
/// results and the per-poll timeout are unchanged.
pub fn read_all_raw(policy: &ProbePolicy) -> Option<Vec<WirelessReading>> {
    let gate = POLL_GATE.get_or_init(|| Mutex::new(()));
    let Ok(_guard) = gate.try_lock() else {
        return None;
    };
    let devices = Arc::new(enumerate_hid_devices());
    let policy = Arc::new(policy.clone());
    let queue = Arc::new(ProbeQueue::new(
        ALL_SOURCES
            .into_iter()
            .filter(|source| policy.allows_source(*source))
            .collect(),
    ));
    let (sender, receiver) = mpsc::channel::<Vec<WirelessReading>>();
    let completion = Arc::new(ProbeCompletion::default());
    let worker_count = PROBE_WORKERS.min(queue.sources.len());
    let mut threads = Vec::with_capacity(worker_count);
    for index in 0..worker_count {
        let Some(live) = LiveProbeGuard::try_acquire() else {
            // The hard thread bound is reached (wedged probes whose claim was
            // reclaimed are still alive): run with fewer workers instead of
            // stacking another thread on top.
            note_probe_thread_event(&PROBE_LIMIT_HITS, "WirelessProbeLimit", None);
            break;
        };
        let sender = sender.clone();
        let devices = Arc::clone(&devices);
        let policy = Arc::clone(&policy);
        let queue = Arc::clone(&queue);
        completion.register();
        let done = ProbeDone(Arc::clone(&completion));
        if let Ok(handle) = std::thread::Builder::new()
            .name(format!("ot-wb-worker-{index}"))
            .spawn(move || {
                // Drop order (reverse declaration): each source claim is released
                // before the coordinator notification, which precedes the live slot.
                let _live = live;
                let _done = done;
                while let Some(source) = queue.pop() {
                    let Some(in_flight_guard) = try_claim_source(source) else {
                        continue;
                    };
                    // Clear a previous failed admission observed by this
                    // worker before starting the next source.
                    let _ = PendingIoPermit::admission_was_full();
                    let emit = |item: WirelessReading| {
                        let _ = sender.send(vec![item]);
                    };
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        run_probe(source, &devices, &queue.cancel, &policy, &emit)
                    }))
                    .unwrap_or_default();
                    if PendingIoPermit::admission_was_full() {
                        note_source_backoff(source);
                    }
                    drop(in_flight_guard);
                    if !result.is_empty() {
                        let _ = sender.send(result);
                    }
                }
            })
        {
            threads.push(handle);
        }
    }
    drop(sender);
    let deadline = Instant::now() + PROVIDER_TIMEOUT;
    let mut fresh = Vec::new();
    while Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(remaining) {
            Ok(items) => fresh.extend(items),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => break,
        }
    }
    queue.cancel();
    // give cancelled probes a bounded grace period (woken by each probe's exit, no
    // polling), then join every finished thread.
    let all_exited = completion.wait_all(Instant::now() + Duration::from_millis(150));
    // Completed devices that arrived during the grace period are still published.
    while let Ok(items) = receiver.try_recv() {
        fresh.extend(items);
    }
    for handle in threads {
        // Once every probe signalled exit the remaining thread teardown is instantaneous.
        if all_exited || handle.is_finished() {
            let _ = handle.join();
        } else {
            note_probe_thread_event(&PROBES_ABANDONED, "WirelessProbeAbandoned", None);
        }
    }

    Some(fresh)
}

/// Tüm kablosuz pil okumalarını toplar. Engelleyici değildir: her sağlayıcı ayrı
/// iş parçacığında 1.2 sn'lik bütçeyle çalışır, zaman aşanlar atlanır.
pub fn read_all() -> Vec<WirelessReading> {
    match read_all_raw(&ProbePolicy::default()) {
        Some(fresh) => finalize(fresh),
        None => cached_snapshot(),
    }
}

// ---------------------------------------------------------------------------
// Donanım gerektirmeyen saf unit testler
// ---------------------------------------------------------------------------
