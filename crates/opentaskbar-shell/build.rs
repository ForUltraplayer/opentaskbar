//! Compiles the native Win32 watchdog helper for the *exact* target architecture.
//!
//! For portable/community builds, the C watchdog is embedded into the shell crate
//! with `include_bytes!`, so an x86 Rust build must never silently embed a
//! checked-in x64 binary. The build script compiles `tools/watchdog/watchdog.c`
//! with the host C toolchain into `OUT_DIR`, verifies its PE machine type, and
//! exports the path as `OT_WATCHDOG_EXE` for `watchdog.rs`.
//!
//! For Microsoft Store builds (`--features store`), the watchdog is never embedded
//! inside `OpenTaskBar.exe`; instead `xtask release msix` compiles and stages
//! `OpenTaskbarWatchdog.exe` side-by-side in the MSIX package root.

// Build-time failures are intentional configuration/toolchain errors: abort the
// build with a clear message instead of shipping a wrong-architecture binary.
#![allow(clippy::expect_used, clippy::panic)]

// `cc` is used in non-Store builds to compile the embedded native watchdog.
#[cfg(feature = "store")]
use cc as _;

#[cfg(not(feature = "store"))]
mod embedded {
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// PE COFF machine constants (WinNT.h IMAGE_FILE_MACHINE_*).
    const IMAGE_FILE_MACHINE_I386: u16 = 0x014C;
    const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;

    mod native {
        include!("../../tools/build-support/native_exe.rs");
    }

    fn pe_machine(path: &Path) -> Option<u16> {
        let bytes = fs::read(path).ok()?;
        if bytes.len() < 0x40 || &bytes[..2] != b"MZ" {
            return None;
        }
        let offset = u32::from_le_bytes(bytes[0x3C..0x40].try_into().ok()?) as usize;
        // Checked arithmetic: a corrupt/oversized e_lfanew must fail closed on any
        // host pointer width instead of wrapping and panicking while slicing.
        let pe_end = offset.checked_add(4)?;
        let machine_end = offset.checked_add(6)?;
        if machine_end > bytes.len() || &bytes[offset..pe_end] != b"PE\0\0" {
            return None;
        }
        Some(u16::from_le_bytes(
            bytes[pe_end..machine_end].try_into().ok()?,
        ))
    }

    pub fn build() {
        println!("cargo:rerun-if-changed=../../tools/build-support/native_exe.rs");
        // A C compiler and the Windows SDK are host tools; cross-compiling the
        // native watchdog from a non-Windows host is not supported.
        const {
            assert!(
                cfg!(windows),
                "opentaskbar-shell's native watchdog is compiled from C and requires \
                 a Windows build host with an MSVC or GNU-style C toolchain"
            );
        };
        let target = env::var("TARGET").expect("TARGET");
        let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let expected_machine = match target_arch.as_str() {
            "x86_64" => IMAGE_FILE_MACHINE_AMD64,
            "x86" => IMAGE_FILE_MACHINE_I386,
            other => panic!(
                "No native watchdog build rule for target architecture `{other}`; \
                 add one in crates/opentaskbar-shell/build.rs before shipping this target."
            ),
        };

        let manifest_dir =
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
        let source = std::path::absolute(manifest_dir.join("../../tools/watchdog/watchdog.c"))
            .expect("Bad watchdog source path");
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

        let watchdog = native::try_build(&native::Spec {
            name: "OpenTaskbarWatchdog",
            source: &source,
            out_dir: &out_dir,
            target: &target,
            cargo_metadata: true,
            libs: &[
                "user32",
                "shell32",
                "dwmapi",
                "ole32",
                "oleaut32",
                "uiautomationcore",
                "uuid",
            ],
        })
        .unwrap_or_else(|err| panic!("{err}"));

        let actual = pe_machine(&watchdog).unwrap_or(0);
        assert!(
            actual == expected_machine,
            "watchdog PE machine mismatch: expected 0x{expected_machine:04X}, \
             got 0x{actual:04X} at {}",
            watchdog.display()
        );

        println!(
            "cargo:rustc-env=OT_WATCHDOG_EXE={}",
            watchdog.to_string_lossy()
        );
        println!("cargo:rerun-if-changed={}", source.to_string_lossy());
    }
}

fn main() {
    #[cfg(not(feature = "store"))]
    embedded::build();
}
