//! Focused host checks for working-tree Rust changes. Cargo owns compilation freshness.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use serde_json::Value;

struct Member {
    directory: String,
    dependencies: BTreeSet<String>,
}

type Members = BTreeMap<String, Member>;

fn cargo() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

fn members(root: &Path) -> Result<Members, String> {
    let output = Command::new(cargo())
        .current_dir(root)
        .args([
            "metadata",
            "--no-deps",
            "--locked",
            "--offline",
            "--format-version",
            "1",
        ])
        .output()
        .map_err(|error| format!("Cargo metadata: {error}"))?;
    if !output.status.success() {
        return Err(format!("Cargo metadata failed ({})", output.status));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Invalid Cargo metadata: {error}"))?;
    let ids = metadata["workspace_members"]
        .as_array()
        .ok_or("Cargo metadata has no workspace members")?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or("Cargo metadata has no packages")?;
    let mut result = Members::new();
    for id in ids {
        let package = packages
            .iter()
            .find(|package| package["id"] == *id)
            .ok_or("Workspace package is missing from Cargo metadata")?;
        let name = package["name"].as_str().ok_or("Package name is missing")?;
        let manifest = Path::new(
            package["manifest_path"]
                .as_str()
                .ok_or("Manifest path is missing")?,
        );
        let directory = manifest
            .parent()
            .and_then(|path| path.strip_prefix(root).ok())
            .and_then(Path::to_str)
            .ok_or("Workspace package is outside the repository")?
            .replace('\\', "/");
        let dependencies = package["dependencies"]
            .as_array()
            .ok_or("Package dependencies are missing")?
            .iter()
            .map(|dependency| {
                dependency["name"]
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| "Dependency name is missing".to_owned())
            })
            .collect::<Result<_, _>>()?;
        if result
            .insert(
                name.to_owned(),
                Member {
                    directory,
                    dependencies,
                },
            )
            .is_some()
        {
            return Err("Duplicate workspace package name".to_owned());
        }
    }
    if result.is_empty() {
        return Err("Workspace has no packages".to_owned());
    }
    Ok(result)
}

fn paths(bytes: &[u8]) -> Result<Vec<&str>, String> {
    if !bytes.is_empty() && !bytes.ends_with(&[0]) {
        return Err("Git returned an incomplete path list".to_owned());
    }
    bytes
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| {
            std::str::from_utf8(path).map_err(|_| "Git returned a non-UTF-8 path".to_owned())
        })
        .collect()
}

fn affected(members: &Members, paths: &[&str]) -> Option<BTreeSet<String>> {
    if paths.is_empty() {
        return None;
    }
    let mut selected = BTreeSet::new();
    for path in paths {
        if !path.starts_with("crates/")
            || !Path::new(path)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
            || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return None;
        }
        let (name, _) = members.iter().find(|(_, member)| {
            path.strip_prefix(&member.directory)
                .is_some_and(|rest| rest.starts_with("/src/"))
        })?;
        selected.insert(name.clone());
    }
    loop {
        let dependents: Vec<_> = members
            .iter()
            .filter(|(name, member)| {
                !selected.contains(*name)
                    && member.dependencies.iter().any(|dep| selected.contains(dep))
            })
            .map(|(name, _)| name.clone())
            .collect();
        if dependents.is_empty() {
            break;
        }
        selected.extend(dependents);
    }
    // The xtask test targets also include application source text directly.
    if members.contains_key("opentaskbar-xtask") {
        selected.insert("opentaskbar-xtask".to_owned());
    }
    Some(selected)
}

