//! Microsoft Store packaging. No local signing or certificate purchase required.
//!
//! Store builds are compiled separately from portable builds with `--features store`
//! and stage the architecture-matched `OpenTaskbarWatchdog.exe` side-by-side in
//! the MSIX package root so Microsoft Store signs both executables.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
mod native {
    include!("../../../build-support/native_exe.rs");
}

#[derive(Debug, PartialEq, Eq)]
struct MsixPlan {
    arch: String,
    target: &'static str,
    machine: u16,
    version: String,
    package_name: String,
    cargo_args: Vec<String>,
    staged_files: Vec<&'static str>,
}

fn plan_for(arch: &str, base_version: &str) -> MsixPlan {
    let (target, machine) = super::target_for_arch(arch);
    let version = format!("{base_version}.0");
    let package_name = format!("OpenTaskbar_{version}_{arch}.msix");
    let cargo_args = vec![
        "build".to_owned(),
        "--locked".to_owned(),
        "-p".to_owned(),
        "opentaskbar-app".to_owned(),
        "--release".to_owned(),
        "--target".to_owned(),
        target.to_owned(),
        "--features".to_owned(),
        "store".to_owned(),
    ];
    MsixPlan {
        arch: arch.to_owned(),
        target,
        machine,
        version,
        package_name,
        cargo_args,
        staged_files: vec![
            "OpenTaskBar.exe",
            "OpenTaskbarWatchdog.exe",
            "AppxManifest.xml",
            "README.md",
            "LICENSE",
            "NOTICE",
            "Assets",
        ],
    }
}

pub(super) fn sdk_tool() -> Result<PathBuf, String> {
    let base = std::env::var_os("ProgramFiles(x86)").ok_or("ProgramFiles(x86) is unavailable")?;
    let bin = PathBuf::from(base).join("Windows Kits/10/bin");
    let mut candidates = Vec::new();
    for entry in fs::read_dir(bin).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let version = entry
            .file_name()
            .to_string_lossy()
            .split('.')
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>();
        let tool = entry.path().join("x64/makeappx.exe");
        if let Ok(version) = version
            && tool.is_file()
        {
            candidates.push((version, tool));
        }
    }
    candidates.sort();
    candidates
        .pop()
        .map(|(_, path)| path)
        .ok_or_else(|| "Install the Windows SDK (MakeAppx.exe)".to_owned())
}

fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn attribute(xml: &str, name: &str, value: &str) -> Result<String, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|error| error.to_string())?;
    let identity = doc
        .root_element()
        .children()
        .find(|node| node.has_tag_name("Identity"))
        .ok_or("missing MSIX Identity")?;
    let range = identity
        .attribute_node(name)
        .ok_or_else(|| format!("missing Identity {name}"))?
        .range_value();
    let mut updated = xml.to_owned();
    updated.replace_range(range, value);
    roxmltree::Document::parse(&updated).map_err(|error| error.to_string())?;
    Ok(updated)
}

fn verify_staged_entries(staging: &Path, expected: &[&str]) -> Result<(), String> {
    for entry in expected {
        if !staging.join(entry).exists() {
            return Err(format!(
                "MSIX staging directory is missing required entry: {entry}"
            ));
        }
    }
    Ok(())
}

fn stage_package(
    root: &Path,
    staging: &Path,
    app_exe: &Path,
    watchdog_exe: &Path,
    plan: &MsixPlan,
) -> Result<(), String> {
    fs::copy(app_exe, staging.join("OpenTaskBar.exe")).map_err(|e| e.to_string())?;
    fs::copy(watchdog_exe, staging.join("OpenTaskbarWatchdog.exe")).map_err(|e| e.to_string())?;
    // Store-flavoured README (no GitHub install instructions in the package)
    // plus the license texts reviewers and users can inspect in place.
    fs::copy(
        root.join("packaging/msix/README.md"),
        staging.join("README.md"),
    )
    .map_err(|e| e.to_string())?;
    fs::copy(root.join("LICENSE"), staging.join("LICENSE")).map_err(|e| e.to_string())?;
    fs::copy(root.join("NOTICE"), staging.join("NOTICE")).map_err(|e| e.to_string())?;
    copy_tree(&root.join("packaging/msix/Assets"), &staging.join("Assets"))
        .map_err(|e| e.to_string())?;
    let xml = fs::read_to_string(root.join("packaging/msix/AppxManifest.Rust.xml"))
        .map_err(|e| e.to_string())?;
    let xml = attribute(
        &attribute(&xml, "Version", &plan.version)?,
        "ProcessorArchitecture",
        &plan.arch,
    )?;
    fs::write(staging.join("AppxManifest.xml"), xml).map_err(|e| e.to_string())?;
    verify_staged_entries(staging, &plan.staged_files)
}

