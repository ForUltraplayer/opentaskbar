//! MSI installer gate: WiX ICE validation, dialog/payload contract and an
//! optional silent install into a custom folder.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::repo_path;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()));
        if let Err(error) = fs::create_dir_all(&path) {
            eprintln!("warning: could not create {}: {error}", path.display());
        }
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn find_wix(root: &Path, explicit: Option<String>, version: &str) -> Result<PathBuf, String> {
    if let Some(value) = explicit {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("WiX tool is missing: {}", path.display()));
    }
    let local = root.join(format!("artifacts/tools/wix-{version}/wix.exe"));
    if local.is_file() {
        return Ok(local);
    }
    if Command::new("wix.exe")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        return Ok(PathBuf::from("wix.exe"));
    }
    let global = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(".dotnet/tools/wix.exe");
    if global.is_file() {
        return Ok(global);
    }
    Err(format!(
        "WiX v{version} is required to verify the MSI (run cargo xtask release msi --tag TAG --install-tool first)."
    ))
}

fn run_checked(program: &Path, args: &[String], what: &str) -> Result<(), String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("Cannot run {what}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let details = if stderr.trim().is_empty() {
        stdout.trim().to_owned()
    } else {
        stderr.trim().to_owned()
    };
    Err(format!("{what} failed ({}): {details}", output.status))
}

fn run_captured(program: &Path, args: &[String], what: &str) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("Cannot run {what}: {error}"))?;
    let mut captured = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        if !captured.is_empty() {
            captured.push('\n');
        }
        captured.push_str(stderr.trim_end());
    }
    if !output.status.success() {
        return Err(format!(
            "{what} failed ({}): {}",
            output.status,
            captured.trim()
        ));
    }
    Ok(captured)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn single_language_template(template: &str) -> Option<String> {
    let (arch, languages) = template.split_once(';')?;
    let base = languages.split(',').next()?.trim();
    if arch.is_empty() || base.is_empty() {
        return None;
    }
    Some(format!("{arch};{base}"))
}

fn push_msiexec_property(command: &mut Command, name: &str, value: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.raw_arg(format!("{name}=\"{}\"", value.display()));
    }
    #[cfg(not(windows))]
    {
        command.arg(format!("{name}={}", value.display()));
    }
}

fn push_msiexec_transform(command: &mut Command, transform: &str) {
    if transform.starts_with(':') {
        command.arg(format!("TRANSFORMS={transform}"));
    } else {
        push_msiexec_property(command, "TRANSFORMS", Path::new(transform));
    }
}

/// Last lines of an msiexec verbose log, for turning a bare exit code
/// (for example 1619, ERROR_INSTALL_PACKAGE_OPEN) into an actionable error.
fn msi_log_tail(log: &Path) -> String {
    let Ok(text) = fs::read_to_string(log) else {
        return "(verbose log unavailable)".to_owned();
    };
    let lines: Vec<&str> = text.lines().collect();
    let tail = lines[lines.len().saturating_sub(30)..].join("\n");
    if tail.trim().is_empty() {
        "(verbose log empty)".to_owned()
    } else {
        tail
    }
}

