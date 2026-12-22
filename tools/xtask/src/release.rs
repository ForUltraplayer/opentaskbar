//! Native release command dispatcher and portable build.

use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

const HELP: &str = "\
Usage: cargo xtask release <command> [options]

Commands:
  all        Build and package both architectures
  build      Build a portable Windows executable
  doctor     Check build tools
  tag        Print the current workspace release tag
  clean      Remove generated release outputs (requires --yes)
  package    Create release archives, checksums and metadata
  verify     Verify release checksums
  manifests  Generate and verify winget and Scoop manifests
  validate-manifests  Validate generated YAML with winget
  msi        Build unsigned multilingual MSI (embedded language transforms)
  msix       Build unsigned Microsoft Store MSIX
  help       Show help

Version options:
  --tag <TAG>            Defaults to Git HEAD (dev) or workspace stable tag

Build options:
  --arch <x64|x86>       Target architecture (default: x64)
  --skip-target-install  Skip rustup target installation
  --dry-run              Print commands without building
  -h, --help             Show help

MSIX is unsigned for Microsoft Store submission.
";

#[derive(Debug, PartialEq, Eq)]
struct Options {
    arch: String,
    skip_target_install: bool,
    dry_run: bool,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        arch: "x64".to_owned(),
        skip_target_install: false,
        dry_run: false,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--arch" => {
                let value = args.next().ok_or("--arch requires x64 or x86")?;
                if !matches!(value.as_str(), "x64" | "x86") {
                    return Err(format!("unsupported architecture: {value}"));
                }
                options.arch.clone_from(value);
            }
            "--skip-target-install" => options.skip_target_install = true,
            "--dry-run" => options.dry_run = true,
            _ => return Err(format!("unknown option: {arg}")),
        }
    }
    Ok(options)
}

fn execute(root: &Path, program: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot start {}: {error}", program.display()))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stdout.is_empty() {
        print!("{stdout}");
    }
    if !stderr.is_empty() {
        eprint!("{stderr}");
    }
    if !output.status.success() {
        let mut combined = stdout.into_owned();
        if !stderr.trim().is_empty() {
            if !combined.is_empty() {
                combined.push('\n');
            }
            combined.push_str(stderr.trim_end());
        }
        // Keep the tail: tools such as WiX print their diagnostic last, and a
        // bare exit status gives a release log nothing actionable to act on.
        let lines: Vec<&str> = combined.lines().collect();
        let tail = lines[lines.len().saturating_sub(40)..].join("\n");
        return Err(format!(
            "{} failed ({}): {}",
            program.display(),
            output.status,
            if tail.trim().is_empty() {
                "(no output captured)"
            } else {
                tail.trim()
            }
        ));
    }
    Ok(())
}

/// Runs a tool and returns its combined stdout/stderr so callers can inspect
/// warnings that still exit successfully (WiX ICE diagnostics do this).
pub(super) fn execute_captured(
    root: &Path,
    program: &Path,
    args: &[&str],
) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot start {}: {error}", program.display()))?;
    let mut captured = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        if !captured.is_empty() {
            captured.push('\n');
        }
        captured.push_str(stderr.trim_end());
    }
    if !output.status.success() {
        return Err(format!(
            "{} failed ({}): {}",
            program.display(),
            output.status,
            captured.trim()
        ));
    }
    Ok(captured)
}

fn pe_machine(mut file: impl Read + Seek) -> std::io::Result<Option<u16>> {
    let mut dos = [0_u8; 64];
    match file.read_exact(&mut dos) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    if &dos[..2] != b"MZ" {
        return Ok(None);
    }
    let offset = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]);
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut header = [0_u8; 6];
    match file.read_exact(&mut header) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    if &header[..4] != b"PE\0\0" {
        return Ok(None);
    }
    Ok(Some(u16::from_le_bytes([header[4], header[5]])))
}

fn validate(path: &Path, expected: u16) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let machine = pe_machine(file).map_err(|error| format!("{}: {error}", path.display()))?;
    if machine != Some(expected) {
        return Err(format!("invalid PE architecture: {}", path.display()));
    }
    Ok(())
}

/// Fixed short asset names for the public release inventory. The release tag
/// stays in the download URL path (`/download/<tag>/<name>`), so old releases
/// remain addressable and `/releases/latest/download/<name>` resolves to the
/// newest stable asset. MSIX keeps the conventional versioned name.
pub(super) fn exe_name(arch: &str) -> String {
    format!("OpenTaskbar-{arch}.exe")
}

pub(super) fn msi_name(arch: &str) -> String {
    format!("OpenTaskbar-{arch}.msi")
}

pub(super) fn zip_name(arch: &str) -> String {
    format!("OpenTaskbar-{arch}-portable.zip")
}

