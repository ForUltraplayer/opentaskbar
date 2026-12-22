//! Inspect and clean the Cargo target directory.
//!
//! Size reports and deletion run only when a person invokes `cargo xtask target`.
//! Nothing in the build calls this module. Deletion is opt-in (`--yes`), never
//! follows a symlink or junction out of the target directory, and skips a
//! directory whose files are still open.

use std::fmt::Write;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

const HELP: &str = "\
Usage: cargo xtask target [status|clean|gc] [options]

Commands:
  status   Print the size of each top-level target entry (default)
  clean    Remove selected target subdirectories
  gc       Remove Cargo's incremental caches (safe; they are rebuildable)

Clean options:
  --profile <name>  Remove this top-level directory (repeatable)
  --keep <name>     With no --profile, remove every other top-level directory
  --dry-run         Print the plan and do not delete (this is the default)
  --yes             Delete the selected directories
  -h, --help        Show help

With neither --profile nor --keep, clean selects stale directories only:
names that are `tmp`, start with `flycheck`, or start with `.xtask-delete-`.
`debug`, `release`, `release-fast`, `debugging` and cross-compile directories
stay in place until a profile is named. `cargo xtask release clean` does not
remove this directory.

The `gc` command removes only `incremental/` directories under `debug` and
`release` profiles, including cross-compile target directories. Dependency
artifacts and final binaries are kept; the next build simply loses incremental
reuse. It accepts `--dry-run` (default) and `--yes`.

The target path is `CARGO_TARGET_DIR`, then `build.target-dir` in this
repository's `.cargo/config.toml`, then `<repo>/target`. Global Cargo configs
and configs in parent directories are not read.
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Directory,
    File,
    Symlink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    bytes: u64,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Status {
    root: PathBuf,
    missing: bool,
    entries: Vec<Entry>,
    total: u64,
    warnings: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct CleanReport {
    root: PathBuf,
    dry_run: bool,
    selection: &'static str,
    kept: Vec<String>,
    planned: Vec<(String, u64)>,
    removed: Vec<String>,
    skipped: Vec<(String, String)>,
    notes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct GcReport {
    root: PathBuf,
    dry_run: bool,
    planned: Vec<(String, u64)>,
    removed: Vec<String>,
    skipped: Vec<(String, String)>,
    notes: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum Parsed {
    Help,
    Status,
    Clean(CleanRequest),
    Gc { apply: bool },
}

#[derive(Debug, PartialEq, Eq)]
struct CleanRequest {
    profiles: Vec<String>,
    keep: Vec<String>,
    apply: bool,
}

pub fn run(args: &[String]) -> Result<(), String> {
    match parse_args(args)? {
        Parsed::Help => {
            print!("{HELP}");
            Ok(())
        }
        Parsed::Status => {
            let root = locate_target_dir(&crate::repo_root())?;
            let status = scan_target(&root)?;
            print!("{}", render_status(&status));
            Ok(())
        }
        Parsed::Clean(request) => {
            let root = locate_target_dir(&crate::repo_root())?;
            let report = clean_target(&root, &request, directory_in_use)?;
            print!("{}", render_clean(&report));
            if request.apply && !report.skipped.is_empty() {
                return Err(
                    "one or more directories were left in place because they are in use".to_owned(),
                );
            }
            Ok(())
        }
        Parsed::Gc { apply } => {
            let root = locate_target_dir(&crate::repo_root())?;
            let report = gc_target(&root, apply, directory_in_use)?;
            print!("{}", render_gc(&report));
            if apply && !report.skipped.is_empty() {
                return Err(
                    "one or more incremental caches were left in place because they are in use"
                        .to_owned(),
                );
            }
            Ok(())
        }
    }
}

fn parse_args(args: &[String]) -> Result<Parsed, String> {
    let mut command: Option<&str> = None;
    let mut profiles = Vec::new();
    let mut keep = Vec::new();
    let mut dry_run = false;
    let mut yes = false;
    let mut help = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--help" || arg == "-h" {
            help = true;
        } else if arg == "--dry-run" {
            dry_run = true;
        } else if arg == "--yes" {
            yes = true;
        } else if let Some(value) = arg.strip_prefix("--profile=") {
            profiles.push(value.to_owned());
        } else if arg == "--profile" {
            index += 1;
            profiles.push(
                args.get(index)
                    .cloned()
                    .ok_or_else(|| "--profile requires a directory name".to_owned())?,
            );
        } else if let Some(value) = arg.strip_prefix("--keep=") {
            keep.push(value.to_owned());
        } else if arg == "--keep" {
            index += 1;
            keep.push(
                args.get(index)
                    .cloned()
                    .ok_or_else(|| "--keep requires a directory name".to_owned())?,
            );
        } else if arg.starts_with('-') {
            return Err(format!("unknown option: {arg}"));
        } else if command.is_some() {
            return Err(format!("unexpected argument: {arg}"));
        } else {
            command = Some(arg.as_str());
        }
        index += 1;
    }
    if help || command == Some("help") {
        return Ok(Parsed::Help);
    }
    match command {
        None | Some("status") => {
            if dry_run || yes || !profiles.is_empty() || !keep.is_empty() {
                return Err("status does not accept clean options; use `target clean`".to_owned());
            }
            Ok(Parsed::Status)
        }
        Some("clean") => {
            if dry_run && yes {
                return Err("pass only one of --dry-run and --yes".to_owned());
            }
            Ok(Parsed::Clean(CleanRequest {
                profiles,
                keep,
                apply: yes,
            }))
        }
        Some("gc") => {
            if dry_run && yes {
                return Err("pass only one of --dry-run and --yes".to_owned());
            }
            if !profiles.is_empty() || !keep.is_empty() {
                return Err("gc does not accept --profile or --keep".to_owned());
            }
            Ok(Parsed::Gc { apply: yes })
        }
        Some(other) => Err(format!("unknown target command: {other}; use --help")),
    }
}

/// `CARGO_TARGET_DIR`, then `.cargo/config.toml`, then `<repo>/target`.
pub fn locate_target_dir(repo: &Path) -> Result<PathBuf, String> {
    let cwd = std::env::current_dir()
        .map_err(|error| format!("cannot read working directory: {error}"))?;
    locate_target_dir_from(repo, &cwd)
}

/// Resolves the Cargo target directory for a command running with
/// `relative_env_base` as its working directory.
pub(crate) fn locate_target_dir_from(
    repo: &Path,
    relative_env_base: &Path,
) -> Result<PathBuf, String> {
    let env_value = std::env::var_os("CARGO_TARGET_DIR");
    locate_target_dir_with_env(repo, relative_env_base, env_value.as_deref())
}

pub(crate) fn locate_target_dir_with_env(
    repo: &Path,
    relative_env_base: &Path,
    env_value: Option<&std::ffi::OsStr>,
) -> Result<PathBuf, String> {
    let env_value = env_value.filter(|value| !value.is_empty());
    let config_value = read_config_target_dir(repo)?;
    Ok(resolve_target_dir(
        repo,
        relative_env_base,
        env_value,
        config_value.as_deref(),
    ))
}

fn read_config_target_dir(repo: &Path) -> Result<Option<PathBuf>, String> {
    let path = repo.join(".cargo/config.toml");
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    parse_config_target_dir(&text)
        .map(|value| value.map(PathBuf::from))
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn parse_config_target_dir(text: &str) -> Result<Option<String>, String> {
    let value: toml::Value = toml::from_str(text).map_err(|error| error.to_string())?;
    let Some(target_dir) = value.get("build").and_then(|build| build.get("target-dir")) else {
        return Ok(None);
    };
    match target_dir.as_str() {
        Some(dir) if !dir.is_empty() => Ok(Some(dir.to_owned())),
        Some(_) => Err("build.target-dir is empty".to_owned()),
        None => Err("build.target-dir must be a string".to_owned()),
    }
}

fn resolve_target_dir(
    repo: &Path,
    cwd: &Path,
    env_value: Option<&std::ffi::OsStr>,
    config_value: Option<&Path>,
) -> PathBuf {
    if let Some(value) = env_value.filter(|value| !value.is_empty()) {
        let path = PathBuf::from(value);
        return if path.is_absolute() {
            path
        } else {
            cwd.join(path)
        };
    }
    if let Some(value) = config_value {
        return if value.is_absolute() {
            value.to_path_buf()
        } else {
            repo.join(value)
        };
    }
    repo.join("target")
}

fn scan_target(root: &Path) -> Result<Status, String> {
    let root_meta = match fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Status {
                root: root.to_path_buf(),
                missing: true,
                entries: Vec::new(),
                total: 0,
                warnings: Vec::new(),
            });
        }
        Err(error) => {
            return Err(format!("cannot read {}: {error}", root.display()));
        }
    };
    if is_reparse(&root_meta) {
        return Err(format!(
            "{} is a symlink or junction; refusing to follow it",
            root.display()
        ));
    }
    if !root_meta.is_dir() {
        return Err(format!("{} is not a directory", root.display()));
    }
    let mut warnings = Vec::new();
    let mut entries = Vec::new();
    let mut directories = Vec::new();
    let mut total = 0_u64;
    for (name, path) in read_children(root)? {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) => {
                warnings.push(format!("cannot read {name}: {error}"));
                continue;
            }
        };
        if is_reparse(&meta) {
            entries.push(Entry {
                name,
                bytes: 0,
                kind: Kind::Symlink,
            });
            continue;
        }
        if meta.is_dir() {
            directories.push((entries.len(), path));
            entries.push(Entry {
                name,
                bytes: 0,
                kind: Kind::Directory,
            });
        } else {
            let bytes = meta.len();
            total += bytes;
            entries.push(Entry {
                name,
                bytes,
                kind: Kind::File,
            });
        }
    }
    let workers = std::thread::available_parallelism().map_or(1, usize::from);
    for (index, bytes, mut directory_warnings) in directory_sizes(&directories, workers)? {
        entries[index].bytes = bytes;
        total += bytes;
        warnings.append(&mut directory_warnings);
    }
    entries.sort_by(|left, right| {
        kind_order(left.kind)
            .cmp(&kind_order(right.kind))
            .then(right.bytes.cmp(&left.bytes))
            .then(left.name.cmp(&right.name))
    });
    Ok(Status {
        root: root.to_path_buf(),
        missing: false,
        entries,
        total,
        warnings,
    })
}

