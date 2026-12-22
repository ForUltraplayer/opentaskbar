//! Exercise the same cancellation and completion contract with a local Windows pipe.

use super::*;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(
        name: *const u16,
        open_mode: u32,
        pipe_mode: u32,
        max_instances: u32,
        out_buffer_size: u32,
        in_buffer_size: u32,
        default_timeout: u32,
        security: *const c_void,
    ) -> Handle;
    fn ConnectNamedPipe(pipe: Handle, overlapped: *mut Overlapped) -> i32;
}

#[test]
fn overlapped_read_cancels_and_allows_a_later_read() {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const PIPE_ACCESS_INBOUND: u32 = 1;
    const ERROR_PIPE_CONNECTED: u32 = 535;
    static PIPE_ID: AtomicUsize = AtomicUsize::new(0);

    let name = wide(&format!(
        r"\\.\pipe\OpenTaskbar-hid-test-{}-{}",
        std::process::id(),
        PIPE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    // SAFETY: the name is NUL terminated and the default security attributes
    // are used. The returned handle is immediately adopted by `OwnedHandle`.
    let server = OwnedHandle::new(unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
            0,
            1,
            4096,
            4096,
            0,
            std::ptr::null(),
        )
    })
    .expect("create local test pipe");
    // SAFETY: the UTF-16 name outlives the call, and the resulting synchronous
    // client handle is owned by `client`.
    let client = OwnedHandle::new(unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            0,
        )
    })
    .expect("open local test pipe");

    // A client may connect before ConnectNamedPipe is called. That is a
    // successful connection reported as ERROR_PIPE_CONNECTED.
    let already_connected = Cell::new(false);
    let operation = new_pending_io_operation(&server, 0).expect("admit pipe connection");
    let connected = run_pending_io_without_output(&server, operation, 300, |operation| {
        // SAFETY: the operation owns a stable OVERLAPPED and the server handle.
        let result = unsafe { ConnectNamedPipe(server.raw(), &raw mut operation.overlapped) };
        if result == 0 && unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
            already_connected.set(true);
            // Preserve the error for the helper, which treats it as a failed
            // submission and releases the operation without waiting.
        }
        result
    });
    assert!(
        connected || already_connected.get(),
        "connect local test pipe"
    );

    let mut buffer = [0u8; 4];
    assert_eq!(
        overlapped_io(&server, false, 50, &[], Some(&mut buffer)),
        None
    );
    let payload = [1u8, 2, 3, 4];
    let mut written = 0;
    // SAFETY: the client is synchronous and both buffers cover the call.
    let sent = unsafe {
        WriteFile(
            client.raw(),
            payload.as_ptr(),
            payload.len() as u32,
            &raw mut written,
            std::ptr::null_mut(),
        )
    };
    assert_ne!(sent, 0);
    assert_eq!(written as usize, payload.len());
    assert_eq!(
        overlapped_io(&server, false, 300, &[], Some(&mut buffer)),
        Some(payload.len())
    );
    assert_eq!(buffer, payload);
}
