//! winget/Scoop manifest gate: every package-manager hash must come from the
//! release checksums.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{repo_path, version};

pub(crate) const WINGET_SCHEMA_VERSION: &str = "1.10.0";

pub(crate) fn winget_schema_header(kind: &str) -> String {
    format!(
        "# yaml-language-server: $schema=https://aka.ms/winget-manifest.{kind}.{WINGET_SCHEMA_VERSION}.schema.json"
    )
}

fn read_lines(path: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    Ok(text.lines().map(str::to_owned).collect())
}

fn values(lines: &[String], prefix: &str) -> Vec<String> {
    lines
        .iter()
        .filter_map(|line| line.strip_prefix(prefix).map(str::trim))
        .map(str::to_owned)
        .collect()
}

fn contains_line(lines: &[String], line: &str) -> bool {
    lines.iter().any(|candidate| candidate == line)
}

fn checksums(directory: &Path) -> Result<BTreeMap<String, String>, String> {
    let path = directory.join("checksums.txt");
    let lines = read_lines(&path)?;
    let mut map = BTreeMap::new();
    for line in lines {
        let Some((hash, asset)) = line.split_once(" *") else {
            return Err(format!("malformed checksum row: {line}"));
        };
        let valid_hash = hash.len() == 64
            && hash
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !valid_hash
            || asset.is_empty()
            || asset.contains(['/', '\\', ':'])
            || map.insert(asset.to_owned(), hash.to_owned()).is_some()
        {
            return Err(format!("invalid or duplicate checksum row: {line}"));
        }
    }
    Ok(map)
}

fn asset_name(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or(url)
}

fn get_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