fn directory_sizes(
    directories: &[(usize, PathBuf)],
    workers: usize,
) -> Result<Vec<(usize, u64, Vec<String>)>, String> {
    let size = |(index, path): &(usize, PathBuf)| {
        let mut warnings = Vec::new();
        let bytes = tree_size(path, &mut warnings);
        (*index, bytes, warnings)
    };
    let workers = workers.clamp(1, 4).min(directories.len());
    if workers <= 1 {
        return Ok(directories.iter().map(size).collect());
    }
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut failure = None;
        for worker in 0..workers {
            match std::thread::Builder::new().spawn_scoped(scope, move || {
                directories
                    .iter()
                    .skip(worker)
                    .step_by(workers)
                    .map(size)
                    .collect::<Vec<_>>()
            }) {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    failure = Some(format!("cannot start target scan worker: {error}"));
                    break;
                }
            }
        }
        let mut sizes = Vec::with_capacity(directories.len());
        for handle in handles {
            match handle.join() {
                Ok(results) => sizes.extend(results),
                Err(_) => {
                    failure.get_or_insert_with(|| "target scan worker failed".to_owned());
                }
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        sizes.sort_unstable_by_key(|(index, _, _)| *index);
        Ok(sizes)
    })
}

fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    #[cfg(windows)]
    {
        text.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        text
    }
}

fn kind_order(kind: Kind) -> u8 {
    match kind {
        Kind::Directory => 0,
        Kind::File => 1,
        Kind::Symlink => 2,
    }
}

