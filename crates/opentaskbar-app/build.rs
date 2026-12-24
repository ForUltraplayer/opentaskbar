// Build-time failures are intentional configuration/toolchain errors: abort the
// build with a clear message instead of shipping a wrong-architecture binary.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=OPENTASKBAR_RELEASE_TAG");
    // Opt-in runtime diagnostic counters (`OPENTASKBAR_NUI_COUNTERS=1`).
    // A custom cfg keeps the default build free of the recording path without
    // opening a packaging-channel feature switch.
    println!("cargo:rerun-if-env-changed=OPENTASKBAR_NUI_COUNTERS");
    println!("cargo:rustc-check-cfg=cfg(nui_counters)");
    if env::var_os("OPENTASKBAR_NUI_COUNTERS")
        .is_some_and(|value| !value.is_empty() && value != "0")
    {
        println!("cargo:rustc-cfg=nui_counters");
    }
    let tag = env::var("OPENTASKBAR_RELEASE_TAG")
        .unwrap_or_else(|_| format!("v{}", env!("CARGO_PKG_VERSION")));
    let version = tag.strip_prefix('v').unwrap_or(&tag);
    println!("cargo:rustc-env=OT_RELEASE_VERSION={version}");
    println!("cargo:rustc-env=OT_DISPLAY_VERSION=v{version}");
    println!("cargo:rerun-if-changed=resources/opentaskbar.exe.manifest");
    println!("cargo:rerun-if-changed=resources/OpenTaskBar.ico");

    if env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Reserve an 8 MiB main-thread stack on MSVC so deeply nested GPUI settings
        // modals and dropdown popovers never overflow Windows' default 1 MiB stack.
        if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bin=OpenTaskBar=/STACK:8388608");
        }
        // Generate the resource script so VERSIONINFO always matches the
        // workspace version (Properties > Details showed blank/gray fields
        // without it, issues #411/#416).
        let manifest_dir =
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
        let numeric: Vec<u32> = version
            .trim_start_matches('v')
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect::<String>()
            .split('.')
            .filter_map(|part| part.parse().ok())
            .collect();
        let (major, minor, patch) = (
            numeric.first().copied().unwrap_or(0),
            numeric.get(1).copied().unwrap_or(0),
            numeric.get(2).copied().unwrap_or(0),
        );
        let file_version = format!("{major}.{minor}.{patch}.0");
        let resources = manifest_dir.join("resources");
        let rc = format!(
            "#define RT_MANIFEST 24\n\
             1 ICON \"{icon}\"\n\
             1 RT_MANIFEST \"{manifest}\"\n\
             1 VERSIONINFO\n\
             FILEVERSION {major},{minor},{patch},0\n\
             PRODUCTVERSION {major},{minor},{patch},0\n\
             FILEOS 0x40004\n\
             FILETYPE 0x1\n\
             FILESUBTYPE 0x0\n\
             BEGIN\n\
             \x20BLOCK \"StringFileInfo\"\n\
             \x20BEGIN\n\
             \x20 BLOCK \"040904B0\"\n\
             \x20 BEGIN\n\
             \x20  VALUE \"CompanyName\", \"OpenTaskbar contributors\"\n\
             \x20  VALUE \"FileDescription\", \"OpenTaskbar\"\n\
             \x20  VALUE \"FileVersion\", \"{file_version}\"\n\
             \x20  VALUE \"InternalName\", \"OpenTaskbar\"\n\
             \x20  VALUE \"LegalCopyright\", \"Copyright (c) 2026 OpenTaskbar contributors\"\n\
             \x20  VALUE \"OriginalFilename\", \"OpenTaskbar.exe\"\n\
             \x20  VALUE \"ProductName\", \"OpenTaskbar\"\n\
             \x20  VALUE \"ProductVersion\", \"{file_version}\"\n\
             \x20 END\n\
             \x20END\n\
             \x20BLOCK \"VarFileInfo\"\n\
             \x20BEGIN\n\
             \x20 VALUE \"Translation\", 0x409, 1200\n\
             \x20END\n\
             END\n",
            icon = resources
                .join("OpenTaskBar.ico")
                .to_string_lossy()
                .replace('\\', "/"),
            manifest = resources
                .join("opentaskbar.exe.manifest")
                .to_string_lossy()
                .replace('\\', "/"),
        );
        let rc_path = out_dir.join("opentaskbar.rc");
        let changed = match std::fs::read(&rc_path) {
            Ok(previous) => previous != rc.as_bytes(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
            Err(error) => panic!("read generated resource script: {error}"),
        };
        if changed {
            std::fs::write(&rc_path, rc).expect("write generated resource script");
        }
        embed_resource::compile(rc_path.to_string_lossy().into_owned(), embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
}
