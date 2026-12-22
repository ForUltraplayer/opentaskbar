//! Project gate runner (`cargo xtask gate ...`).
//!
//! Cross-cutting repository checks live here so they share one source of truth
//! with the Rust workspace: locale parity, release version, portable EXE,
//! package-manager manifests and the MSI installer contract. The release
//! command handles native packaging; CI controls publication.
// Gate tooling deliberately fails fast on malformed manifests/input files and ignores
// best-effort cleanup Results; library crates keep the stricter panic-free policy.
#![allow(
    clippy::panic,
    clippy::expect_used,
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped
)]
// The existing workspace ZIP and JSON dependencies transitively require two syn
// majors. cargo-deny still reports multiple versions and checks advisories.
#![allow(clippy::multiple_crate_versions)]

mod check_changed;
mod docs;
mod gate_batch;
mod git;
mod guards;
mod i18n_lint;
mod locale;
mod locale_groups;
mod manifests;
mod msi;
mod msi_ice;
mod notice;
mod policy;
mod portable;
mod release;
mod sources;
mod target_dir;
mod version;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Anchored to the crate manifest so gates work from any working directory.
fn repo_root() -> PathBuf {
    // std::fs::canonicalize returns a Windows verbatim path (\\\\?\\).
    // Legacy tools such as Windows Installer need ordinary DOS paths.
    dunce::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .expect("repository root must exist")
}

/// Resolve a CLI path against the repository root unless it is already absolute.
fn repo_path(value: &str) -> PathBuf {
    let path = Path::new(value);
    if path.is_absolute() {
        dunce::simplified(path).to_path_buf()
    } else {
        repo_root().join(path)
    }
}

/// Reads `--name value` or `--name=value`.
fn option(args: &[String], name: &str) -> Option<String> {
    for (index, arg) in args.iter().enumerate() {
        let Some(rest) = arg.strip_prefix("--") else {
            continue;
        };
        if let Some((key, value)) = rest.split_once('=') {
            if key == name {
                return Some(value.to_owned());
            }
        } else if rest == name {
            return args.get(index + 1).cloned();
        }
    }
    None
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|arg| arg.strip_prefix("--") == Some(name))
}

fn usage() {
    eprintln!("Usage: cargo xtask check changed");
    eprintln!("Usage: cargo xtask notice");
    eprintln!("Usage: cargo xtask release --help");
    eprintln!("Usage: cargo xtask target --help");
    eprintln!(
        "Usage: cargo xtask gate <source|all|locale|i18n|docs|version|portable|manifests|msi|policy|readiness> [options]"
    );
    eprintln!("  locale     parity of the 25 Rust locale catalogs");
    eprintln!(
        "  docs       README editions, source-derived counts and local documentation links (--fix syncs the switcher and version tags)"
    );
    eprintln!("  i18n       literal key validity and localized UI text arguments");
    eprintln!("  version    tag <-> Cargo workspace version <-> MSIX identity");
    eprintln!("  portable   PE architecture, sidecar DLLs and icon-worker smoke test");
    eprintln!("  manifests  winget/Scoop manifests against release checksums");
    eprintln!("  msi        WiX ICE, dialog/payload contract and optional smoke install");
    eprintln!("  policy     flag asset parity, logging, parity + store-compliance gates");
    eprintln!("  readiness  independent release-readiness blockers (fails while tracked)");
    eprintln!("  source     locale, i18n and policy in one process");
    eprintln!("  all        source and release gates; requires --tag and --msi-path");
    eprintln!(
        "Common: --quiet; --tag, --output-dir, --architecture, --msi-path, --transform, --smoke-install"
    );
}

fn run_gate(args: &[String]) -> Result<String, Vec<String>> {
    let subcommand = args
        .iter()
        .find(|arg| !arg.starts_with('-'))
        .map(String::as_str);
    match subcommand {
        Some("source") => gate_batch::run(false, args),
        Some("all") => gate_batch::run(true, args),
        Some("locale") => locale::run(),
        Some("i18n") => i18n_lint::run(),
        Some("docs") if args.iter().any(|arg| arg == "--fix") => docs::sync(),
        Some("docs") => docs::run(),
        Some("version") => version::run(option(args, "tag").as_deref()),
        Some("portable") => portable::run(
            option(args, "output-dir"),
            option(args, "executable-name"),
            option(args, "architecture"),
        ),
        Some("manifests") => manifests::run(option(args, "tag"), option(args, "output-dir")),
        Some("policy") => policy::run(),
        Some("readiness") => policy::run_readiness(),
        Some("msi") => msi::run(
            option(args, "msi-path"),
            option(args, "architecture"),
            option(args, "wix-path"),
            option(args, "wix-version"),
            option(args, "transform"),
            flag(args, "smoke-install"),
        ),
        Some(other) => Err(vec![format!("Unknown gate: {other}")]),
        None => Err(vec![
            "Missing gate name (locale, version, portable, manifests, msi, policy or readiness)."
                .to_owned(),
        ]),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("check") {
        if args.len() != 2 || args[1] != "changed" {
            usage();
            return ExitCode::FAILURE;
        }
        return match check_changed::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("check: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("release") {
        return match release::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("release: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("target") {
        return match target_dir::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("target: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) == Some("notice") {
        return match notice::run() {
            Ok(message) => {
                println!("{message}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("notice: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if args.first().map(String::as_str) != Some("gate") {
        usage();
        return ExitCode::FAILURE;
    }
    let quiet = flag(&args, "quiet");
    match run_gate(&args[1..]) {
        Ok(message) => {
            if !quiet {
                println!("{message}");
            }
            ExitCode::SUCCESS
        }
        Err(failures) => {
            for failure in &failures {
                eprintln!("error: {failure}");
            }
            eprintln!("Gate failed with {} problem(s).", failures.len());
            ExitCode::FAILURE
        }
    }
}

#[cfg(all(test, windows))]
mod path_tests {
    use super::*;

    #[test]
    fn external_tools_receive_regular_drive_paths() {
        let path = Path::new(r"\\?\D:\projects\Open Taskbar\artifacts\release\payload.exe");
        assert_eq!(
            repo_path(path.to_str().expect("test path")),
            PathBuf::from(r"D:\projects\Open Taskbar\artifacts\release\payload.exe")
        );
        let root = repo_root();
        assert!(root.is_absolute());
        assert!(root.join("Cargo.toml").is_file());
    }
}