fn render_status(status: &Status) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Cargo target: {}", display_path(&status.root));
    if status.missing {
        let _ = writeln!(out, "(directory is absent)");
        let _ = writeln!(out, "total  0 B");
        return out;
    }
    let width = status
        .entries
        .iter()
        .map(|entry| entry.name.len())
        .chain(["total".len()])
        .max()
        .unwrap_or(5);
    for entry in &status.entries {
        let size = match entry.kind {
            Kind::Symlink => format!("{}  (symlink, not followed)", format_bytes(entry.bytes)),
            Kind::Directory | Kind::File => format_bytes(entry.bytes),
        };
        let _ = writeln!(out, "{:<width$}  {size}", entry.name, width = width);
    }
    let _ = writeln!(
        out,
        "{:<width$}  {}",
        "total",
        format_bytes(status.total),
        width = width
    );
    for warning in &status.warnings {
        let _ = writeln!(out, "warning: {warning}");
    }
    out
}

fn render_clean(report: &CleanReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Cargo target: {}", display_path(&report.root));
    let _ = writeln!(
        out,
        "mode: {}",
        if report.dry_run { "dry-run" } else { "delete" }
    );
    let _ = writeln!(out, "selection: {}", report.selection);
    if report.kept.is_empty() {
        let _ = writeln!(out, "keep: (none)");
    } else {
        let _ = writeln!(out, "keep: {}", report.kept.join(", "));
    }
    if report.planned.is_empty() && report.removed.is_empty() && report.skipped.is_empty() {
        let _ = writeln!(out, "nothing to remove");
    }
    let verb = if report.dry_run {
        "would remove"
    } else {
        "removed"
    };
    let rows = if report.dry_run {
        report
            .planned
            .iter()
            .map(|(name, bytes)| (name.clone(), *bytes))
            .collect::<Vec<_>>()
    } else {
        report
            .removed
            .iter()
            .map(|name| (name.clone(), 0))
            .collect::<Vec<_>>()
    };
    for (name, bytes) in &rows {
        if report.dry_run {
            let _ = writeln!(out, "{verb} {name}  {}", format_bytes(*bytes));
        } else {
            let _ = writeln!(out, "{verb} {name}");
        }
    }
    for (name, reason) in &report.skipped {
        let _ = writeln!(out, "skipped {name} ({reason})");
    }
    for note in &report.notes {
        let _ = writeln!(out, "note: {note}");
    }
    if report.dry_run && !report.planned.is_empty() {
        let _ = writeln!(out, "pass --yes to delete");
    }
    out
}

fn render_gc(report: &GcReport) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Cargo target: {}", display_path(&report.root));
    let _ = writeln!(
        out,
        "mode: {}",
        if report.dry_run { "dry-run" } else { "delete" }
    );
    let _ = writeln!(out, "selection: incremental caches");
    if report.planned.is_empty() && report.removed.is_empty() && report.skipped.is_empty() {
        let _ = writeln!(out, "nothing to remove");
    }
    let verb = if report.dry_run {
        "would remove"
    } else {
        "removed"
    };
    if report.dry_run {
        for (name, bytes) in &report.planned {
            let _ = writeln!(out, "{verb} {name}  {}", format_bytes(*bytes));
        }
    } else {
        for name in &report.removed {
            let _ = writeln!(out, "{verb} {name}");
        }
    }
    for (name, reason) in &report.skipped {
        let _ = writeln!(out, "skipped {name} ({reason})");
    }
    for note in &report.notes {
        let _ = writeln!(out, "note: {note}");
    }
    if report.dry_run && !report.planned.is_empty() {
        let _ = writeln!(out, "pass --yes to delete");
    }
    out
}

fn gc_target(
    root: &Path,
    apply: bool,
    mut probe: impl FnMut(&Path) -> Result<Option<String>, String>,
) -> Result<GcReport, String> {
    let root_meta = match fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(GcReport {
                root: root.to_path_buf(),
                dry_run: !apply,
                planned: Vec::new(),
                removed: Vec::new(),
                skipped: Vec::new(),
                notes: vec!["target directory is absent".to_owned()],
            });
        }
        Err(error) => return Err(format!("cannot read {}: {error}", root.display())),
    };
    if is_reparse(&root_meta) {
        return Err(format!(
            "{} is a symlink or junction; refusing to follow it",
            root.display()
        ));
    }
    if !root_meta.is_dir() {
        return Err(format!("{} is not a directory", root.display()));
    }

    let mut notes = Vec::new();
    let mut planned = Vec::new();
    let mut candidates = Vec::new();
    for relative in incremental_dirs(root)? {
        let path = root.join(&relative);
        let mut warnings = Vec::new();
        let bytes = tree_size(&path, &mut warnings);
        notes.extend(warnings);
        planned.push((display_path(&relative), bytes));
        candidates.push(relative);
    }

    if !apply {
        return Ok(GcReport {
            root: root.to_path_buf(),
            dry_run: true,
            planned,
            removed: Vec::new(),
            skipped: Vec::new(),
            notes,
        });
    }

    ensure_build_idle(root)?;
    let mut removed = Vec::new();
    let mut skipped = Vec::new();
    for relative in candidates {
        ensure_build_idle(root)?;
        let path = root.join(&relative);
        if let Some(reason) = probe(&path)? {
            skipped.push((display_path(&relative), reason));
            continue;
        }
        match delete_descendant(root, &relative) {
            Ok(()) => removed.push(display_path(&relative)),
            Err(error) => skipped.push((display_path(&relative), error)),
        }
    }
    Ok(GcReport {
        root: root.to_path_buf(),
        dry_run: false,
        planned,
        removed,
        skipped,
        notes,
    })
}

/// Returns `debug/incremental`, `release/incremental`, and the same pair below
/// every cross-compile or custom profile directory.
fn incremental_dirs(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    for (name, path) in read_children(root)? {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("{name}: {error}")),
        };
        if is_reparse(&meta) || !meta.is_dir() {
            continue;
        }
        if validate_profile_name(&name).is_err() {
            continue;
        }
        if name == "debug" || name == "release" {
            push_incremental(&mut found, root, &path);
        } else {
            for profile in ["debug", "release"] {
                let profile_dir = path.join(profile);
                let Ok(profile_meta) = fs::symlink_metadata(&profile_dir) else {
                    continue;
                };
                if profile_meta.is_dir() && !is_reparse(&profile_meta) {
                    push_incremental(&mut found, root, &profile_dir);
                }
            }
        }
    }
    Ok(found)
}

