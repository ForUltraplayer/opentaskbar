//! Third-party `NOTICE` maintenance.
//!
//! `NOTICE` lists every third-party package in the resolved dependency graph
//! (the full `Cargo.lock` set, all targets and dev-dependencies included) with
//! the SPDX expression from its published Cargo metadata. That scope is
//! deliberately conservative: a crate compiled only for another target or for
//! tests is attributed too. Copyright lines are curated text carried over by
//! crate name; the generator never invents them.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::repo_root;

/// Entry separator in the shipped file (an em dash, not a hyphen).
const SEPARATOR: char = '\u{2014}';

/// Kept byte-for-byte in sync with the shipped file's preamble.
const HEADER: &str = "\
OpenTaskbar \u{2014} third-party notices
================================

OpenTaskbar itself is MIT licensed (see LICENSE). The components below
are distributed as part of the Rust dependency graph. Each component
remains under its own license; the SPDX expression shown is the one
declared in the component's published Cargo metadata.

Bundled font
------------
Inter (resources/fonts/Inter-*.ttf) \u{2014} SIL Open Font License 1.1.
Full text: resources/fonts/LICENSE.txt (also embedded in the app).

Rust dependencies (name version \u{2014} license)
------------------------------------------
";

#[derive(Clone, Debug, Eq, PartialEq)]
struct Entry {
    name: String,
    version: String,
    license: String,
    copyright: Vec<String>,
}

/// Regenerates `NOTICE` from `cargo metadata`, carrying curated copyright lines
/// over by crate name.
pub fn run() -> Result<String, String> {
    let root = repo_root();
    let previous = fs::read_to_string(root.join("NOTICE"))
        .map_err(|error| format!("cannot read NOTICE: {error}"))?;
    let mut copyright: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for entry in parse(&previous)? {
        let lines = copyright.entry(entry.name).or_default();
        for line in entry.copyright {
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
    }

    let mut entries = metadata_entries(&root)?;
    for entry in &mut entries {
        if let Some(lines) = copyright.get(&entry.name) {
            entry.copyright.clone_from(lines);
        }
    }
    sort_entries(&mut entries);
    for pair in entries.windows(2) {
        if pair[0].name == pair[1].name
            && pair[0].version == pair[1].version
            && pair[0].license != pair[1].license
        {
            return Err(format!(
                "{} {} resolves with two license expressions ({} and {}); \
                 fix the graph before regenerating NOTICE",
                pair[0].name, pair[0].version, pair[0].license, pair[1].license
            ));
        }
    }
    entries.dedup_by(|left, right| left.name == right.name && left.version == right.version);

    let rendered = render(&entries);
    fs::write(root.join("NOTICE"), rendered)
        .map_err(|error| format!("cannot write NOTICE: {error}"))?;
    Ok(format!(
        "NOTICE regenerated: {} third-party packages",
        entries.len()
    ))
}

/// Fails when `NOTICE` and `Cargo.lock` disagree on the package set.
pub(crate) fn check(root: &Path, errors: &mut Vec<String>) {
    let locked = match lock_entries(root) {
        Ok(locked) => locked,
        Err(error) => {
            errors.push(error);
            return;
        }
    };
    let text = match fs::read_to_string(root.join("NOTICE")) {
        Ok(text) => text,
        Err(error) => {
            errors.push(format!("NOTICE: cannot read: {error}"));
            return;
        }
    };
    let entries = match parse(&text) {
        Ok(entries) => entries,
        Err(error) => {
            errors.push(error);
            return;
        }
    };

    let mut listed = BTreeSet::new();
    for entry in &entries {
        if !listed.insert((entry.name.clone(), entry.version.clone())) {
            errors.push(format!(
                "NOTICE: {} {} is listed more than once",
                entry.name, entry.version
            ));
        }
    }
    for (name, version) in &locked {
        if !listed.contains(&(name.clone(), version.clone())) {
            errors.push(format!(
                "NOTICE: missing {name} {version} from Cargo.lock; run `cargo xtask notice`"
            ));
        }
    }
    for (name, version) in &listed {
        if !locked.contains(&(name.clone(), version.clone())) {
            errors.push(format!(
                "NOTICE: {name} {version} is no longer in Cargo.lock; run `cargo xtask notice`"
            ));
        }
    }
}

fn parse(text: &str) -> Result<Vec<Entry>, String> {
    let mut entries: Vec<Entry> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        if let Some(rest) = line.strip_prefix("- ") {
            let (name, rest) = rest
                .split_once(' ')
                .ok_or_else(|| format!("NOTICE:{number}: malformed dependency entry"))?;
            let (version, license) =
                rest.split_once(&format!(" {SEPARATOR} ")).ok_or_else(|| {
                    format!("NOTICE:{number}: expected `name version {SEPARATOR} license`")
                })?;
            entries.push(Entry {
                name: name.to_owned(),
                version: version.to_owned(),
                license: license.to_owned(),
                copyright: Vec::new(),
            });
        } else if let Some(note) = line.strip_prefix("    ") {
            let entry = entries
                .last_mut()
                .ok_or_else(|| format!("NOTICE:{number}: indented note before any entry"))?;
            entry.copyright.push(note.to_owned());
        }
    }
    Ok(entries)
}

