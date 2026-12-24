//! Disk health and throughput sampling.
//!
//! All device queries open volumes and physical disks with zero desired access
//! (`dwDesiredAccess = 0`) and read/write sharing, never write to any disk,
//! never request elevation, and never read or store serial numbers.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::telemetry::{
    CreateFileW, DeviceIoControl, FILE_SHARE_READ, FILE_SHARE_WRITE, INVALID_HANDLE_VALUE,
    IOCTL_STORAGE_QUERY_PROPERTY, OPEN_EXISTING, VolumeHandle, open_volume,
};

/// Upper bound on fixed drives sampled for the storage flyout extras.
pub const MAX_TRACKED_DRIVES: usize = 8;
/// Minimum interval between consecutive live throughput polls.
pub const THROUGHPUT_POLL_MIN_INTERVAL: Duration = Duration::from_secs(1);
/// How long physical disk health readings are cached before re-querying.
pub const HEALTH_CACHE_TTL: Duration = Duration::from_mins(10);

/// `IOCTL_DISK_PERFORMANCE` (`0x0007_0020`).
const IOCTL_DISK_PERFORMANCE: u32 = 458_784;
/// `IOCTL_STORAGE_GET_DEVICE_NUMBER` (`0x002D_1080`).
const IOCTL_STORAGE_GET_DEVICE_NUMBER: u32 = 2_953_344;
/// `IOCTL_STORAGE_PREDICT_FAILURE` (`0x002D_1100`).
const IOCTL_STORAGE_PREDICT_FAILURE: u32 = 2_953_472;
/// `FILE_DEVICE_DISK`.
const FILE_DEVICE_DISK: u32 = 7;
/// `StorageDeviceProtocolSpecificProperty`.
const STORAGE_DEVICE_PROTOCOL_SPECIFIC_PROPERTY: u32 = 50;
/// `PropertyStandardQuery`.
const PROPERTY_STANDARD_QUERY: u32 = 0;
/// `ProtocolTypeNvme`.
const PROTOCOL_TYPE_NVME: u32 = 3;
/// `NVMeDataTypeLogPage`.
const NVME_DATA_TYPE_LOG_PAGE: u32 = 2;
/// NVMe SMART / Health Information log page identifier (`0x02`).
const NVME_LOG_PAGE_HEALTH_INFO: u32 = 0x02;
/// Fixed size of the NVMe SMART / Health Information log page in bytes.
const NVME_HEALTH_LOG_BYTES: usize = 512;
/// Minimum byte length of `DISK_PERFORMANCE` (88 bytes on 32- and 64-bit Windows).
const DISK_PERFORMANCE_MIN_BYTES: usize = 88;
/// Byte size of `STORAGE_PROTOCOL_DATA_DESCRIPTOR` (`Version` + `Size` + 40-byte `STORAGE_PROTOCOL_SPECIFIC_DATA`).
const PROTOCOL_DATA_DESCRIPTOR_SIZE: usize = 8 + 40;
/// Byte size of `STORAGE_PREDICT_FAILURE` (`u32` + `[u8; 512]`).
const PREDICT_FAILURE_BYTES: usize = 4 + 512;

/// `STORAGE_DEVICE_NUMBER` returned by `IOCTL_STORAGE_GET_DEVICE_NUMBER`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct StorageDeviceNumber {
    device_type: u32,
    device_number: u32,
    partition_number: u32,
}

/// `STORAGE_PROTOCOL_SPECIFIC_DATA` embedded in protocol-specific queries and descriptors.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct StorageProtocolSpecificData {
    protocol_type: u32,
    data_type: u32,
    protocol_data_request_value: u32,
    protocol_data_request_sub_value: u32,
    protocol_data_offset: u32,
    protocol_data_length: u32,
    fixed_protocol_return_data: u32,
    protocol_data_request_sub_value2: u32,
    protocol_data_request_sub_value3: u32,
    protocol_data_request_sub_value4: u32,
}