fn push_incremental(found: &mut Vec<PathBuf>, root: &Path, profile_dir: &Path) {
    let incremental = profile_dir.join("incremental");
    let Ok(meta) = fs::symlink_metadata(&incremental) else {
        return;
    };
    if !meta.is_dir() || is_reparse(&meta) {
        return;
    }
    if let Ok(relative) = incremental.strip_prefix(root) {
        found.push(relative.to_path_buf());
    }
}

fn delete_descendant(root: &Path, relative: &Path) -> Result<(), String> {
    let source = root.join(relative);
    let root_canon = dunce::canonicalize(root)
        .map_err(|error| format!("cannot resolve {}: {error}", root.display()))?;
    let source_canon = dunce::canonicalize(&source)
        .map_err(|error| format!("cannot resolve {}: {error}", source.display()))?;
    if source_canon == root_canon || !source_canon.starts_with(&root_canon) {
        return Err(format!(
            "{} escapes the target directory",
            display_path(relative)
        ));
    }
    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("invalid incremental path: {}", source.display()))?;
    let holding_name = format!(".xtask-delete-{}-{file_name}", std::process::id());
    let holding = source.with_file_name(&holding_name);
    if holding.exists() {
        return Err(format!("refusing to replace {}", holding.display()));
    }
    fs::rename(&source, &holding).map_err(|error| {
        format!(
            "cannot move {} (it may be in use): {error}",
            source.display()
        )
    })?;
    if let Err(error) = fs::remove_dir_all(&holding) {
        if let Err(restore) = fs::rename(&holding, &source) {
            return Err(format!(
                "stopped deleting {}: {error}; restore {} manually: {restore}",
                display_path(relative),
                holding.display()
            ));
        }
        return Err(format!(
            "stopped deleting {} because it is in use: {error}",
            display_path(relative)
        ));
    }
    Ok(())
}

fn clean_target(
    root: &Path,
    request: &CleanRequest,
    mut probe: impl FnMut(&Path) -> Result<Option<String>, String>,
) -> Result<CleanReport, String> {
    for name in request.profiles.iter().chain(request.keep.iter()) {
        validate_profile_name(name)?;
    }
    if request.profiles.iter().any(|name| {
        request
            .keep
            .iter()
            .any(|kept| profile_names_match(kept, name))
    }) {
        return Err("a directory is listed in both --profile and --keep".to_owned());
    }
    let selection = if !request.profiles.is_empty() {
        "profile"
    } else if !request.keep.is_empty() {
        "all except --keep"
    } else {
        "stale (tmp, flycheck*, .xtask-delete-*)"
    };
    if !root.exists() {
        if request.profiles.is_empty() {
            return Ok(CleanReport {
                root: root.to_path_buf(),
                dry_run: !request.apply,
                selection,
                kept: request.keep.clone(),
                planned: Vec::new(),
                removed: Vec::new(),
                skipped: Vec::new(),
                notes: vec!["target directory is absent".to_owned()],
            });
        }
        return Err(format!(
            "target directory does not exist: {}",
            root.display()
        ));
    }
    if is_reparse(&fs::symlink_metadata(root).map_err(|error| error.to_string())?) {
        return Err(format!(
            "{} is a symlink or junction; refusing to follow it",
            root.display()
        ));
    }
    if !root.is_dir() {
        return Err(format!("{} is not a directory", root.display()));
    }

    let mut notes = Vec::new();
    let mut directories = Vec::new();
    let mut links = Vec::new();
    for (name, path) in read_children(root)? {
        let meta = fs::symlink_metadata(path).map_err(|error| format!("{name}: {error}"))?;
        if is_reparse(&meta) {
            notes.push(reparse_note(&name));
            links.push(name);
        } else if meta.is_dir() && validate_profile_name(&name).is_ok() {
            directories.push(name);
        }
    }

    let selected = if !request.profiles.is_empty() {
        let mut chosen: Vec<String> = Vec::new();
        for name in &request.profiles {
            if links.iter().any(|link| profile_names_match(link, name)) {
                return Err(format!(
                    "{name} is a symlink or junction; refusing to follow it"
                ));
            }
            let Some(dir) = directories
                .iter()
                .find(|dir| profile_names_match(dir, name))
            else {
                return Err(format!("target directory has no profile `{name}`"));
            };
            if !chosen.iter().any(|prior| profile_names_match(prior, dir)) {
                chosen.push(dir.clone());
            }
        }
        chosen
    } else if !request.keep.is_empty() {
        directories
            .into_iter()
            .filter(|name| {
                !request
                    .keep
                    .iter()
                    .any(|kept| profile_names_match(kept, name))
            })
            .collect()
    } else {
        directories
            .into_iter()
            .filter(|name| is_default_stale(name))
            .collect()
    };

    let mut planned = Vec::new();
    for name in &selected {
        let path = vetted_child(root, name)?;
        let mut warnings = Vec::new();
        let bytes = tree_size(&path, &mut warnings);
        notes.extend(warnings);
        planned.push((name.clone(), bytes));
    }

    if !request.apply {
        return Ok(CleanReport {
            root: root.to_path_buf(),
            dry_run: true,
            selection,
            kept: request.keep.clone(),
            planned,
            removed: Vec::new(),
            skipped: Vec::new(),
            notes,
        });
    }

    ensure_build_idle(root)?;
    let mut removed = Vec::new();
    let mut skipped = Vec::new();
    for (name, _) in &planned {
        ensure_build_idle(root)?;
        let path = vetted_child(root, name)?;
        if let Some(reason) = probe(&path)? {
            skipped.push((name.clone(), reason));
            continue;
        }
        match delete_directory(root, name) {
            Ok(()) => removed.push(name.clone()),
            Err(error) => {
                skipped.push((name.clone(), error));
            }
        }
    }
    Ok(CleanReport {
        root: root.to_path_buf(),
        dry_run: false,
        selection,
        kept: request.keep.clone(),
        planned,
        removed,
        skipped,
        notes,
    })
}

fn reparse_note(name: &str) -> String {
    format!("{name} is a symlink or junction and was not selected")
}

