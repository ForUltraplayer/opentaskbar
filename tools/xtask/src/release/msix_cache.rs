//! Fingerprint the exact payload and SDK used to create an unsigned MSIX.

use std::path::Path;

use sha2::Sha256;

use super::artifact_cache::file_hash;
use super::artifact_cache::{self, add_directory, add_field};

#[derive(PartialEq, Eq)]
pub(super) struct Inputs(String);

impl Inputs {
    pub(super) fn read(
        root: &Path,
        arch: &str,
        version: &str,
        app: &Path,
        watchdog: &Path,
        makeappx: &Path,
    ) -> Result<Option<Self>, String> {
        let mut hash = Sha256::default();
        for value in [
            "msix-v2",
            env!("OPENTASKBAR_MSIX_GENERATOR_HASH"),
            arch,
            version,
        ] {
            add_field(&mut hash, value.as_bytes());
        }
        for path in [app, watchdog] {
            add_field(&mut hash, file_hash(path)?.as_bytes());
        }
        for source in [
            "packaging/msix/AppxManifest.Rust.xml",
            "packaging/msix/README.md",
            "LICENSE",
            "NOTICE",
        ] {
            add_field(&mut hash, source.as_bytes());
            add_field(&mut hash, file_hash(&root.join(source))?.as_bytes());
        }
        add_directory(&mut hash, &root.join("packaging/msix/Assets"))?;
        // MakeAppx loads SDK DLLs and localized resources from its directory.
        let sdk = makeappx.parent().ok_or("MakeAppx has no SDK directory")?;
        if let Err(error) = add_directory(&mut hash, sdk) {
            eprintln!("warning: cannot fingerprint MakeAppx SDK; MSIX cache disabled: {error}");
            return Ok(None);
        }
        Ok(Some(Self(artifact_cache::key(hash)?)))
    }

    pub(super) fn current(&self, stamp: &Path, output: &Path) -> Result<bool, String> {
        artifact_cache::current("msix-v2", &self.0, stamp, output)
    }

    pub(super) fn save(&self, stamp: &Path, output: &Path) -> Result<(), String> {
        artifact_cache::save("msix-v2", &self.0, stamp, output)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn fingerprints_payload_manifest_assets_and_sdk() {
        let stage = super::super::workspace::Stage::new(&std::env::temp_dir(), "msix-cache-test")
            .expect("test directory");
        let root = stage.path();
        let assets = root.join("packaging/msix/Assets");
        let sdk = root.join("sdk");
        fs::create_dir_all(&assets).expect("assets");
        fs::create_dir(&sdk).expect("sdk");
        for path in [
            "packaging/msix/AppxManifest.Rust.xml",
            "packaging/msix/README.md",
            "packaging/msix/Assets/logo.png",
            "LICENSE",
            "NOTICE",
            "app.exe",
            "watchdog.exe",
            "sdk/makeappx.exe",
            "sdk/appxpackaging.dll",
        ] {
            fs::write(root.join(path), b"original").expect("fixture");
        }
        let read = |arch, version| {
            Inputs::read(
                root,
                arch,
                version,
                &root.join("app.exe"),
                &root.join("watchdog.exe"),
                &sdk.join("makeappx.exe"),
            )
            .expect("fingerprint")
            .expect("cacheable SDK")
        };
        let original = read("x64", "1.0.0.0");
        assert!(original != read("x86", "1.0.0.0"));
        assert!(original != read("x64", "1.0.1.0"));
        for path in [
            "packaging/msix/AppxManifest.Rust.xml",
            "packaging/msix/README.md",
            "packaging/msix/Assets/logo.png",
            "LICENSE",
            "NOTICE",
            "app.exe",
            "watchdog.exe",
            "sdk/makeappx.exe",
            "sdk/appxpackaging.dll",
        ] {
            fs::write(root.join(path), b"changed").expect("change fixture");
            assert!(original != read("x64", "1.0.0.0"), "{path}");
            fs::write(root.join(path), b"original").expect("restore fixture");
        }
        assert!(original == read("x64", "1.0.0.0"));
        assert!(
            Inputs::read(
                root,
                "x64",
                "1.0.0.0",
                &root.join("app.exe"),
                &root.join("watchdog.exe"),
                &root.join("missing/makeappx.exe"),
            )
            .expect("optional SDK fingerprint")
            .is_none()
        );
    }
}
