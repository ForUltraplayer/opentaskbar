//! Repository policy gate: asset parity and a few source-level invariants that
//! are cheaper to enforce here than in Rust lints.

use std::fs;
use std::path::{Path, PathBuf};

use crate::repo_root;

fn has_plain_println(line: &str) -> bool {
    let mut offset = 0;
    while let Some(index) = line[offset..].find("println!(") {
        let position = offset + index;
        // `eprintln!` ends with the same substring but is an intentional diagnostic.
        if position == 0 || line.as_bytes()[position - 1] != b'e' {
            return true;
        }
        offset = position + 1;
    }
    false
}

fn read(root: &Path, relative: &str) -> Result<String, Vec<String>> {
    fs::read_to_string(root.join(relative))
        .map_err(|error| vec![format!("Cannot read {relative}: {error}")])
}

/// Every ISO code in the catalogue must have a bundled flag file and an embedded asset entry.
fn check_flags(root: &Path, errors: &mut Vec<String>) -> Result<(), Vec<String>> {
    let catalogue = read(root, "crates/opentaskbar-platform/src/country_city.rs")?;
    let assets = read(root, "crates/opentaskbar-design/src/fonts.rs")?;
    let mut count = 0usize;
    for line in catalogue.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("(\"") else {
            continue;
        };
        let Some(code) = rest.split('"').next() else {
            continue;
        };
        if code.len() != 2 || !code.bytes().all(|byte| byte.is_ascii_uppercase()) {
            continue;
        }
        count += 1;
        let file = root
            .join("resources/assets/flags")
            .join(format!("{code}.png"));
        if !file.is_file() {
            errors.push(format!("Missing bundled flag: {}", file.display()));
        }
        if !assets.contains(&format!("\"flags/{code}.png\"")) {
            errors.push(format!("Missing embedded asset key: flags/{code}.png"));
        }
    }
    if count < 240 {
        errors.push(format!(
            "Expected the full ISO catalogue, found {count} codes"
        ));
    }
    Ok(())
}

/// Production code logs through `opentaskbar_core::log`; `println!` is only valid
/// for cargo directives in build scripts. Paths come from the shared `paths` contract.
fn check_source_rules(sources: &[(PathBuf, String)], errors: &mut Vec<String>) {
    for (file, text) in sources {
        let display = file.display();
        if file.file_name().is_some_and(|name| name == "build.rs") {
            continue;
        }
        let normalized = file.to_string_lossy().replace('\\', "/");
        let is_gpui_ui = normalized.contains("/crates/opentaskbar-app/src/ui/");
        let is_focus_module =
            normalized.ends_with("/crates/opentaskbar-app/src/ui/components/focus.rs");
        let is_ui_components = normalized.contains("/crates/opentaskbar-app/src/ui/components/");
        for (index, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if has_plain_println(trimmed) && !trimmed.contains("cargo:") {
                errors.push(format!(
                    "{display}:{}: use opentaskbar_core::log, not println!",
                    index + 1
                ));
            }
            if trimmed.contains("std::env::current_dir(") || trimmed.contains("env::current_dir(") {
                errors.push(format!(
                    "{display}:{}: use the shared paths contract, not current_dir()",
                    index + 1
                ));
            }
            if is_gpui_ui
                && !is_focus_module
                && (trimmed.contains(".focus(|")
                    || trimmed.contains(".focus({")
                    || trimmed.contains(".focus(move"))
            {
                errors.push(format!(
                    "{display}:{}: use apply_focus_ring() from ui/components/focus.rs instead of raw .focus() styling",
                    index + 1
                ));
            }
            if is_ui_components && !is_focus_module && trimmed.contains("window.blur(") {
                errors.push(format!(
                    "{display}:{}: use FocusPolicy::FocusVisible instead of ad-hoc window.blur() focus suppression",
                    index + 1
                ));
            }
        }
    }
}