fn selection(root: &Path) -> Result<Option<BTreeSet<String>>, String> {
    let git = crate::git::resolve()?;
    let index = git.run_bytes(root, &["ls-files", "-v", "-z", "--"])?;
    if !index.is_empty()
        && (!index.ends_with(&[0])
            || index
                .split(|byte| *byte == 0)
                .filter(|entry| !entry.is_empty())
                .any(|entry| !entry.starts_with(b"H ")))
    {
        // Sparse or assume-unchanged entries can hide working-tree changes.
        return Ok(None);
    }
    let tracked = git.run_bytes(
        root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            "HEAD",
            "--",
        ],
    )?;
    let untracked = git.run_bytes(
        root,
        &["ls-files", "--others", "--exclude-standard", "-z", "--"],
    )?;
    let ignored = git.run_bytes(
        root,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
            "--",
            "crates",
        ],
    )?;
    if !ignored.is_empty() {
        return Ok(None);
    }
    let mut changed = paths(&tracked)?;
    changed.extend(paths(&untracked)?);
    if changed.is_empty() {
        return Ok(None);
    }
    Ok(affected(&members(root)?, &changed))
}

pub(crate) fn run() -> Result<(), String> {
    let root = crate::repo_root();
    let selected = match selection(&root) {
        Ok(selected) => selected,
        Err(error) => {
            eprintln!("Focused selection unavailable: {error}. Checking the workspace.");
            None
        }
    };
    let mut command = Command::new(cargo());
    command
        .current_dir(root)
        .args(["check", "--locked", "--all-targets"]);
    if let Some(packages) = selected {
        println!(
            "Checking affected packages {}",
            packages.iter().cloned().collect::<Vec<_>>().join(", ")
        );
        for package in packages {
            command.args(["-p", &package]);
        }
    } else {
        println!("Checking the full workspace");
        command.arg("--workspace");
    }
    let status = command
        .status()
        .map_err(|error| format!("Cargo check: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("Cargo check failed ({status})"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Members {
        [
            ("core", "crates/core", vec![]),
            ("ui", "crates/ui", vec!["core"]),
            ("app", "crates/app", vec!["ui"]),
            ("other", "crates/other", vec![]),
            ("opentaskbar-xtask", "tools/xtask", vec![]),
        ]
        .into_iter()
        .map(|(name, directory, dependencies)| {
            (
                name.to_owned(),
                Member {
                    directory: directory.to_owned(),
                    dependencies: dependencies.into_iter().map(str::to_owned).collect(),
                },
            )
        })
        .collect()
    }

    #[test]
    fn selects_transitive_dependents_and_source_contract_tests() {
        let selected = affected(&fixture(), &["crates/core/src/nested/lib.rs"]).expect("selection");
        assert_eq!(
            selected,
            ["app", "core", "opentaskbar-xtask", "ui"]
                .map(str::to_owned)
                .into()
        );
        let selected = affected(&fixture(), &["crates/other/src/lib.rs"]).expect("selection");
        assert_eq!(
            selected,
            ["opentaskbar-xtask", "other"].map(str::to_owned).into()
        );
    }

    #[test]
    fn selects_dependents_from_the_workspace_manifest() {
        let members = members(&crate::repo_root()).expect("workspace metadata");
        let selected =
            affected(&members, &["crates/opentaskbar-design/src/lib.rs"]).expect("selection");
        assert!(selected.contains("opentaskbar-design"));
        assert!(selected.contains("opentaskbar-app"));
        assert!(selected.contains("opentaskbar-xtask"));
        assert!(!selected.contains("opentaskbar-platform"));
    }

    #[test]
    fn falls_back_for_unknown_or_non_source_inputs() {
        for path in [
            "Cargo.lock",
            "crates/core/Cargo.toml",
            "crates/core/build.rs",
            "crates/core/assets/icon.png",
            "tools/xtask/src/main.rs",
            "crates/core/src/../lib.rs",
            "crates/missing/src/lib.rs",
        ] {
            assert!(
                affected(&fixture(), &["crates/core/src/lib.rs", path]).is_none(),
                "{path}"
            );
        }
        assert!(affected(&fixture(), &[]).is_none());
        assert_eq!(paths(b"a b\0c\0").expect("paths"), ["a b", "c"]);
        assert!(paths(b"unterminated").is_err());
        assert!(paths(&[0xff, 0]).is_err());
    }
}