/// Contiguous `STORAGE_PROPERTY_QUERY` / `STORAGE_PROTOCOL_DATA_DESCRIPTOR` + 512-byte
/// NVMe SMART / Health Information log page buffer (no padding bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct NvmeHealthBuffer {
    header_a: u32,
    header_b: u32,
    protocol_data: StorageProtocolSpecificData,
    payload: [u8; NVME_HEALTH_LOG_BYTES],
}

impl Default for NvmeHealthBuffer {
    fn default() -> Self {
        Self {
            header_a: 0,
            header_b: 0,
            protocol_data: StorageProtocolSpecificData::default(),
            payload: [0u8; NVME_HEALTH_LOG_BYTES],
        }
    }
}

/// 8-byte aligned buffer for `IOCTL_DISK_PERFORMANCE` (`DISK_PERFORMANCE` requires 8-byte alignment).
#[repr(C, align(8))]
struct DiskPerfBuffer([u8; 128]);

/// 4-byte aligned buffer for `IOCTL_STORAGE_PREDICT_FAILURE`.
#[repr(C, align(4))]
struct PredictFailureBuffer([u8; PREDICT_FAILURE_BYTES]);

const _: () = assert!(size_of::<StorageDeviceNumber>() == 12);
const _: () = assert!(size_of::<StorageProtocolSpecificData>() == 40);
const _: () =
    assert!(size_of::<NvmeHealthBuffer>() == PROTOCOL_DATA_DESCRIPTOR_SIZE + NVME_HEALTH_LOG_BYTES);
const _: () = assert!(align_of::<NvmeHealthBuffer>() == 4);
const _: () = assert!(align_of::<DiskPerfBuffer>() == 8);
const _: () = assert!(align_of::<PredictFailureBuffer>() == 4);

/// Cumulative read/write byte counters from `IOCTL_DISK_PERFORMANCE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskCounters {
    pub bytes_read: u64,
    pub bytes_written: u64,
}

/// Baseline sample retained between consecutive throughput polls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThroughputBaseline {
    pub counters: DiskCounters,
    pub at: Instant,
}

/// Per-drive live throughput state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveThroughput {
    /// Baseline captured; waiting for the next sample to compute a rate.
    Measuring,
    /// Measured read and write speed in bytes per second. An idle disk reports `0`.
    Ready { read_bps: u64, write_bps: u64 },
    /// Driver returned no counters or volume could not be queried.
    Unavailable,
}

/// Raw health reading produced by a read-only disk query before classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawDiskHealth {
    Nvme {
        critical_warning: u8,
        percentage_used: u8,
    },
    PredictFailure {
        predict_failure: u32,
    },
    AccessDenied,
    Unavailable,
}

/// Classified health state of a physical disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskHealth {
    Good { wear_percent: Option<u8> },
    Warning { wear_percent: Option<u8> },
    Unavailable,
}

