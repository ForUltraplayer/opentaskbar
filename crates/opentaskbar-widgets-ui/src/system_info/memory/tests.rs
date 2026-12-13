use super::*;

/// A type 17 structure (SMBIOS 2.8 length) with its strings.
fn device(
    size: u16,
    extended_mb: u32,
    kind: u8,
    rated: u16,
    configured: u16,
    strings: &[&str],
) -> Vec<u8> {
    let mut formatted = vec![0u8; 0x28];
    formatted[0] = MEMORY_DEVICE;
    formatted[1] = 0x28;
    formatted[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
    formatted[0x12] = kind;
    formatted[0x15..0x17].copy_from_slice(&rated.to_le_bytes());
    formatted[0x17] = 1;
    formatted[0x1A] = 2;
    formatted[0x1C..0x20].copy_from_slice(&extended_mb.to_le_bytes());
    formatted[0x20..0x22].copy_from_slice(&configured.to_le_bytes());
    for text in strings {
        formatted.extend_from_slice(text.as_bytes());
        formatted.push(0);
    }
    formatted.push(0);
    if strings.is_empty() {
        formatted.push(0);
    }
    formatted
}

const END: [u8; 6] = [END_OF_TABLE, 4, 0, 0, 0, 0];

#[test]
fn populated_slots_are_read_and_empty_ones_skipped() {
    let stick = device(
        0x7FFF,
        32_768,
        0x22,
        4800,
        6000,
        &["G Skill Intl", "F5-6000J3036F16G   "],
    );
    let mut table = Vec::new();
    table.extend(&stick);
    table.extend(device(0, 0, 0x02, 0, 0, &["Unknown", "Unknown"]));
    table.extend(&stick);
    table.extend(END);
    let modules = parse_modules(&table);
    let expected = MemoryModule {
        size_mb: 32_768,
        kind: Some("DDR5"),
        speed_mts: 6000,
        maker: "G.Skill".to_owned(),
        part: "F5-6000J3036F16G".to_owned(),
    };
    assert_eq!(modules, [expected.clone(), expected]);
    assert_eq!(summary(&modules), "DDR5 6000 MHz · G.Skill");
}

#[test]
fn unknown_makers_and_placeholders_are_left_out() {
    let table: Vec<u8> = [
        device(16_384, 0, 0x1A, 3200, 0, &["80AD", "0000000000"]),
        END.to_vec(),
    ]
    .concat();
    let modules = parse_modules(&table);
    assert_eq!(modules[0].maker, "");
    assert_eq!(modules[0].part, "");
    // The rated speed stands in for a missing configured one.
    assert_eq!(summary(&modules), "DDR4 3200 MHz");
}

#[test]
fn mixed_modules_are_listed_by_kind_and_a_cut_table_stops_cleanly() {
    let table: Vec<u8> = [
        device(8192, 0, 0x1A, 3200, 3200, &["Kingston", "KF432C16BB/8"]),
        device(16_384, 0, 0x1A, 3200, 2933, &["Corsair", "CMK16GX4M1"]),
    ]
    .concat();
    let modules = parse_modules(&table);
    assert_eq!(summary(&modules), "DDR4 2933 MHz · Kingston, Corsair");
    assert_eq!(parse_modules(&table[..20]), []);
    assert_eq!(summary(&[]), "");
}

#[test]
fn adata_ax_modules_are_sold_as_xpg() {
    let table: Vec<u8> = [
        device(
            0x7FFF,
            32_768,
            0x22,
            6400,
            6400,
            &["A-DATA Technology", "AX5U6400C3232G-BLARWH"],
        ),
        device(
            0x7FFF,
            32_768,
            0x22,
            6400,
            6400,
            &["A-DATA Technology", "AX5U6400C3232G-BLARWH"],
        ),
        END.to_vec(),
    ]
    .concat();
    assert_eq!(summary(&parse_modules(&table)), "DDR5 6400 MHz · XPG");
    let plain: Vec<u8> = [
        device(16_384, 0, 0x1A, 3200, 0, &["04CB", "AD4U32008G22"]),
        END.to_vec(),
    ]
    .concat();
    assert_eq!(summary(&parse_modules(&plain)), "DDR4 3200 MHz · ADATA");
}
