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
