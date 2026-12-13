use super::*;

#[test]
fn hardware_names_lose_trademarks_and_extra_spaces() {
    assert_eq!(
        tidy("  AMD Ryzen 9 7950X 16-Core Processor   "),
        "AMD Ryzen 9 7950X 16-Core Processor"
    );
    assert_eq!(tidy("Intel(R) Core(TM) i7-12700K"), "Intel Core i7-12700K");
}

#[test]
fn board_names_skip_placeholders_and_repeated_makers() {
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(
        board_name(
            some("ASUSTeK COMPUTER INC."),
            some("ROG STRIX X670E-E GAMING WIFI")
        ),
        "ASUS ROG STRIX X670E-E GAMING WIFI"
    );
    assert_eq!(
        board_name(
            some("Micro-Star International Co., Ltd."),
            some("MAG B650 TOMAHAWK")
        ),
        "MSI MAG B650 TOMAHAWK"
    );
    assert_eq!(
        board_name(some("Gigabyte"), some("Gigabyte B650 AORUS")),
        "Gigabyte B650 AORUS"
    );
    assert_eq!(
        board_name(some("To Be Filled By O.E.M."), some("X570 Taichi")),
        "X570 Taichi"
    );
    assert_eq!(board_name(some("Default string"), None), "");
    assert_eq!(board_name(None, None), "");
}

#[test]
fn windows_11_is_named_from_its_build() {
    assert_eq!(
        windows_name("Windows 10 Pro", Some("25H2"), Some(26_300), Some(1)),
        "Windows 11 Pro 25H2 (26300.1)"
    );
    assert_eq!(
        windows_name("Windows 10 Home", Some("22H2"), Some(19_045), None),
        "Windows 10 Home 22H2 (19045)"
    );
    assert_eq!(
        windows_name("Windows 10 Pro", None, None, None),
        "Windows 10 Pro"
    );
}

#[test]
fn rows_leave_out_what_could_not_be_read() {
    let info = SystemInfo {
        cpu: "CPU X".to_owned(),
        gpus: vec![
            GpuInfo {
                name: "GPU A".to_owned(),
                memory_bytes: 16 * 1_073_741_824,
                kind: GpuKind::Discrete,
                driver: String::new(),
            },
            GpuInfo {
                name: "GPU B".to_owned(),
                memory_bytes: 509_378_560,
                kind: GpuKind::Integrated,
                driver: String::new(),
            },
            GpuInfo {
                name: "GPU C".to_owned(),
                memory_bytes: 0,
                kind: GpuKind::Integrated,
                driver: String::new(),
            },
        ],
        installed_memory_bytes: 64 * 1_073_741_824,
        memory_modules: Vec::new(),
        board: String::new(),
        windows: "Windows 11 Pro".to_owned(),
    };
    let values: Vec<String> = info
        .blocks()
        .into_iter()
        .filter_map(|block| match block {
            FlyoutBlock::Paragraph(value) => Some(value),
            FlyoutBlock::StatRow { .. } => None,
            other => panic!("unexpected block {other:?}"),
        })
        .collect();
    assert_eq!(
        values,
        [
            "CPU X",
            "GPU A · 16 GB",
            "GPU B · 486 MB",
            "GPU C",
            "64 GB",
            "Windows 11 Pro"
        ]
    );
    assert_eq!(SystemInfo::default().blocks(), []);
}

#[test]
fn integrated_graphics_are_told_from_cards() {
    const GIB: u64 = 1_073_741_824;
    assert_eq!(
        GpuKind::classify(VENDOR_AMD, 512 * 1_048_576),
        GpuKind::Integrated
    );
    assert_eq!(
        GpuKind::classify(VENDOR_INTEL, 128 * 1_048_576),
        GpuKind::Integrated
    );
    assert_eq!(GpuKind::classify(VENDOR_AMD, 16 * GIB), GpuKind::Discrete);
    assert_eq!(GpuKind::classify(VENDOR_INTEL, 8 * GIB), GpuKind::Discrete);
    // NVIDIA makes no integrated graphics for PCs, however little memory.
    assert_eq!(GpuKind::classify(0x10DE, GIB), GpuKind::Discrete);
}

#[test]
fn several_gpus_are_numbered_with_their_kind() {
    let gpu = |name: &str, kind| GpuInfo {
        name: name.to_owned(),
        memory_bytes: 0,
        kind,
        driver: String::new(),
    };
    let labels = |info: &SystemInfo| -> Vec<String> {
        info.blocks()
            .into_iter()
            .filter_map(|block| match block {
                FlyoutBlock::StatRow { label, .. } => Some(label),
                FlyoutBlock::Paragraph(_) => None,
                other => panic!("unexpected block {other:?}"),
            })
            .collect()
    };
    let mut info = SystemInfo {
        gpus: vec![gpu("A", GpuKind::Discrete)],
        ..SystemInfo::default()
    };
    assert_eq!(
        labels(&info),
        [format!(
            "{} · {}",
            loc::t("Gpu"),
            loc::t("SystemInfoGpuDiscrete")
        )]
    );
    info.gpus.push(gpu("B", GpuKind::Integrated));
    assert_eq!(
        labels(&info),
        [
            format!(
                "{} · {}",
                loc::t_fmt("SystemInfoGpuNumbered", &["1"]),
                loc::t("SystemInfoGpuDiscrete")
            ),
            format!(
                "{} · {}",
                loc::t_fmt("SystemInfoGpuNumbered", &["2"]),
                loc::t("SystemInfoGpuIntegrated")
            ),
        ]
    );
}

#[test]
fn processor_names_drop_the_trailing_word_processor() {
    assert_eq!(
        cpu_name("AMD Ryzen 9 7950X3D 16-Core Processor   "),
        "AMD Ryzen 9 7950X3D 16-Core"
    );
    assert_eq!(
        cpu_name("Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz"),
        "Intel Core i7-8700 CPU @ 3.20GHz"
    );
    assert_eq!(cpu_name("Processor"), "Processor");
}

#[test]
fn driver_versions_read_as_their_makers_show_them() {
    let umd = |parts: [i64; 4]| parts[0] << 48 | parts[1] << 32 | parts[2] << 16 | parts[3];
    assert_eq!(
        driver_version(VENDOR_NVIDIA, umd([32, 0, 15, 9144])),
        "591.44"
    );
    assert_eq!(
        driver_version(VENDOR_NVIDIA, umd([31, 0, 15, 3623])),
        "536.23"
    );
    assert_eq!(
        driver_version(VENDOR_NVIDIA, umd([32, 0, 16, 105])),
        "601.05"
    );
    assert_eq!(
        driver_version(VENDOR_AMD, umd([32, 0, 21025, 10016])),
        "32.0.21025.10016"
    );
}

#[test]
fn the_gpu_row_names_its_driver() {
    let info = SystemInfo {
        gpus: vec![GpuInfo {
            name: "GPU A".to_owned(),
            memory_bytes: 16 * 1_073_741_824,
            kind: GpuKind::Discrete,
            driver: "591.44".to_owned(),
        }],
        ..SystemInfo::default()
    };
    let Some(FlyoutBlock::Paragraph(value)) = info.blocks().into_iter().nth(1) else {
        panic!("no GPU row");
    };
    assert_eq!(
        value,
        format!(
            "GPU A · 16 GB · {}",
            loc::t_fmt("SystemInfoGpuDriver", &["591.44"])
        )
    );
}
