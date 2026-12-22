//! Generate package-manager descriptors from verified release checksums.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde_json::json;

pub(super) fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Usage: cargo xtask release manifests [--tag TAG]");
        return Ok(());
    }
    let [flag, tag] = args else {
        return Err("expected --tag TAG".to_owned());
    };
    if flag != "--tag" {
        return Err("expected --tag TAG".to_owned());
    }
    let output = crate::repo_root().join("artifacts/release");
    generate(&output, tag)
}

fn render(output: &Path, tag: &str) -> Result<[(&'static str, String); 4], String> {
    let (version, _) = crate::version::parse_tag(tag).ok_or("invalid release tag")?;
    let checksums =
        fs::read_to_string(output.join("checksums.txt")).map_err(|error| error.to_string())?;
    let lookup = |name: &str| {
        checksums
            .lines()
            .find_map(|line| {
                let (hash, asset) = line.split_once(" *")?;
                (asset == name).then_some(hash)
            })
            .ok_or_else(|| format!("missing checksum: {name}"))
    };
    let base = "https://github.com/alztrk/opentaskbar/releases/download";
    let common = format!("PackageIdentifier: OpenTaskbar.OpenTaskbar\nPackageVersion: {version}\n");
    let mut installer = format!(
        "{}\n{common}InstallerType: wix\nScope: user\nInstallers:\n",
        crate::manifests::winget_schema_header("installer")
    );
    for arch in ["x64", "x86"] {
        let name = super::msi_name(arch);
        let hash = lookup(&name)?;
        writeln!(
            installer,
            "- Architecture: {arch}\n  InstallerUrl: {base}/{tag}/{name}\n  InstallerSha256: {hash}"
        )
        .map_err(|error| error.to_string())?;
    }
    writeln!(
        installer,
        "ManifestType: installer\nManifestVersion: {}",
        crate::manifests::WINGET_SCHEMA_VERSION
    )
    .map_err(|error| error.to_string())?;
    let locale = format!(
        "{}\n{common}PackageLocale: en-US\nPublisher: alztrk\nPackageName: OpenTaskbar\nLicense: MIT\nShortDescription: A customizable Windows desktop dock.\nManifestVersion: {}\n",
        crate::manifests::winget_schema_header("defaultLocale"),
        crate::manifests::WINGET_SCHEMA_VERSION
    );
    let default = format!("{locale}ManifestType: defaultLocale\n");
    let version_manifest = format!(
        "{}\n{common}DefaultLocale: en-US\nManifestType: version\nManifestVersion: {}\n",
        crate::manifests::winget_schema_header("version"),
        crate::manifests::WINGET_SCHEMA_VERSION
    );
    let mut architectures = serde_json::Map::new();
    for (key, arch) in [("64bit", "x64"), ("32bit", "x86")] {
        let name = super::zip_name(arch);
        architectures.insert(
            key.to_owned(),
            json!({
                "url": format!("{base}/{tag}/{name}"),
                "hash": lookup(&name)?
            }),
        );
    }
    let scoop = json!({
        "version": version,
        "description": "A customizable Windows desktop dock",
        "homepage": "https://github.com/alztrk/opentaskbar",
        "license": "MIT",
        "architecture": architectures,
        "bin": "OpenTaskBar.exe",
        "shortcuts": [["OpenTaskBar.exe", "OpenTaskbar"]]
    });
    Ok([
        (super::WINGET_INSTALLER_FILE, installer),
        (super::WINGET_DEFAULT_FILE, default),
        (super::WINGET_VERSION_FILE, version_manifest),
        (
            super::SCOOP_FILE,
            serde_json::to_string_pretty(&scoop).map_err(|error| error.to_string())?,
        ),
    ])
}

pub(super) fn verify_expected(output: &Path, tag: &str) -> Result<(), String> {
    for (name, expected) in render(output, tag)? {
        let path = output.join(name);
        let actual = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        if actual != expected {
            return Err(format!(
                "descriptor differs from generated content: {}",
                path.display()
            ));
        }
    }
    Ok(())
}

pub(super) fn generate(output: &Path, tag: &str) -> Result<(), String> {
    if output.join("release-manifest.json").is_file() {
        return generate_complete(output, tag);
    }
    // Published checksums can regenerate descriptors after the technical artifact expires.
    super::archive::verify_checksums_only(output)?;
    write_descriptors(output, tag)
}

pub(super) fn generate_complete(output: &Path, tag: &str) -> Result<(), String> {
    super::archive::verify(output)?;
    write_descriptors(output, tag)
}

fn write_descriptors(output: &Path, tag: &str) -> Result<(), String> {
    for (name, content) in render(output, tag)? {
        let path = output.join(name);
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temp, content).map_err(|error| error.to_string())?;
        fs::rename(&temp, &path).map_err(|error| error.to_string())?;
    }
    verify_expected(output, tag)?;
    let message = crate::manifests::run(
        Some(tag.to_owned()),
        Some(output.to_string_lossy().into_owned()),
    )
    .map_err(|errors| errors.join("\n"))?;
    println!("{message}");
    Ok(())
}