#[cfg(windows)]
fn compile_watchdog(
    root: &Path,
    out_dir: &Path,
    target: &str,
    machine: u16,
) -> Result<PathBuf, String> {
    let source = std::path::absolute(root.join("tools/watchdog/watchdog.c"))
        .map_err(|error| error.to_string())?;
    let watchdog = native::try_build(&native::Spec {
        name: "OpenTaskbarWatchdog",
        source: &source,
        out_dir,
        target,
        cargo_metadata: false,
        libs: &[
            "user32",
            "shell32",
            "dwmapi",
            "ole32",
            "oleaut32",
            "uiautomationcore",
            "uuid",
        ],
    })?;
    super::validate(&watchdog, machine)?;
    Ok(watchdog)
}

#[cfg(not(windows))]
fn compile_watchdog(
    _root: &Path,
    _out_dir: &Path,
    _target: &str,
    _machine: u16,
) -> Result<PathBuf, String> {
    Err("MSIX packaging requires Windows".to_owned())
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "Usage: cargo xtask release msix [--tag TAG] [--arch x64|x86] [--skip-target-install] [--dry-run]"
        );
        return Ok(());
    }
    let mut build_args = Vec::new();
    let mut tag = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--tag" {
            tag = Some(iter.next().ok_or("--tag requires a value")?.as_str());
        } else {
            build_args.push(arg.clone());
            if arg == "--arch" {
                build_args.push(iter.next().ok_or("--arch requires a value")?.clone());
            }
        }
    }
    let tag = tag.ok_or("--tag is required")?;
    let (base_version, _) = crate::version::parse_tag(tag).ok_or("invalid release tag")?;
    let options = super::parse(&build_args)?;
    let plan = plan_for(&options.arch, base_version);
    if !options.skip_target_install {
        println!("rustup target add {}", plan.target);
    }
    println!("cargo {}", plan.cargo_args.join(" "));
    println!(
        "Compile OpenTaskbarWatchdog.exe ({}) for MSIX side-by-side staging (uncompressed)",
        plan.target
    );
    println!("Unsigned Store MSIX: {}", plan.package_name);
    if options.dry_run {
        return Ok(());
    }
    if !cfg!(windows) {
        return Err("MSIX packaging requires Windows".to_owned());
    }
    crate::version::run(Some(tag)).map_err(|errors| errors.join("\n"))?;
    let root = crate::repo_root();
    let commit = super::source_commit(&root)?;
    let tool = sdk_tool()?;
    if !options.skip_target_install {
        super::execute(&root, Path::new("rustup"), &["target", "add", plan.target])?;
    }
    let status = Command::new("cargo")
        .args(&plan.cargo_args)
        .env("OPENTASKBAR_RELEASE_TAG", tag)
        .current_dir(&root)
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!("Store Cargo build failed: {status}"));
    }
    let target_dir = crate::target_dir::locate_target_dir_from(&root, &root)?;
    let app_exe = target_dir.join(plan.target).join("release/OpenTaskBar.exe");
    super::validate(&app_exe, plan.machine)?;

    let output = root.join("artifacts/msix-rust");
    fs::create_dir_all(&output).map_err(|error| error.to_string())?;
    let pid = std::process::id();
    let staging = output.join(format!("staging-{}-{pid}", plan.arch));
    let watchdog_build = output.join(format!(".watchdog-{}-{pid}", plan.arch));
    fs::create_dir(&staging).map_err(|error| error.to_string())?;
    let destination = output.join(&plan.package_name);
    let stamp = root.join(format!("artifacts/msix-cache/{}.stamp", plan.arch));
    let temporary = output.join(format!(".msix-{}-{pid}.tmp.msix", plan.arch));
    let result: Result<(), String> = (|| {
        let watchdog_exe = compile_watchdog(&root, &watchdog_build, plan.target, plan.machine)?;
        let inputs = super::msix_cache::Inputs::read(
            &root,
            &plan.arch,
            &plan.version,
            &app_exe,
            &watchdog_exe,
            &tool,
        )?;
        if let Some(inputs) = &inputs
            && inputs.current(&stamp, &destination)?
        {
            if super::source_commit(&root)? != commit {
                return Err("source changed during MSIX validation".to_owned());
            }
            println!("MSIX is current: {}", destination.display());
            return Ok(());
        }
        stage_package(&root, &staging, &app_exe, &watchdog_exe, &plan)?;
        super::execute(
            &root,
            &tool,
            &[
                "pack",
                "/d",
                staging.to_str().ok_or("invalid staging path")?,
                "/p",
                temporary.to_str().ok_or("invalid output path")?,
                "/o",
            ],
        )?;
        if super::source_commit(&root)? != commit {
            return Err("source changed during MSIX build".to_owned());
        }
        if let Some(inputs) = &inputs
            && super::msix_cache::Inputs::read(
                &root,
                &plan.arch,
                &plan.version,
                &app_exe,
                &watchdog_exe,
                &tool,
            )?
            .as_ref()
                != Some(inputs)
        {
            return Err("MSIX inputs changed during build".to_owned());
        }
        fs::rename(&temporary, &destination).map_err(|error| error.to_string())?;
        if let Some(inputs) = &inputs {
            inputs.save(&stamp, &destination)?;
        }
        Ok(())
    })();
    let cleanup_staging = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&watchdog_build);
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result?;
    cleanup_staging.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPECTED_STARTUP_TASK_ID: &str = "OpenTaskbarStartup";

    #[test]
    fn changes_identity_only() {
        let xml = r#"<Package><Identity Version="1.0.0.0" ProcessorArchitecture="x64"/></Package>"#;
        assert_eq!(
            attribute(xml, "Version", "2.0.0.0").as_deref(),
            Ok(r#"<Package><Identity Version="2.0.0.0" ProcessorArchitecture="x64"/></Package>"#)
        );
    }

    #[test]
    fn manifest_startup_task_matches_app_identity_and_store_branding() {
        let root = crate::repo_root();
        let identity_src =
            fs::read_to_string(root.join("crates/opentaskbar-platform/src/app_identity.rs"))
                .expect("read app_identity.rs");
        assert!(
            identity_src.contains(&format!(
                "pub const STARTUP_TASK_ID: &str = \"{EXPECTED_STARTUP_TASK_ID}\";"
            )),
            "STARTUP_TASK_ID in app_identity.rs must stay in sync with MSIX manifest test"
        );

        let xml = fs::read_to_string(root.join("packaging/msix/AppxManifest.Rust.xml"))
            .expect("read AppxManifest.Rust.xml");
        let doc = roxmltree::Document::parse(&xml).expect("valid MSIX XML");

        let props_display = doc
            .descendants()
            .find(|node| node.has_tag_name("DisplayName"))
            .and_then(|node| node.text());
        assert_eq!(props_display, Some("OpenTaskbar"));

        let visual = doc
            .descendants()
            .find(|node| node.has_tag_name("VisualElements"))
            .expect("VisualElements");
        assert_eq!(visual.attribute("DisplayName"), Some("OpenTaskbar"));
        let description = visual.attribute("Description").unwrap_or_default();
        assert_ne!(description, "");
        assert!(
            !description.to_ascii_lowercase().contains("rust port"),
            "Store description should not mention 'Rust port': {description}"
        );

        let startup = doc
            .descendants()
            .find(|node| node.has_tag_name("StartupTask"))
            .expect("StartupTask");
        assert_eq!(startup.attribute("TaskId"), Some(EXPECTED_STARTUP_TASK_ID));
        assert_eq!(startup.attribute("DisplayName"), Some("OpenTaskbar"));
    }

    #[test]
    fn manifest_declares_required_store_capabilities() {
        let root = crate::repo_root();
        let xml = fs::read_to_string(root.join("packaging/msix/AppxManifest.Rust.xml"))
            .expect("read AppxManifest.Rust.xml");
        let doc = roxmltree::Document::parse(&xml).expect("valid MSIX XML");
        let package = doc.root_element();

        let uap3_ns = "http://schemas.microsoft.com/appx/manifest/uap/windows10/3";
        let rescap_ns = "http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities";
        assert!(
            package
                .namespaces()
                .any(|ns| ns.name() == Some("uap3") && ns.uri() == uap3_ns),
            "AppxManifest.Rust.xml must declare xmlns:uap3"
        );
        let ignorable = package.attribute("IgnorableNamespaces").unwrap_or_default();
        assert!(
            ignorable.split_whitespace().any(|ns| ns == "uap3"),
            "IgnorableNamespaces must include uap3"
        );

        let capabilities = package
            .children()
            .find(|node| node.has_tag_name("Capabilities"))
            .expect("Capabilities");
        let children: Vec<_> = capabilities
            .children()
            .filter(roxmltree::Node::is_element)
            .collect();

        assert!(children.iter().any(|node| {
            node.has_tag_name((rescap_ns, "Capability"))
                && node.attribute("Name") == Some("runFullTrust")
        }));
        assert!(children.iter().any(|node| {
            node.has_tag_name((uap3_ns, "Capability"))
                && node.attribute("Name") == Some("userNotificationListener")
        }));
        assert!(children.iter().any(|node| {
            node.has_tag_name("DeviceCapability") && node.attribute("Name") == Some("radios")
        }));
        assert!(children.iter().any(|node| {
            node.has_tag_name("DeviceCapability") && node.attribute("Name") == Some("location")
        }));

        // AppxManifest XSD requires Capability elements before DeviceCapability elements.
        let first_device_idx = children
            .iter()
            .position(|node| node.has_tag_name("DeviceCapability"))
            .expect("DeviceCapability present");
        let last_capability_idx = children
            .iter()
            .rposition(|node| node.tag_name().name() == "Capability")
            .expect("Capability present");
        assert!(
            last_capability_idx < first_device_idx,
            "Capability elements must precede DeviceCapability elements for MSIX XSD validity"
        );
    }

    #[test]
    fn msix_plan_uses_store_feature_and_stages_watchdog() {
        for (arch, expected_target, expected_machine) in [
            ("x64", "x86_64-pc-windows-msvc", 0x8664),
            ("x86", "i686-pc-windows-msvc", 0x014c),
        ] {
            let plan = plan_for(arch, "0.3.5");
            assert_eq!(plan.target, expected_target);
            assert_eq!(plan.machine, expected_machine);
            assert!(
                plan.cargo_args
                    .windows(2)
                    .any(|pair| pair == ["--features", "store"]),
                "Store MSIX must build opentaskbar-app with --features store"
            );
            assert!(
                plan.staged_files.contains(&"OpenTaskBar.exe")
                    && plan.staged_files.contains(&"OpenTaskbarWatchdog.exe"),
                "Store MSIX must stage both OpenTaskBar.exe and OpenTaskbarWatchdog.exe"
            );
        }
    }

    #[test]
    fn stage_package_copies_uncompressed_app_and_watchdog_binaries() {
        let root = crate::repo_root();
        let stage = super::super::workspace::Stage::new(&std::env::temp_dir(), "msix-stage-test")
            .expect("temporary staging root");
        let app = stage.path().join("mock-app.exe");
        let watchdog = stage.path().join("mock-watchdog.exe");
        let package_dir = stage.path().join("pkg");
        fs::create_dir(&package_dir).expect("create package dir");
        fs::write(&app, b"MZ-store-app").expect("write mock app");
        fs::write(&watchdog, b"MZ-store-watchdog").expect("write mock watchdog");

        let plan = plan_for("x64", "0.3.5");
        stage_package(&root, &package_dir, &app, &watchdog, &plan).expect("stage MSIX package");

        assert_eq!(
            fs::read(package_dir.join("OpenTaskBar.exe")).expect("staged app"),
            b"MZ-store-app"
        );
        assert_eq!(
            fs::read(package_dir.join("OpenTaskbarWatchdog.exe")).expect("staged watchdog"),
            b"MZ-store-watchdog"
        );
        assert!(package_dir.join("AppxManifest.xml").is_file());
        assert!(package_dir.join("README.md").is_file());
        assert!(package_dir.join("Assets").is_dir());
    }
}