fn profile_names_match(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        a.eq_ignore_ascii_case(b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

fn is_default_stale(name: &str) -> bool {
    name == "tmp" || name.starts_with("flycheck") || name.starts_with(".xtask-delete-")
}

fn validate_profile_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with([' ', '.'])
        || name.contains(['/', '\\', ':', '<', '>', '"', '|', '?', '*'])
    {
        return Err(format!("invalid profile name: {name}"));
    }
    let path = Path::new(name);
    let mut components = path.components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(component)), None) if component == Path::new(name).as_os_str() => {
            Ok(())
        }
        _ => Err(format!("invalid profile name: {name}")),
    }
}

fn vetted_child(root: &Path, name: &str) -> Result<PathBuf, String> {
    validate_profile_name(name)?;
    let child = root.join(name);
    let meta = fs::symlink_metadata(&child)
        .map_err(|error| format!("cannot read {}: {error}", child.display()))?;
    if is_reparse(&meta) {
        return Err(format!(
            "{name} is a symlink or junction; refusing to follow it"
        ));
    }
    if !meta.is_dir() {
        return Err(format!("{name} is not a directory"));
    }
    let root_canon = dunce::canonicalize(root)
        .map_err(|error| format!("cannot resolve {}: {error}", root.display()))?;
    let child_canon = dunce::canonicalize(&child)
        .map_err(|error| format!("cannot resolve {}: {error}", child.display()))?;
    if child_canon == root_canon || !child_canon.starts_with(&root_canon) {
        return Err(format!("{name} escapes the target directory"));
    }
    Ok(child)
}

fn ensure_build_idle(root: &Path) -> Result<(), String> {
    check_build_locks(root, 2)
}

fn check_build_locks(dir: &Path, remaining_depth: usize) -> Result<(), String> {
    for name in [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"] {
        let lock = dir.join(name);
        let busy = fs::symlink_metadata(&lock).and_then(|meta| {
            if is_reparse(&meta) || !meta.is_file() {
                return Err(io::Error::other("expected a regular Cargo lock file"));
            }
            file_in_use(&lock)
        });
        match busy {
            Ok(true) => {
                return Err(format!(
                    "a Cargo build holds {}; refusing to delete target output",
                    lock.display()
                ));
            }
            Ok(false) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(format!("cannot check {}: {error}", lock.display())),
        }
    }
    if remaining_depth > 0 {
        let read_error = |error| format!("cannot inspect {}: {error}", dir.display());
        for entry in fs::read_dir(dir).map_err(read_error)? {
            let entry = entry.map_err(read_error)?;
            let meta = entry.metadata().map_err(read_error)?;
            if meta.is_dir() && !is_reparse(&meta) {
                check_build_locks(&entry.path(), remaining_depth - 1)?;
            }
        }
    }
    Ok(())
}

fn directory_in_use(path: &Path) -> Result<Option<String>, String> {
    let exe = std::env::current_exe()
        .and_then(dunce::canonicalize)
        .map_err(|error| format!("cannot resolve running executable: {error}"))?;
    let directory = dunce::canonicalize(path)
        .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
    if exe.starts_with(directory) {
        return Ok(Some(format!("in use: {}", exe.display())));
    }
    let mut locked: Option<String> = None;
    visit_files(path, &mut |file| match file_in_use(file) {
        Ok(true) => {
            locked = Some(format!("in use: {}", file.display()));
            Ok(true)
        }
        Ok(false) => Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("cannot check {}: {error}", file.display())),
    })?;
    Ok(locked)
}

/// Returns `Ok(true)` once `visit` asks to stop.
fn visit_files(
    dir: &Path,
    visit: &mut impl FnMut(&Path) -> Result<bool, String>,
) -> Result<bool, String> {
    for (name, path) in read_children(dir)? {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(format!("{name}: {error}")),
        };
        if is_reparse(&meta) {
            continue;
        }
        if meta.is_dir() {
            if visit_files(&path, visit)? {
                return Ok(true);
            }
        } else if meta.is_file() && visit(&path)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn tree_size(dir: &Path, warnings: &mut Vec<String>) -> u64 {
    let mut total = 0_u64;
    let children = match fs::read_dir(dir) {
        Ok(children) => children,
        Err(error) => {
            warnings.push(format!("{}: {error}", dir.display()));
            return 0;
        }
    };
    for entry in children {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                warnings.push(format!("{}: {error}", dir.display()));
                continue;
            }
        };
        let meta = match entry.metadata() {
            Ok(meta) => meta,
            Err(error) => {
                warnings.push(format!("{}: {error}", entry.path().display()));
                continue;
            }
        };
        if is_reparse(&meta) {
            continue;
        }
        if meta.is_dir() {
            total += tree_size(&entry.path(), warnings);
        } else {
            total += meta.len();
        }
    }
    total
}

/// Rename aside, then delete, so a lock taken after the probe fails the rename
/// or can be moved back. Nested junctions are not walked by `remove_dir_all`.
fn delete_directory(root: &Path, name: &str) -> Result<(), String> {
    let source = vetted_child(root, name)?;
    let holding_name = format!(".xtask-delete-{}-{name}", std::process::id());
    validate_profile_name(&holding_name)?;
    let holding = root.join(&holding_name);
    if holding.exists() {
        return Err(format!("refusing to replace {}", holding.display()));
    }
    fs::rename(&source, &holding).map_err(|error| {
        format!(
            "cannot move {} (it may be in use): {error}",
            source.display()
        )
    })?;
    if let Err(error) = fs::remove_dir_all(&holding) {
        if let Err(restore) = fs::rename(&holding, &source) {
            return Err(format!(
                "stopped deleting {name}: {error}; restore {} manually: {restore}",
                holding.display()
            ));
        }
        return Err(format!(
            "stopped deleting {name} because it is in use: {error}"
        ));
    }
    Ok(())
}

fn read_children(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut children = Vec::new();
    let entries =
        fs::read_dir(dir).map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(format!(
                "target entry is not valid Unicode: {}",
                entry.path().display()
            ));
        };
        children.push((name.to_owned(), entry.path()));
    }
    Ok(children)
}

