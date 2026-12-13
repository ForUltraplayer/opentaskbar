#![allow(clippy::ref_as_ptr)]
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::single_match_else, clippy::struct_field_names)]
use crate::telemetry::*;

pub const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
pub const PDH_MORE_DATA: u32 = 0x8000_07D2;
pub const GPU_ENGINE_PATH: &str = r"\GPU Engine(*)\Utilization Percentage";

/// Native `PDH_FMT_COUNTERVALUE`: a `DWORD` status followed by an 8-byte aligned value union.
#[repr(C)]
pub struct PdhFmtValue {
    pub(crate) status: u32,
    pub(crate) value: f64,
}

/// Native `PDH_FMT_COUNTERVALUE_ITEM_W`: instance name plus the formatted value above.
#[repr(C)]
pub struct PdhFmtItemW {
    pub(crate) name: *const u16,
    pub(crate) value: PdhFmtValue,
}

#[link(name = "pdh")]
#[allow(non_snake_case)]
unsafe extern "system" {
    pub fn PdhOpenQueryW(data_source: *const u16, user_data: usize, query: *mut isize) -> u32;
    pub fn PdhAddCounterW(
        query: isize,
        counter_path: *const u16,
        user_data: usize,
        counter: *mut isize,
    ) -> u32;
    pub fn PdhAddEnglishCounterW(
        query: isize,
        counter_path: *const u16,
        user_data: usize,
        counter: *mut isize,
    ) -> u32;
    pub fn PdhCollectQueryData(query: isize) -> u32;
    pub fn PdhGetFormattedCounterArrayW(
        counter: isize,
        format: u32,
        buffer_size: *mut u32,
        item_count: *mut u32,
        buffer: *mut c_void,
    ) -> u32;
    pub fn PdhGetFormattedCounterValue(
        counter: isize,
        format: u32,
        counter_type: *mut u32,
        value: *mut PdhFmtValue,
    ) -> u32;
    pub fn PdhCloseQuery(query: isize) -> u32;
}

/// Copies a PDH-owned NUL-terminated wide string (`szName`) into a Rust `String`.
pub(crate) unsafe fn pdh_wide_string(text: *const u16) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: PDH supplies a valid NUL-terminated wide string for each formatted item.
    unsafe {
        let mut len = 0usize;
        while len < 1024 && *text.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    }
}

/// Group key for one GPU engine node, e.g. `0x00000000_0x0000F3A1_phys_0|3D`.
///
/// PDH instance names look like
/// `pid_1234_luid_0x00000000_0x0000F3A1_phys_0_eng_0_engtype_3D`.
pub fn gpu_engine_key(instance: &str) -> Option<String> {
    const LUID: &str = "_luid_";
    const ENGINE: &str = "_engtype_";
    let luid_at = instance.find(LUID)? + LUID.len();
    let engine_at = instance.find(ENGINE)?;
    if engine_at <= luid_at {
        return None;
    }
    let luid = &instance[luid_at..engine_at];
    let engine = &instance[engine_at + ENGINE.len()..];
    if luid.is_empty() || luid.len() > 96 || engine.is_empty() || engine.len() > 64 {
        return None;
    }
    Some(format!("{luid}|{engine}"))
}

/// Engine kind (e.g. `"3D"`, `"Video Decode"`) from a PDH instance name such as
/// `pid_1234_luid_0x00000000_0x0000F3A1_phys_0_eng_0_engtype_3D`.
pub fn gpu_engine_name(instance: &str) -> Option<&str> {
    if !instance.contains("_luid_") {
        return None;
    }
    let (_, engine) = instance.rsplit_once("_engtype_")?;
    (!engine.is_empty() && engine.len() <= 64).then_some(engine)
}

/// One long-lived PDH query. Rate counters need a time delta, so the query is never recreated.
pub struct PdhGpu {
    pub(crate) query: isize,
    pub(crate) counter: isize,
    /// `u64` backing store keeps the `PDH_FMT_COUNTERVALUE_ITEM_W` array 8-byte aligned.
    pub(crate) buffer: Vec<u64>,
    /// Whether the rate counter already holds a baseline collection.
    pub(crate) primed: bool,
}

