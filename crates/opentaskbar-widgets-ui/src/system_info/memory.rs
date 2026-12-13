//! Installed memory modules, read from the firmware's SMBIOS table (type 17,
//! "Memory Device"): maker, part number, type and speed of each stick.

use windows_sys::Win32::System::SystemInformation::GetSystemFirmwareTable;

/// `RSMB`: the raw SMBIOS table provider.
const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
/// Firmware tables are a few kilobytes; anything far past that is not read.
const MAX_TABLE_BYTES: u32 = 1 << 20;
/// `RawSMBIOSData` header before the structures: version bytes and length.
const RAW_HEADER_BYTES: usize = 8;
const MEMORY_DEVICE: u8 = 17;
const END_OF_TABLE: u8 = 127;

/// One installed memory module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryModule {
    pub size_mb: u32,
    /// "DDR5", or `None` for a type this list does not name.
    pub kind: Option<&'static str>,
    /// Running speed in MT/s; 0 when unknown.
    pub speed_mts: u16,
    /// Brand, empty when unknown.
    pub maker: String,
    /// Part number, empty when unknown.
    pub part: String,
}

/// Reads the modules; empty when the firmware table cannot be read.
pub fn read_modules() -> Vec<MemoryModule> {
    // SAFETY: a null buffer of size 0 only asks for the table's size.
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if size == 0 || size > MAX_TABLE_BYTES {
        return Vec::new();
    }
    let mut table = vec![0u8; size as usize];
    // SAFETY: `table` holds `size` writable bytes.
    let written = unsafe { GetSystemFirmwareTable(RSMB, 0, table.as_mut_ptr(), size) };
    if written == 0 || written > size {
        return Vec::new();
    }
    table.truncate(written as usize);
    parse_modules(table.get(RAW_HEADER_BYTES..).unwrap_or_default())
}

/// The populated memory devices among the SMBIOS `structures`.
pub fn parse_modules(structures: &[u8]) -> Vec<MemoryModule> {
    let mut modules = Vec::new();
    let mut rest = structures;
    while let [kind, len, ..] = *rest {
        let len = usize::from(len);
        if len < 4 || rest.len() < len {
            break;
        }
        let (formatted, after) = rest.split_at(len);
        // The strings follow the formatted part and end with an empty one.
        let strings_len = after
            .windows(2)
            .position(|pair| pair == [0, 0])
            .map_or(after.len(), |end| end + 2);
        let strings = &after[..strings_len];
        if kind == END_OF_TABLE {
            break;
        }
        if kind == MEMORY_DEVICE
            && let Some(module) = memory_device(formatted, strings)
        {
            modules.push(module);
        }
        rest = &after[strings_len..];
    }
    modules
}

fn memory_device(formatted: &[u8], strings: &[u8]) -> Option<MemoryModule> {
    let byte = |offset: usize| formatted.get(offset).copied();
    let word = |offset: usize| {
        formatted
            .get(offset..offset + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let size_mb = match word(0x0C)? {
        0 | 0xFFFF => return None,
        0x7FFF => formatted
            .get(0x1C..0x20)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & 0x7FFF_FFFF)?,
        // Bit 15 set means the size is in kilobytes.
        size if size & 0x8000 != 0 => u32::from(size & 0x7FFF) / 1024,
        size => u32::from(size),
    };
    let configured = word(0x20).filter(|&speed| speed != 0 && speed != 0xFFFF);
    let rated = word(0x15).filter(|&speed| speed != 0 && speed != 0xFFFF);
    Some(MemoryModule {
        size_mb,
        kind: byte(0x12).and_then(memory_kind),
        speed_mts: configured.or(rated).unwrap_or(0),
        maker: byte(0x17)
            .map(|index| brand(smbios_string(strings, index)))
            .unwrap_or_default(),
        part: byte(0x1A)
            .map(|index| part_number(smbios_string(strings, index)))
            .unwrap_or_default(),
    })
}

/// The 1-based `index`th string of a structure; empty for 0 or past the end.
fn smbios_string(strings: &[u8], index: u8) -> String {
    let Some(position) = usize::from(index).checked_sub(1) else {
        return String::new();
    };
    strings
        .split(|&b| b == 0)
        .nth(position)
        .map(|text| String::from_utf8_lossy(text).trim().to_owned())
        .unwrap_or_default()
}

fn memory_kind(code: u8) -> Option<&'static str> {
    Some(match code {
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => return None,
    })
}

/// Makers as firmware reports them (names or JEDEC ids) and their brand.
const MEMORY_MAKERS: [(&str, &str); 17] = [
    ("a-data", "ADATA"),
    ("adata", "ADATA"),
    ("04cb", "ADATA"),
    ("g skill", "G.Skill"),
    ("g.skill", "G.Skill"),
    ("04cd", "G.Skill"),
    ("kingston", "Kingston"),
    ("0198", "Kingston"),
    ("corsair", "Corsair"),
    ("029e", "Corsair"),
    ("samsung", "Samsung"),
    ("ce00", "Samsung"),
    ("hynix", "SK hynix"),
    ("ad00", "SK hynix"),
    ("micron", "Micron"),
    ("2c00", "Micron"),
    ("crucial", "Crucial"),
];

fn brand(raw: String) -> String {
    let lower = raw.to_ascii_lowercase();
    if let Some((_, brand)) = MEMORY_MAKERS
        .iter()
        .find(|(key, _)| lower.starts_with(key) || lower.ends_with(key))
    {
        return (*brand).to_owned();
    }
    // An unknown JEDEC id or a placeholder says nothing to a person.
    let is_code = raw.len() <= 16 && raw.chars().all(|c| c.is_ascii_hexdigit());
    if is_code || placeholder(&lower) {
        String::new()
    } else {
        raw
    }
}

fn part_number(raw: String) -> String {
    if placeholder(&raw.to_ascii_lowercase()) {
        String::new()
    } else {
        raw
    }
}

fn placeholder(lower: &str) -> bool {
    lower.is_empty()
        || lower.chars().all(|c| c == '0' || c == ' ')
        || ["unknown", "not specified", "undefined", "manufacturer"]
            .iter()
            .any(|word| lower.contains(word))
}

/// "DDR5 6400 MHz · XPG": the type, the slowest module's speed and the brands.
/// The speed is in MT/s but labelled MHz, as boxes and BIOS screens show it.
/// Part numbers stay out: they are codes, not product names.
#[cfg(test)]
pub fn summary(modules: &[MemoryModule]) -> String {
    let mut parts = Vec::new();
    let kind = modules.iter().find_map(|module| module.kind);
    let speed = modules
        .iter()
        .map(|module| module.speed_mts)
        .filter(|&speed| speed > 0)
        .min();
    match (kind, speed) {
        (Some(kind), Some(speed)) => parts.push(format!("{kind} {speed} MHz")),
        (Some(kind), None) => parts.push(kind.to_owned()),
        (None, Some(speed)) => parts.push(format!("{speed} MHz")),
        (None, None) => {}
    }
    let mut brands: Vec<&str> = Vec::new();
    for brand in modules.iter().map(product_brand) {
        if !brand.is_empty() && !brands.contains(&brand) {
            brands.push(brand);
        }
    }
    if !brands.is_empty() {
        parts.push(brands.join(", "));
    }
    parts.join(" · ")
}

/// The brand on the box: ADATA sells its "AX" modules as XPG.
#[cfg(test)]
fn product_brand(module: &MemoryModule) -> &str {
    if module.maker == "ADATA" && module.part.starts_with("AX") {
        "XPG"
    } else {
        &module.maker
    }
}

#[cfg(test)]
mod tests;
