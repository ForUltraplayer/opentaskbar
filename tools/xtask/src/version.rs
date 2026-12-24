//! Release version gate: tag <-> Cargo workspace version -> generated MSIX identity.
//! The MSIX source manifest's Version is a packaging placeholder; store.rs injects
//! the version derived from the release tag when staging the package.

use std::fs;

use crate::repo_root;

pub(crate) fn parse_tag(tag: &str) -> Option<(&str, &str)> {
    let rest = tag.strip_prefix('v')?;
    let (base, channel) = rest.split_once('-')?;
    let numeric = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let parts: Vec<&str> = base.split('.').collect();
    if parts.len() != 3 || !parts.iter().all(|part| numeric(part)) {
        return None;
    }
    let channel_ok = if channel == "stable" || is_commit_suffix(channel) {
        true
    } else {
        channel.strip_prefix("dev").is_some_and(|suffix| {
            suffix.is_empty() || suffix.strip_prefix('.').is_some_and(numeric)
        })
    };
    channel_ok.then_some((base, channel))
}

pub(crate) fn is_commit_suffix(suffix: &str) -> bool {
    suffix.len() == 8
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn head_commit() -> Result<String, String> {
    crate::git::head(&repo_root())
}

pub(crate) fn tag_for_workspace(version: &str, commit: &str) -> Result<String, String> {
    let tag = format!("v{version}");
    let (base, channel) = parse_tag(&tag).ok_or("invalid workspace version")?;
    if channel == "stable" {
        return Ok(tag);
    }
    let short = commit
        .get(..8)
        .filter(|suffix| is_commit_suffix(suffix))
        .ok_or("invalid Git commit SHA")?;
    Ok(format!("v{base}-{short}"))
}

fn cargo_workspace_version(text: &str) -> Option<String> {
    let table = text.parse::<toml::Table>().ok()?;
    table
        .get("workspace")?
        .get("package")?
        .get("version")?
        .as_str()
        .map(str::to_owned)
}

fn msix_identity_version(text: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.root_element();
    let identity = if root.has_tag_name("Identity") {
        root
    } else {
        root.children().find(|node| node.has_tag_name("Identity"))?
    };
    identity.attribute("Version").map(str::to_owned)
}

fn read(path: &std::path::Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))
}

pub fn run(tag_override: Option<&str>) -> Result<String, Vec<String>> {
    let tag = tag_override
        .map(str::to_owned)
        .or_else(|| std::env::var("GITHUB_REF_NAME").ok())
        .or_else(|| std::env::var("RELEASE_TAG").ok())
        .ok_or_else(|| {
            vec!["No release tag supplied (--tag, GITHUB_REF_NAME or RELEASE_TAG).".to_owned()]
        })?;
    let Some((base, channel)) = parse_tag(&tag) else {
        return Err(vec![format!(
            "Tag must look like v0.3.5-0123abcd or v0.3.5-stable (legacy dev/dev.N accepted) (got: {tag})."
        )]);
    };

    let root = repo_root();
    let cargo_path = root.join("Cargo.toml");
    let msix_path = root.join("packaging/msix/AppxManifest.Rust.xml");
    let mut failures = Vec::new();
    let cargo_text = match read(&cargo_path) {
        Ok(text) => text,
        Err(error) => return Err(vec![error]),
    };
    let msix_text = match read(&msix_path) {
        Ok(text) => text,
        Err(error) => return Err(vec![error]),
    };
    let cargo_version =
        cargo_workspace_version(&cargo_text).unwrap_or_else(|| "<missing>".to_owned());
    let msix_source_version =
        msix_identity_version(&msix_text).unwrap_or_else(|| "<missing>".to_owned());

    let expected_cargo = format!("{base}-{channel}");
    let expected_msix = format!("{base}.0");
    let cargo_tag = format!("v{cargo_version}");
    let compatible = parse_tag(&cargo_tag).is_some_and(|(cargo_base, cargo_channel)| {
        cargo_base == base && (cargo_channel == "stable") == (channel == "stable")
    });
    if !compatible {
        failures.push(format!(
            "Tag version {expected_cargo} does not match Cargo workspace version {cargo_version}."
        ));
    }
    if is_commit_suffix(channel) {
        match head_commit() {
            Ok(commit) if commit.starts_with(channel) => {}
            Ok(_) => failures.push("Release tag does not match Git HEAD".to_owned()),
            Err(error) => failures.push(error),
        }
    }
    if msix_source_version == "<missing>" {
        failures
            .push("Rust MSIX source manifest has no valid Identity Version attribute.".to_owned());
    }
    if !failures.is_empty() {
        return Err(failures);
    }
    Ok(format!(
        "Version gate OK: tag={tag} channel={channel} cargo={cargo_version} rust-msix={expected_msix} (generated during packaging; source={msix_source_version})"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_parses_dev_stable_and_numeric_dev_channel() {
        assert_eq!(parse_tag("v0.3.5-dev"), Some(("0.3.5", "dev")));
        assert_eq!(parse_tag("v0.3.5-dev.2"), Some(("0.3.5", "dev.2")));
        assert_eq!(parse_tag("v0.3.5-stable"), Some(("0.3.5", "stable")));
        assert_eq!(parse_tag("v0.3.5-0123abcd"), Some(("0.3.5", "0123abcd")));
        assert_eq!(parse_tag("v0.3.5-12345678"), Some(("0.3.5", "12345678")));
        assert_eq!(parse_tag("v0.3.5-xyz12345"), None);
        assert_eq!(
            tag_for_workspace("0.3.5-dev.2", "0123abcd1234").as_deref(),
            Ok("v0.3.5-0123abcd")
        );
        assert_eq!(
            tag_for_workspace("0.3.5-stable", "").as_deref(),
            Ok("v0.3.5-stable")
        );
        assert_eq!(parse_tag("0.3.5-dev"), None);
        assert_eq!(parse_tag("v0.3-dev"), None);
        assert_eq!(parse_tag("v0.3.5-dev.1.2"), None);
        assert_eq!(parse_tag("v0.3.5-preview"), None);
    }

    #[test]
    fn version_sources_are_read_from_their_declared_sections() {
        let cargo =
            "[workspace]\nversion = \"9.9.9\"\n\n[workspace.package]\nversion = \"0.3.5-dev.1\"\n";
        assert_eq!(
            cargo_workspace_version(cargo).as_deref(),
            Some("0.3.5-dev.1")
        );
        let msix =
            "<Identity\n Name=\"X\"\n Version=\"0.3.5.0\"\n ProcessorArchitecture=\"x64\" />";
        assert_eq!(msix_identity_version(msix).as_deref(), Some("0.3.5.0"));
    }
}
