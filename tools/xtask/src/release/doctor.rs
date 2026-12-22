//! Check the native build environment without installing or modifying tools.

use std::path::{Path, PathBuf};
use std::process::Command;

fn probe(program: &Path, args: &[&str]) -> Result<String, String> {
    let result = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("{}: {error}", program.display()))?;
    if !result.status.success() {
        return Err(format!("{}: {}", program.display(), result.status));
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

fn show(label: &str, result: Result<String, String>, failures: &mut Vec<String>) {
    match result {
        Ok(value) => println!("OK {label}: {value}"),
        Err(error) => {
            println!("MISSING {label}: {error}");
            failures.push(label.to_owned());
        }
    }
}

pub(super) fn run() -> Result<(), String> {
    let root = crate::repo_root();
    let mut failures = Vec::new();
    for (name, arg) in [("cargo", "--version"), ("rustup", "--version")] {
        show(name, probe(Path::new(name), &[arg]), &mut failures);
    }
    show(
        "Git",
        crate::git::resolve().map(crate::git::Git::description),
        &mut failures,
    );
    if !cfg!(windows) {
        return Err("Windows is required for release production".to_owned());
    }
    // These independent tool probes both start .NET processes. Keep their
    // output ordered while allowing the version checks to overlap.
    let (dotnet, wix) = std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("wix-doctor".to_owned())
            .spawn_scoped(scope, || {
                super::installer::resolve_wix(&root, false).map(|path| path.display().to_string())
            })
            .map_err(|error| format!("cannot start WiX probe: {error}"))?;
        let dotnet = probe(Path::new("dotnet"), &["--version"]);
        let wix = worker
            .join()
            .map_err(|_| "WiX probe failed unexpectedly".to_owned())?;
        Ok::<_, String>((dotnet, wix))
    })?;
    show(".NET SDK", dotnet, &mut failures);
    show("WiX 5.0.2 and UI extension", wix, &mut failures);
    show(
        "MakeAppx",
        super::store::sdk_tool().map(|path| path.display().to_string()),
        &mut failures,
    );
    let targets = probe(Path::new("rustup"), &["target", "list", "--installed"])?;
    for target in ["x86_64-pc-windows-msvc", "i686-pc-windows-msvc"] {
        let result = if targets.lines().any(|line| line == target) {
            Ok("installed".to_owned())
        } else {
            Err(format!("run rustup target add {target}"))
        };
        show(target, result, &mut failures);
    }
    let vswhere = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .map(|path| path.join("Microsoft Visual Studio/Installer/vswhere.exe"));
    let linker = probe(Path::new("where.exe"), &["link.exe"]).or_else(|_| {
        let path = vswhere.ok_or("vswhere.exe unavailable")?;
        let installed = probe(
            &path,
            &[
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-property",
                "installationPath",
            ],
        )?;
        if installed.is_empty() {
            Err("install Visual Studio C++ Build Tools".to_owned())
        } else {
            Ok(installed)
        }
    });
    show("MSVC build tools", linker, &mut failures);
    println!(
        "Winget (manifest schema validation): {}",
        probe(Path::new("winget"), &["--version"]).unwrap_or_else(|_| "not installed".to_owned())
    );
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "missing or invalid requirements: {}",
            failures.join(", ")
        ))
    }
}