/// Settings controls use theme roles and shared typography. Standard controls
/// should come from PlainUI; application-specific wrappers keep their own names.
fn check_settings_design(root: &Path, errors: &mut Vec<String>) {
    let settings = root.join("crates/opentaskbar-settings/src");
    let mut files = Vec::new();
    crate::sources::rust_files(&settings, &mut files, errors);
    for file in files {
        let source = match fs::read_to_string(&file) {
            Ok(source) => source,
            Err(error) => {
                errors.push(format!("Cannot read {}: {error}", file.display()));
                continue;
            }
        };
        for (index, line) in source.lines().enumerate() {
            if let Some(name) = plainui_control_definition(line) {
                errors.push(format!(
                    "{}:{}: use PlainUI's `{name}` or name the application-specific control for its purpose",
                    file.display(),
                    index + 1
                ));
            }
            if (file.starts_with(settings.join("components"))
                || file.starts_with(settings.join("group_editor")))
                && has_literal_ui_color(line)
            {
                errors.push(format!(
                    "{}:{}: use a theme role for UI colours",
                    file.display(),
                    index + 1
                ));
            }
            if file.starts_with(settings.join("group_editor")) && has_literal_type_size(line) {
                errors.push(format!(
                    "{}:{}: use a typography role for Group Editor text sizes",
                    file.display(),
                    index + 1
                ));
            }
        }
    }
}

/// Detect local declarations that shadow the names of existing PlainUI controls.
/// The rule deliberately leaves aliases, wrappers and domain-specific names alone.
fn plainui_control_definition(line: &str) -> Option<&str> {
    const CONTROLS: &[&str] = &[
        "Accordion",
        "Alert",
        "Button",
        "Checkbox",
        "Combobox",
        "Dialog",
        "DropdownMenu",
        "EmptyState",
        "IconButton",
        "LoadingOverlay",
        "Popover",
        "ProgressBar",
        "ScrollArea",
        "Select",
        "Separator",
        "SettingRow",
        "Slider",
        "Switch",
        "Tabs",
        "Tooltip",
    ];
    let mut declaration = line.trim_start();
    if let Some(rest) = declaration.strip_prefix("pub(") {
        declaration = rest.split_once(')')?.1.trim_start();
    } else if let Some(rest) = declaration.strip_prefix("pub ") {
        declaration = rest.trim_start();
    }
    let name = declaration
        .strip_prefix("struct ")?
        .split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .next()?;
    CONTROLS.contains(&name).then_some(name)
}

fn has_literal_ui_color(line: &str) -> bool {
    let line = line.trim();
    !line.starts_with("//") && (line.contains("rgba(0x") || line.contains("rgb(0x"))
}

fn has_literal_type_size(line: &str) -> bool {
    let line = line.trim();
    !line.starts_with("//")
        && [".text_size(px(", ".font_size(", ".line_height(px("]
            .iter()
            .any(|call| {
                line.split_once(call).is_some_and(|(_, value)| {
                    value
                        .trim_start()
                        .starts_with(|ch: char| ch.is_ascii_digit())
                })
            })
}

/// Shell-interception primitives that Microsoft Store builds must not contain.
const STORE_FORBIDDEN_TRAY_APIS: [&str; 6] = [
    "ChangeWindowMessageFilterEx",
    "RegisterClassExW",
    "CreateWindowExW",
    "WM_COPYDATA",
    "HWND_BROADCAST",
    "ReadProcessMemory",
];

/// The `Shell_TrayWnd` observer stays in `live_tray/spy.rs`, which only
/// community builds compile; the modules Store builds keep must stay free of it.
fn check_store_tray_isolation(root: &Path, errors: &mut Vec<String>) -> Result<(), Vec<String>> {
    const LIVE_TRAY: &str = "crates/opentaskbar-platform/src/live_tray.rs";
    const EXPLORER_TRAY: &str = "crates/opentaskbar-platform/src/explorer_tray.rs";
    let live_tray = read(root, LIVE_TRAY)?;
    if !live_tray
        .replace("\r\n", "\n")
        .contains("#[cfg(not(feature = \"store\"))]\nmod spy;")
    {
        errors.push(format!(
            "{LIVE_TRAY}: `mod spy;` must be gated by #[cfg(not(feature = \"store\"))]"
        ));
    }
    for (relative, text) in [
        (LIVE_TRAY, live_tray),
        (EXPLORER_TRAY, read(root, EXPLORER_TRAY)?),
    ] {
        for (index, line) in text.lines().enumerate() {
            if line.trim().starts_with("//") {
                continue;
            }
            if let Some(api) = STORE_FORBIDDEN_TRAY_APIS
                .iter()
                .find(|api| line.contains(*api))
            {
                errors.push(format!(
                    "{relative}:{}: `{api}` belongs in the community-only live_tray/spy.rs",
                    index + 1
                ));
            }
        }
    }
    Ok(())
}

