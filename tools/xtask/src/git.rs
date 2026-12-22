//! Resolve Git once per invocation, even when Windows PATH is stale or incomplete.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const OVERRIDE: &str = "OPENTASKBAR_GIT";
const EXECUTABLE: &str = if cfg!(windows) { "git.exe" } else { "git" };

pub(crate) struct Git {
    path: PathBuf,
    version: String,
}

impl Git {
    fn probe(path: PathBuf) -> Result<Self, String> {
        if !path.is_absolute() || !path.is_file() {
            return Err(format!(
                "not an absolute executable path: {}",
                path.display()
            ));
        }
        let output = Command::new(&path)
            .arg("--version")
            .output()
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !output.status.success() || !version.starts_with("git version ") {
            return Err(format!("{} did not report a Git version", path.display()));
        }
        Ok(Self { path, version })
    }

    pub(crate) fn description(&self) -> String {
        format!("{} ({})", self.version, self.path.display())
    }

    pub(crate) fn run_bytes(&self, root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
        let output = Command::new(&self.path)
            .args(args)
            .current_dir(root)
            .output()
            .map_err(|error| format!("{}: {error}", self.path.display()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Git {} failed ({}): {}",
                args.join(" "),
                output.status,
                stderr.trim()
            ));
        }
        Ok(output.stdout)
    }

    fn run(&self, root: &Path, args: &[&str]) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.run_bytes(root, args)?)
            .trim()
            .to_owned())
    }
}

fn path_candidates() -> Vec<PathBuf> {
    env::var_os("PATH")
        .map(|paths| {
            env::split_paths(&paths)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(EXECUTABLE))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(windows)]
fn add_installation(candidates: &mut Vec<PathBuf>, root: &Path) {
    if root.is_absolute() {
        candidates.push(root.join("cmd/git.exe"));
        candidates.push(root.join("bin/git.exe"));
    }
}

#[cfg(windows)]
fn windows_candidates() -> Vec<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    };

    let mut candidates = Vec::new();
    // Git for Windows registers InstallPath in HKCU or HKLM. Inspect both
    // registry views, including 32-bit Git on 64-bit Windows.
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let key = RegKey::predef(hive);
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            if let Ok(install) =
                key.open_subkey_with_flags(r"SOFTWARE\GitForWindows", KEY_READ | view)
                && let Ok(path) = install.get_value::<String, _>("InstallPath")
            {
                add_installation(&mut candidates, Path::new(&path));
            }
            if let Ok(app) = key.open_subkey_with_flags(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\git.exe",
                KEY_READ | view,
            ) && let Ok(path) = app.get_value::<String, _>("")
            {
                candidates.push(PathBuf::from(path.trim_matches('"')));
            }
        }
    }

    // Portable/unregistered installations and shells started before installation.
    for variable in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = env::var_os(variable) {
            add_installation(&mut candidates, &PathBuf::from(root).join("Git"));
        }
    }
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        add_installation(&mut candidates, &local.join("Programs/Git"));
        add_installation(&mut candidates, &local.join("Git"));

        // GitHub Desktop ships its own Git in versioned app directories.
        if let Ok(entries) = std::fs::read_dir(local.join("GitHubDesktop")) {
            let mut versions = entries
                .flatten()
                .filter_map(|entry| {
                    let name = entry.file_name();
                    let name = name.to_str()?.strip_prefix("app-")?;
                    let version = name
                        .split('.')
                        .map(str::parse::<u32>)
                        .collect::<Result<Vec<_>, _>>()
                        .ok()?;
                    Some((version, entry.path()))
                })
                .collect::<Vec<_>>();
            versions.sort_unstable();
            for (_, path) in versions.into_iter().rev() {
                add_installation(&mut candidates, &path.join("resources/app/git"));
            }
        }
    }
    if let Some(home) = env::var_os("USERPROFILE") {
        add_installation(
            &mut candidates,
            &PathBuf::from(home).join("scoop/apps/git/current"),
        );
    }
    if let Some(scoop) = env::var_os("SCOOP") {
        add_installation(
            &mut candidates,
            &PathBuf::from(scoop).join("apps/git/current"),
        );
    }
    if let Some(scoop) = env::var_os("SCOOP_GLOBAL") {
        add_installation(
            &mut candidates,
            &PathBuf::from(scoop).join("apps/git/current"),
        );
    }
    if let Some(chocolatey) = env::var_os("ChocolateyInstall") {
        candidates.push(PathBuf::from(chocolatey).join("bin/git.exe"));
    }
    candidates
}