fn run_smoke_install(
    msi: &Path,
    install_dir: &Path,
    transform: Option<&str>,
) -> Result<(), String> {
    if install_dir.exists() {
        fs::remove_dir_all(install_dir)
            .map_err(|error| format!("Cannot clean {}: {error}", install_dir.display()))?;
    }
    fs::create_dir_all(install_dir)
        .map_err(|error| format!("Cannot create {}: {error}", install_dir.display()))?;
    // Windows Installer rejects ".." segments, `\\?\` prefixes, and escaped
    // quotes (`\"...\"`) that `Command::arg` produces when callers embed quotes.
    let msi_canonical = dunce::canonicalize(msi)
        .map_err(|error| format!("Cannot resolve {}: {error}", msi.display()))?;
    let canonical = dunce::canonicalize(install_dir)
        .map_err(|error| format!("Cannot resolve {}: {error}", install_dir.display()))?;
    let transform_arg = transform
        .map(|value| {
            if value.starts_with(':') {
                Ok(value.to_owned())
            } else {
                dunce::canonicalize(Path::new(value))
                    .map(|path| path.to_string_lossy().into_owned())
                    .map_err(|error| format!("Cannot resolve {value}: {error}"))
            }
        })
        .transpose()?;

    let msi_size = fs::metadata(&msi_canonical).map_or(0, |meta| meta.len());
    let install_log = canonical.with_extension("msi-smoke-install.log");
    let mut install_cmd = Command::new("msiexec.exe");
    install_cmd.arg("/i").arg(&msi_canonical);
    if let Some(value) = &transform_arg {
        push_msiexec_transform(&mut install_cmd, value);
    }
    install_cmd.args(["/qn", "/norestart"]);
    install_cmd.arg("/lv").arg(&install_log);
    push_msiexec_property(&mut install_cmd, "INSTALLFOLDER", &canonical);
    let install = install_cmd
        .status()
        .map_err(|error| format!("Cannot run msiexec install: {error}"))?;
    if !install.success() {
        return Err(format!(
            "Silent MSI install failed with status {install} for {} ({} bytes); \
             verbose log {} tail: {}",
            msi_canonical.display(),
            msi_size,
            install_log.display(),
            msi_log_tail(&install_log)
        ));
    }
    if !install_dir.join("OpenTaskbar.exe").is_file() {
        return Err(format!(
            "MSI did not install OpenTaskbar.exe into the custom folder {}.",
            install_dir.display()
        ));
    }

    let mut uninstall_cmd = Command::new("msiexec.exe");
    uninstall_cmd.arg("/x").arg(&msi_canonical);
    if let Some(value) = &transform_arg {
        push_msiexec_transform(&mut uninstall_cmd, value);
    }
    uninstall_cmd.args(["/qn", "/norestart"]);
    let uninstall = uninstall_cmd
        .status()
        .map_err(|error| format!("Cannot run msiexec uninstall: {error}"))?;
    if !uninstall.success() {
        return Err(format!(
            "Silent MSI uninstall failed with status {uninstall}."
        ));
    }
    if install_dir.exists() {
        return Err(format!(
            "MSI left the custom install folder behind after uninstall: {}",
            install_dir.display()
        ));
    }
    Ok(())
}