pub(super) fn msix_name(version: &str, arch: &str) -> String {
    format!("OpenTaskbar_{version}.0_{arch}.msix")
}

/// Canonical descriptor filenames, matching the layout the consuming
/// repositories expect: winget-pkgs manifest names and the Scoop bucket name.
pub(super) const WINGET_VERSION_FILE: &str = "OpenTaskbar.OpenTaskbar.yaml";
pub(super) const WINGET_INSTALLER_FILE: &str = "OpenTaskbar.OpenTaskbar.installer.yaml";
pub(super) const WINGET_DEFAULT_FILE: &str = "OpenTaskbar.OpenTaskbar.locale.en-US.yaml";
pub(super) const SCOOP_FILE: &str = "opentaskbar.json";

pub(super) const TECHNICAL_FILES: [&str; 5] = [
    "release-manifest.json",
    WINGET_VERSION_FILE,
    WINGET_INSTALLER_FILE,
    WINGET_DEFAULT_FILE,
    SCOOP_FILE,
];

fn target_for_arch(arch: &str) -> (&'static str, u16) {
    if arch == "x64" {
        ("x86_64-pc-windows-msvc", 0x8664)
    } else {
        ("i686-pc-windows-msvc", 0x014c)
    }
}

/// Release production starts from a clean checkout. The commit is kept in
/// `release-manifest.json`; no separate provenance file is written.
pub(super) fn source_commit(root: &Path) -> Result<String, String> {
    crate::git::clean_head(root)
}

fn build(options: &Options, tag: &str) -> Result<(), String> {
    let (target, machine) = target_for_arch(&options.arch);
    if !options.skip_target_install {
        println!("rustup target add {target}");
    }
    println!("cargo build --locked -p opentaskbar-app --release --target {target}");
    if options.dry_run {
        return Ok(());
    }
    if !cfg!(windows) {
        return Err("portable release builds require Windows".to_owned());
    }
    crate::version::run(Some(tag)).map_err(|errors| errors.join("\n"))?;
    let root = crate::repo_root();
    let commit = source_commit(&root)?;
    if !options.skip_target_install {
        execute(&root, Path::new("rustup"), &["target", "add", target])?;
    }
    let status = Command::new("cargo")
        .args([
            "build",
            "--locked",
            "-p",
            "opentaskbar-app",
            "--release",
            "--target",
            target,
        ])
        .env("OPENTASKBAR_RELEASE_TAG", tag)
        .current_dir(&root)
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!("Cargo build failed: {status}"));
    }
    let target_dir = crate::target_dir::locate_target_dir_from(&root, &root)?;
    let source = target_dir.join(target).join("release/OpenTaskBar.exe");
    validate(&source, machine)?;
    let output = root.join("artifacts/release");
    std::fs::create_dir_all(&output).map_err(|error| error.to_string())?;
    let destination = output.join(format!("OpenTaskbar-{}.exe", options.arch));
    // Distributed uncompressed: UPX costs +254 ms startup and +32.6 MB private
    // bytes per process (measured), which contradicts the low-resource goals.
    // The zip, MSI cab and MSIX carry their own compression.
    let inputs = portable_cache::Inputs::read(&source, None)?;
    let stamp = root.join(format!("artifacts/portable-cache/{}.stamp", options.arch));
    if inputs.current(&stamp, &destination)? {
        validate(&destination, machine)?;
        if source_commit(&root)? != commit {
            return Err("source changed during portable build".to_owned());
        }
        println!("Portable executable is current: {}", destination.display());
        return Ok(());
    }
    let staging = output.join(format!(
        ".portable-{}-{}.tmp.exe",
        options.arch,
        std::process::id()
    ));
    let result: Result<(), String> = (|| {
        std::fs::copy(&source, &staging).map_err(|error| error.to_string())?;
        if !inputs.source_matches(&staging)? {
            return Err("portable source changed while copying".to_owned());
        }
        validate(&staging, machine)?;
        if portable_cache::Inputs::read(&source, None)? != inputs {
            return Err("portable inputs changed during compression".to_owned());
        }
        std::fs::rename(&staging, &destination).map_err(|error| error.to_string())?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&staging);
    }
    result?;
    inputs.save(&stamp, &destination)?;
    if source_commit(&root)? != commit {
        return Err("source changed during portable build".to_owned());
    }
    println!("Portable executable: {}", destination.display());
    Ok(())
}

mod archive;
mod artifact_cache;
mod cli;
mod descriptors;
mod doctor;
pub(crate) mod installer;
mod msi_cache;
mod msix_cache;
mod pipeline;
mod portable_cache;
mod store;
mod workspace;

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let resolved = cli::normalize(args)?;
    let args = resolved.as_slice();
    let read_only = args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--help" | "-h" | "--dry-run"))
        || matches!(
            args.first().map(String::as_str),
            None | Some("help" | "doctor" | "verify" | "tag")
        );
    if read_only {
        return dispatch(args);
    }
    let _lock = workspace::Lock::acquire(&crate::repo_root())?;
    dispatch(args)
}

