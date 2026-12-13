//! Production-linked seam tests for the cross-workstream fixes that core can
//! reach only indirectly.
//!
//! Everything core can reach directly is exercised against the real
//! production API (`single_instance`). The remaining tests pin invariants
//! that have no in-crate behavioural counterpart: the radio write must never
//! block the UI thread or call `GetResults` on a void WinRT `Set` action,
//! and the Night Light CloudStore blob constants must keep their exact
//! Windows-compatible byte values (a self-consistent encode/decode round
//! trip in the widgets crate would not catch a constant drifted on both
//! sides). Behavioural coverage for the other seams lives in the owning
//! crates (platform radio, widgets Night Light, shell watchdog, app
//! monitor enumeration, app auto-hide and app updater) and is not
//! duplicated here.
// Integration tests exercise failure paths by design: `unwrap`/`expect`/`panic!`
// keep assertions terse, and `let _ = ...` is best-effort cleanup of temp files.
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::let_underscore_must_use,
        clippy::let_underscore_untyped
    )
)]

mod common;

// ---------------------------------------------------------------------------
// Single-instance mutex — real production API.
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[test]
fn single_instance_mutex_allows_one_process_and_releases_on_drop() {
    use opentaskbar_core::single_instance::{MUTEX_NAME, SingleInstance};

    assert_eq!(
        MUTEX_NAME, r"Local\OpenTaskbar.SingleInstance",
        "mutex name is a cross-process contract"
    );
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!(r"Local\OpenTaskbar.Test.{}.{}", std::process::id(), nanos);
    let first = SingleInstance::acquire(&name).expect("first acquire must succeed");
    assert!(
        SingleInstance::acquire(&name).is_none(),
        "a second instance must exit instead of opening a second dock"
    );
    drop(first);
    let third = SingleInstance::acquire(&name).expect("drop must release the mutex");
    drop(third);
}

#[cfg(not(windows))]
#[test]
fn single_instance_mutex_is_windows_only() {
    // `single_instance` is #[cfg(windows)]; nothing to acquire on other hosts.
    assert!(!cfg!(windows));
}

// ---------------------------------------------------------------------------
// Radio::set seam.
// ---------------------------------------------------------------------------

/// The radio module landed `set_blocking` for background callers: `set` (the UI-thread API)
/// now only spawns a detached worker and flips the cached state, while the real
/// WinRT write polls `IAsyncInfo::Status` instead of calling `GetResults` on the
/// void Set action. Check the shipped bodies, not a local copy of the old seam.
#[test]
fn production_radio_set_spawns_a_detached_worker_and_polls_completion() {
    let source = common::source("crates/opentaskbar-platform/src/radio.rs").replace("\r\n", "\n");
    let body_of = |marker: &str| -> &str {
        let at = source.find(marker).expect("production function must exist");
        let body = &source[at..];
        &body[..body.find("\n}\n").unwrap_or(body.len())]
    };

    let ui_set = body_of("pub fn set(kind: &str, on: bool) -> bool");
    assert!(
        ui_set.contains("std::thread::Builder::new()"),
        "the UI thread must hand the write to a worker"
    );
    assert!(
        !ui_set.contains("join()"),
        "UI thread must never block on a worker join"
    );
    assert!(
        ui_set.contains("cache_toggle("),
        "the chip must flip optimistically before the worker finishes"
    );
    assert!(
        ui_set.contains("set_in_apartment(") && ui_set.contains("refresh_async()"),
        "the worker must perform the write and refresh fire-and-forget"
    );
    assert!(
        !ui_set.contains("set_blocking("),
        "the blocking sibling must never be called from the UI thread"
    );

    let apartment = body_of("fn set_in_apartment(");
    assert!(
        apartment.contains("wait_async_enum(") && source.contains("fn wait_async_enum("),
        "poll IAsyncInfo::Status before reading the enum result"
    );
    assert!(
        !apartment.contains("get_results"),
        "GetResults on a void Set action is invalid"
    );

    let blocking = body_of("pub fn set_blocking(");
    assert!(
        blocking.contains("on_worker(") && blocking.contains("refresh_async()"),
        "set_blocking deliberately joins a COM worker for background callers"
    );
}

