#![allow(clippy::cast_lossless)]
use super::*;

#[test]
fn rejects_device_and_extended_paths() {
    assert!(is_device_path(r"\\.\PhysicalDrive0"));
    assert!(is_device_path(r"\\?\C:\secret"));
    assert!(is_device_path("//./COM1"));
    assert!(!is_device_path(r"C:\Users\me\file.txt"));
    assert_eq!(validate_paths(&[r"\\.\pipe\x".into()]), Err("device-path"));
    assert_eq!(validate_paths(&[]), Err("empty"));
    assert!(validate_paths(&[r"C:\a.txt".into()]).is_ok());
}

#[test]
fn double_nul_layout() {
    let buf = double_nul(&["a".into(), "bb".into()]);
    assert_eq!(buf, vec![b'a' as u16, 0, b'b' as u16, b'b' as u16, 0, 0]);
}

#[test]
fn cancellation_is_not_an_error() {
    assert_eq!(classify_result(0, false), FileOperationOutcome::Success);
    assert_eq!(classify_result(0, true), FileOperationOutcome::Cancelled);
    assert_eq!(
        classify_result(0x4C, false),
        FileOperationOutcome::Cancelled
    );
    assert_eq!(classify_result(5, false), FileOperationOutcome::Failed(5));
}

#[test]
fn destination_resolution_uses_file_name() {
    let p = resolve_destination(r"C:\Drop", r"C:\Other\file.txt").unwrap();
    assert_eq!(p, PathBuf::from(r"C:\Drop\file.txt"));
    assert!(resolve_destination(r"\\?\C:\Drop", "file.txt").is_none());
}