/// Computes the next `(baseline, throughput)` pair from a previous baseline and a new
/// cumulative counter reading at monotonic timestamp `now`.
///
/// - `None` counters yield `Unavailable` and clear the baseline.
/// - The first sample establishes a baseline and yields `Measuring`.
/// - Counters that move backwards start a new baseline and yield `Measuring`.
/// - Zero or non-positive elapsed time keeps the previous baseline and yields `Measuring`.
/// - Equal counters over a positive interval yield a real `0` bytes/sec.
pub fn compute_throughput(
    previous: Option<ThroughputBaseline>,
    current: Option<DiskCounters>,
    now: Instant,
) -> (Option<ThroughputBaseline>, DriveThroughput) {
    let Some(cur) = current else {
        return (None, DriveThroughput::Unavailable);
    };
    let Some(prev) = previous else {
        return (
            Some(ThroughputBaseline {
                counters: cur,
                at: now,
            }),
            DriveThroughput::Measuring,
        );
    };
    if cur.bytes_read < prev.counters.bytes_read || cur.bytes_written < prev.counters.bytes_written
    {
        return (
            Some(ThroughputBaseline {
                counters: cur,
                at: now,
            }),
            DriveThroughput::Measuring,
        );
    }
    let Some(elapsed) = now.checked_duration_since(prev.at) else {
        return (Some(prev), DriveThroughput::Measuring);
    };
    if elapsed.is_zero() {
        return (Some(prev), DriveThroughput::Measuring);
    }
    let elapsed_secs = elapsed.as_secs_f64();
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
        return (Some(prev), DriveThroughput::Measuring);
    }
    let delta_read = cur.bytes_read - prev.counters.bytes_read;
    let delta_write = cur.bytes_written - prev.counters.bytes_written;
    let read_bps = rate_per_sec(delta_read, elapsed_secs);
    let write_bps = rate_per_sec(delta_write, elapsed_secs);
    (
        Some(ThroughputBaseline {
            counters: cur,
            at: now,
        }),
        DriveThroughput::Ready {
            read_bps,
            write_bps,
        },
    )
}

fn rate_per_sec(delta_bytes: u64, elapsed_secs: f64) -> u64 {
    if delta_bytes == 0 {
        return 0;
    }
    let rate = (delta_bytes as f64 / elapsed_secs).round();
    if !rate.is_finite() || rate <= 0.0 {
        0
    } else if rate >= u64::MAX as f64 {
        u64::MAX
    } else {
        rate as u64
    }
}