pub fn run(
    msi_path: Option<String>,
    architecture: Option<String>,
    wix_path: Option<String>,
    wix_version: Option<String>,
    transform: Option<String>,
    smoke_install: bool,
) -> Result<String, Vec<String>> {
    let Some(value) = msi_path else {
        return Err(vec!["Missing --msi-path PATH.".to_owned()]);
    };
    let msi = repo_path(&value);
    if !msi.is_file() {
        return Err(vec![format!("MSI package is missing: {}", msi.display())]);
    }
    let architecture = architecture.unwrap_or_else(|| "x64".to_owned());
    if !matches!(architecture.as_str(), "x64" | "x86") {
        return Err(vec![format!(
            "Unsupported architecture {architecture}; expected x64 or x86."
        )]);
    }
    let wix_version = wix_version.unwrap_or_else(|| "5.0.2".to_owned());
    let root = crate::repo_root();
    let wix = match find_wix(&root, wix_path, &wix_version) {
        Ok(wix) => wix,
        Err(error) => return Err(vec![error]),
    };

    // Run the complete ICE set. WiX cannot open a package whose summary lists
    // several languages (WIX0309), so validate a temporary copy reduced to the
    // base language. The language transforms only replace localized strings.
    let work = TempDir::new("opentaskbar-msi-check");
    #[cfg(windows)]
    let validation_msi = {
        let template =
            crate::release::installer::msi_db::read_template(&msi).map_err(|error| vec![error])?;
        let single = single_language_template(&template).ok_or_else(|| {
            vec![format!(
                "MSI {} has a malformed PID_TEMPLATE: {template:?}",
                msi.display()
            )]
        })?;
        let copy = work.0.join("validate.msi");
        fs::copy(&msi, &copy).map_err(|error| {
            vec![format!(
                "Cannot copy {} for ICE validation: {error}",
                msi.display()
            )]
        })?;
        crate::release::installer::msi_db::set_summary_template(&copy, &single)
            .map_err(|error| vec![error])?;
        copy
    };
    #[cfg(not(windows))]
    let validation_msi = msi.clone();

    let msi_text = validation_msi.to_string_lossy();
    let validate_args = vec![
        "msi".to_owned(),
        "validate".to_owned(),
        msi_text.into_owned(),
    ];
    let diagnostics = match run_captured(&wix, &validate_args, "MSI ICE validation") {
        Ok(diagnostics) => diagnostics,
        Err(error) => return Err(vec![error]),
    };

    #[cfg(windows)]
    let product_version = {
        let property = crate::release::installer::msi_db::read_property(&msi, "ProductVersion")
            .map_err(|error| vec![error])?;
        let Some(version) = property else {
            return Err(vec![format!(
                "MSI {} has no ProductVersion property.",
                msi.display()
            )]);
        };
        crate::msi_ice::validate(&diagnostics, &version)?;
        version
    };
    #[cfg(not(windows))]
    let _ = diagnostics;

    let decompiled = work.0.join("package.wxs");
    let intermediate = work.0.join("intermediate");
    let msi_text = msi.to_string_lossy();
    let decompile_args = vec![
        "msi".to_owned(),
        "decompile".to_owned(),
        msi_text.into_owned(),
        "-out".to_owned(),
        decompiled.to_string_lossy().into_owned(),
        "-intermediateFolder".to_owned(),
        intermediate.to_string_lossy().into_owned(),
    ];
    if let Err(error) = run_checked(&wix, &decompile_args, "MSI decompile") {
        return Err(vec![error]);
    }
    let source = match fs::read_to_string(&decompiled) {
        Ok(source) => source,
        Err(error) => {
            return Err(vec![format!(
                "Cannot read decompiled MSI {}: {error}",
                decompiled.display()
            )]);
        }
    };
    let required = [
        ("InstallDirDlg", "Destination Folder dialog"),
        ("WIXUI_INSTALLDIR", "install directory property"),
        ("Scope=\"perUser\"", "per-user install scope"),
        ("NOT ALLUSERS", "per-user-only launch condition"),
        (
            "SetREINSTALLMODE",
            "forced file replacement for same-version upgrades",
        ),
        (
            "PREVIOUSINSTALLFOLDER AND (WIX_UPGRADE_DETECTED",
            "install-folder preservation across upgrades",
        ),
        ("Name=\"OpenTaskbar.exe\"", "OpenTaskbar.exe payload"),
        (
            "ExeCommand=\"--uninstall-cleanup\"",
            "uninstall cleanup custom action",
        ),
    ];
    let product_name = format!("Name=\"OpenTaskbar ({architecture})\"");
    let missing: Vec<&str> = required
        .iter()
        .filter(|(token, _)| !source.contains(token))
        .map(|(_, meaning)| *meaning)
        .chain((!source.contains(&product_name)).then_some("x64/x86 product name as a fallback"))
        .collect();
    if !missing.is_empty() {
        return Err(vec![format!(
            "MSI {} is missing: {}.",
            msi.display(),
            missing.join(", ")
        )]);
    }

    #[cfg(windows)]
    {
        let (template, storages) =
            crate::release::installer::msi_db::inspect_embedded_transforms(&msi)
                .map_err(|error| vec![error])?;
        let (_, langs) = template
            .split_once(';')
            .ok_or_else(|| vec![format!("Malformed MSI PID_TEMPLATE: {template:?}")])?;
        let lang_list: Vec<&str> = langs
            .split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .collect();
        let expected_languages = crate::release::installer::cultures(&crate::repo_root())
            .map_err(|error| vec![error])?
            .len();
        if lang_list.len() != expected_languages {
            return Err(vec![format!(
                "MSI {} PID_TEMPLATE lists {} languages ({template}); expected {expected_languages}.",
                msi.display(),
                lang_list.len()
            )]);
        }
        for lcid in &lang_list[1..] {
            if !storages.iter().any(|name| name == lcid) {
                return Err(vec![format!(
                    "MSI {} is missing embedded language transform storage :{lcid}.",
                    msi.display()
                )]);
            }
        }

        let rows = crate::release::installer::msi_db::read_upgrade_rows(&msi)
            .map_err(|error| vec![error])?;
        let mut same_version_removals = 0;
        let mut downgrade_detects = 0;
        let mut row_failures = Vec::new();
        for row in &rows {
            if row.upgrade_code.is_empty() || row.language.is_empty() {
                row_failures.push(format!(
                    "Upgrade row is missing its upgrade code or language: {row:?}"
                ));
            }
            let version_max_inclusive = row.attributes & 0x200 != 0;
            let only_detect = row.attributes & 0x2 != 0;
            if row.action_property == "WIX_UPGRADE_DETECTED"
                && row.version_min.is_empty()
                && row.version_max == product_version
                && version_max_inclusive
                && !only_detect
            {
                same_version_removals += 1;
            } else if row.action_property == "WIX_DOWNGRADE_DETECTED"
                && row.version_min == product_version
                && row.version_max.is_empty()
                && only_detect
            {
                downgrade_detects += 1;
            } else {
                row_failures.push(format!("unexpected Upgrade row: {row:?}"));
            }
        }
        if same_version_removals != 1 {
            row_failures.push(format!(
                "expected one intentional same-version removal row, found {same_version_removals}"
            ));
        }
        if downgrade_detects != 1 {
            row_failures.push(format!(
                "expected one downgrade-detection row, found {downgrade_detects}"
            ));
        }

        let sequence = crate::release::installer::msi_db::read_install_execute_sequence(&msi)
            .map_err(|error| vec![error])?;
        let sequence_of = |action: &str| {
            sequence
                .iter()
                .find(|(name, _)| name == action)
                .map(|(_, sequence)| *sequence)
        };
        match (
            sequence_of("InstallInitialize"),
            sequence_of("InstallExecute"),
            sequence_of("RemoveExistingProducts"),
            sequence_of("InstallFinalize"),
        ) {
            (Some(initialize), Some(execute), Some(remove), Some(finalize))
                if initialize < execute && execute < remove && remove < finalize => {}
            (initialize, execute, remove, finalize) => row_failures.push(format!(
                "RemoveExistingProducts must run after the new files are installed and inside the install transaction (InstallInitialize={initialize:?}, InstallExecute={execute:?}, RemoveExistingProducts={remove:?}, InstallFinalize={finalize:?})."
            )),
        }

        let all_users = crate::release::installer::msi_db::read_property(&msi, "ALLUSERS")
            .map_err(|error| vec![error])?;
        if let Some(value) = all_users.as_deref().filter(|value| !value.is_empty()) {
            row_failures.push(format!(
                "MSI {} sets ALLUSERS={value}; the package must stay per-user only.",
                msi.display()
            ));
        }
        if !row_failures.is_empty() {
            return Err(row_failures);
        }
    }

    if smoke_install {
        let resolved_transform = match transform {
            Some(value) if value.starts_with(':') => Some(value),
            Some(value) => {
                let path = repo_path(&value);
                if !path.is_file() {
                    return Err(vec![format!(
                        "Language transform is missing: {}",
                        path.display()
                    )]);
                }
                Some(path.to_string_lossy().into_owned())
            }
            None => None,
        };
        let install_dir = root.join(format!("artifacts/tmp/msi-smoke-{architecture}"));
        if let Err(error) = run_smoke_install(&msi, &install_dir, resolved_transform.as_deref()) {
            return Err(vec![error]);
        }
    }

    let mut message = format!(
        "MSI check passed for {}: ICE validation, embedded language transforms, Destination Folder dialog, per-user scope and {} payload present.",
        msi.file_name().unwrap_or_default().to_string_lossy(),
        architecture
    );
    if smoke_install {
        message.push_str(" Silent custom-folder install/uninstall passed.");
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::single_language_template;

    const WXS: &str = include_str!("../../../packaging/msi/OpenTaskbar.wxs");

    #[test]
    fn package_uses_a_shared_unicode_database_codepage() {
        assert!(WXS.contains("<Package Codepage=\"65001\""));
    }

    #[test]
    fn wxs_comments_are_well_formed_xml() {
        // `--` inside an XML comment makes the whole WiX source unparsable.
        let mut rest = WXS;
        while let Some(start) = rest.find("<!--") {
            let after = &rest[start + 4..];
            let end = after.find("-->").expect("unterminated XML comment");
            assert!(
                !after[..end].contains("--"),
                "XML comment contains `--`: {}",
                &after[..end.min(80)]
            );
            rest = &after[end + 3..];
        }
    }

    #[test]
    fn wxs_uses_a_trademark_neutral_description() {
        assert!(!WXS.contains("macOS"));
        assert_eq!(
            WXS.matches("Description=\"!(loc.ShortcutDescription)\"")
                .count(),
            2
        );
        let en = std::fs::read_to_string(
            crate::repo_root().join("packaging/msi/localization/en-US.wxl"),
        )
        .expect("en-US.wxl");
        assert!(!en.contains("macOS"));
        assert!(en.contains(
            "Id=\"ShortcutDescription\" Value=\"A customizable dock and taskbar for Windows.\""
        ));
    }

    #[test]
    fn wxs_runs_uninstall_cleanup_only_on_a_real_uninstall() {
        let action = WXS
            .split("<CustomAction Id=\"OpenTaskbarUninstallCleanup\"")
            .nth(1)
            .and_then(|rest| rest.split("/>").next())
            .expect("uninstall cleanup custom action");
        for attribute in [
            "FileRef=\"OpenTaskbarExe\"",
            "ExeCommand=\"--uninstall-cleanup\"",
            "Execute=\"deferred\"",
            "Impersonate=\"yes\"",
            "Return=\"ignore\"",
        ] {
            assert!(action.contains(attribute), "missing {attribute}");
        }
        let custom = WXS
            .split("<Custom Action=\"OpenTaskbarUninstallCleanup\"")
            .nth(1)
            .and_then(|rest| rest.split("/>").next())
            .expect("uninstall cleanup is sequenced");
        assert!(custom.contains("Before=\"RemoveFiles\""));
        assert!(custom.contains("REMOVE~=&quot;ALL&quot; AND NOT UPGRADINGPRODUCTCODE"));
    }

    #[test]
    fn uninstall_cleanup_argument_matches_the_app() {
        let app = include_str!("../../../crates/opentaskbar-app/src/uninstall_cleanup.rs");
        assert!(app.contains("UNINSTALL_CLEANUP_ARG: &str = \"--uninstall-cleanup\""));
    }

    #[test]
    fn wxs_keeps_per_user_scope_and_rollback_safe_upgrades() {
        assert!(WXS.contains("Scope=\"perUser\""));
        assert!(WXS.contains("Schedule=\"afterInstallExecute\""));
        assert!(WXS.contains("<SetProperty Id=\"REINSTALLMODE\""));
        assert!(WXS.contains("Value=\"amus\""));
        assert!(WXS.contains("<Launch Condition=\"NOT ALLUSERS\""));
        assert!(WXS.contains("PREVIOUSINSTALLFOLDER AND (WIX_UPGRADE_DETECTED"));
    }

    #[test]
    fn single_language_template_keeps_the_architecture_and_base_language() {
        assert_eq!(
            single_language_template("x64;1033,1031,1055").as_deref(),
            Some("x64;1033")
        );
        assert_eq!(
            single_language_template("Intel;3082").as_deref(),
            Some("Intel;3082")
        );
        assert_eq!(single_language_template("x64"), None);
        assert_eq!(single_language_template(";1033"), None);
        assert_eq!(single_language_template("x64;"), None);
    }

    #[test]
    fn ice_suppression_flags_are_not_used() {
        assert!(!include_str!("release/installer.rs").contains("\"-sice\""));
        assert!(!include_str!("msi.rs").contains("\"-sice\".to_owned()"));
    }

    /// Product strings every WXL owns, independent of the WixUI wizard chrome.
    const PRODUCT_STRING_IDS: &[&str] = &[
        "DowngradeError",
        "LaunchAfterInstall",
        "PerUserOnlyError",
        "ProductLanguage",
        "ShortcutDescription",
    ];

    /// Cultures for which the WiX UI extension 5.0.2 ships no wizard localization,
    /// so `<culture>.wxl` also carries the WixUI variables used by WixUI_InstallDir.
    const CUSTOM_WIXUI_CULTURES: &[&str] = &["id-ID", "si-LK", "sr-Cyrl-RS", "sr-Latn-RS", "ta-LK"];

    fn placeholders(value: &str) -> Vec<&str> {
        value
            .split('[')
            .filter_map(|rest| rest.split_once(']'))
            .map(|(name, _)| name)
            .filter(|name| {
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
            .collect()
    }

    #[test]
    fn every_localization_file_has_the_same_string_ids() {
        const EXPECTED_LCIDS: &[(&str, &str)] = &[
            ("ar-SA", "1025"),
            ("bg-BG", "1026"),
            ("de-DE", "1031"),
            ("en-US", "1033"),
            ("es-ES", "3082"),
            ("fr-FR", "1036"),
            ("hi-IN", "1081"),
            ("id-ID", "1057"),
            ("it-IT", "1040"),
            ("ja-JP", "1041"),
            ("ko-KR", "1042"),
            ("nl-NL", "1043"),
            ("pl-PL", "1045"),
            ("pt-BR", "1046"),
            ("ru-RU", "1049"),
            ("si-LK", "1115"),
            ("sr-Cyrl-RS", "10266"),
            ("sr-Latn-RS", "9242"),
            ("sv-SE", "1053"),
            ("ta-LK", "2121"),
            ("tr-TR", "1055"),
            ("uk-UA", "1058"),
            ("zh-CN", "2052"),
            ("zh-HK", "3076"),
            ("zh-TW", "1028"),
        ];
        // Dialog families the WixUI_InstallDir flow (and its common UI) can show:
        // install, browse/choose folder, disk space, errors, cancel/exit, repair,
        // modify and remove.
        const WIXUI_DIALOGS: &[&str] = &[
            "BrowseDlg",
            "CancelDlg",
            "DiskCostDlg",
            "ErrorDlg",
            "ExitDialog",
            "FatalError",
            "FilesInUse",
            "InstallDirDlg",
            "InvalidDirDlg",
            "LicenseAgreementDlg",
            "MaintenanceTypeDlg",
            "MaintenanceWelcomeDlg",
            "MsiRMFilesInUse",
            "OutOfDiskDlg",
            "OutOfRbDiskDlg",
            "PrepareDlg",
            "ProgressDlg",
            "ResumeDlg",
            "UserExit",
            "VerifyReadyDlg",
            "WaitForCostingDlg",
            "WelcomeDlg",
            "WixUI",
        ];
        let directory = crate::repo_root().join("packaging/msi/localization");
        let mut seen = Vec::new();
        let mut wizard = std::collections::BTreeMap::new();
        for entry in std::fs::read_dir(&directory).expect("localization directory") {
            let path = entry.expect("localization entry").path();
            if path.extension().and_then(|value| value.to_str()) != Some("wxl") {
                continue;
            }
            let culture = path
                .file_stem()
                .and_then(|v| v.to_str())
                .expect("wxl stem")
                .to_owned();
            let text = std::fs::read_to_string(&path).expect("localization file");
            let doc = roxmltree::Document::parse(&text).expect("valid WXL XML");
            let root = doc.root_element();
            assert_eq!(
                root.attribute("Culture"),
                Some(culture.as_str()),
                "Culture mismatch in {}",
                path.display()
            );
            let mut entries = std::collections::BTreeMap::new();
            for node in root.children().filter(|n| n.has_tag_name("String")) {
                let id = node.attribute("Id").expect("String Id");
                let value = node.attribute("Value").expect("String Value");
                assert!(!value.trim().is_empty(), "{culture}/{id} is empty");
                entries.insert(id.to_owned(), value.to_owned());
            }
            for id in PRODUCT_STRING_IDS {
                assert!(entries.contains_key(*id), "{culture} is missing {id}");
            }
            let custom: std::collections::BTreeMap<String, String> = entries
                .iter()
                .filter(|(id, _)| !PRODUCT_STRING_IDS.contains(&id.as_str()))
                .map(|(id, value)| (id.clone(), value.clone()))
                .collect();
            if custom.is_empty() {
                assert!(
                    !CUSTOM_WIXUI_CULTURES.contains(&culture.as_str()),
                    "{culture} must carry its own WixUI wizard strings"
                );
            } else {
                assert!(
                    CUSTOM_WIXUI_CULTURES.contains(&culture.as_str()),
                    "{} has unexpected extra strings",
                    path.display()
                );
                wizard.insert(culture.clone(), custom);
            }
            let expected_lcid = EXPECTED_LCIDS
                .iter()
                .find(|(tag, _)| *tag == culture)
                .map(|(_, lcid)| *lcid)
                .unwrap_or_else(|| panic!("unexpected WXL culture {culture}"));
            assert_eq!(
                entries.get("ProductLanguage").map(String::as_str),
                Some(expected_lcid),
                "{culture} has wrong ProductLanguage LCID"
            );
            seen.push(culture);
        }
        seen.sort();
        let expected: Vec<&str> = EXPECTED_LCIDS.iter().map(|(tag, _)| *tag).collect();
        assert_eq!(
            seen, expected,
            "WXL culture set must match all 25 installer locales"
        );

        let cultures: Vec<&str> = wizard.keys().map(String::as_str).collect();
        assert_eq!(
            cultures.as_slice(),
            CUSTOM_WIXUI_CULTURES,
            "every culture without WixUI extension strings must carry them in its WXL"
        );
        let reference = wizard.values().next().expect("custom WixUI strings");
        assert_eq!(
            reference.len(),
            130,
            "WixUI_InstallDir text variable count changed for the pinned WiX UI extension"
        );
        for dialog in WIXUI_DIALOGS {
            assert!(
                reference.keys().any(|id| id.starts_with(*dialog)),
                "WixUI strings do not cover {dialog}"
            );
        }
        for (culture, entries) in &wizard {
            assert_eq!(
                entries.keys().collect::<Vec<_>>(),
                reference.keys().collect::<Vec<_>>(),
                "{culture} has a different WixUI string set"
            );
            for (id, value) in entries {
                assert!(
                    !id.ends_with("Bitmap") && !id.ends_with("Icon") && !id.ends_with("VolumeList"),
                    "{culture}/{id} must not override a WixUI asset or layout variable"
                );
                if id.ends_with("Title") && !id.ends_with("_Title") {
                    assert!(
                        value.starts_with("{\\WixUI_Font_"),
                        "{culture}/{id} lost its WixUI font prefix"
                    );
                }
                assert_eq!(
                    placeholders(value),
                    placeholders(&reference[id]),
                    "{culture}/{id} changed the placeholders"
                );
            }
            for id in [
                "WelcomeDlgTitle",
                "InstallDirDlgFolderLabel",
                "ProgressDlgTextInstalling",
                "VerifyReadyDlgRemoveTitle",
            ] {
                assert!(
                    entries[id].contains("[ProductName]"),
                    "{culture}/{id} lost [ProductName]"
                );
            }
        }
    }
}
