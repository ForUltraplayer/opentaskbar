// Build-time failures are intentional configuration/toolchain errors: abort the
// build with a clear message instead of shipping a wrong-architecture binary.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::env;

// `cc` is used in non-Store builds to compile the embedded native updater.
#[cfg(feature = "store")]
use cc as _;

#[cfg(not(feature = "store"))]
mod updater {
    use std::env;
    use std::fs;
    use std::path::{Path, PathBuf};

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
        let pe_end = offset.checked_add(4)?;
        let machine_end = offset.checked_add(6)?;
        if machine_end > bytes.len() || &bytes[offset..pe_end] != b"PE\0\0" {
            return None;
        }
        Some(u16::from_le_bytes(
            bytes[pe_end..machine_end].try_into().ok()?,
        ))
    }

    pub fn build_native_updater() {
        println!("cargo:rerun-if-changed=../../tools/build-support/native_exe.rs");
        let target = env::var("TARGET").expect("TARGET");
        let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
        let expected_machine = match target_arch.as_str() {
            "x86_64" => IMAGE_FILE_MACHINE_AMD64,
            "x86" => IMAGE_FILE_MACHINE_I386,
            other => panic!("No native updater build rule for target architecture `{other}`"),
        };

        let manifest_dir =
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
        let source = std::path::absolute(manifest_dir.join("../../tools/updater/updater.c"))
            .expect("Bad updater source path");
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

        // A wrong-architecture helper must fail the build instead of shipping a
        // binary that cannot update an installation of the same architecture.
        let updater = native::try_build(&native::Spec {
            name: "OpenTaskbarUpdater",
            source: &source,
            out_dir: &out_dir,
            target: &target,
            cargo_metadata: true,
            libs: &["user32", "shell32", "bcrypt", "advapi32", "userenv"],
        })
        .unwrap_or_else(|err| panic!("{err}"));

        let actual = pe_machine(&updater).unwrap_or(0);
        assert!(
            actual == expected_machine,
            "updater PE machine mismatch: expected 0x{expected_machine:04X}, got 0x{actual:04X}"
        );

        println!(
            "cargo:rustc-env=OT_UPDATER_EXE={}",
            updater.to_string_lossy()
        );
        println!("cargo:rerun-if-changed={}", source.to_string_lossy());
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=OPENTASKBAR_RELEASE_TAG");
    let tag = env::var("OPENTASKBAR_RELEASE_TAG")
        .unwrap_or_else(|_| format!("v{}", env!("CARGO_PKG_VERSION")));
    let version = tag.strip_prefix('v').unwrap_or(&tag);
    println!("cargo:rustc-env=OT_RELEASE_VERSION={version}");
    println!("cargo:rustc-env=OT_DISPLAY_VERSION=v{version}");

    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        #[cfg(not(feature = "store"))]
        updater::build_native_updater();
    }
}