/// Maps a raw read-only disk health reading to a typed [`DiskHealth`].
///
/// Any failure, access denied, or missing reading maps to [`DiskHealth::Unavailable`],
/// never [`DiskHealth::Good`]. NVMe `percentage_used > 100` (rated endurance exceeded)
/// maps to [`DiskHealth::Warning`] with wear clamped to `100`.
pub fn classify_disk_health(raw: RawDiskHealth) -> DiskHealth {
    match raw {
        RawDiskHealth::Nvme {
            critical_warning,
            percentage_used,
        } => {
            let wear_exceeded = percentage_used > 100;
            let wear_percent = Some(percentage_used.min(100));
            if critical_warning != 0 || wear_exceeded {
                DiskHealth::Warning { wear_percent }
            } else {
                DiskHealth::Good { wear_percent }
            }
        }
        RawDiskHealth::PredictFailure { predict_failure } => {
            if predict_failure != 0 {
                DiskHealth::Warning { wear_percent: None }
            } else {
                DiskHealth::Good { wear_percent: None }
            }
        }
        RawDiskHealth::AccessDenied | RawDiskHealth::Unavailable => DiskHealth::Unavailable,
    }
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let slice = bytes.get(offset..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i64_le(bytes: &[u8], offset: usize) -> Option<i64> {
    let end = offset.checked_add(8)?;
    let slice = bytes.get(offset..end)?;
    Some(i64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

/// Parses cumulative `BytesRead` and `BytesWritten` from a `DISK_PERFORMANCE` buffer.
pub fn parse_disk_performance(bytes: &[u8]) -> Option<DiskCounters> {
    if bytes.len() < DISK_PERFORMANCE_MIN_BYTES {
        return None;
    }
    let bytes_read = read_i64_le(bytes, 0)?;
    let bytes_written = read_i64_le(bytes, 8)?;
    if bytes_read < 0 || bytes_written < 0 {
        return None;
    }
    Some(DiskCounters {
        bytes_read: bytes_read as u64,
        bytes_written: bytes_written as u64,
    })
}

/// Validates and extracts `Critical Warning` (byte 0) and `Percentage Used` (byte 5)
/// from a `STORAGE_PROTOCOL_DATA_DESCRIPTOR` carrying NVMe log page `0x02`.
pub fn parse_nvme_health_descriptor(bytes: &[u8]) -> Option<RawDiskHealth> {
    if bytes.len() < PROTOCOL_DATA_DESCRIPTOR_SIZE {
        return None;
    }
    let version = read_u32_le(bytes, 0)?;
    let size = read_u32_le(bytes, 4)?;
    if (version as usize) < PROTOCOL_DATA_DESCRIPTOR_SIZE
        || (size as usize) < PROTOCOL_DATA_DESCRIPTOR_SIZE
    {
        return None;
    }
    let protocol_type = read_u32_le(bytes, 8)?;
    let data_type = read_u32_le(bytes, 12)?;
    let data_offset = read_u32_le(bytes, 24)? as usize;
    let data_length = read_u32_le(bytes, 28)? as usize;

    if protocol_type != PROTOCOL_TYPE_NVME || data_type != NVME_DATA_TYPE_LOG_PAGE {
        return None;
    }
    if data_offset < size_of::<StorageProtocolSpecificData>() || data_length < NVME_HEALTH_LOG_BYTES
    {
        return None;
    }
    let payload_start = 8usize.checked_add(data_offset)?;
    let payload_end = payload_start.checked_add(data_length)?;
    let log_page = bytes.get(payload_start..payload_end)?;
    Some(RawDiskHealth::Nvme {
        critical_warning: log_page[0],
        percentage_used: log_page[5],
    })
}

/// Validates and extracts `PredictFailure` from a `STORAGE_PREDICT_FAILURE` buffer.
pub fn parse_predict_failure(bytes: &[u8]) -> Option<RawDiskHealth> {
    if bytes.len() < PREDICT_FAILURE_BYTES {
        return None;
    }
    let predict_failure = read_u32_le(bytes, 0)?;
    Some(RawDiskHealth::PredictFailure { predict_failure })
}

/// Queries cumulative read/write byte counters for one drive letter via
/// `IOCTL_DISK_PERFORMANCE` on a zero-access volume handle.
pub fn query_drive_counters(letter: char) -> Option<DiskCounters> {
    if !letter.is_ascii_alphabetic() {
        return None;
    }
    let handle = open_volume(letter.to_ascii_uppercase())?;
    let mut buf = DiskPerfBuffer([0u8; 128]);
    let mut returned = 0u32;
    // SAFETY: `handle.0` is an open volume handle owned by `VolumeHandle`, `buf.0` is an
    // 8-byte aligned output buffer of 128 bytes, and `returned` is a valid stack out-param.
    let ok = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_DISK_PERFORMANCE,
            std::ptr::null(),
            0,
            buf.0.as_mut_ptr().cast(),
            buf.0.len() as u32,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let len = (returned as usize).min(buf.0.len());
    parse_disk_performance(&buf.0[..len])
}

/// Samples cumulative read/write counters for up to [`MAX_TRACKED_DRIVES`] fixed drives.
pub fn sample_drives_counters(drives: &[char]) -> Vec<(char, Option<DiskCounters>)> {
    drives
        .iter()
        .take(MAX_TRACKED_DRIVES)
        .map(|&letter| {
            let upper = letter.to_ascii_uppercase();
            (upper, query_drive_counters(upper))
        })
        .collect()
}

/// Opens `\\.\PhysicalDrive{disk_number}` with zero desired access and read/write sharing.
fn open_physical_drive(disk_number: u32) -> Option<VolumeHandle> {
    let path: Vec<u16> = format!("\\\\.\\PhysicalDrive{disk_number}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `path` is a live NUL-terminated UTF-16 device path; zero desired access
    // requires no elevation, and the returned handle is wrapped in `VolumeHandle` for RAII close.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle as isize == INVALID_HANDLE_VALUE {
        None
    } else {
        Some(VolumeHandle(handle))
    }
}

/// Resolves a drive letter to its physical disk number via `IOCTL_STORAGE_GET_DEVICE_NUMBER`.
fn volume_physical_disk_number(letter: char) -> Option<u32> {
    if !letter.is_ascii_alphabetic() {
        return None;
    }
    let handle = open_volume(letter.to_ascii_uppercase())?;
    let mut out = StorageDeviceNumber::default();
    let mut returned = 0u32;
    // SAFETY: `handle.0` is a live volume handle, `out` is a properly aligned stack
    // `StorageDeviceNumber`, and `returned` is a valid stack out-parameter.
    let ok = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            std::ptr::null(),
            0,
            std::ptr::from_mut(&mut out).cast(),
            size_of::<StorageDeviceNumber>() as u32,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0
        || (returned as usize) < size_of::<StorageDeviceNumber>()
        || out.device_type != FILE_DEVICE_DISK
    {
        return None;
    }
    Some(out.device_number)
}

/// Queries NVMe SMART / Health Information log page `0x02` on an open physical disk handle.
fn query_nvme_health_raw(handle: &VolumeHandle) -> Option<RawDiskHealth> {
    let input = NvmeHealthBuffer {
        header_a: STORAGE_DEVICE_PROTOCOL_SPECIFIC_PROPERTY,
        header_b: PROPERTY_STANDARD_QUERY,
        protocol_data: StorageProtocolSpecificData {
            protocol_type: PROTOCOL_TYPE_NVME,
            data_type: NVME_DATA_TYPE_LOG_PAGE,
            protocol_data_request_value: NVME_LOG_PAGE_HEALTH_INFO,
            protocol_data_request_sub_value: 0,
            protocol_data_offset: size_of::<StorageProtocolSpecificData>() as u32,
            protocol_data_length: NVME_HEALTH_LOG_BYTES as u32,
            fixed_protocol_return_data: 0,
            protocol_data_request_sub_value2: 0,
            protocol_data_request_sub_value3: 0,
            protocol_data_request_sub_value4: 0,
        },
        payload: [0u8; NVME_HEALTH_LOG_BYTES],
    };
    let mut output = NvmeHealthBuffer::default();
    let mut returned = 0u32;
    // SAFETY: `handle.0` is an open physical disk handle; `input` and `output` are separate,
    // properly aligned stack buffers whose byte lengths match the sizes passed to `DeviceIoControl`.
    let ok = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_QUERY_PROPERTY,
            std::ptr::from_ref(&input).cast(),
            size_of::<NvmeHealthBuffer>() as u32,
            std::ptr::from_mut(&mut output).cast(),
            size_of::<NvmeHealthBuffer>() as u32,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let byte_len = (returned as usize).min(size_of::<NvmeHealthBuffer>());
    // SAFETY: `NvmeHealthBuffer` is `#[repr(C)]` composed solely of `u32` and `[u8; 512]`
    // fields with no padding bytes, so viewing `byte_len` initialized bytes as `&[u8]` is valid.
    let bytes =
        unsafe { std::slice::from_raw_parts(std::ptr::from_ref(&output).cast::<u8>(), byte_len) };
    parse_nvme_health_descriptor(bytes)
}

/// Queries `IOCTL_STORAGE_PREDICT_FAILURE` on an open physical disk handle.
fn query_predict_failure_raw(handle: &VolumeHandle) -> Option<RawDiskHealth> {
    let mut output = PredictFailureBuffer([0u8; PREDICT_FAILURE_BYTES]);
    let mut returned = 0u32;
    // SAFETY: `handle.0` is an open physical disk handle and `output.0` is a 4-byte aligned
    // buffer sized to `STORAGE_PREDICT_FAILURE`.
    let ok = unsafe {
        DeviceIoControl(
            handle.0,
            IOCTL_STORAGE_PREDICT_FAILURE,
            std::ptr::null(),
            0,
            output.0.as_mut_ptr().cast(),
            output.0.len() as u32,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let len = (returned as usize).min(output.0.len());
    parse_predict_failure(&output.0[..len])
}

/// Queries health for one physical disk using read-only, zero-access IOCTLs.
fn query_physical_disk_health(disk_number: u32) -> DiskHealth {
    let Some(handle) = open_physical_drive(disk_number) else {
        return classify_disk_health(RawDiskHealth::AccessDenied);
    };
    let raw = query_nvme_health_raw(&handle)
        .or_else(|| query_predict_failure_raw(&handle))
        .unwrap_or(RawDiskHealth::Unavailable);
    classify_disk_health(raw)
}

/// Queries health for up to [`MAX_TRACKED_DRIVES`] fixed drives, deduplicating physical
/// disks so multiple partitions on the same physical disk are queried only once.
pub fn sample_drives_health(drives: &[char]) -> Vec<(char, DiskHealth)> {
    let mut disk_cache: HashMap<u32, DiskHealth> = HashMap::new();
    drives
        .iter()
        .take(MAX_TRACKED_DRIVES)
        .map(|&letter| {
            let upper = letter.to_ascii_uppercase();
            let health = match volume_physical_disk_number(upper) {
                Some(disk_number) => *disk_cache
                    .entry(disk_number)
                    .or_insert_with(|| query_physical_disk_health(disk_number)),
                None => DiskHealth::Unavailable,
            };
            (upper, health)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_nvme_descriptor(
        version_size: (u32, u32),
        proto_data: (u32, u32),
        offset_len: (u32, u32),
        warning_wear: (u8, u8),
    ) -> Vec<u8> {
        let (version, size) = version_size;
        let (protocol_type, data_type) = proto_data;
        let (data_offset, data_length) = offset_len;
        let (critical_warning, percentage_used) = warning_wear;
        let mut buf = vec![0u8; PROTOCOL_DATA_DESCRIPTOR_SIZE + NVME_HEALTH_LOG_BYTES];
        buf[0..4].copy_from_slice(&version.to_le_bytes());
        buf[4..8].copy_from_slice(&size.to_le_bytes());
        buf[8..12].copy_from_slice(&protocol_type.to_le_bytes());
        buf[12..16].copy_from_slice(&data_type.to_le_bytes());
        buf[24..28].copy_from_slice(&data_offset.to_le_bytes());
        buf[28..32].copy_from_slice(&data_length.to_le_bytes());
        if let Some(start) = 8usize.checked_add(data_offset as usize)
            && start + 6 <= buf.len()
        {
            buf[start] = critical_warning;
            buf[start + 5] = percentage_used;
        }
        buf
    }

    #[test]
    fn throughput_first_sample_is_baseline_only() {
        let t0 = Instant::now();
        let c0 = DiskCounters {
            bytes_read: 1_000,
            bytes_written: 2_000,
        };
        let (baseline, state) = compute_throughput(None, Some(c0), t0);
        assert_eq!(state, DriveThroughput::Measuring);
        assert_eq!(
            baseline,
            Some(ThroughputBaseline {
                counters: c0,
                at: t0
            })
        );
    }

    #[test]
    fn throughput_real_zero_on_idle_disk() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        let c0 = DiskCounters {
            bytes_read: 50_000,
            bytes_written: 10_000,
        };
        let (b0, _) = compute_throughput(None, Some(c0), t0);
        let (b1, state) = compute_throughput(b0, Some(c0), t1);
        assert_eq!(
            state,
            DriveThroughput::Ready {
                read_bps: 0,
                write_bps: 0,
            }
        );
        assert_eq!(
            b1,
            Some(ThroughputBaseline {
                counters: c0,
                at: t1
            })
        );
    }

    #[test]
    fn throughput_computes_rate_from_delta_and_elapsed() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(2);
        let c0 = DiskCounters {
            bytes_read: 100,
            bytes_written: 200,
        };
        let c1 = DiskCounters {
            bytes_read: 2_100,
            bytes_written: 1_000,
        };
        let (b0, _) = compute_throughput(None, Some(c0), t0);
        let (_, state) = compute_throughput(b0, Some(c1), t1);
        assert_eq!(
            state,
            DriveThroughput::Ready {
                read_bps: 1_000,
                write_bps: 400,
            }
        );
    }

    #[test]
    fn throughput_backwards_counter_starts_new_baseline() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        let c0 = DiskCounters {
            bytes_read: 5_000,
            bytes_written: 4_000,
        };
        let c_backwards = DiskCounters {
            bytes_read: 1_000,
            bytes_written: 4_500,
        };
        let (b0, _) = compute_throughput(None, Some(c0), t0);
        let (b1, state) = compute_throughput(b0, Some(c_backwards), t1);
        assert_eq!(state, DriveThroughput::Measuring);
        assert_eq!(
            b1,
            Some(ThroughputBaseline {
                counters: c_backwards,
                at: t1,
            })
        );
    }

    #[test]
    fn throughput_zero_elapsed_time_stays_measuring() {
        let t0 = Instant::now();
        let c0 = DiskCounters {
            bytes_read: 1_000,
            bytes_written: 2_000,
        };
        let c1 = DiskCounters {
            bytes_read: 3_000,
            bytes_written: 4_000,
        };
        let (b0, _) = compute_throughput(None, Some(c0), t0);
        let (b1, state) = compute_throughput(b0, Some(c1), t0);
        assert_eq!(state, DriveThroughput::Measuring);
        assert_eq!(b1, b0);
    }

    #[test]
    fn throughput_missing_counters_is_unavailable() {
        let t0 = Instant::now();
        let c0 = DiskCounters {
            bytes_read: 1_000,
            bytes_written: 2_000,
        };
        let (b0, _) = compute_throughput(None, Some(c0), t0);
        let (b1, state) = compute_throughput(b0, None, t0 + Duration::from_secs(1));
        assert_eq!(state, DriveThroughput::Unavailable);
        assert_eq!(b1, None);
    }

    #[test]
    fn parse_disk_performance_validates_size_and_sign() {
        let short = vec![0u8; DISK_PERFORMANCE_MIN_BYTES - 1];
        assert_eq!(parse_disk_performance(&short), None);

        let mut negative = vec![0u8; DISK_PERFORMANCE_MIN_BYTES];
        negative[0..8].copy_from_slice(&(-1i64).to_le_bytes());
        assert_eq!(parse_disk_performance(&negative), None);

        let mut valid = vec![0u8; DISK_PERFORMANCE_MIN_BYTES];
        valid[0..8].copy_from_slice(&123_456i64.to_le_bytes());
        valid[8..16].copy_from_slice(&654_321i64.to_le_bytes());
        assert_eq!(
            parse_disk_performance(&valid),
            Some(DiskCounters {
                bytes_read: 123_456,
                bytes_written: 654_321,
            })
        );
    }

    #[test]
    fn health_mapping_covers_critical_warnings_wear_and_failures() {
        assert_eq!(
            classify_disk_health(RawDiskHealth::Nvme {
                critical_warning: 0,
                percentage_used: 0,
            }),
            DiskHealth::Good {
                wear_percent: Some(0),
            }
        );
        assert_eq!(
            classify_disk_health(RawDiskHealth::Nvme {
                critical_warning: 0,
                percentage_used: 100,
            }),
            DiskHealth::Good {
                wear_percent: Some(100),
            }
        );
        for bit in [0x01u8, 0x02, 0x04, 0x08, 0x10] {
            assert_eq!(
                classify_disk_health(RawDiskHealth::Nvme {
                    critical_warning: bit,
                    percentage_used: 15,
                }),
                DiskHealth::Warning {
                    wear_percent: Some(15),
                }
            );
        }
        assert_eq!(
            classify_disk_health(RawDiskHealth::Nvme {
                critical_warning: 0,
                percentage_used: 101,
            }),
            DiskHealth::Warning {
                wear_percent: Some(100),
            }
        );
        assert_eq!(
            classify_disk_health(RawDiskHealth::Nvme {
                critical_warning: 0,
                percentage_used: 255,
            }),
            DiskHealth::Warning {
                wear_percent: Some(100),
            }
        );
        assert_eq!(
            classify_disk_health(RawDiskHealth::PredictFailure { predict_failure: 0 }),
            DiskHealth::Good { wear_percent: None }
        );
        assert_eq!(
            classify_disk_health(RawDiskHealth::PredictFailure { predict_failure: 1 }),
            DiskHealth::Warning { wear_percent: None }
        );
        assert_eq!(
            classify_disk_health(RawDiskHealth::AccessDenied),
            DiskHealth::Unavailable
        );
        assert_eq!(
            classify_disk_health(RawDiskHealth::Unavailable),
            DiskHealth::Unavailable
        );
    }

    #[test]
    fn parse_nvme_descriptor_rejects_short_and_implausible_buffers() {
        let valid = build_nvme_descriptor(
            (48, 48),
            (PROTOCOL_TYPE_NVME, NVME_DATA_TYPE_LOG_PAGE),
            (40, 512),
            (0x02, 42),
        );
        assert_eq!(
            parse_nvme_health_descriptor(&valid),
            Some(RawDiskHealth::Nvme {
                critical_warning: 0x02,
                percentage_used: 42,
            })
        );

        // Short header / truncated payload.
        assert_eq!(parse_nvme_health_descriptor(&valid[..47]), None);
        assert_eq!(parse_nvme_health_descriptor(&valid[..559]), None);

        // Implausible header version/size.
        let bad_version = build_nvme_descriptor(
            (0, 48),
            (PROTOCOL_TYPE_NVME, NVME_DATA_TYPE_LOG_PAGE),
            (40, 512),
            (0, 10),
        );
        assert_eq!(parse_nvme_health_descriptor(&bad_version), None);

        // Wrong protocol or data type.
        let wrong_proto =
            build_nvme_descriptor((48, 48), (1, NVME_DATA_TYPE_LOG_PAGE), (40, 512), (0, 10));
        assert_eq!(parse_nvme_health_descriptor(&wrong_proto), None);

        // Offset overlapping the protocol data struct itself.
        let bad_offset = build_nvme_descriptor(
            (48, 48),
            (PROTOCOL_TYPE_NVME, NVME_DATA_TYPE_LOG_PAGE),
            (16, 512),
            (0, 10),
        );
        assert_eq!(parse_nvme_health_descriptor(&bad_offset), None);

        // Offset + length overflowing past the returned buffer.
        let out_of_bounds = build_nvme_descriptor(
            (48, 48),
            (PROTOCOL_TYPE_NVME, NVME_DATA_TYPE_LOG_PAGE),
            (64, 512),
            (0, 10),
        );
        assert_eq!(parse_nvme_health_descriptor(&out_of_bounds), None);

        // Short data length.
        let short_data = build_nvme_descriptor(
            (48, 48),
            (PROTOCOL_TYPE_NVME, NVME_DATA_TYPE_LOG_PAGE),
            (40, 128),
            (0, 10),
        );
        assert_eq!(parse_nvme_health_descriptor(&short_data), None);
    }

    #[test]
    fn parse_predict_failure_rejects_short_buffer() {
        let short = vec![0u8; PREDICT_FAILURE_BYTES - 1];
        assert_eq!(parse_predict_failure(&short), None);

        let mut ok_buf = vec![0u8; PREDICT_FAILURE_BYTES];
        assert_eq!(
            parse_predict_failure(&ok_buf),
            Some(RawDiskHealth::PredictFailure { predict_failure: 0 })
        );

        ok_buf[0..4].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            parse_predict_failure(&ok_buf),
            Some(RawDiskHealth::PredictFailure { predict_failure: 1 })
        );
    }
}