/// Wait between a new query's baseline collection and its first rated sample.
const GPU_PRIME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

impl PdhGpu {
    pub(crate) fn new() -> Option<Self> {
        let path: Vec<u16> = GPU_ENGINE_PATH.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let mut query = 0isize;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 || query == 0 {
                return None;
            }
            let mut counter = 0isize;
            // English path first, then the localized counter on non-English Windows.
            let added = (PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) == 0
                || PdhAddCounterW(query, path.as_ptr(), 0, &mut counter) == 0)
                && counter != 0;
            if !added {
                let _ = PdhCloseQuery(query);
                return None;
            }
            Some(Self {
                query,
                counter,
                buffer: vec![0u64; 512],
                primed: false,
            })
        }
    }

    /// Collects one sample and returns the busiest engine load in percent (`0..=100`) together
    /// with the engine kind that produced it (e.g. `"3D"`; the localized `GpuEngine` label when unknown).
    pub(crate) fn read_max(&mut self) -> Option<(f64, String)> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }

            let mut size = (self.buffer.len() * size_of::<u64>()) as u32;
            let mut count = 0u32;
            let mut status = PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                self.buffer.as_mut_ptr().cast(),
            );
            if status == PDH_MORE_DATA && size > 0 {
                let words = (size as usize).div_ceil(size_of::<u64>()).max(1);
                self.buffer.resize(words, 0);
                size = (self.buffer.len() * size_of::<u64>()) as u32;
                status = PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut size,
                    &mut count,
                    self.buffer.as_mut_ptr().cast(),
                );
            }

            let mut found = false;
            let mut best = 0.0f64;
            let mut best_engine = String::new();
            if status == 0 && count > 0 {
                let capacity = (self.buffer.len() * size_of::<u64>()) / size_of::<PdhFmtItemW>();
                let items = std::slice::from_raw_parts(
                    self.buffer.as_ptr().cast::<PdhFmtItemW>(),
                    (count as usize).min(capacity),
                );
                // Keyed by luid+engine (one GPU engine node) with its engine label alongside.
                let mut by_engine: HashMap<String, (f64, String)> = HashMap::new();
                for item in items {
                    // Status > 1 means "no data" / "not validated": skip that instance.
                    if item.value.status > 1 || !item.value.value.is_finite() {
                        continue;
                    }
                    let value = item.value.value.max(0.0);
                    found = true;
                    let name = pdh_wide_string(item.name);
                    let engine = gpu_engine_name(&name);
                    // `>=` keeps an engine label even for an idle (0%) GPU, as the old flyout did.
                    if value >= best {
                        best = value;
                        best_engine = engine.map_or_else(|| loc::t("GpuEngine"), str::to_owned);
                    }
                    if let (Some(key), Some(engine)) = (gpu_engine_key(&name), engine) {
                        let entry = by_engine.entry(key).or_insert((0.0, engine.to_owned()));
                        entry.0 += value;
                    }
                }
                // reference reports the busiest engine of the busiest GPU: sum per engine node, then max.
                if let Some((_, (value, engine))) = by_engine
                    .into_iter()
                    .max_by(|a, b| (a.1).0.total_cmp(&(b.1).0))
                    && value > best
                {
                    best = value;
                    best_engine = engine;
                }
            }

            // A few systems expose only a single (non-wildcard) counter instance.
            if !found {
                let mut formatted = PdhFmtValue {
                    status: 0,
                    value: 0.0,
                };
                if PdhGetFormattedCounterValue(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    std::ptr::null_mut(),
                    &mut formatted,
                ) == 0
                    && formatted.status <= 1
                    && formatted.value.is_finite()
                {
                    found = true;
                    best = formatted.value.max(0.0);
                    best_engine = loc::t("GpuEngine");
                }
            }
            found.then_some((best, best_engine))
        }
    }
}