pub fn run(tag: Option<String>, output_dir: Option<String>) -> Result<String, Vec<String>> {
    let Some(tag) = tag else {
        return Err(vec!["No release tag supplied (pass --tag TAG).".to_owned()]);
    };
    let Some((version, _)) = version::parse_tag(&tag) else {
        return Err(vec![format!(
            "Tag must look like v0.3.5-0123abcd or v0.3.5-stable (legacy dev/dev.N accepted) (got: {tag})."
        )]);
    };
    let directory: PathBuf = output_dir.map_or_else(
        || crate::repo_root().join("artifacts/release"),
        |value| repo_path(&value),
    );

    let installer_path = directory.join(crate::release::WINGET_INSTALLER_FILE);
    let default_path = directory.join(crate::release::WINGET_DEFAULT_FILE);
    let version_path = directory.join(crate::release::WINGET_VERSION_FILE);
    let scoop_path = directory.join(crate::release::SCOOP_FILE);
    for path in [&installer_path, &default_path, &version_path, &scoop_path] {
        if !path.is_file() {
            return Err(vec![format!("Manifest is missing: {}", path.display())]);
        }
    }

    let hashes = match checksums(&directory) {
        Ok(hashes) => hashes,
        Err(error) => return Err(vec![error]),
    };
    let installer_lines = match read_lines(&installer_path) {
        Ok(lines) => lines,
        Err(error) => return Err(vec![error]),
    };
    let default_lines = match read_lines(&default_path) {
        Ok(lines) => lines,
        Err(error) => return Err(vec![error]),
    };
    let version_lines = match read_lines(&version_path) {
        Ok(lines) => lines,
        Err(error) => return Err(vec![error]),
    };
    let scoop_text = match fs::read_to_string(&scoop_path) {
        Ok(text) => text,
        Err(error) => {
            return Err(vec![format!(
                "Cannot read {}: {error}",
                scoop_path.display()
            )]);
        }
    };
    let scoop: Value = match serde_json::from_str(&scoop_text) {
        Ok(value) => value,
        Err(error) => {
            return Err(vec![format!(
                "Invalid JSON in {}: {error}",
                scoop_path.display()
            )]);
        }
    };

    let mut failures = Vec::new();
    for (lines, kind) in [
        (&installer_lines, "installer"),
        (&default_lines, "defaultLocale"),
        (&version_lines, "version"),
    ] {
        if lines.first() != Some(&winget_schema_header(kind)) {
            failures.push(format!(
                "winget {kind} has a missing or incorrect schema header."
            ));
        }
    }
    let single = |lines: &[String], prefix: &str, expected: &str, message: &str| {
        let found = values(lines, prefix);
        if found.len() != 1 || found[0] != expected {
            Some(format!("{message} (expected {expected})"))
        } else {
            None
        }
    };
    if let Some(error) = single(
        &installer_lines,
        "PackageIdentifier:",
        "OpenTaskbar.OpenTaskbar",
        "winget PackageIdentifier must be OpenTaskbar.OpenTaskbar.",
    ) {
        failures.push(error);
    }
    if let Some(error) = single(
        &installer_lines,
        "PackageVersion:",
        version,
        "winget PackageVersion must match the release.",
    ) {
        failures.push(error);
    }
    if let Some(error) = single(
        &installer_lines,
        "ManifestVersion:",
        WINGET_SCHEMA_VERSION,
        "winget ManifestVersion must be 1.10.0.",
    ) {
        failures.push(error);
    }
    if !contains_line(&default_lines, "ManifestType: defaultLocale") {
        failures
            .push("winget default manifest must declare ManifestType defaultLocale.".to_owned());
    }
    let package_version = format!("PackageVersion: {version}");
    for (lines, kind, extra) in [
        (&version_lines, "version", "DefaultLocale: en-US"),
        (&default_lines, "defaultLocale", "PackageLocale: en-US"),
    ] {
        for required in [
            "PackageIdentifier: OpenTaskbar.OpenTaskbar",
            package_version.as_str(),
            &format!("ManifestType: {kind}"),
            &format!("ManifestVersion: {WINGET_SCHEMA_VERSION}"),
            extra,
        ] {
            if !contains_line(lines, required) {
                failures.push(format!("winget {kind} must declare {required:?}."));
            }
        }
    }
    if !contains_line(&default_lines, "Publisher: alztrk") {
        failures.push("winget default locale must declare Publisher: alztrk.".to_owned());
    }
    if values(&installer_lines, "- Architecture:").join(",") != "x64,x86" {
        failures.push("winget must declare x64 and x86 installers.".to_owned());
    }

    let urls = values(&installer_lines, "  InstallerUrl:");
    let sha_lines = values(&installer_lines, "  InstallerSha256:");
    if urls.len() != 2 || sha_lines.len() != 2 {
        failures.push("winget must have one URL and hash per architecture.".to_owned());
    }
    for ((url, hash), arch) in urls.iter().zip(sha_lines.iter()).zip(["x64", "x86"]) {
        let asset = asset_name(url);
        if url
            != &format!(
                "https://github.com/alztrk/opentaskbar/releases/download/{tag}/{}",
                crate::release::msi_name(arch)
            )
        {
            failures.push(format!(
                "winget installer URL must point at the {tag} release: {asset}"
            ));
        }
        if hashes.get(asset) != Some(hash) {
            failures.push(format!("winget hash mismatch for {asset}."));
        }
    }

    if get_str(&scoop, "version") != Some(version) {
        failures.push(format!("Scoop version must be {version}."));
    }
    if get_str(&scoop, "bin") != Some("OpenTaskBar.exe") {
        failures.push("Scoop bin must be OpenTaskBar.exe.".to_owned());
    }
    let shortcuts_ok = scoop
        .get("shortcuts")
        .and_then(Value::as_array)
        .is_some_and(|entries| {
            entries
                .iter()
                .any(|entry| entry.get(0).and_then(Value::as_str) == Some("OpenTaskBar.exe"))
        });
    if !shortcuts_ok {
        failures.push("Scoop must create an OpenTaskbar shortcut.".to_owned());
    }
    let architectures = scoop.get("architecture");
    for (key, arch) in [("64bit", "x64"), ("32bit", "x86")] {
        let Some(block) = architectures.and_then(|value| value.get(key)) else {
            failures.push(format!("Scoop is missing the {key} architecture."));
            continue;
        };
        let Some(url) = get_str(block, "url") else {
            failures.push(format!("Scoop {key} is missing its URL."));
            continue;
        };
        let asset = asset_name(url);
        if url
            != format!(
                "https://github.com/alztrk/opentaskbar/releases/download/{tag}/{}",
                crate::release::zip_name(arch)
            )
        {
            failures.push(format!(
                "Scoop URL must point at the {tag} release: {asset}"
            ));
        }
        if !hashes.contains_key(asset)
            || get_str(block, "hash") != hashes.get(asset).map(String::as_str)
        {
            failures.push(format!("Scoop hash mismatch for {asset}."));
        }
    }

    if !failures.is_empty() {
        return Err(failures);
    }
    Ok(format!(
        "Package-manager manifests OK for {tag} (winget x64/x86 + Scoop 64bit/32bit)."
    ))
}