fn file_in_use(path: &Path) -> io::Result<bool> {
    #[cfg(windows)]
    {
        exclusive_open_busy(path)
    }
    #[cfg(not(windows))]
    {
        let file = fs::File::open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(false),
            Err(fs::TryLockError::WouldBlock) => Ok(true),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }
}

#[cfg(windows)]
fn exclusive_open_busy(path: &Path) -> io::Result<bool> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ: u32 = 0x8000_0000;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    options.access_mode(GENERIC_READ);
    options.share_mode(0);
    match options.open(path) {
        Ok(file) => {
            drop(file);
            Ok(false)
        }
        Err(error) if matches!(error.raw_os_error(), Some(5 | 32 | 33)) => Ok(true),
        Err(error) => Err(error),
    }
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn format_bytes(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * 1024 * 1024;
    if bytes >= GIB {
        format_scaled(bytes, GIB, "GiB")
    } else if bytes >= MIB {
        format_scaled(bytes, MIB, "MiB")
    } else if bytes >= KIB {
        format_scaled(bytes, KIB, "KiB")
    } else {
        format!("{bytes} B")
    }
}

fn format_scaled(bytes: u64, unit: u64, suffix: &str) -> String {
    let tenths = bytes.saturating_mul(10).saturating_add(unit / 2) / unit;
    format!("{}.{} {suffix}", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link_dir(target: &Path, link: &Path) -> bool {
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_dir(target, link).is_ok() {
                true
            } else {
                // mklink interprets forward slashes in paths as switches.
                let link = link.components().collect::<PathBuf>();
                let target = target.components().collect::<PathBuf>();
                std::process::Command::new("cmd")
                    .args(["/c", "mklink", "/J"])
                    .arg(link)
                    .arg(target)
                    .status()
                    .is_ok_and(|status| status.success())
            }
        }
        #[cfg(not(windows))]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
    }

    fn scratch(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("otb-target-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&path).expect("scratch");
        path
    }

    fn write_file(path: &Path, bytes: usize) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, vec![1_u8; bytes]).expect("write");
    }

    #[test]
    fn directory_sizes_preserve_results_and_warnings_across_workers() {
        let root = scratch("parallel-sizes");
        write_file(&root.join("first/nested/file"), 11);
        write_file(&root.join("second/file"), 7);
        let directories = vec![
            (0, root.join("first")),
            (1, root.join("missing")),
            (2, root.join("second")),
        ];
        let serial = directory_sizes(&directories, 1).expect("serial scan");
        let parallel = directory_sizes(&directories, 4).expect("parallel scan");
        assert_eq!(serial, parallel);
        assert_eq!(parallel[0].1, 11);
        assert_eq!(parallel[2].1, 7);
        assert_eq!(parallel[1].2.len(), 1);
        fs::remove_dir_all(root).expect("remove scratch");
    }

    #[test]
    fn formats_binary_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1023), "1023 B");
        assert_eq!(format_bytes(1024), "1.0 KiB");
        assert_eq!(format_bytes(1536), "1.5 KiB");
        assert_eq!(format_bytes(1024 * 1024), "1.0 MiB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.0 GiB");
    }

    #[test]
    fn resolves_env_before_config_and_joins_relative_paths() {
        #[cfg(windows)]
        let paths = [r"D:\repo", r"D:\cwd", r"E:\cache"];
        #[cfg(not(windows))]
        let paths = ["/repo", "/cwd", "/cache"];
        let [repo, cwd, cache] = paths.map(Path::new);
        assert_eq!(resolve_target_dir(repo, cwd, None, Some(cache)), cache);
        assert_eq!(
            resolve_target_dir(
                repo,
                cwd,
                Some(cache.as_os_str()),
                Some(Path::new("artifacts/cargo"))
            ),
            cache
        );
        assert_eq!(
            resolve_target_dir(repo, cwd, Some(std::ffi::OsStr::new("local-target")), None),
            cwd.join("local-target")
        );
        assert_eq!(
            resolve_target_dir(repo, cwd, None, Some(Path::new("artifacts/cargo"))),
            repo.join("artifacts/cargo")
        );
        assert_eq!(
            resolve_target_dir(repo, cwd, None, None),
            repo.join("target")
        );
    }

    #[test]
    fn reads_target_dir_from_cargo_config() {
        let text = "[build]\ntarget-dir = \"artifacts/cargo\"\n";
        assert_eq!(
            parse_config_target_dir(text).expect("config"),
            Some("artifacts/cargo".to_owned())
        );
        assert_eq!(parse_config_target_dir("[build]\n").expect("empty"), None);
        assert!(parse_config_target_dir("[build]\ntarget-dir = 1\n").is_err());
    }

    #[test]
    fn status_sums_each_top_level_directory_and_skips_symlink_targets() {
        let root = scratch("size");
        write_file(&root.join("debug/nested/lib.rlib"), 2048);
        write_file(&root.join("debug/app.exe"), 100);
        write_file(&root.join("release/app.exe"), 50);
        write_file(&root.join("tmp/part"), 10);
        write_file(&root.join(".cargo-lock"), 4);
        let outside = scratch("outside");
        write_file(&outside.join("secret.bin"), 4096);
        assert!(
            link_dir(&outside, &root.join("escape")),
            "create a directory symlink or junction"
        );
        assert!(link_dir(&outside, &root.join("debug/nested/escape")));
        let status = scan_target(&root).expect("scan");
        let debug = status
            .entries
            .iter()
            .find(|entry| entry.name == "debug")
            .expect("debug");
        assert_eq!(debug.bytes, 2148);
        assert_eq!(debug.kind, Kind::Directory);
        assert_eq!(
            status
                .entries
                .iter()
                .find(|entry| entry.name == "release")
                .expect("release")
                .bytes,
            50
        );
        assert_eq!(
            status
                .entries
                .iter()
                .find(|entry| entry.name == ".cargo-lock")
                .expect("lock")
                .kind,
            Kind::File
        );
        let link = status
            .entries
            .iter()
            .find(|entry| entry.name == "escape")
            .expect("link");
        assert_eq!(link.kind, Kind::Symlink);
        assert_eq!(link.bytes, 0);
        assert_eq!(status.total, 2148 + 50 + 10 + 4);
        let rendered = render_status(&status);
        assert!(rendered.contains("debug"));
        assert!(rendered.contains("total"));
        assert!(!rendered.contains("secret.bin"));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn refuses_to_scan_a_target_symlink() {
        let base = scratch("scan-link");
        let outside = scratch("scan-link-outside");
        write_file(&outside.join("secret.bin"), 4096);
        let link = base.join("target");
        assert!(
            link_dir(&outside, &link),
            "create a directory symlink or junction"
        );
        let error = scan_target(&link).expect_err("scan must refuse the link");
        assert!(error.contains("refusing to follow"), "{error}");
        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn dry_run_keeps_every_directory() {
        let root = scratch("dry");
        write_file(&root.join("debug/a"), 3);
        write_file(&root.join("tmp/a"), 3);
        write_file(&root.join("flycheck0/a"), 3);
        let request = CleanRequest {
            profiles: Vec::new(),
            keep: Vec::new(),
            apply: false,
        };
        let report = clean_target(&root, &request, |_| Ok(None)).expect("plan");
        assert!(report.dry_run);
        assert_eq!(report.planned.len(), 2);
        assert_eq!(report.removed.len(), 0);
        assert!(root.join("tmp/a").is_file());
        assert!(root.join("flycheck0/a").is_file());
        assert!(root.join("debug/a").is_file());
        let text = render_clean(&report);
        assert!(text.contains("would remove tmp"));
        assert!(text.contains("would remove flycheck0"));
        assert!(text.contains("pass --yes to delete"));
        assert!(!text.contains("would remove debug"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn yes_removes_only_stale_profiles() {
        let root = scratch("yes");
        for name in [
            "debug",
            "release",
            "release-fast",
            "debugging",
            "x86_64-pc-windows-msvc",
            "tmp",
            "flycheck1",
        ] {
            write_file(&root.join(name).join("marker"), 2);
        }
        let request = CleanRequest {
            profiles: Vec::new(),
            keep: Vec::new(),
            apply: true,
        };
        let report = clean_target(&root, &request, |_| Ok(None)).expect("clean");
        assert!(!report.dry_run);
        assert!(root.join("debug/marker").is_file());
        assert!(root.join("release/marker").is_file());
        assert!(root.join("release-fast/marker").is_file());
        assert!(root.join("debugging/marker").is_file());
        assert!(root.join("x86_64-pc-windows-msvc/marker").is_file());
        assert!(!root.join("tmp").exists());
        assert!(!root.join("flycheck1").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn gc_dry_run_keeps_incremental_caches() {
        let root = scratch("gc-dry");
        write_file(&root.join("debug/incremental/session/marker"), 16);
        write_file(&root.join("debug/deps/lib.rlib"), 8);
        let report = gc_target(&root, false, |_| Ok(None)).expect("plan");
        assert!(report.dry_run);
        assert_eq!(report.planned.len(), 1);
        assert!(root.join("debug/incremental/session/marker").is_file());
        let text = render_gc(&report);
        assert!(text.contains("would remove"), "{text}");
        assert!(text.contains("incremental"), "{text}");
        assert!(text.contains("pass --yes"), "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn gc_removes_incremental_caches_but_keeps_dependencies() {
        let root = scratch("gc-yes");
        write_file(&root.join("debug/incremental/session/marker"), 16);
        write_file(&root.join("debug/deps/lib.rlib"), 8);
        write_file(&root.join("release/incremental/session/marker"), 16);
        write_file(
            &root.join("x86_64-pc-windows-msvc/debug/incremental/session/marker"),
            16,
        );
        write_file(&root.join("x86_64-pc-windows-msvc/debug/deps/lib.rlib"), 8);
        let report = gc_target(&root, true, |_| Ok(None)).expect("delete");
        assert!(!report.dry_run);
        assert!(!root.join("debug/incremental").exists());
        assert!(!root.join("release/incremental").exists());
        assert!(
            !root
                .join("x86_64-pc-windows-msvc/debug/incremental")
                .exists()
        );
        assert!(root.join("debug/deps/lib.rlib").is_file());
        assert!(
            root.join("x86_64-pc-windows-msvc/debug/deps/lib.rlib")
                .is_file()
        );
        assert_eq!(report.removed.len(), 3);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn gc_parse_accepts_only_dry_run_and_yes() {
        let gc = ["gc"].map(str::to_owned);
        assert_eq!(parse_args(&gc).expect("gc"), Parsed::Gc { apply: false });
        let yes = ["gc", "--yes"].map(str::to_owned);
        assert_eq!(
            parse_args(&yes).expect("gc --yes"),
            Parsed::Gc { apply: true }
        );
        assert!(
            parse_args(&["gc".to_owned(), "--profile".to_owned(), "debug".to_owned()]).is_err()
        );
        assert!(
            parse_args(&["gc".to_owned(), "--dry-run".to_owned(), "--yes".to_owned()]).is_err()
        );
    }

    #[test]
    fn keep_preserves_named_profiles_and_removes_the_rest() {
        let root = scratch("keep");
        write_file(&root.join("debug/a"), 1);
        write_file(&root.join("release/a"), 1);
        write_file(&root.join("tmp/a"), 1);
        let request = CleanRequest {
            profiles: Vec::new(),
            keep: vec!["debug".to_owned()],
            apply: true,
        };
        clean_target(&root, &request, |_| Ok(None)).expect("clean");
        assert!(root.join("debug/a").is_file());
        assert!(!root.join("release").exists());
        assert!(!root.join("tmp").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_profiles_are_removed_once() {
        let root = scratch("duplicates");
        write_file(&root.join("tmp/a"), 1);
        let args = ["clean", "--profile", "tmp", "--profile", "tmp", "--yes"].map(str::to_owned);
        let Parsed::Clean(request) = parse_args(&args).expect("args") else {
            panic!("clean request")
        };
        let report = clean_target(&root, &request, directory_in_use).expect("clean");
        assert_eq!(report.removed, ["tmp"]);
        assert!(!root.join("tmp").exists());
        fs::remove_dir(root).expect("remove scratch root");
    }

    #[cfg(windows)]
    #[test]
    fn keep_matches_case_insensitively_and_rejects_overlap() {
        let root = scratch("case");
        write_file(&root.join("debug/a"), 1);
        let mut request = CleanRequest {
            profiles: vec![],
            keep: vec!["Debug".into()],
            apply: true,
        };
        let report = clean_target(&root, &request, directory_in_use).expect("clean");
        assert_eq!(report.removed.len(), 0);
        request.profiles.push("debug".into());
        assert!(
            clean_target(&root, &request, directory_in_use)
                .expect_err("cleanup must abort")
                .contains("both --profile and --keep")
        );
        assert!(root.join("debug/a").is_file());
        fs::remove_dir_all(root).expect("remove scratch root");
    }

    #[test]
    fn held_build_locks_abort_before_deleting_any_profile() {
        let root = scratch("cargo-locks");
        write_file(&root.join("tmp/a"), 1);
        write_file(&root.join("flycheck0/a"), 1);
        let request = CleanRequest {
            profiles: vec![],
            keep: vec![],
            apply: true,
        };
        for relative in [
            ".cargo-lock",
            "debug/.cargo-lock",
            "debug/.cargo-build-lock",
            "triple/release/.cargo-artifact-lock",
        ] {
            let path = root.join(relative).components().collect::<PathBuf>();
            write_file(&path, 0);
            let file = fs::File::options()
                .read(true)
                .write(true)
                .open(&path)
                .expect("open Cargo lock");
            file.lock().expect("hold Cargo lock");
            let error = clean_target(&root, &request, |_| panic!("reached deletion probe"))
                .expect_err("cleanup must abort");
            assert!(error.contains(&path.display().to_string()), "{error}");
            assert!(root.join("tmp/a").exists());
            assert!(root.join("flycheck0/a").exists());
        }
        fs::remove_dir_all(root).expect("remove scratch root");
    }

    #[test]
    fn without_yes_a_named_profile_is_not_deleted() {
        let root = scratch("gate");
        write_file(&root.join("debug/a"), 1);
        let request = CleanRequest {
            profiles: vec!["debug".to_owned()],
            keep: Vec::new(),
            apply: false,
        };
        let report = clean_target(&root, &request, |_| Ok(None)).expect("plan");
        assert_eq!(report.planned.len(), 1);
        assert!(root.join("debug/a").is_file());
        let parsed = parse_args(&["clean".to_owned()]).expect("parse");
        assert_eq!(
            parsed,
            Parsed::Clean(CleanRequest {
                profiles: Vec::new(),
                keep: Vec::new(),
                apply: false,
            })
        );
        assert!(
            parse_args(&[
                "clean".to_owned(),
                "--dry-run".to_owned(),
                "--yes".to_owned()
            ])
            .is_err()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_path_traversal_without_deleting() {
        let root = scratch("traverse");
        write_file(&root.join("debug/keep"), 8);
        let outside = scratch("secret");
        write_file(&outside.join("keep"), 8);
        for name in [
            "..",
            r"..\..",
            "../debug",
            r"debug\..\..",
            "foo/bar",
            "",
            ".",
            "tmp ",
        ] {
            let request = CleanRequest {
                profiles: vec![name.to_owned()],
                keep: Vec::new(),
                apply: true,
            };
            let error = clean_target(&root, &request, |_| Ok(None)).expect_err(name);
            assert!(error.contains("invalid profile name"), "{name}: {error}");
            assert!(root.join("debug/keep").is_file(), "{name}");
            assert!(outside.join("keep").is_file(), "{name}");
        }
        let request = CleanRequest {
            profiles: vec!["missing".to_owned()],
            keep: Vec::new(),
            apply: true,
        };
        assert!(clean_target(&root, &request, |_| Ok(None)).is_err());
        assert!(root.join("debug/keep").is_file());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn skips_a_directory_the_probe_reports_as_locked() {
        let root = scratch("lock");
        write_file(&root.join("tmp/open"), 4);
        write_file(&root.join("flycheck0/open"), 4);
        let request = CleanRequest {
            profiles: Vec::new(),
            keep: Vec::new(),
            apply: true,
        };
        let report = clean_target(&root, &request, |path| {
            if path.file_name().and_then(|name| name.to_str()) == Some("tmp") {
                Ok(Some("in use: tmp".to_owned()))
            } else {
                Ok(None)
            }
        })
        .expect("clean");
        assert!(root.join("tmp/open").is_file());
        assert!(!root.join("flycheck0").exists());
        assert_eq!(report.skipped.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_to_delete_a_profile_symlink() {
        let root = scratch("symlink");
        let outside = scratch("linked");
        write_file(&outside.join("secret"), 12);
        assert!(
            link_dir(&outside, &root.join("tmp")),
            "create a directory symlink or junction"
        );
        let request = CleanRequest {
            profiles: vec!["tmp".to_owned()],
            keep: Vec::new(),
            apply: true,
        };
        let error = clean_target(&root, &request, |_| Ok(None)).expect_err("symlink");
        assert!(error.contains("refusing to follow"), "{error}");
        assert!(outside.join("secret").is_file());
        assert!(is_reparse(
            &fs::symlink_metadata(root.join("tmp")).expect("link")
        ));
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(windows)]
    #[test]
    fn detects_a_file_held_open_without_sharing() {
        let root = scratch("held");
        let file = root.join("tmp/held.bin");
        write_file(&file, 16);
        let mut options = fs::OpenOptions::new();
        options.read(true);
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
        let held = options.open(&file).expect("hold");
        let reason = directory_in_use(&root.join("tmp")).expect("probe");
        assert!(reason.is_some(), "{reason:?}");
        drop(held);
        assert!(directory_in_use(&root.join("tmp")).expect("free").is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn help_and_status_commands_parse() {
        assert_eq!(parse_args(&[]).expect("default"), Parsed::Status);
        assert_eq!(
            parse_args(&["status".to_owned()]).expect("status"),
            Parsed::Status
        );
        assert_eq!(
            parse_args(&["--help".to_owned()]).expect("help"),
            Parsed::Help
        );
        assert!(parse_args(&["clean".to_owned(), "--nope".to_owned()]).is_err());
        assert!(parse_args(&["status".to_owned(), "--yes".to_owned()]).is_err());
    }
}