fn dispatch(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("help" | "--help" | "-h") => {
            print!("{HELP}");
            Ok(())
        }
        Some("build") if args[1..].iter().any(|arg| arg == "--help" || arg == "-h") => {
            print!("{HELP}");
            Ok(())
        }
        Some("all") => pipeline::run(&args[1..]),
        Some("clean") => workspace::clean(&args[1..]),
        Some("build") => {
            let tag = crate::option(&args[1..], "tag").ok_or("missing build tag")?;
            let mut options = args[1..].to_vec();
            let index = options
                .iter()
                .position(|arg| arg == "--tag")
                .ok_or("missing build tag")?;
            drop(options.drain(index..index + 2));
            build(&parse(&options)?, &tag)
        }
        Some("package") => archive::package(&args[1..]),
        Some("verify") => archive::verify_command(&args[1..]),
        Some("msi") => installer::run(&args[1..]),
        Some("msix") => store::run(&args[1..]),
        Some("manifests") => descriptors::run(&args[1..]),
        Some("validate-manifests") => descriptors::validate_command(&args[1..]),
        Some("doctor") if args[1..].iter().any(|arg| arg == "--help" || arg == "-h") => {
            println!("Usage: cargo xtask release doctor");
            Ok(())
        }
        Some("doctor") => doctor::run(),
        Some("tag") if args[1..].iter().any(|arg| arg == "--help" || arg == "-h") => {
            println!("Usage: cargo xtask release tag");
            Ok(())
        }
        Some("tag") => {
            let tag = cli::workspace_tag()?;
            crate::version::run(Some(&tag)).map_err(|errors| errors.join("\n"))?;
            println!("{tag}");
            Ok(())
        }
        Some(command) => Err(format!("unknown release command: {command}; use --help")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_options() {
        let args = ["--arch", "x86", "--dry-run"].map(str::to_owned);
        assert_eq!(
            parse(&args),
            Ok(Options {
                arch: "x86".to_owned(),
                skip_target_install: false,
                dry_run: true,
            })
        );
        assert!(parse(&["--arch".to_owned()]).is_err());
        assert!(parse(&["--unknown".to_owned()]).is_err());
    }

    #[test]
    fn checks_pe_header() {
        use std::io::Cursor;

        assert_eq!(pe_machine(Cursor::new(b"MZ")).expect("read"), None);
        let mut bytes = [0_u8; 70];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[60..64].copy_from_slice(&64_u32.to_le_bytes());
        bytes[64..68].copy_from_slice(b"PE\0\0");
        bytes[68..70].copy_from_slice(&0x8664_u16.to_le_bytes());
        assert_eq!(pe_machine(Cursor::new(bytes)).expect("read"), Some(0x8664));
        bytes[60..64].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(pe_machine(Cursor::new(bytes)).expect("read"), None);
        bytes[60..64].copy_from_slice(&64_u32.to_le_bytes());
        bytes[64] = 0;
        assert_eq!(pe_machine(Cursor::new(bytes)).expect("read"), None);
    }

    #[test]
    fn resolves_release_target_dir_env_variants() {
        let root = std::env::temp_dir().join(format!(
            "opentaskbar-release-target-dir-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let cargo_dir = root.join(".cargo");
        std::fs::create_dir_all(&cargo_dir).expect("create .cargo dir");
        std::fs::write(
            cargo_dir.join("config.toml"),
            "[build]\ntarget-dir = \"artifacts/cargo\"\n",
        )
        .expect("write config.toml");

        #[cfg(windows)]
        let absolute_env = Path::new(r"E:\ci-target-x86");
        #[cfg(not(windows))]
        let absolute_env = Path::new("/tmp/ci-target-x86");

        assert_eq!(
            crate::target_dir::locate_target_dir_with_env(&root, &root, None).expect("unset env"),
            root.join("artifacts/cargo")
        );
        assert_eq!(
            crate::target_dir::locate_target_dir_with_env(
                &root,
                &root,
                Some(std::ffi::OsStr::new(""))
            )
            .expect("empty env"),
            root.join("artifacts/cargo")
        );
        assert_eq!(
            crate::target_dir::locate_target_dir_with_env(
                &root,
                &root,
                Some(std::ffi::OsStr::new("artifacts/cargo-x86"))
            )
            .expect("relative env"),
            root.join("artifacts/cargo-x86")
        );
        assert_eq!(
            crate::target_dir::locate_target_dir_with_env(
                &root,
                &root,
                Some(absolute_env.as_os_str())
            )
            .expect("absolute env"),
            absolute_env
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