fn select(
    override_path: Option<PathBuf>,
    candidates: Vec<PathBuf>,
    mut probe: impl FnMut(PathBuf) -> Result<Git, String>,
) -> Result<Git, String> {
    if let Some(path) = override_path {
        return probe(path).map_err(|error| format!("invalid {OVERRIDE}: {error}"));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut last_error = None;
    for path in candidates {
        if path.is_absolute() && seen.insert(path.clone()) && path.is_file() {
            match probe(path) {
                Ok(git) => return Ok(git),
                Err(error) => last_error = Some(error),
            }
        }
    }
    let detail = last_error.map_or_else(String::new, |error| format!(" Last error: {error}."));
    Err(format!(
        "Git executable not found in PATH or known installation locations.{detail} \
         Set {OVERRIDE} to the absolute path of git{} and retry.",
        if cfg!(windows) { ".exe" } else { "" }
    ))
}

fn discover() -> Result<Git, String> {
    let override_path = env::var_os(OVERRIDE).map(PathBuf::from);
    let mut candidates = path_candidates();
    #[cfg(windows)]
    candidates.extend(windows_candidates());
    #[cfg(not(windows))]
    candidates.extend([
        PathBuf::from("/usr/bin/git"),
        PathBuf::from("/usr/local/bin/git"),
    ]);
    select(override_path, candidates, Git::probe)
}

pub(crate) fn resolve() -> Result<&'static Git, String> {
    static GIT: OnceLock<Result<Git, String>> = OnceLock::new();
    GIT.get_or_init(discover).as_ref().map_err(Clone::clone)
}

pub(crate) fn run(root: &Path, args: &[&str]) -> Result<String, String> {
    resolve()?.run(root, args)
}

pub(crate) fn head(root: &Path) -> Result<String, String> {
    let sha = run(root, &["rev-parse", "HEAD"])?;
    parse_sha(&sha)
}

fn parse_sha(sha: &str) -> Result<String, String> {
    if sha.len() != 40 || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("invalid Git commit SHA".to_owned());
    }
    Ok(sha.to_ascii_lowercase())
}

fn parse_clean_head(status: &str) -> Result<String, String> {
    let mut sha = None;
    for line in status.lines() {
        if let Some(oid) = line.strip_prefix("# branch.oid ") {
            if sha.is_some() {
                return Err("duplicate Git commit SHA".to_owned());
            }
            sha = Some(parse_sha(oid)?);
        } else if !line.starts_with("# ") {
            return Err("release production requires a clean Git checkout".to_owned());
        }
    }
    sha.ok_or_else(|| "missing Git commit SHA".to_owned())
}

pub(crate) fn clean_head(root: &Path) -> Result<String, String> {
    // The porcelain header and worktree records describe the same status query.
    let status = run(
        root,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "--no-renames",
            "--untracked-files=normal",
        ],
    )?;
    parse_clean_head(&status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_head_requires_a_valid_commit_and_no_worktree_changes() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let status = format!("# branch.oid {sha}\n# branch.head (detached)");
        assert_eq!(parse_clean_head(&status).as_deref(), Ok(sha));
        for record in [
            "1 .M tracked",
            "2 R. renamed",
            "u UU conflict",
            "? new-file",
        ] {
            assert!(parse_clean_head(&format!("{status}\n{record}")).is_err());
        }
        assert!(parse_clean_head("# branch.oid (initial)\n# branch.head master").is_err());
        assert!(parse_clean_head("# branch.head master").is_err());
        assert!(parse_clean_head(&format!("{status}\n# branch.oid {sha}")).is_err());
    }

    #[test]
    fn explicit_override_is_authoritative() {
        let path = PathBuf::from("missing-custom-git");
        let result = select(Some(path.clone()), Vec::new(), |candidate| {
            assert_eq!(candidate, path);
            Err("not found".to_owned())
        });
        assert_eq!(
            result.err().as_deref(),
            Some("invalid OPENTASKBAR_GIT: not found")
        );
    }

    #[test]
    fn skips_relative_missing_and_duplicate_candidates() {
        // Use real files but mock the executable probe: no Git install, PATH
        // mutation, registry writes or subprocesses needed for this test.
        let exe = env::current_exe().expect("test executable");
        let other = exe.parent().expect("test directory").join("missing-git");
        let mut visits = 0;
        let result = select(
            None,
            vec![PathBuf::from("git.exe"), other, exe.clone(), exe.clone()],
            |candidate| {
                assert_eq!(candidate, exe);
                visits += 1;
                Err("invalid version".to_owned())
            },
        );
        assert_eq!(visits, 1);
        assert!(
            result
                .err()
                .is_some_and(|error| error.contains("invalid version"))
        );
    }

    #[test]
    fn falls_back_after_an_unusable_git() {
        let first = crate::repo_root().join("Cargo.toml");
        let second = env::current_exe().expect("test executable");
        let git = select(None, vec![first.clone(), second.clone()], |path| {
            if path == first {
                return Err("unusable executable".to_owned());
            }
            Ok(Git {
                path,
                version: "git version test".to_owned(),
            })
        })
        .expect("fallback executable");
        assert_eq!(git.path, second);
    }

    #[cfg(windows)]
    #[test]
    fn finds_installed_git_without_path_on_github_runner() {
        if env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let git = select(None, windows_candidates(), Git::probe)
            .expect("Windows runner Git installation outside PATH");
        let sha = git
            .run(&crate::repo_root(), &["rev-parse", "HEAD"])
            .expect("Git HEAD using the resolved executable");
        assert_eq!(sha.len(), 40);
    }
}
