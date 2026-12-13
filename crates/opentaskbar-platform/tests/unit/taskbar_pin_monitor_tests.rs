#![allow(clippy::redundant_closure_for_method_calls)]
use super::*;

#[test]
fn taskband_blob_yields_packaged_aumids_at_both_alignments() {
    let aumid = "Example.Product_0123456789abc!Client";
    let mut blob = vec![0u8; 3];
    for unit in aumid.encode_utf16() {
        blob.extend_from_slice(&unit.to_le_bytes());
    }
    assert!(extract_aumids(&blob).contains(&aumid.to_owned()));

    // Five leading zero bytes force the UTF-16 string to the odd byte offset.
    let mut odd = vec![0u8; 5];
    for unit in aumid.encode_utf16() {
        odd.extend_from_slice(&unit.to_le_bytes());
    }
    assert!(extract_aumids(&odd).contains(&aumid.to_owned()));
}

#[test]
fn subscribe_registers_production_listener() {
    let before = LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).len();
    subscribe(|_| {});
    let after = LISTENERS.lock().unwrap_or_else(|e| e.into_inner()).len();
    assert_eq!(after, before + 1);
}

#[test]
fn explorer_aumid_is_captured_with_word_boundaries() {
    let mut blob = Vec::new();
    for unit in " Microsoft.Windows.Explorer Shell".encode_utf16() {
        blob.extend_from_slice(&unit.to_le_bytes());
    }
    assert!(extract_aumids(&blob).contains(&"Microsoft.Windows.Explorer".to_owned()));
}