/// Relative paths allowed to contain `#[cfg(feature = "store")]` gates for
/// platform-lifecycle reasons only (update channel, embedded-PE delivery,
/// installer cleanup, manifest-vs-registry registration mechanism). The
/// packaging `store` feature may change *how* a capability is provided,
/// never *whether* it exists.
const PARITY_LIFECYCLE_GATED_FILES: &[&str] = &[
    "crates/opentaskbar-app/build.rs",
    "crates/opentaskbar-platform/src/uri_protocol.rs",
    "crates/opentaskbar-platform/src/update.rs",
    "crates/opentaskbar-app/src/ui/settings/pages/preferences.rs",
    "crates/opentaskbar-app/src/uninstall_cleanup.rs",
    "crates/opentaskbar-shell/build.rs",
    "crates/opentaskbar-shell/src/watchdog.rs",
];

/// Store-channel divergences that are tracked blockers pending a Microsoft
/// decision. They are inventoried (never silently approved): removing one
/// requires either a parity implementation or an explicit recorded decision.
const PARITY_PENDING_APPROVAL_FILES: &[&str] = &[
    "crates/opentaskbar-app/src/dock/run.rs",
    "crates/opentaskbar-platform/src/live_tray.rs",
    "crates/opentaskbar-platform/src/live_tray/spy.rs",
    "crates/opentaskbar-platform/src/taskbar_overlay.rs",
    "crates/opentaskbar-platform/src/core_audio.rs",
];

/// Files allowed to select behaviour via runtime package detection
/// (`is_packaged()`): startup registration mechanism, update channel,
/// notification-listener mode, URI registration mechanism, and the
/// update UI that mirrors the channel.
const PARITY_RUNTIME_DETECTION_FILES: &[&str] = &[
    "crates/opentaskbar-app/src/lib.rs",
    "crates/opentaskbar-platform/src/update.rs",
    "crates/opentaskbar-platform/src/uri_protocol.rs",
    "crates/opentaskbar-app/src/ui/settings/model/actions.rs",
    "crates/opentaskbar-app/src/ui/settings/model/state.rs",
    "crates/opentaskbar-app/src/ui/settings/pages/preferences.rs",
    "crates/opentaskbar-app/src/ui/settings_search.rs",
    "crates/opentaskbar-platform/src/app_identity.rs",
    "crates/opentaskbar-platform/src/notification_listener.rs",
    "crates/opentaskbar-platform/src/startup_registration.rs",
    "crates/opentaskbar-platform/src/net_monitor/setup.rs",
];

/// Files allowed to carry compile-time channel variants *other* than
/// `feature = "store"` (for example `feature = "store"`-adjacent delivery
/// switches). Any `cfg(feature = "...")` on one of these must stay inside
/// the same lifecycle/pending sets above; everything else fails closed.
const PARITY_CFG_FEATURE_FILES: &[&str] = &[
    "crates/opentaskbar-app/build.rs",
    "crates/opentaskbar-platform/src/update.rs",
    "crates/opentaskbar-platform/src/uri_protocol.rs",
    "crates/opentaskbar-app/src/uninstall_cleanup.rs",
    "crates/opentaskbar-app/src/ui/settings/pages/preferences.rs",
    "crates/opentaskbar-shell/build.rs",
    "crates/opentaskbar-shell/src/watchdog.rs",
    "crates/opentaskbar-widgets/src/telemetry/developer.rs",
    "crates/opentaskbar-app/src/dock/run.rs",
];

fn is_production_source(path: &Path) -> bool {
    !path
        .to_string_lossy()
        .replace('\\', "/")
        .contains("/tests/")
}