pub(super) fn validate_command(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Usage: cargo xtask release validate-manifests [--tag TAG]");
        return Ok(());
    }
    let tag = crate::option(args, "tag").ok_or("--tag is required")?;
    crate::version::parse_tag(&tag).ok_or("invalid release tag")?;
    let root = crate::repo_root();
    let output = root.join("artifacts/release");
    super::archive::verify(&output)?;
    verify_expected(&output, &tag)?;
    crate::manifests::run(Some(tag.clone()), None).map_err(|errors| errors.join("\n"))?;
    let stage = super::workspace::Stage::new(&root.join("artifacts"), "winget-validate")?;
    for (suffix, name) in [
        (super::WINGET_VERSION_FILE, "OpenTaskbar.OpenTaskbar.yaml"),
        (
            super::WINGET_INSTALLER_FILE,
            "OpenTaskbar.OpenTaskbar.installer.yaml",
        ),
        (
            super::WINGET_DEFAULT_FILE,
            "OpenTaskbar.OpenTaskbar.locale.en-US.yaml",
        ),
    ] {
        fs::copy(output.join(suffix), stage.path().join(name))
            .map_err(|error| error.to_string())?;
    }
    super::execute(
        &root,
        Path::new("winget"),
        &[
            "validate",
            stage
                .path()
                .to_str()
                .ok_or("invalid validation directory")?,
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_generation_requires_a_verified_manifest() {
        let stage = super::super::workspace::Stage::new(&std::env::temp_dir(), "descriptor-verify")
            .expect("test directory");
        let output = stage.path();
        fs::write(
            output.join("checksums.txt"),
            format!("{} *payload.exe\n", "a".repeat(64)),
        )
        .expect("checksums");
        assert!(generate_complete(output, "v1.2.3-stable").is_err());
        assert!(!output.join(super::super::WINGET_VERSION_FILE).exists());
        fs::write(output.join("release-manifest.json"), "{}").expect("manifest");
        assert!(generate_complete(output, "v1.2.3-stable").is_err());
        assert!(!output.join(super::super::WINGET_VERSION_FILE).exists());
    }

    #[test]
    fn renders_required_descriptors_and_detects_changes() {
        let stage = super::super::workspace::Stage::new(&std::env::temp_dir(), "descriptor-test")
            .expect("test directory");
        let output = stage.path();
        let tag = "v1.2.3-stable";
        let mut checksums = String::new();
        for arch in ["x64", "x86"] {
            for name in [super::super::zip_name(arch), super::super::msi_name(arch)] {
                writeln!(checksums, "{} *{name}", "a".repeat(64)).expect("checksum row");
            }
        }
        fs::write(output.join("checksums.txt"), checksums).expect("checksums");
        let generated = render(output, tag).expect("render descriptors");
        for (name, content) in generated {
            fs::write(output.join(name), content).expect("descriptor fixture");
        }
        assert!(verify_expected(output, tag).is_ok());
        assert!(
            crate::manifests::run(
                Some(tag.to_owned()),
                Some(output.to_string_lossy().into_owned())
            )
            .is_ok()
        );
        let path = output.join(super::super::WINGET_VERSION_FILE);
        let content = fs::read_to_string(&path).expect("version manifest");
        assert!(content.starts_with(&crate::manifests::winget_schema_header("version")));
        fs::write(
            &path,
            content.lines().skip(1).collect::<Vec<_>>().join("\n"),
        )
        .expect("remove schema header");
        assert!(
            crate::manifests::run(
                Some(tag.to_owned()),
                Some(output.to_string_lossy().into_owned())
            )
            .is_err()
        );
        assert!(content.contains("ManifestType: version"));
        assert!(content.contains("DefaultLocale: en-US"));
        fs::write(
            path,
            content.replace("DefaultLocale: en-US", "DefaultLocale: tr-TR"),
        )
        .expect("modified manifest");
        assert!(verify_expected(output, tag).is_err());
    }

    #[test]
    fn regenerates_descriptors_from_checksums_only() {
        // After the 90-day technical artifact expires, only the published
        // checksums.txt remains; descriptors must regenerate from it alone.
        let stage =
            super::super::workspace::Stage::new(&std::env::temp_dir(), "descriptor-regen-test")
                .expect("test directory");
        let output = stage.path();
        let tag = "v1.2.3-stable";
        let mut checksums = String::new();
        for arch in ["x64", "x86"] {
            for name in [super::super::zip_name(arch), super::super::msi_name(arch)] {
                writeln!(checksums, "{} *{name}", "b".repeat(64)).expect("checksum row");
            }
        }
        fs::write(output.join("checksums.txt"), checksums).expect("checksums");
        generate(output, tag).expect("regenerate from checksums only");
        for name in [
            super::super::WINGET_VERSION_FILE,
            super::super::WINGET_INSTALLER_FILE,
            super::super::WINGET_DEFAULT_FILE,
            super::super::SCOOP_FILE,
        ] {
            assert!(output.join(name).is_file(), "missing {name}");
        }
        assert!(
            crate::manifests::run(
                Some(tag.to_owned()),
                Some(output.to_string_lossy().into_owned())
            )
            .is_ok()
        );
    }
}