/// Third-party packages only: path and workspace packages have no `source`
/// and are covered by the repository `LICENSE` instead.
fn metadata_entries(root: &Path) -> Result<Vec<Entry>, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--locked", "--format-version", "1"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot run cargo metadata: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("cannot parse cargo metadata: {error}"))?;
    let packages = metadata["packages"]
        .as_array()
        .ok_or("cargo metadata has no packages")?;
    let mut entries = Vec::new();
    for package in packages {
        if package["source"].is_null() {
            continue;
        }
        let name = package["name"]
            .as_str()
            .ok_or("cargo metadata package has no name")?;
        let version = package["version"]
            .as_str()
            .ok_or("cargo metadata package has no version")?;
        let license = package["license"]
            .as_str()
            .filter(|license| !license.is_empty())
            .ok_or_else(|| {
                format!("{name} {version} declares no SPDX license in its Cargo metadata")
            })?;
        entries.push(Entry {
            name: name.to_owned(),
            version: version.to_owned(),
            license: license.to_owned(),
            copyright: Vec::new(),
        });
    }
    Ok(entries)
}

fn lock_entries(root: &Path) -> Result<BTreeSet<(String, String)>, String> {
    let text = fs::read_to_string(root.join("Cargo.lock"))
        .map_err(|error| format!("NOTICE: cannot read Cargo.lock: {error}"))?;
    let lock: toml::Value = toml::from_str(&text)
        .map_err(|error| format!("NOTICE: cannot parse Cargo.lock: {error}"))?;
    let packages = lock
        .get("package")
        .and_then(toml::Value::as_array)
        .ok_or("NOTICE: Cargo.lock has no packages")?;
    packages
        .iter()
        .filter(|package| package.get("source").is_some())
        .map(|package| {
            let name = package
                .get("name")
                .and_then(toml::Value::as_str)
                .ok_or("NOTICE: Cargo.lock package has no name")?;
            let version = package
                .get("version")
                .and_then(toml::Value::as_str)
                .ok_or("NOTICE: Cargo.lock package has no version")?;
            Ok((name.to_owned(), version.to_owned()))
        })
        .collect()
}

fn render(entries: &[Entry]) -> String {
    let mut output = String::from(HEADER);
    for entry in entries {
        writeln!(
            output,
            "- {} {} {SEPARATOR} {}",
            entry.name, entry.version, entry.license
        )
        .expect("writing to a String cannot fail");
        for note in &entry.copyright {
            writeln!(output, "    {note}").expect("writing to a String cannot fail");
        }
    }
    output
}

fn sort_entries(entries: &mut [Entry]) {
    entries.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| compare_versions(&left.version, &right.version))
    });
}

/// Numeric-aware so `0.9.0` sorts before `0.10.0`.
fn compare_versions(left: &str, right: &str) -> Ordering {
    let mut left = left.split('.');
    let mut right = right.split('.');
    loop {
        match (left.next(), right.next()) {
            (Some(left), Some(right)) => {
                let order = match (leading_number(left), leading_number(right)) {
                    (Some(left), Some(right)) => left.cmp(&right),
                    _ => left.cmp(right),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

fn leading_number(part: &str) -> Option<u64> {
    part.chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_entries_and_their_notes() {
        let entries = parse(
            "header\n- a 1.0.0 \u{2014} MIT\n    Copyright (c) A\n- b 2.0.0 \u{2014} Apache-2.0\n",
        )
        .expect("valid notice");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "a");
        assert_eq!(entries[0].license, "MIT");
        assert_eq!(entries[0].copyright, vec!["Copyright (c) A".to_owned()]);
        assert_eq!(entries[1].copyright, Vec::<String>::new());
    }

    #[test]
    fn rejects_notes_without_an_entry() {
        assert!(parse("    Copyright (c) A\n").is_err());
    }

    #[test]
    fn renders_the_round_tripped_entries() {
        let entries = parse(&render(&[
            Entry {
                name: "a".to_owned(),
                version: "1.0.0".to_owned(),
                license: "MIT".to_owned(),
                copyright: vec!["Copyright (c) A".to_owned()],
            },
            Entry {
                name: "b".to_owned(),
                version: "2.0.0".to_owned(),
                license: "Apache-2.0".to_owned(),
                copyright: Vec::new(),
            },
        ]))
        .expect("valid notice");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].name, "b");
    }

    #[test]
    fn versions_sort_numerically() {
        assert_eq!(compare_versions("0.9.5", "0.10.5"), Ordering::Less);
        assert_eq!(compare_versions("0.10.5", "0.9.5"), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0", "1.0.0"), Ordering::Equal);
        assert_eq!(compare_versions("1.2.0", "1.10.0"), Ordering::Less);
    }
}
