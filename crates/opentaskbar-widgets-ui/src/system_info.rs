//! Hardware and Windows summary for the System Stats flyout: processor,
//! graphics cards, installed memory, motherboard and Windows edition. Read
//! once, from the registry and DXGI, the first time the section is unfolded.

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIDevice, IDXGIFactory1,
};
use windows::core::Interface;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::GetPhysicallyInstalledSystemMemory;

#[cfg(test)]
use opentaskbar_core::i18n as loc;

#[cfg(test)]
use opentaskbar_ui::flyout::FlyoutBlock;

mod memory;

#[cfg(test)]
const BYTES_PER_GB: f64 = 1_073_741_824.0;
/// First Windows build that is Windows 11; its registry still says "Windows 10".
const WINDOWS_11_FIRST_BUILD: u32 = 22_000;
/// Graphics cards listed at most (laptops show an integrated and a discrete one).
const MAX_GPUS: usize = 4;

/// PCI vendor ids of the makers whose processors carry graphics.
const VENDOR_AMD: u32 = 0x1002;
const VENDOR_INTEL: u32 = 0x8086;
const VENDOR_NVIDIA: u32 = 0x10DE;
/// Integrated graphics reserve at most this much memory of their own; cards
/// from the same makers have far more.
const INTEGRATED_MAX_MEMORY_BYTES: u64 = 2 * 1_073_741_824;

/// Where a graphics card sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuKind {
    /// Its own card, with its own memory.
    Discrete,
    /// Part of the processor, sharing system memory.
    Integrated,
}

impl GpuKind {
    /// DXGI does not say which adapter is integrated. Integrated graphics come
    /// from AMD or Intel and reserve little memory of their own, while cards
    /// (NVIDIA's always) have gigabytes.
    fn classify(vendor_id: u32, memory_bytes: u64) -> Self {
        if matches!(vendor_id, VENDOR_AMD | VENDOR_INTEL)
            && memory_bytes < INTEGRATED_MAX_MEMORY_BYTES
        {
            Self::Integrated
        } else {
            Self::Discrete
        }
    }

    #[cfg(test)]
    fn label_key(self) -> &'static str {
        match self {
            Self::Discrete => "SystemInfoGpuDiscrete",
            Self::Integrated => "SystemInfoGpuIntegrated",
        }
    }
}

/// One graphics card and its dedicated memory in bytes (0 for shared-memory GPUs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuInfo {
    pub name: String,
    pub memory_bytes: u64,
    pub kind: GpuKind,
    /// Installed driver version, empty when Windows does not report it.
    pub driver: String,
}

/// What the section lists; a part that could not be read stays empty.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemInfo {
    pub cpu: String,
    pub gpus: Vec<GpuInfo>,
    pub installed_memory_bytes: u64,
    pub memory_modules: Vec<memory::MemoryModule>,
    pub board: String,
    pub windows: String,
}

impl SystemInfo {
    pub fn read() -> Self {
        Self {
            cpu: cpu_name(
                &registry_string(
                    r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
                    "ProcessorNameString",
                )
                .unwrap_or_default(),
            ),
            gpus: read_gpus(),
            installed_memory_bytes: installed_memory_bytes(),
            memory_modules: memory::read_modules(),
            board: board_name(
                registry_string(r"HARDWARE\DESCRIPTION\System\BIOS", "BaseBoardManufacturer"),
                registry_string(r"HARDWARE\DESCRIPTION\System\BIOS", "BaseBoardProduct"),
            ),
            windows: read_windows_name(),
        }
    }

    /// Preferred GPU display name for the System Stats card: picks the first
    /// discrete adapter when present, otherwise the first non-empty GPU name.
    pub fn primary_gpu_name(&self) -> Option<&str> {
        self.gpus
            .iter()
            .find(|gpu| gpu.kind == GpuKind::Discrete && !gpu.name.is_empty())
            .or_else(|| self.gpus.iter().find(|gpu| !gpu.name.is_empty()))
            .map(|gpu| gpu.name.as_str())
    }