impl Drop for PdhGpu {
    fn drop(&mut self) {
        // SAFETY: `query` came from `PdhOpenQueryW` and is closed exactly once here.
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

pub static GPU_QUERY: OnceLock<Mutex<Option<PdhGpu>>> = OnceLock::new();

/// One PDH sample of the GPU engine counter: `(load in [0, 1], busiest engine name)`.
///
/// Runs on the background GPU worker: a poisoned/contended query or a collection failure yields
/// `None`, and only a new query's first sample waits briefly for its baseline. A valid but idle
/// GPU yields `Some((0.0, engine))`.
pub fn sample_gpu_pdh() -> Option<(f32, String)> {
    let slot = GPU_QUERY.get_or_init(|| Mutex::new(PdhGpu::new()));
    let mut guard = slot.try_lock().ok()?;
    let best = {
        let query = guard.as_mut()?;
        // The query is long-lived, so each read measures the time since the previous refresh.
        // Only a brand-new query lacks a baseline: prime it and wait a short, real interval.
        // Two back-to-back reads would rate the engines over a near-zero window, which
        // spikes to 100% whenever an engine happened to be busy at that instant.
        if !query.primed {
            let _ = query.read_max();
            query.primed = true;
            std::thread::sleep(GPU_PRIME_INTERVAL);
        }
        query.read_max()?
    };
    drop(guard);
    let ratio = (best.0 / 100.0) as f32;
    ratio.is_finite().then(|| (ratio.clamp(0.0, 1.0), best.1))
}

/// Engine kind of the busiest GPU engine from the latest background PDH sample
/// (e.g. `"3D"`, `"Video Decode"`). Never invokes `PdhCollectQueryData` synchronously
/// on the UI thread; reads the value cached by `sample_gpu_temp()`'s worker.
pub fn sample_gpu_engine_name() -> Option<String> {
    GPU_SAMPLE
        .lock()
        .ok()
        .and_then(|g| g.2.clone())
        .filter(|s| !s.is_empty())
}

// NVML is resolved on demand from System32: no link-time dependency, and a rogue DLL placed next to
// the executable cannot replace the driver library (matches the reference System32-only DllImport search).

pub type NvmlInitFn = unsafe extern "C" fn() -> i32;
pub type NvmlShutdownFn = unsafe extern "C" fn() -> i32;
pub type NvmlCountFn = unsafe extern "C" fn(*mut u32) -> i32;
pub type NvmlHandleFn = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
pub type NvmlTempFn = unsafe extern "C" fn(*mut c_void, i32, *mut u32) -> i32;

pub struct NvmlLib {
    /// Integer handle keeps the `OnceLock` static `Send + Sync`.
    pub(crate) module: isize,
    pub(crate) shutdown: NvmlShutdownFn,
    pub(crate) get_count: NvmlCountFn,
    pub(crate) get_handle: NvmlHandleFn,
    pub(crate) get_temp: NvmlTempFn,
}

impl Drop for NvmlLib {
    fn drop(&mut self) {
        // SAFETY: the handle and symbols all came from the same live library loaded below.
        unsafe {
            let _ = (self.shutdown)();
            let _ = FreeLibrary(self.module as HMODULE);
        }
    }
}

/// Resolves one exported DLL symbol into its typed function pointer.
pub(crate) unsafe fn nvml_symbol<T: Copy>(module: HMODULE, name: &[u8]) -> Option<T> {
    // SAFETY: `module` is a live library handle and `name` is NUL-terminated.
    let raw: FARPROC = Some(unsafe { GetProcAddress(module, name.as_ptr().cast())? });
    // `FARPROC` is a niche-optimized `Option<fn()>`; copy its pointer bits into `T`.
    Some(unsafe { std::mem::transmute_copy::<FARPROC, T>(&raw) })
}

pub fn nvml_lib() -> Option<&'static NvmlLib> {
    NVML.get_or_init(|| unsafe {
        let name: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
        let mut module = LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        // Standard (non-DCH) NVIDIA installs keep nvml.dll under Program Files, not System32.
        if module.is_null()
            && let Some(root) = std::env::var_os("ProgramW6432")
        {
            let path = std::path::Path::new(&root)
                .join("NVIDIA Corporation")
                .join("NVSMI")
                .join("nvml.dll");
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            module = LoadLibraryW(wide.as_ptr());
        }
        if module.is_null() {
            return None;
        }
        let (init, shutdown, get_count, get_handle, get_temp) = (
            nvml_symbol::<NvmlInitFn>(module, b"nvmlInit_v2\0"),
            nvml_symbol::<NvmlShutdownFn>(module, b"nvmlShutdown\0"),
            nvml_symbol::<NvmlCountFn>(module, b"nvmlDeviceGetCount_v2\0"),
            nvml_symbol::<NvmlHandleFn>(module, b"nvmlDeviceGetHandleByIndex_v2\0"),
            nvml_symbol::<NvmlTempFn>(module, b"nvmlDeviceGetTemperature\0"),
        );
        let (init, shutdown, get_count, get_handle, get_temp) =
            match (init, shutdown, get_count, get_handle, get_temp) {
                (Some(a), Some(b), Some(c), Some(d), Some(e)) => (a, b, c, d, e),
                _ => {
                    let _ = FreeLibrary(module);
                    return None;
                }
            };
        if init() != 0 {
            let _ = FreeLibrary(module);
            return None;
        }
        Some(NvmlLib {
            module: module as isize,
            shutdown,
            get_count,
            get_handle,
            get_temp,
        })
    })
    .as_ref()
}

pub static NVML: OnceLock<Option<NvmlLib>> = OnceLock::new();

// --- WDDM adapter temperature (vendor-agnostic, `SystemSensors` parity) ---

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtLuid {
    pub(crate) low_part: u32,
    pub(crate) high_part: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtAdapterInfo {
    pub(crate) adapter: u32,
    pub(crate) adapter_luid: D3dkmtLuid,
    pub(crate) num_of_sources: u32,
    pub(crate) present_move_regions_preferred: u32,
}

#[repr(C)]
pub struct D3dkmtEnumAdapters2 {
    pub(crate) num_adapters: u32,
    pub(crate) adapters: *mut D3dkmtAdapterInfo,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtCloseAdapter {
    pub(crate) adapter: u32,
}

#[repr(C)]
pub struct D3dkmtQueryAdapterInfo {
    pub(crate) adapter: u32,
    pub(crate) info_type: u32,
    pub(crate) private_driver_data: *mut std::ffi::c_void,
    pub(crate) private_driver_data_size: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtAdapterPerfData {
    pub(crate) physical_adapter_index: u32,
    pub(crate) memory_frequency: u64,
    pub(crate) max_memory_frequency: u64,
    pub(crate) max_memory_frequency_oc: u64,
    pub(crate) memory_bandwidth: u64,
    pub(crate) pcie_bandwidth: u64,
    pub(crate) fan_rpm: u32,
    pub(crate) power: u32,
    /// Tenths of a degree Celsius.
    pub(crate) temperature: u32,
    pub(crate) power_state_override: u8,
}

// Pin the documented WDDM ABI (d3dkmthk.h): both structs are naturally aligned on x64.
const _: () = assert!(size_of::<D3dkmtAdapterPerfData>() == 64);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct D3dkmtAdapterPerfDataCaps {
    pub(crate) physical_adapter_index: u32,
    pub(crate) max_memory_bandwidth: u64,
    pub(crate) max_pcie_bandwidth: u64,
    pub(crate) max_fan_rpm: u32,
    /// Deci-Celsius; zero means the driver does not publish a thermal reading.
    pub(crate) temperature_max: u32,
    pub(crate) temperature_warning: u32,
}

const _: () = assert!(size_of::<D3dkmtAdapterPerfDataCaps>() == 40);

// SAFETY: these are the documented gdi32 WDDM entry points; all arguments are live structs.
#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn D3DKMTEnumAdapters2(arg: *mut D3dkmtEnumAdapters2) -> i32;
    pub fn D3DKMTCloseAdapter(arg: *mut D3dkmtCloseAdapter) -> i32;
    pub fn D3DKMTQueryAdapterInfo(arg: *mut D3dkmtQueryAdapterInfo) -> i32;
}

/// Reads GPU temperature through WDDM's `KMTQAITYPE_ADAPTERPERFDATA` (62), which works for
/// AMD/Intel/NVIDIA drivers that expose a thermal reading without vendor-specific DLLs.
pub fn sample_wddm_temperature() -> Option<f32> {
    const KMTQAITYPE_ADAPTERTYPE: u32 = 15;
    const KMTQAITYPE_ADAPTERPERFDATA: u32 = 62;
    const KMTQAITYPE_ADAPTERPERFDATA_CAPS: u32 = 63;
    /// `D3DKMT_ADAPTERTYPE.SoftwareDevice` bit (Microsoft Basic Render Driver etc.).
    const SOFTWARE_DEVICE_BIT: u32 = 1 << 2;
    let mut count = D3dkmtEnumAdapters2 {
        num_adapters: 0,
        adapters: std::ptr::null_mut(),
    };
    // SAFETY: `count` is a live zeroed struct; a null adapter list asks for the count only.
    if unsafe { D3DKMTEnumAdapters2(&mut count) } != 0 || count.num_adapters == 0 {
        return None;
    }
    let mut adapters = vec![D3dkmtAdapterInfo::default(); count.num_adapters as usize];
    count.adapters = adapters.as_mut_ptr();
    // SAFETY: `adapters` outlives the call and has exactly `num_adapters` elements.
    if unsafe { D3DKMTEnumAdapters2(&mut count) } != 0 {
        return None;
    }
    let mut hottest = 0.0f32;
    for info in &mut adapters {
        // Skip software-only adapters (e.g. Microsoft Basic Render Driver) — they have no
        // physical thermal sensor and would otherwise mask a real GPU's reading with zero.
        let mut adapter_type = 0u32;
        let mut type_query = D3dkmtQueryAdapterInfo {
            adapter: info.adapter,
            info_type: KMTQAITYPE_ADAPTERTYPE,
            private_driver_data: (&mut adapter_type as *mut u32).cast(),
            private_driver_data_size: size_of::<u32>() as u32,
        };
        // SAFETY: `type_query` points at a live u32 with the documented D3DKMT_ADAPTERTYPE size.
        if unsafe { D3DKMTQueryAdapterInfo(&mut type_query) } == 0
            && adapter_type & SOFTWARE_DEVICE_BIT != 0
        {
            let mut close = D3dkmtCloseAdapter {
                adapter: info.adapter,
            };
            // SAFETY: handle was opened by D3DKMTEnumAdapters2 and is closed exactly once.
            unsafe {
                D3DKMTCloseAdapter(&mut close);
            }
            continue;
        }

        // Capabilities tell us whether the driver publishes temperature at all. This is a
        // capability gate, not a prerequisite for the perf query.
        let mut caps = D3dkmtAdapterPerfDataCaps::default();
        let mut caps_query = D3dkmtQueryAdapterInfo {
            adapter: info.adapter,
            info_type: KMTQAITYPE_ADAPTERPERFDATA_CAPS,
            private_driver_data: (&mut caps as *mut D3dkmtAdapterPerfDataCaps).cast(),
            private_driver_data_size: size_of::<D3dkmtAdapterPerfDataCaps>() as u32,
        };
        // SAFETY: `caps_query` points at a live caps struct with the documented size.
        let caps_ok = unsafe { D3DKMTQueryAdapterInfo(&mut caps_query) } == 0;

        // Zero on every pass: a partial driver write must not leave a stale reading behind.
        let mut perf = D3dkmtAdapterPerfData::default();
        let mut query = D3dkmtQueryAdapterInfo {
            adapter: info.adapter,
            info_type: KMTQAITYPE_ADAPTERPERFDATA,
            private_driver_data: (&mut perf as *mut D3dkmtAdapterPerfData).cast(),
            private_driver_data_size: size_of::<D3dkmtAdapterPerfData>() as u32,
        };
        // SAFETY: `query` points at a live perf struct with the exact documented size.
        let ok = unsafe { D3DKMTQueryAdapterInfo(&mut query) } == 0;
        if ok && (!caps_ok || caps.temperature_max > 0) {
            let celsius = perf.temperature as f32 / 10.0;
            if celsius > 0.0 && celsius < 150.0 {
                hottest = hottest.max(celsius);
            }
        }
        let mut close = D3dkmtCloseAdapter {
            adapter: info.adapter,
        };
        // SAFETY: the adapter handle was opened by D3DKMTEnumAdapters2 and is closed exactly once.
        unsafe {
            D3DKMTCloseAdapter(&mut close);
        }
    }
    (hottest > 0.0).then_some(hottest)
}

/// Hottest GPU temperature in degrees Celsius.
///
/// Fallback order: vendor-neutral WDDM adapter perf data (AMD / Intel / NVIDIA), then NVML for
/// NVIDIA drivers without a WDDM thermal reading, then AMD ADL Overdrive5 for older AMD drivers.
/// Returns `None` when no source is available. No admin rights, kernel driver or new Cargo
/// dependency is required.
pub fn sample_gpu_temperature() -> Option<f32> {
    if let Some(celsius) = sample_wddm_temperature() {
        return Some(celsius);
    }
    if let Some(celsius) = sample_nvml_temperature() {
        return Some(celsius);
    }
    sample_adl_temperature()
}

pub fn sample_nvml_temperature() -> Option<f32> {
    let lib = nvml_lib()?;
    unsafe {
        let mut count = 0u32;
        if (lib.get_count)(&mut count) != 0 || count == 0 {
            return None;
        }
        let mut hottest = 0.0f32;
        for index in 0..count.min(64) {
            let mut device: *mut c_void = std::ptr::null_mut();
            if (lib.get_handle)(index, &mut device) != 0 || device.is_null() {
                continue;
            }
            let mut celsius = 0u32;
            // NVML_TEMPERATURE_GPU == 0.
            if (lib.get_temp)(device, 0, &mut celsius) == 0 {
                let value = celsius as f32;
                if value > 0.0 && value < 150.0 {
                    hottest = hottest.max(value);
                }
            }
        }
        (hottest > 0.0).then_some(hottest)
    }
}

// --- AMD ADL Overdrive5 temperature fallback (optional, loaded on demand) ---

// ADL allocates its own buffers and requires a CRT-compatible allocator (msvcrt.dll malloc).
#[link(name = "msvcrt")]
unsafe extern "C" {
    pub fn malloc(size: usize) -> *mut c_void;
}

/// CRT-compatible allocation callback passed to `ADL_Main_Control_Create`.
pub extern "system" fn adl_alloc(size: i32, count: i32) -> *mut c_void {
    let bytes = (size.max(0) as usize).saturating_mul(count.max(0) as usize);
    // SAFETY: `malloc` accepts any byte count (including zero) and may validly return null.
    unsafe { malloc(bytes) }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct AdlTemperature {
    pub(crate) i_size: i32,
    /// Milli-degrees Celsius.
    pub(crate) i_temperature: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct AdlThermalControllerInfo {
    pub(crate) i_size: i32,
    /// `0` == GPU thermal domain (`ADL_TDOMAIN_GPU`).
    pub(crate) i_thermal_domain: i32,
    pub(crate) i_domain_index: i32,
    pub(crate) i_flags: i32,
}

// Pin the documented ADL ABI (adl_structures.h): both structs are naturally 4-byte aligned.
const _: () = assert!(size_of::<AdlTemperature>() == 8);
const _: () = assert!(size_of::<AdlThermalControllerInfo>() == 16);

pub type AdlAllocFn = extern "system" fn(i32, i32) -> *mut c_void;
pub type AdlMainControlCreateFn = unsafe extern "system" fn(Option<AdlAllocFn>, i32) -> i32;
pub type AdlMainControlDestroyFn = unsafe extern "system" fn() -> i32;
pub type AdlThermalDevicesEnumFn =
    unsafe extern "system" fn(i32, i32, *mut AdlThermalControllerInfo) -> i32;
pub type AdlTemperatureGetFn = unsafe extern "system" fn(i32, i32, *mut AdlTemperature) -> i32;

pub struct AdlLib {
    /// Integer handle keeps the `OnceLock` static `Send + Sync`.
    pub(crate) module: isize,
    pub(crate) create: AdlMainControlCreateFn,
    pub(crate) destroy: AdlMainControlDestroyFn,
    pub(crate) enum_thermal: AdlThermalDevicesEnumFn,
    pub(crate) get_temp: AdlTemperatureGetFn,
}

impl Drop for AdlLib {
    fn drop(&mut self) {
        // SAFETY: `module` came from a successful LoadLibrary* call. The ADL control object is
        // created and destroyed within each sample, so only the library handle is released here.
        unsafe {
            let _ = FreeLibrary(self.module as HMODULE);
        }
    }
}

pub fn adl_lib() -> Option<&'static AdlLib> {
    ADL.get_or_init(|| unsafe {
        let name: Vec<u16> = "atiadlxx.dll\0".encode_utf16().collect();
        let mut module = LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        // Non-DCH AMD installs ship the DLL inside the Catalyst control center folder.
        if module.is_null()
            && let Some(root) = std::env::var_os("ProgramW6432")
        {
            let path = PathBuf::from(root)
                .join("ATI Technologies")
                .join("ATI.ACE")
                .join("Core-Static")
                .join("atiadlxx.dll");
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            module = LoadLibraryW(wide.as_ptr());
        }
        if module.is_null() {
            return None;
        }
        let symbols = (
            nvml_symbol::<AdlMainControlCreateFn>(module, b"ADL_Main_Control_Create\0"),
            nvml_symbol::<AdlMainControlDestroyFn>(module, b"ADL_Main_Control_Destroy\0"),
            nvml_symbol::<AdlThermalDevicesEnumFn>(module, b"ADL_Overdrive5_ThermalDevices_Enum\0"),
            nvml_symbol::<AdlTemperatureGetFn>(module, b"ADL_Overdrive5_Temperature_Get\0"),
        );
        let (create, destroy, enum_thermal, get_temp) = match symbols {
            (Some(create), Some(destroy), Some(enum_thermal), Some(get_temp)) => {
                (create, destroy, enum_thermal, get_temp)
            }
            _ => {
                let _ = FreeLibrary(module);
                return None;
            }
        };
        Some(AdlLib {
            module: module as isize,
            create,
            destroy,
            enum_thermal,
            get_temp,
        })
    })
    .as_ref()
}

pub static ADL: OnceLock<Option<AdlLib>> = OnceLock::new();
/// ADL owns one global control object: serialize create/enumerate/destroy across threads.
pub static ADL_CONTROL_LOCK: Mutex<()> = Mutex::new(());

/// Hottest GPU temperature in degrees Celsius reported by AMD ADL Overdrive5, if any.
pub fn sample_adl_temperature() -> Option<f32> {
    let lib = adl_lib()?;
    // Never block a UI frame on a concurrent ADL sample.
    let _guard = ADL_CONTROL_LOCK.try_lock().ok()?;
    // SAFETY: all symbols come from the loaded library, the callback has static lifetime, and
    // `1` asks ADL to enumerate only connected adapters.
    if unsafe { (lib.create)(Some(adl_alloc), 1) } != 0 {
        return None;
    }
    let hottest = unsafe { adl_hottest_temperature(lib) };
    // SAFETY: control was created successfully above and is destroyed exactly once here, even
    // when no thermal controller yielded a plausible reading.
    unsafe {
        let _ = (lib.destroy)();
    }
    hottest
}

/// Reads all plausible GPU thermal controllers with an already-created ADL control object.
///
/// # Safety
/// `lib` must come from a live library whose control object has been created and not yet
/// destroyed by `sample_adl_temperature`.
pub unsafe fn adl_hottest_temperature(lib: &AdlLib) -> Option<f32> {
    // ADLTemperature and ADLThermalControllerInfo are plain i32 structs (size asserts above).
    let mut hottest = 0.0f32;
    for adapter in 0..=7 {
        for controller in 0..=3 {
            let mut info = AdlThermalControllerInfo {
                i_size: size_of::<AdlThermalControllerInfo>() as i32,
                ..Default::default()
            };
            // SAFETY: `info` is a live, correctly sized ADL struct for this controller index.
            if unsafe { (lib.enum_thermal)(adapter, controller, &mut info) } != 0
                || info.i_thermal_domain != 0
            {
                continue;
            }
            let mut temp = AdlTemperature {
                i_size: size_of::<AdlTemperature>() as i32,
                ..Default::default()
            };
            // SAFETY: `temp` is a live, correctly sized ADL struct for this controller index.
            if unsafe { (lib.get_temp)(adapter, controller, &mut temp) } != 0 {
                continue;
            }
            // ADL reports milli-degrees Celsius.
            let celsius = temp.i_temperature as f32 / 1000.0;
            if celsius.is_finite() && celsius > 0.0 && celsius < 150.0 {
                hottest = hottest.max(celsius);
            }
        }
    }
    (hottest > 0.0).then_some(hottest)
}

// --- Clock & Calendar Helpers ---

/// Parses the numeric value from a PowerShell `Get-Counter` `\GPU Engine(*)\Utilization Percentage`
/// sample (multiple instances are summed and clamped).
pub fn parse_gpu_usage_counter(output: &str) -> Option<u32> {
    let mut total = 0.0f64;
    let mut saw = false;
    for line in output.lines() {
        let line = line.trim();
        if !line.to_ascii_lowercase().contains("utilization percentage") {
            continue;
        }
        let token = line
            .split_whitespace()
            .rev()
            .find(|t| t.parse::<f64>().is_ok())?;
        total += token.parse::<f64>().ok()?;
        saw = true;
    }
    if !saw && output.trim().parse::<f64>().is_ok() {
        total = output.trim().parse::<f64>().ok()?;
        saw = true;
    }
    saw.then(|| (total.round() as u32).min(100))
}

/// Parses a WMI `MSAcpi_ThermalZoneTemperature` `CurrentTemperature` value (tenths of Kelvin)
/// into Celsius.
pub fn parse_gpu_temperature_kelvin(raw: &str) -> Option<u32> {
    let tenths = raw.trim().parse::<f64>().ok()?;
    let c = tenths / 10.0 - 273.15;
    (c.is_finite() && (0.0..=125.0).contains(&c)).then(|| c.round() as u32)
}

/// Cached `(utilisation %, optional temperature °C)`, its timestamp, and the busiest GPU engine name.
pub type GpuSample = (Option<(u32, Option<u32>)>, Option<Instant>, Option<String>);

pub static GPU_SAMPLE: std::sync::Mutex<GpuSample> = std::sync::Mutex::new((None, None, None));
pub static GPU_SAMPLE_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Non-blocking sample of GPU utilisation (%) and temperature (°C) using native PDH + WDDM/NVML/ADL.
///
/// Returns the most recent cached sample immediately so dock startup and UI ticks never stall on
/// performance-counter or driver queries; refreshes happen on a background thread at most every 2 s.
pub fn sample_gpu_temp() -> Option<(u32, Option<u32>)> {
    let (cached, is_stale) = match GPU_SAMPLE.lock() {
        Ok(g) => (g.0, g.1.is_none_or(|at| at.elapsed().as_secs() >= 2)),
        Err(_) => (None, false),
    };
    if is_stale && !GPU_SAMPLE_IN_FLIGHT.swap(true, std::sync::atomic::Ordering::AcqRel) {
        let spawned = std::thread::Builder::new()
            .name("opentaskbar-gpu".to_owned())
            .spawn(|| {
                let pdh = sample_gpu_pdh();
                let usage = pdh
                    .as_ref()
                    .map(|(r, _)| (r * 100.0).round().clamp(0.0, 100.0) as u32);
                let engine = pdh.map(|(_, name)| name).filter(|name| !name.is_empty());
                let temp = sample_gpu_temperature()
                    .filter(|c| c.is_finite() && *c > 0.0 && *c < 150.0)
                    .map(|c| c.round() as u32);
                let result = if usage.is_some() || temp.is_some() {
                    Some((usage.unwrap_or(0), temp))
                } else {
                    None
                };
                if let Ok(mut g) = GPU_SAMPLE.lock() {
                    *g = (result, Some(Instant::now()), engine.or_else(|| g.2.clone()));
                }
                GPU_SAMPLE_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
            })
            .is_ok();
        if !spawned {
            GPU_SAMPLE_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
        }
    }
    cached
}

// ============================================================================================
// Weather forecast & media seek (`weather_forecast` / `media_seek(secs)`).
// ============================================================================================