fn relative_slash(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Baseline counts of channel-condition sites per allowlisted file, taken
/// when the parity gate was introduced. A *new* site inside an allowlisted
/// file moves the count and fails the gate (new divergences must be
/// reviewed, not absorbed silently); removing a site also moves it (update
/// the baseline deliberately in the same change).
const PARITY_BASELINE_LIFECYCLE: &[(&str, usize)] = &[
    ("crates/opentaskbar-app/build.rs", 3),
    ("crates/opentaskbar-platform/src/uri_protocol.rs", 4),
    // The updater transport module is compiled only for the direct distribution
    // channel. Store builds retain their existing update-watcher exclusion.
    // 32 (was 33): the signed-manifest work made `MAX_PAYLOAD_BYTES` shared with
    // the manifest size bound, so its `not(feature = "store")` gate was removed.
    // No updater transport code became reachable in Store builds.
    ("crates/opentaskbar-platform/src/update.rs", 32),
    (
        "crates/opentaskbar-app/src/ui/settings/pages/preferences.rs",
        1,
    ),
    ("crates/opentaskbar-app/src/uninstall_cleanup.rs", 1),
    ("crates/opentaskbar-shell/build.rs", 3),
    ("crates/opentaskbar-shell/src/watchdog.rs", 10),
];
const PARITY_BASELINE_PENDING: &[(&str, usize)] = &[
    ("crates/opentaskbar-app/src/dock/run.rs", 2),
    // Six Store-only exclusions cover unpackaged tray liveness validation helpers.
    ("crates/opentaskbar-platform/src/live_tray.rs", 10),
    ("crates/opentaskbar-platform/src/live_tray/spy.rs", 0),
    ("crates/opentaskbar-platform/src/taskbar_overlay.rs", 3),
    ("crates/opentaskbar-platform/src/core_audio.rs", 0),
];
const PARITY_BASELINE_RUNTIME: &[(&str, usize)] = &[
    ("crates/opentaskbar-app/src/lib.rs", 1),
    ("crates/opentaskbar-platform/src/update.rs", 2),
    ("crates/opentaskbar-platform/src/uri_protocol.rs", 4),
    ("crates/opentaskbar-app/src/ui/settings/model/actions.rs", 1),
    // URI registration sync on save: the HKCU Url *mechanism* is unpackaged-only,
    // while the preference itself applies in both channels (packaged installs
    // are gated by the manifest protocol). Reviewed with the Save/Cancel model.
    ("crates/opentaskbar-app/src/ui/settings/model/state.rs", 1),
    (
        "crates/opentaskbar-app/src/ui/settings/pages/preferences.rs",
        2,
    ),
    // Second site: the URI-registration search row is catalogued only on the
    // channel that renders it (unpackaged), matching the preferences toggle.
    ("crates/opentaskbar-app/src/ui/settings_search.rs", 2),
    // The diagnostics package reports the install channel through the same
    // package identity (one deliberate added site).
    ("crates/opentaskbar-platform/src/app_identity.rs", 7),
    (
        "crates/opentaskbar-platform/src/notification_listener.rs",
        1,
    ),
    ("crates/opentaskbar-platform/src/startup_registration.rs", 0),
    ("crates/opentaskbar-platform/src/net_monitor/setup.rs", 0),
];

fn baseline_count(baseline: &[(&str, usize)], relative: &str) -> usize {
    baseline
        .iter()
        .find(|(path, _)| *path == relative)
        .map_or(usize::MAX, |(_, count)| *count)
}

/// Feature Parity Gate: no new channel divergence may appear — including
/// new sites inside already-allowlisted files (baseline counts above).
/// Existing lifecycle gates and tracked PENDING_APPROVAL blockers are
/// reported in the summary, never treated as approved.
fn check_feature_parity(
    root: &Path,
    sources: &[(PathBuf, String)],
    errors: &mut Vec<String>,
) -> (usize, usize) {
    let mut lifecycle = 0usize;
    let mut pending = 0usize;
    let mut per_file_lifecycle: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut per_file_pending: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut per_file_runtime: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for (file, text) in sources
        .iter()
        .filter(|(file, _)| is_production_source(file))
    {
        let relative = relative_slash(root, file);
        for (index, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            if trimmed.contains("cfg(feature = \"store\")")
                || trimmed.contains("cfg(not(feature = \"store\"))")
                || trimmed.contains("cfg_attr(feature = \"store\"")
                || (trimmed.contains("cfg(")
                    && trimmed.contains("feature =")
                    && !PARITY_CFG_FEATURE_FILES.contains(&relative.as_str()))
            {
                if PARITY_LIFECYCLE_GATED_FILES.contains(&relative.as_str()) {
                    lifecycle += 1;
                    *per_file_lifecycle.entry(relative.clone()).or_default() += 1;
                } else if PARITY_PENDING_APPROVAL_FILES.contains(&relative.as_str()) {
                    pending += 1;
                    *per_file_pending.entry(relative.clone()).or_default() += 1;
                } else {
                    errors.push(format!(
                        "{relative}:{}: feature parity gate: new `store` cfg divergence; \
                         parity implementations must serve both channels",
                        index + 1
                    ));
                }
            }
            if trimmed.contains("is_packaged()") {
                if PARITY_RUNTIME_DETECTION_FILES.contains(&relative.as_str())
                    || relative.ends_with("app_identity.rs")
                {
                    *per_file_runtime.entry(relative.clone()).or_default() += 1;
                } else {
                    errors.push(format!(
                        "{relative}:{}: feature parity gate: new runtime package-detection \
                         branch outside the lifecycle allowlist",
                        index + 1
                    ));
                }
            }
        }
        // Baseline drift inside allowlisted files also fails: new sites must
        // be reviewed and the baseline updated deliberately in the same change.
        for (map, baseline, kind) in [
            (
                &per_file_lifecycle,
                PARITY_BASELINE_LIFECYCLE,
                "lifecycle cfg",
            ),
            (
                &per_file_pending,
                PARITY_BASELINE_PENDING,
                "pending-approval cfg",
            ),
            (
                &per_file_runtime,
                PARITY_BASELINE_RUNTIME,
                "runtime is_packaged",
            ),
        ] {
            let actual = map.get(&relative).copied().unwrap_or(0);
            let expected = baseline_count(baseline, &relative);
            if expected != usize::MAX && actual != expected {
                errors.push(format!(
                    "{relative}: feature parity gate: {kind} site count {actual} != \
                     baseline {expected}; a new channel divergence inside an allowlisted \
                     file must be reviewed and the baseline updated deliberately"
                ));
            }
        }
    }
    (lifecycle, pending)
}

/// Files whose (comment-level or real) mention of undocumented shell/audio
/// APIs is inventoried for certification honesty. A new file joining this
/// set must be registered here deliberately, with a certification-notes
/// entry — never by accident.
const UNDOCUMENTED_API_INVENTORY_FILES: &[&str] = &[
    "crates/opentaskbar-app/src/dock/layout/geometry.rs",
    "crates/opentaskbar-app/src/dock/run.rs",
    "crates/opentaskbar-app/src/dock/tray.rs",
    "crates/opentaskbar-app/src/platform/win32.rs",
    "crates/opentaskbar-app/src/ui/settings/window_chrome.rs",
    "crates/opentaskbar-platform/src/core_audio.rs",
    "crates/opentaskbar-platform/src/diagnostics/collect.rs",
    "crates/opentaskbar-platform/src/explorer_tray.rs",
    "crates/opentaskbar-platform/src/live_tray.rs",
    "crates/opentaskbar-platform/src/live_tray/spy.rs",
    "crates/opentaskbar-platform/src/monitors.rs",
    "crates/opentaskbar-platform/src/taskbar_overlay.rs",
    "crates/opentaskbar-platform/src/tray_host.rs",
    "crates/opentaskbar-platform/src/win32_ex.rs",
    "crates/opentaskbar-platform/src/win32_helpers.rs",
    "crates/opentaskbar-shell/src/appbar.rs",
    "crates/opentaskbar-shell/src/flyout_reposition/input.rs",
    "crates/opentaskbar-shell/src/native_tray.rs",
    "crates/opentaskbar-shell/src/session.rs",
    "crates/opentaskbar-shell/src/taskbar.rs",
    "crates/opentaskbar-ui/src/launcher_compat.rs",
];

const UNDOCUMENTED_MARKERS: &[&str] = &[
    "PolicyConfigClient",
    "SetWindowCompositionAttribute",
    "RtlGetVersion",
    "TaskbandHWND",
    "Shell_TrayWnd",
];

/// Store Compliance Gate: package identity/capability/extension inventory,
/// updater and elevated-helper isolation, literal external-process spawns,
/// privacy-policy coverage, and license artifacts. Passing this gate says
/// nothing about feature parity (and vice versa).
fn check_store_compliance(root: &Path, sources: &[(PathBuf, String)], errors: &mut Vec<String>) {
    // Manifest capability/extension inventory.
    let manifest_path = root.join("packaging/msix/AppxManifest.Rust.xml");
    match std::fs::read_to_string(&manifest_path) {
        Ok(xml) => match roxmltree::Document::parse(&xml) {
            Ok(doc) => {
                let mut capabilities = Vec::new();
                let mut has_startup_task = false;
                let mut has_protocol = false;
                for node in doc.descendants() {
                    match node.tag_name().name() {
                        "Capability" | "DeviceCapability" => {
                            if let Some(name) = node.attribute("Name") {
                                capabilities.push(name.to_owned());
                            }
                        }
                        "StartupTask" => {
                            has_startup_task =
                                node.attribute("TaskId") == Some("OpenTaskbarStartup");
                        }
                        "Protocol" => {
                            has_protocol = node.attribute("Name") == Some("opentaskbar");
                        }
                        _ => {}
                    }
                }
                capabilities.sort();
                let expected = [
                    "graphicsCapture",
                    "location",
                    "radios",
                    "runFullTrust",
                    "userNotificationListener",
                ];
                if capabilities != expected {
                    errors.push(format!(
                        "Store compliance gate: manifest capabilities {capabilities:?} \
                             != inventoried {expected:?}; update the certification \
                             justifications together with the manifest"
                    ));
                }
                if !has_startup_task {
                    errors.push(
                        "Store compliance gate: startupTask extension missing or \
                             TaskId != OpenTaskbarStartup"
                            .to_owned(),
                    );
                }
                if !has_protocol {
                    errors.push(
                        "Store compliance gate: windows.protocol extension for \
                             `opentaskbar` missing (URI parity)"
                            .to_owned(),
                    );
                }
                if xml.contains("Updater") {
                    errors.push(
                        "Store compliance gate: updater reference inside the MSIX \
                             manifest"
                            .to_owned(),
                    );
                }
            }
            Err(error) => errors.push(format!(
                "Store compliance gate: manifest does not parse: {error}"
            )),
        },
        Err(error) => errors.push(format!(
            "Store compliance gate: cannot read MSIX manifest: {error}"
        )),
    }

    // License artifacts shipped in the package.
    for artifact in ["LICENSE", "NOTICE"] {
        let path = root.join(artifact);
        let ok = std::fs::metadata(&path).is_ok_and(|meta| meta.len() > 0);
        if !ok {
            errors.push(format!(
                "Store compliance gate: {artifact} missing or empty at repository root"
            ));
        }
    }

    // Privacy policy must cover every network/local-data surface we ship.
    match std::fs::read_to_string(root.join("PRIVACY.md")) {
        Ok(privacy) => {
            let privacy = privacy.to_lowercase();
            for marker in [
                "kraken",
                "marketdata",
                "lrclib",
                "twitch",
                "clipboard history",
                "per-process network monitor",
                "custom widget",
            ] {
                if !privacy.contains(marker) {
                    errors.push(format!(
                        "Store compliance gate: PRIVACY.md does not mention `{marker}`"
                    ));
                }
            }
        }
        Err(error) => errors.push(format!(
            "Store compliance gate: cannot read PRIVACY.md: {error}"
        )),
    }

    // Undocumented-API and elevated-helper inventories.
    for (file, text) in sources
        .iter()
        .filter(|(file, _)| is_production_source(file))
    {
        let relative = relative_slash(root, file);
        let mentions_undocumented = UNDOCUMENTED_MARKERS.iter().any(|m| text.contains(m));
        if mentions_undocumented && !UNDOCUMENTED_API_INVENTORY_FILES.contains(&relative.as_str()) {
            errors.push(format!(
                "{relative}: undocumented-API inventory changed; register the file in \
                 policy.rs together with its certification-notes entry"
            ));
        }
        if text.contains("HighestAvailable")
            && relative != "crates/opentaskbar-platform/src/net_monitor/setup.rs"
        {
            errors.push(format!(
                "{relative}: elevated-task surface outside the inventoried \
                 NetMonitor setup (HighestAvailable)"
            ));
        }
        // Literal external-program spawns: inventoried programs only.
        for (index, line) in text.lines().enumerate() {
            let Some(start) = line.find("Command::new(\"") else {
                continue;
            };
            let rest = &line[start + "Command::new(\"".len()..];
            let Some(end) = rest.find('"') else {
                continue;
            };
            let program = &rest[..end];
            let allowed = matches!(
                (relative.as_str(), program),
                (
                    "crates/opentaskbar-widgets/src/telemetry/git_status.rs",
                    "git"
                ) | (
                    "crates/opentaskbar-widgets-ui/src/shutdown_timer.rs",
                    "shutdown.exe"
                )
            );
            if !allowed {
                errors.push(format!(
                    "{relative}:{}: literal external spawn `{program}` is not in the \
                     inventoried allowlist (resolve absolute paths; prefer in-process APIs)",
                    index + 1
                ));
            }
        }
    }
}

/// Release Readiness Gate (independent of the two gates above): a submission
/// may not be built from a tree that still contains tracked
/// PENDING_APPROVAL blockers in the *submitted* configuration, unknown flag
/// provenance, or a placeholder sparse-package Publisher. This gate prints
/// blockers instead of failing packaging outright — run explicitly before a
/// submission build: `cargo xtask gate readiness`.
fn readiness_blockers(root: &Path) -> Vec<String> {
    let mut blockers = Vec::new();
    // Flag provenance: the regenerated set is licensed; the marker sentence
    // must be gone for readiness.
    match std::fs::read_to_string(root.join("resources/assets/flags/LICENSE.txt")) {
        Ok(text) if text.contains("PROVENANCE: UNKNOWN") => {
            blockers.push(
                "flag assets: provenance still UNKNOWN (regenerate from lipis/flag-icons)"
                    .to_owned(),
            );
        }
        Ok(_) => {}
        Err(error) => blockers.push(format!("flag LICENSE.txt unreadable: {error}")),
    }
    // Sparse manifest must not ship the placeholder publisher into a build.
    match std::fs::read_to_string(root.join("packaging/sparse/AppxManifest.xml")) {
        Ok(text) if text.contains("REPLACE-WITH-SPARSE-SIGNING-CERTIFICATE-SUBJECT") => {
            blockers.push(
                "sparse package: Publisher is still the placeholder \
                 (replace with the signing certificate subject)"
                    .to_owned(),
            );
        }
        Ok(_) => {}
        Err(error) => blockers.push(format!("sparse manifest unreadable: {error}")),
    }
    // Pending-approval divergences remain tracked blockers by construction:
    // tray spy / overlay tap compiled out of store builds, PolicyConfig.
    for file in PENDING_APPROVAL_FILES {
        blockers.push(format!(
            "PENDING_APPROVAL divergence remains in {file} (Microsoft decision required)"
        ));
    }
    blockers
}

const PENDING_APPROVAL_FILES: &[&str] = &[
    "crates/opentaskbar-platform/src/live_tray/spy.rs (live tray observer)",
    "crates/opentaskbar-platform/src/taskbar_overlay.rs (TaskbandHWND tap)",
    "crates/opentaskbar-platform/src/core_audio.rs (PolicyConfigClient default-audio switch)",
    "crates/opentaskbar-app/src/widgets/custom_widgets.rs (sidecar execution, Policy 10.2.2 interpretation)",
    "crates/opentaskbar-platform/src/net_monitor/setup.rs (elevated helper architecture)",
];

pub fn run_readiness() -> Result<String, Vec<String>> {
    let root = repo_root();
    let blockers = readiness_blockers(&root);
    if blockers.is_empty() {
        Ok("Release readiness gate OK: no tracked blockers".to_owned())
    } else {
        Err(blockers
            .into_iter()
            .map(|b| format!("NOT READY: {b}"))
            .collect())
    }
}

pub fn run() -> Result<String, Vec<String>> {
    let root = repo_root();
    let mut errors = Vec::new();
    let sources = crate::sources::policy_sources(&root, &mut errors);
    run_with_sources(&sources, errors)
}

pub(crate) fn run_with_sources(
    sources: &[(PathBuf, String)],
    mut errors: Vec<String>,
) -> Result<String, Vec<String>> {
    let root = repo_root();
    check_flags(&root, &mut errors)?;
    check_source_rules(sources, &mut errors);
    check_settings_design(&root, &mut errors);
    check_store_tray_isolation(&root, &mut errors)?;
    let (lifecycle_gates, pending_approval_gates) =
        check_feature_parity(&root, sources, &mut errors);
    check_store_compliance(&root, sources, &mut errors);
    crate::notice::check(&root, &mut errors);
    if errors.is_empty() {
        Ok(format!(
            "Policy gate OK: flag assets, logging, path contract, Settings design and Store tray isolation; \
             feature parity gate OK ({lifecycle_gates} lifecycle-differentiated gates, \
             {pending_approval_gates} PENDING_APPROVAL blockers tracked, none approved); \
             store compliance gate OK (manifest, licenses, privacy, inventories); \
             NOTICE matches Cargo.lock"
        ))
    } else {
        Err(errors)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_color_rule_distinguishes_theme_roles_and_comments() {
        assert!(has_literal_ui_color(".bg(rgba(0x1234_56ff))"));
        assert!(has_literal_ui_color(".text_color(rgb(0x123456))"));
        assert!(!has_literal_ui_color(".bg(rgba(theme.surface))"));
        assert!(!has_literal_ui_color("// Example: rgba(0x123456ff)"));
    }

    #[test]
    fn group_editor_type_rule_distinguishes_roles_and_glyph_metrics() {
        assert!(has_literal_type_size(".text_size(px(13.0))"));
        assert!(has_literal_type_size(".font_size(14.0)"));
        assert!(has_literal_type_size(".line_height(px(16.0))"));
        assert!(!has_literal_type_size(
            ".text_size(px(fonts::scaled_role_size(TypeRole::Control)))"
        ));
        assert!(!has_literal_type_size(".line_height(px(size))"));
        assert!(!has_literal_type_size("// .font_size(14.0)"));
    }

    #[test]
    fn plainui_control_rule_detects_local_standard_controls() {
        assert_eq!(
            plainui_control_definition("pub(crate) struct Button<T> {"),
            Some("Button")
        );
        assert_eq!(
            plainui_control_definition("  struct Slider {"),
            Some("Slider")
        );
        assert_eq!(
            plainui_control_definition("pub(in crate::pages) struct Tooltip;"),
            Some("Tooltip")
        );
        assert_eq!(plainui_control_definition("struct ButtonColors {"), None);
        assert_eq!(
            plainui_control_definition("use plainui::components::Button;"),
            None
        );
        assert_eq!(plainui_control_definition("// struct Button {"), None);
    }

    #[test]
    fn captured_sources_are_checked_and_test_directories_are_excluded_from_parity() {
        let root = Path::new("repository");
        let sources = vec![
            (
                root.join("crates/opentaskbar-core/src/lib.rs"),
                "println!(\"unexpected\");\n#[cfg(feature = \"store\")]".to_owned(),
            ),
            (
                root.join("crates/opentaskbar-core/src/tests/example.rs"),
                "#[cfg(feature = \"store\")]".to_owned(),
            ),
        ];
        let mut errors = Vec::new();
        check_source_rules(&sources, &mut errors);
        check_feature_parity(root, &sources, &mut errors);
        assert_eq!(errors.len(), 2);
        assert!(
            errors
                .iter()
                .any(|error| error.contains("use opentaskbar_core::log"))
        );
        assert!(
            errors
                .iter()
                .any(|error| error.contains("new `store` cfg divergence"))
        );
    }
}