    /// The section's rows; parts that could not be read are left out.
    #[cfg(test)]
    pub fn blocks(&self) -> Vec<FlyoutBlock> {
        let mut blocks = Vec::new();
        let mut push_row = |label: String, value: String| {
            blocks.push(FlyoutBlock::StatRow {
                label,
                value: String::new(),
            });
            blocks.push(FlyoutBlock::Paragraph(value));
        };
        if !self.cpu.is_empty() {
            push_row(loc::t("Cpu"), self.cpu.clone());
        }
        for (index, gpu) in self.gpus.iter().enumerate() {
            let mut value = gpu.name.clone();
            if gpu.memory_bytes > 0 {
                value = format!("{value} · {}", gigabytes(gpu.memory_bytes));
            }
            if !gpu.driver.is_empty() {
                let driver = loc::t_fmt("SystemInfoGpuDriver", &[&gpu.driver]);
                value = format!("{value} · {driver}");
            }
            // Numbered only when there is more than one.
            let title = if self.gpus.len() > 1 {
                loc::t_fmt("SystemInfoGpuNumbered", &[&(index + 1).to_string()])
            } else {
                loc::t("Gpu")
            };
            push_row(format!("{title} · {}", loc::t(gpu.kind.label_key())), value);
        }
        if self.installed_memory_bytes > 0 {
            let modules = memory::summary(&self.memory_modules);
            let total = gigabytes(self.installed_memory_bytes);
            let value = if modules.is_empty() {
                total
            } else {
                format!("{total} · {modules}")
            };
            push_row(loc::t("Memory"), value);
        }
        if !self.board.is_empty() {
            push_row(loc::t("Motherboard"), self.board.clone());
        }
        if !self.windows.is_empty() {
            push_row(loc::t("OperatingSystem"), self.windows.clone());
        }
        blocks
    }
}

/// Whole gigabytes, as memory sizes are sold, or megabytes below one
/// gigabyte (integrated graphics); the units follow `format_bytes`.
#[cfg(test)]
fn gigabytes(bytes: u64) -> String {
    let gigabytes = bytes as f64 / BYTES_PER_GB;
    if gigabytes < 1.0 {
        format!("{:.0} MB", gigabytes * 1024.0)
    } else {
        format!("{gigabytes:.0} GB")
    }
}

/// Boards report their maker's legal name; the brand is what people know.
const BOARD_MAKERS: [(&str, &str); 4] = [
    ("asustek", "ASUS"),
    ("micro-star", "MSI"),
    ("gigabyte", "Gigabyte"),
    ("asrock", "ASRock"),
];

