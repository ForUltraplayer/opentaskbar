// Build-time helper that compiles one C program into a Windows executable.
//
// The `cc` crate locates the host toolchain (MSVC or a GNU-style compiler) and
// prepares its environment. This module adds the executable-specific flags and
// keeps the output inside `out_dir` so parallel builds never share an object
// file. The caller still verifies the PE machine type.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Spec<'a> {
    pub name: &'a str,
    pub source: &'a Path,
    pub out_dir: &'a Path,
    pub target: &'a str,
    pub libs: &'a [&'a str],
    pub cargo_metadata: bool,
}

fn file_name(path: &Path) -> Result<&OsStr, String> {
    path.file_name()
        .ok_or_else(|| format!("path has no file name: {}", path.display()))
}

fn default_host_triple() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        if cfg!(target_env = "gnu") {
            "x86_64-pc-windows-gnu"
        } else {
            "x86_64-pc-windows-msvc"
        }
    } else if cfg!(target_arch = "x86") {
        if cfg!(target_env = "gnu") {
            "i686-pc-windows-gnu"
        } else {
            "i686-pc-windows-msvc"
        }
    } else if cfg!(target_arch = "aarch64") {
        "aarch64-pc-windows-msvc"
    } else {
        "x86_64-pc-windows-msvc"
    }
}

pub fn try_build(spec: &Spec<'_>) -> Result<PathBuf, String> {
    let output_dir = spec.out_dir.join(spec.name);
    fs::create_dir_all(&output_dir)
        .map_err(|e| format!("could not create {}: {e}", output_dir.display()))?;

    let exe = output_dir.join(format!("{}.exe", spec.name));
    let object = output_dir.join(format!("{}.obj", spec.name));
    // Compile from a copy so every compiler argument is a plain relative name.
    // This avoids quoting problems when the repository path contains spaces.
    let source = output_dir.join(format!("{}.c", spec.name));
    drop(fs::remove_file(&exe));
    drop(fs::remove_file(&object));
    fs::copy(spec.source, &source).map_err(|e| {
        format!(
            "could not copy {} to {}: {e}",
            spec.source.display(),
            source.display()
        )
    })?;

    let host = env::var("HOST").unwrap_or_else(|_| default_host_triple().to_owned());
    let mut build = cc::Build::new();
    build
        .host(&host)
        .target(spec.target)
        .opt_level(2)
        .warnings(true)
        .debug(false)
        .cargo_metadata(spec.cargo_metadata)
        .out_dir(&output_dir);
    // Build scripts need compiler environment directives. The release CLI runs
    // outside Cargo and must keep those directives out of its output.
    let tool = build.try_get_compiler().map_err(|e| {
        format!(
            "could not locate C compiler for {} ({}): {e}",
            spec.name, spec.target
        )
    })?;
    let mut cmd = tool.to_command();
    cmd.current_dir(&output_dir);

    let exe_name = file_name(&exe)?;
    let obj_name = file_name(&object)?;
    let src_name = file_name(&source)?;

    if tool.is_like_msvc() {
        cmd.arg("/nologo")
            .arg("/O2")
            .arg("/W4")
            .arg("/Brepro")
            .arg(format!("/Fo:{}", obj_name.to_string_lossy()))
            .arg(format!("/Fe:{}", exe_name.to_string_lossy()))
            .arg(src_name)
            .args(spec.libs.iter().map(|lib| format!("{lib}.lib")))
            .arg("/link")
            .arg("/subsystem:windows")
            .arg("/DEPENDENTLOADFLAG:0x800");
    } else if tool.is_like_gnu() || tool.is_like_clang() {
        cmd.arg("-O2")
            .arg("-s")
            .arg("-mwindows")
            .arg(src_name)
            .arg("-o")
            .arg(exe_name)
            .args(spec.libs.iter().map(|lib| format!("-l{lib}")));
        // MinGW/binutils honours this for reproducible output; MSVC uses /Brepro.
        cmd.env("SOURCE_DATE_EPOCH", "315532800");
    } else {
        drop(fs::remove_file(&source));
        drop(fs::remove_file(&object));
        return Err(format!(
            "unsupported C compiler for {}: {}",
            spec.name,
            tool.path().display()
        ));
    }

    let output = cmd.output().map_err(|e| {
        format!(
            "could not start C compiler {}: {e}",
            tool.path().display()
        )
    })?;
    drop(fs::remove_file(&source));
    drop(fs::remove_file(&object));

    if !output.status.success() {
        return Err(format!(
            "C compiler {} failed for {} ({}):\nstdout:\n{}\nstderr:\n{}",
            tool.path().display(),
            spec.source.display(),
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    if !exe.is_file() {
        return Err(format!(
            "C compiler did not produce {}",
            exe.display()
        ));
    }
    Ok(exe)
}
