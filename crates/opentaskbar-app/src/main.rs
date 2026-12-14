//! Thin executable wrapper for `OpenTaskBar`.
//!
//! Application modules, startup wiring, and unit tests live in the
//! `opentaskbar_app` library crate (`src/lib.rs`) so `rustc` compiles the app
//! body as a cacheable `rlib` and only this wrapper invokes the linker.
#![cfg_attr(windows, windows_subsystem = "windows")]
// Two `syn` majors come from third-party build/proc-macro dependencies; the
// workspace dependency versions are outside this crate's control.
#![allow(clippy::multiple_crate_versions)]

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    if wants_hid_dump(std::env::args_os().skip(1)) {
        if let Err(message) = dump_wireless_hid() {
            eprintln!("--dump-wireless-hid: {message}");
            return std::process::ExitCode::FAILURE;
        }
        return std::process::ExitCode::SUCCESS;
    }

    opentaskbar_app::run();
    std::process::ExitCode::SUCCESS
}

#[cfg(any(windows, test))]
fn wants_hid_dump(mut args: impl Iterator<Item = std::ffi::OsString>) -> bool {
    args.any(|arg| arg == "--dump-wireless-hid")
}

#[cfg(windows)]
fn dump_wireless_hid() -> Result<(), &'static str> {
    use std::io::Write;
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::Duration;
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };

    // GUI subsystem processes may lack a console. Preserve redirected output.
    // SAFETY: Both calls use predefined constants and require no borrowed handles.
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).is_err() {
            AttachConsole(ATTACH_PARENT_PROCESS).map_err(|_| "no output console available")?;
        }
    }

    let receiver = opentaskbar_widgets::diagnostics::request_hid_collection_dump()
        .map_err(|_| "could not start HID enumeration")?;
    let report = receiver
        .recv_timeout(Duration::from_secs(5))
        .map_err(|error| match error {
            RecvTimeoutError::Timeout => "HID enumeration timed out after 5 seconds",
            RecvTimeoutError::Disconnected => "HID worker stopped without a report",
        })?;
    writeln!(std::io::stdout().lock(), "{report}").map_err(|_| "could not write HID report")
}

#[cfg(test)]
mod tests {
    use super::wants_hid_dump;

    #[test]
    fn recognizes_only_exact_wireless_hid_flag() {
        let parse = |args: &[&str]| wants_hid_dump(args.iter().copied().map(Into::into));
        assert!(parse(&["--dump-wireless-hid"]));
        assert!(!parse(&[]));
        assert!(!parse(&[
            "--dump-wireless-hid-extra",
            "--dump-wireless-hid=1"
        ]));
    }
}