/// Drops trademark marks and repeated spaces from a hardware name.
fn tidy(name: &str) -> String {
    name.replace("(R)", "")
        .replace("(TM)", "")
        .replace("(tm)", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The processor's name without a trailing "Processor": the row is already
/// labelled as the processor.
fn cpu_name(raw: &str) -> String {
    let name = tidy(raw);
    match name.rsplit_once(' ') {
        Some((model, last)) if last.eq_ignore_ascii_case("processor") => model.to_owned(),
        _ => name,
    }
}

/// "Manufacturer Product", without the manufacturer when the product repeats it.
fn board_name(manufacturer: Option<String>, product: Option<String>) -> String {
    let manufacturer = tidy(&manufacturer.unwrap_or_default());
    let manufacturer = BOARD_MAKERS
        .iter()
        .find(|(prefix, _)| manufacturer.to_ascii_lowercase().starts_with(prefix))
        .map_or(manufacturer.clone(), |(_, brand)| (*brand).to_owned());
    let product = tidy(&product.unwrap_or_default());
    let placeholder = |text: &str| {
        let lower = text.to_ascii_lowercase();
        text.is_empty() || lower.contains("to be filled") || lower == "default string"
    };
    match (placeholder(&manufacturer), placeholder(&product)) {
        (true, true) => String::new(),
        (true, false) => product,
        (false, true) => manufacturer,
        (false, false)
            if product
                .to_ascii_lowercase()
                .starts_with(&manufacturer.to_ascii_lowercase()) =>
        {
            product
        }
        (false, false) => format!("{manufacturer} {product}"),
    }
}

/// "Windows 11 Pro 25H2 (26300.1)": the registry product name, corrected for
/// Windows 11, with its feature release and build.
fn windows_name(
    product: &str,
    display_version: Option<&str>,
    build: Option<u32>,
    revision: Option<u32>,
) -> String {
    let mut name = product.trim().to_owned();
    if build.is_some_and(|build| build >= WINDOWS_11_FIRST_BUILD) {
        name = name.replacen("Windows 10", "Windows 11", 1);
    }
    if let Some(version) = display_version.filter(|version| !version.is_empty()) {
        name = format!("{name} {version}");
    }
    match (build, revision) {
        (Some(build), Some(revision)) => format!("{name} ({build}.{revision})"),
        (Some(build), None) => format!("{name} ({build})"),
        _ => name,
    }
}

fn read_windows_name() -> String {
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let Some(product) = registry_string(KEY, "ProductName") else {
        return String::new();
    };
    let build = registry_string(KEY, "CurrentBuild").and_then(|build| build.parse().ok());
    windows_name(
        &product,
        registry_string(KEY, "DisplayVersion").as_deref(),
        build,
        registry_dword(KEY, "UBR"),
    )
}

/// Hardware graphics cards, without the software rasterizer and duplicates.
fn read_gpus() -> Vec<GpuInfo> {
    // SAFETY: plain factory creation; the interface is released on drop.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return Vec::new();
    };
    let mut gpus: Vec<GpuInfo> = Vec::new();
    for index in 0.. {
        // SAFETY: enumeration stops at the first index without an adapter.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: `adapter` is a live interface returned above.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let len = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        let name = tidy(&String::from_utf16_lossy(&desc.Description[..len]));
        if name.is_empty() || gpus.iter().any(|gpu| gpu.name == name) {
            continue;
        }
        let memory_bytes = desc.DedicatedVideoMemory as u64;
        // SAFETY: `adapter` is live; asking about IDXGIDevice returns the
        // user-mode driver version, as DXGI documents.
        let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
            .map(|version| driver_version(desc.VendorId, version))
            .unwrap_or_default();
        gpus.push(GpuInfo {
            name,
            memory_bytes,
            kind: GpuKind::classify(desc.VendorId, memory_bytes),
            driver,
        });
        if gpus.len() == MAX_GPUS {
            break;
        }
    }
    // Cards first: they are what people mean by their graphics card.
    gpus.sort_by_key(|gpu| gpu.kind == GpuKind::Integrated);
    gpus
}

/// The driver version as its maker shows it: NVIDIA's "591.44" from the last
/// five digits of Windows' "32.0.15.9144", others as Windows numbers it.
fn driver_version(vendor_id: u32, umd_version: i64) -> String {
    let part = |shift: u32| (umd_version >> shift) & 0xFFFF;
    let (major, minor, build, revision) = (part(48), part(32), part(16), part(0));
    if vendor_id == VENDOR_NVIDIA {
        let release = (build % 10) * 10_000 + revision;
        format!("{}.{:02}", release / 100, release % 100)
    } else {
        format!("{major}.{minor}.{build}.{revision}")
    }
}

fn installed_memory_bytes() -> u64 {
    let mut kilobytes = 0u64;
    // SAFETY: writes one u64 into the local.
    if unsafe { GetPhysicallyInstalledSystemMemory(&raw mut kilobytes) } == 0 {
        return 0;
    }
    kilobytes.saturating_mul(1024)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn registry_string(key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut buffer = [0u16; 256];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: the key and value names are NUL-terminated and `size` is the
    // byte length of `buffer`, which RegGetValueW NUL-terminates.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    if status != 0 {
        return None;
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..len]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn registry_dword(key: &str, name: &str) -> Option<u32> {
    use windows_sys::Win32::System::Registry::RRF_RT_REG_DWORD;
    let (key, name) = (wide(key), wide(name));
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: the names are NUL-terminated and `value` holds one DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut value).cast(),
            &raw mut size,
        )
    };
    (status == 0).then_some(value)
}

#[cfg(test)]
mod tests;