// ---------------------------------------------------------------------------
// Night Light registry payloads .
// ---------------------------------------------------------------------------

/// Decode the CloudStore `Data` blob the same way the production helper does.
fn decode_night_light(data: &[u8], envelope: &[u8], payload: &[u8], bond: &[u8]) -> Option<bool> {
    const EMPTY_ENVELOPE: [u8; 13] = [0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 0x2A, 0, 0, 0];
    let header = usize::from(data.len() >= 16 && data.starts_with(&[2, 0, 0, 0])) * 16;
    let mut rest = &data[header..];
    if rest == EMPTY_ENVELOPE {
        return Some(false);
    }
    rest = rest.strip_prefix(envelope)?;
    let mut i = 0;
    while i < rest.len() && rest[i] & 0x80 != 0 {
        i += 1;
    }
    rest = rest.get(i + 1..)?;
    rest = rest.strip_prefix(payload)?;
    let mut j = 0;
    while j < rest.len() && rest[j] & 0x80 != 0 {
        j += 1;
    }
    rest = rest.get(j + 1..)?;
    if rest.len() < 3 || !rest.ends_with(&[0, 0, 0]) {
        return None;
    }
    let body = &rest[..rest.len() - 3];
    let flags = body.strip_prefix(bond)?;
    Some(flags.starts_with(&[0x10, 0]))
}

fn night_light_blob(envelope: &[u8], payload: &[u8], bond: &[u8], on: bool) -> Vec<u8> {
    // Production strips a 16-byte CloudStore header when the blob starts with
    // `[2,0,0,0]`; fill it with zeros so the envelope starts at the right offset.
    let mut blob = vec![0u8; 16];
    blob[..4].copy_from_slice(&[2, 0, 0, 0]);
    blob.extend_from_slice(envelope);
    blob.push(0x01); // varint modified timestamp
    blob.extend_from_slice(payload);
    blob.push(0x01); // varint payload length
    blob.extend_from_slice(bond);
    blob.extend_from_slice(if on { &[0x10, 0][..] } else { &[0x11, 0][..] });
    blob.extend_from_slice(&[0, 0, 0]);
    blob
}

#[test]
fn night_light_payload_vectors_use_the_production_constants() {
    const TELEMETRY: &str = "crates/opentaskbar-widgets/src/telemetry/night_light.rs";
    let source = common::source(TELEMETRY);
    let envelope = common::byte_array_const(&source, "ENVELOPE_PREFIX")
        .expect("ENVELOPE_PREFIX must be a byte array");
    let payload = common::byte_array_const(&source, "PAYLOAD_PREFIX")
        .expect("PAYLOAD_PREFIX must be a byte array");
    let bond =
        common::byte_array_const(&source, "BOND_HEADER").expect("BOND_HEADER must be a byte array");
    let empty = common::byte_array_const(&source, "EMPTY_ENVELOPE")
        .expect("EMPTY_ENVELOPE must be a byte array");
    assert_eq!(envelope, vec![0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 6]);
    assert_eq!(payload, vec![0x2A, 0x2B, 0x0E]);
    assert_eq!(bond, vec![0x43, 0x42, 1, 0]);

    assert_eq!(
        decode_night_light(&empty, &envelope, &payload, &bond),
        Some(false)
    );
    assert_eq!(
        decode_night_light(
            &night_light_blob(&envelope, &payload, &bond, true),
            &envelope,
            &payload,
            &bond
        ),
        Some(true)
    );
    assert_eq!(
        decode_night_light(
            &night_light_blob(&envelope, &payload, &bond, false),
            &envelope,
            &payload,
            &bond
        ),
        Some(false)
    );
    assert_eq!(decode_night_light(&[], &envelope, &payload, &bond), None);
    assert_eq!(
        decode_night_light(b"not a CloudStore blob", &envelope, &payload, &bond),
        None
    );

    common::assert_source_has(
        TELEMETRY,
        &[
            "fn decode_night_light_on(",
            "fn encode_night_light_toggle(",
            "pub fn read_night_light() -> Option<bool>",
            "pub fn toggle_night_light() -> bool",
        ],
    );
}
