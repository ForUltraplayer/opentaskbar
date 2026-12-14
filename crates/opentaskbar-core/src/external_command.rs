//! Typed parser, validator, and JSON catalog for external Command Palette / launcher actions.
//!
//! Accepts both `opentaskbar://...` deep-link URIs and plain CLI strings passed via
//! `--command <cmd>`, normalizes arguments, rejects unsafe payloads, and produces the
//! canonical wire payload forwarded over `WM_COPYDATA` to the running dock instance.

use std::fmt;

use serde::Serialize;

use crate::settings;

/// URI scheme for OpenTaskBar deep links (`opentaskbar://...`).
pub const URI_SCHEME: &str = "opentaskbar";
/// URI scheme prefix including separator.
pub const URI_PREFIX: &str = "opentaskbar://";
/// Maximum accepted raw input byte length (both URI and CLI forms).
pub const MAX_COMMAND_BYTES: usize = 512;
/// Unique `COPYDATASTRUCT.dwData` tag identifying an OpenTaskBar external command payload.
/// Chosen outside `SHELLTRAYDATA` (`1`) so it can never collide with Win32 tray packets.
pub const COPYDATA_MAGIC: usize = 0x4F54_4243; // "OTBC"
/// Window class name registered by the running dock command receiver.
pub const DOCK_COMMAND_WINDOW_CLASS: &str = "OpenTaskBarDock";
/// CLI flag used to invoke a single external command.
pub const CLI_COMMAND_ARG: &str = "--command";
/// CLI flags that print the supported command catalog as JSON and exit 0.
pub const CLI_LIST_COMMANDS_ARG: &str = "--list-commands";
pub const CLI_EXPORT_COMMANDS_ARG: &str = "--export-commands";
/// CLI flag used when launching Settings directly to a named section.
pub const CLI_SETTINGS_SECTION_ARG: &str = "--settings-section";

/// Target page when opening the Settings window via `open-settings/<section>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsSection {
    Dock,
    Animations,
    Widgets,
    DynamicIsland,
    Displays,
    Themes,
    AiAccounts,
    Shortcuts,
    Preferences,
    About,
}

impl SettingsSection {
    /// (section, canonical slug, accepted aliases) in navigation order; the
    /// single listing behind `slug`, `parse`, and `ALL`.
    const TABLE: &[(Self, &str, &[&str])] = &[
        (Self::Dock, "dock", &[]),
        (Self::Animations, "animations", &["animation"]),
        (Self::Widgets, "widgets", &["widget"]),
        (
            Self::DynamicIsland,
            "island",
            &["dynamic-island", "dynamicisland"],
        ),
        (Self::Displays, "displays", &["display", "monitors"]),
        (Self::Themes, "themes", &["theme", "appearance"]),
        (Self::AiAccounts, "ai-accounts", &["aiaccounts", "ai"]),
        (Self::Shortcuts, "shortcuts", &["hotkeys", "keys"]),
        (
            Self::Preferences,
            "preferences",
            &["general", "system", "advanced"],
        ),
        (Self::About, "about", &[]),
    ];

    /// Canonical lowercase slug used in URIs, CLI arguments, and `--settings-section`.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        let mut index = 0;
        while index < Self::TABLE.len() {
            if Self::TABLE[index].0 as u8 == self as u8 {
                return Self::TABLE[index].1;
            }
            index += 1;
        }
        ""
    }

    /// All supported canonical section slugs in navigation order.
    pub const ALL: [Self; 10] = [
        Self::Dock,
        Self::Animations,
        Self::Widgets,
        Self::DynamicIsland,
        Self::Displays,
        Self::Themes,
        Self::AiAccounts,
        Self::Shortcuts,
        Self::Preferences,
        Self::About,
    ];

    /// Parses a section slug (case-insensitive, accepting friendly aliases).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let needle = raw.trim().to_ascii_lowercase();
        Self::TABLE
            .iter()
            .find(|(_, slug, aliases)| needle == *slug || aliases.contains(&needle.as_str()))
            .map(|(section, _, _)| *section)
    }
}

/// Validated external action that can be triggered from a Command Palette, launcher,
/// `opentaskbar://` URI, or CLI `--command` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalCommand {
    /// Opens OpenTaskBar Settings, optionally jumping directly to a specific page.
    OpenSettings { section: Option<SettingsSection> },
    /// Toggles (opens or dismisses) a widget's flyout using its canonical widget ID.
    ToggleFlyout { widget_id: String },
    /// Toggles dock visibility (shows if hidden, hides if visible).
    ToggleDock,
    /// Reveals the dock.
    ShowDock,
    /// Hides the dock.
    HideDock,
    /// Starts or pauses the Focus timer.
    ToggleFocus,
    /// Reloads settings from disk live.
    ReloadSettings,
    /// Expands or collapses the Dynamic Island if enabled.
    ToggleIsland,
    /// Cleanly exits OpenTaskBar and restores the Windows taskbar.
    Quit,
}

impl ExternalCommand {
    /// Canonical wire string (without scheme) forwarded over `WM_COPYDATA` and accepted by `--command`.
    #[must_use]
    pub fn to_wire_payload(&self) -> String {
        match self {
            Self::OpenSettings { section: None } => "open-settings".to_owned(),
            Self::OpenSettings {
                section: Some(section),
            } => format!("open-settings/{}", section.slug()),
            Self::ToggleFlyout { widget_id } => format!("toggle-flyout/{widget_id}"),
            Self::ToggleDock => "toggle-dock".to_owned(),
            Self::ShowDock => "show-dock".to_owned(),
            Self::HideDock => "hide-dock".to_owned(),
            Self::ToggleFocus => "toggle-focus".to_owned(),
            Self::ReloadSettings => "reload-settings".to_owned(),
            Self::ToggleIsland => "toggle-island".to_owned(),
            Self::Quit => "quit".to_owned(),
        }
    }

    /// Canonical `opentaskbar://...` deep-link URI for this command.
    #[must_use]
    pub fn to_canonical_uri(&self) -> String {
        format!("{URI_PREFIX}{}", self.to_wire_payload())
    }
}

/// Rejection reasons for untrusted external command inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalCommandError {
    Empty,
    PayloadTooLarge { len: usize, max: usize },
    ControlCharacter,
    InvalidScheme,
    UnsafeCharacters,
    UnknownCommand,
    MissingArgument,
    InvalidArgument,
}

impl fmt::Display for ExternalCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("command must not be empty"),
            Self::PayloadTooLarge { len, max } => {
                write!(f, "command payload too large ({len} bytes; max {max})")
            }
            Self::ControlCharacter => f.write_str("command contains control characters"),
            Self::InvalidScheme => f.write_str("unsupported URI scheme; expected opentaskbar://"),
            Self::UnsafeCharacters => f.write_str("command contains disallowed characters"),
            Self::UnknownCommand => f.write_str("unknown command"),
            Self::MissingArgument => f.write_str("command requires an argument"),
            Self::InvalidArgument => f.write_str("invalid command argument"),
        }
    }
}

impl std::error::Error for ExternalCommandError {}

/// No-argument commands reject any `/argument` suffix.
fn no_arg(
    arg: Option<&str>,
    command: ExternalCommand,
) -> Result<ExternalCommand, ExternalCommandError> {
    if arg.is_some() {
        Err(ExternalCommandError::InvalidArgument)
    } else {
        Ok(command)
    }
}

/// Validates and parses either an `opentaskbar://...` URI or a plain CLI command string.
pub fn parse_external_command(raw: &str) -> Result<ExternalCommand, ExternalCommandError> {
    if raw.len() > MAX_COMMAND_BYTES {
        return Err(ExternalCommandError::PayloadTooLarge {
            len: raw.len(),
            max: MAX_COMMAND_BYTES,
        });
    }
    if raw.chars().any(char::is_control) {
        return Err(ExternalCommandError::ControlCharacter);
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ExternalCommandError::Empty);
    }

    let body = if let Some((scheme, rest)) = trimmed.split_once("://") {
        if !scheme.eq_ignore_ascii_case(URI_SCHEME) {
            return Err(ExternalCommandError::InvalidScheme);
        }
        rest
    } else if let Some((scheme_candidate, _)) = trimmed.split_once(':') {
        // Reject scheme-like prefixes such as `javascript:...` or `mailto:...` while still
        // permitting plain `toggle-flyout/custom:my-widget`.
        if !scheme_candidate.contains('/') {
            return Err(ExternalCommandError::InvalidScheme);
        }
        trimmed
    } else {
        trimmed
    };

    // Disallow query strings, fragments, backslashes, path traversal, or non-ASCII injection.
    if body.contains('?')
        || body.contains('#')
        || body.contains('\\')
        || body.contains("..")
        || !body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'/' | b':'))
    {
        return Err(ExternalCommandError::UnsafeCharacters);
    }

    let normalized = body.trim_matches('/');
    if normalized.is_empty() {
        return Err(ExternalCommandError::Empty);
    }

    let mut segments = normalized.split('/');
    let action = segments.next().ok_or(ExternalCommandError::Empty)?;
    let arg = segments.next();
    if segments.next().is_some() {
        return Err(ExternalCommandError::InvalidArgument);
    }

    match action.to_ascii_lowercase().as_str() {
        "open-settings" => match arg {
            None => Ok(ExternalCommand::OpenSettings { section: None }),
            Some(sec) if !sec.is_empty() => {
                let section =
                    SettingsSection::parse(sec).ok_or(ExternalCommandError::InvalidArgument)?;
                Ok(ExternalCommand::OpenSettings {
                    section: Some(section),
                })
            }
            Some(_) => Err(ExternalCommandError::InvalidArgument),
        },
        "toggle-flyout" => {
            let raw_id = arg.ok_or(ExternalCommandError::MissingArgument)?;
            let canonical =
                resolve_flyout_widget_id(raw_id).ok_or(ExternalCommandError::InvalidArgument)?;
            Ok(ExternalCommand::ToggleFlyout {
                widget_id: canonical,
            })
        }
        "toggle-dock" => no_arg(arg, ExternalCommand::ToggleDock),
        "show-dock" => no_arg(arg, ExternalCommand::ShowDock),
        "hide-dock" => no_arg(arg, ExternalCommand::HideDock),
        "toggle-focus" => no_arg(arg, ExternalCommand::ToggleFocus),
        "reload-settings" => no_arg(arg, ExternalCommand::ReloadSettings),
        "toggle-island" => no_arg(arg, ExternalCommand::ToggleIsland),
        "quit" => no_arg(arg, ExternalCommand::Quit),
        _ => Err(ExternalCommandError::UnknownCommand),
    }
}

/// Validates and canonicalizes a widget ID for `toggle-flyout/<widget_id>`.
fn resolve_flyout_widget_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(canonical) = settings::canonical_builtin_widget_id(trimmed) {
        return Some(canonical.to_owned());
    }
    if let Some(slug) = settings::custom_widget_slug(trimmed) {
        return Some(format!("custom:{slug}"));
    }
    None
}

/// CLI action extracted from process arguments (excluding `argv[0]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CliAction {
    /// Print the supported command catalog as JSON and exit 0.
    ListCommands,
    /// Forward/execute a parsed external command (or reject an invalid one).
    Command(Result<ExternalCommand, ExternalCommandError>),
    /// Normal application startup (no external command arguments present).
    None,
}

/// Inspects CLI arguments for `--list-commands`, `--export-commands`, `--command <cmd>`,
/// `--command=<cmd>`, or an `opentaskbar://...` deep-link argument.
#[must_use]
pub fn parse_cli_action<I, S>(args: I) -> CliAction
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_owned()).collect();

    if items
        .iter()
        .any(|a| a == CLI_LIST_COMMANDS_ARG || a == CLI_EXPORT_COMMANDS_ARG)
    {
        return CliAction::ListCommands;
    }

    let mut iter = items.iter();
    while let Some(arg) = iter.next() {
        if arg == CLI_COMMAND_ARG {
            return match iter.next() {
                Some(value) => CliAction::Command(parse_external_command(value)),
                None => CliAction::Command(Err(ExternalCommandError::MissingArgument)),
            };
        }
        if let Some(value) = arg.strip_prefix("--command=") {
            return CliAction::Command(parse_external_command(value));
        }
        if arg
            .get(..URI_PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(URI_PREFIX))
        {
            return CliAction::Command(parse_external_command(arg));
        }
    }

    CliAction::None
}

/// Extracts `--settings-section <slug>` or `--settings-section=<slug>` from CLI arguments.
#[must_use]
pub fn parse_settings_section_arg<I, S>(args: I) -> Option<SettingsSection>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        let arg = arg.as_ref();
        if let Some(value) = arg.strip_prefix("--settings-section=") {
            return SettingsSection::parse(value);
        }
        if arg == CLI_SETTINGS_SECTION_ARG {
            return iter.next().and_then(|v| SettingsSection::parse(v.as_ref()));
        }
    }
    None
}

#[derive(Serialize)]
struct CommandCatalog<'a> {
    schema_version: u32,
    uri_scheme: &'a str,
    cli_flag: &'a str,
    commands: Vec<CommandCatalogEntry<'a>>,
    settings_sections: Vec<&'a str>,
    widget_ids: &'a [&'a str],
}

#[derive(Serialize)]
struct CommandCatalogEntry<'a> {
    id: &'a str,
    uri: String,
    cli: String,
    description: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    examples: Vec<&'a str>,
}

/// Catalog entry for a no-argument command: uri/cli derive from the id.
fn simple_catalog_entry<'a>(
    id: &'a str,
    description: &'a str,
    examples: Vec<&'a str>,
) -> CommandCatalogEntry<'a> {
    CommandCatalogEntry {
        id,
        uri: format!("{URI_PREFIX}{id}"),
        cli: format!("OpenTaskBar.exe --command {id}"),
        description,
        examples,
    }
}

/// Builds the machine-readable JSON catalog printed by `--list-commands` and `--export-commands`.
#[must_use]
pub fn commands_catalog_json() -> String {
    let catalog = CommandCatalog {
        schema_version: 1,
        uri_scheme: URI_SCHEME,
        cli_flag: CLI_COMMAND_ARG,
        commands: vec![
            CommandCatalogEntry {
                id: "open-settings",
                uri: "opentaskbar://open-settings[/<section>]".to_owned(),
                cli: "OpenTaskBar.exe --command open-settings[/<section>]".to_owned(),
                description: "Open OpenTaskBar Settings, optionally jumping directly to a section.",
                examples: vec![
                    "opentaskbar://open-settings",
                    "opentaskbar://open-settings/widgets",
                    "opentaskbar://open-settings/themes",
                    "opentaskbar://open-settings/preferences",
                ],
            },
            CommandCatalogEntry {
                id: "toggle-flyout",
                uri: "opentaskbar://toggle-flyout/<widget_id>".to_owned(),
                cli: "OpenTaskBar.exe --command toggle-flyout/<widget_id>".to_owned(),
                description: "Toggle a widget flyout open or closed.",
                examples: vec![
                    "opentaskbar://toggle-flyout/weather",
                    "opentaskbar://toggle-flyout/battery",
                    "opentaskbar://toggle-flyout/audio",
                    "opentaskbar://toggle-flyout/focus",
                    "opentaskbar://toggle-flyout/quicksettings",
                    "opentaskbar://toggle-flyout/netspeed",
                    "opentaskbar://toggle-flyout/stats",
                ],
            },
            simple_catalog_entry(
                "toggle-dock",
                "Toggle dock visibility between shown and hidden.",
                vec![],
            ),
            simple_catalog_entry("show-dock", "Reveal the dock.", vec![]),
            simple_catalog_entry("hide-dock", "Hide the dock until shown again.", vec![]),
            simple_catalog_entry("toggle-focus", "Start or pause the Focus timer.", vec![]),
            simple_catalog_entry(
                "reload-settings",
                "Reload settings from disk without restarting the dock.",
                vec![],
            ),
            simple_catalog_entry(
                "toggle-island",
                "Expand or collapse the Dynamic Island when enabled.",
                vec![],
            ),
            simple_catalog_entry(
                "quit",
                "Exit OpenTaskBar cleanly and restore the Windows taskbar.",
                vec![],
            ),
        ],
        settings_sections: SettingsSection::ALL.iter().map(|s| s.slug()).collect(),
        widget_ids: &settings::SUPPORTED_WIDGET_IDS,
    };

    serde_json::to_string_pretty(&catalog).unwrap_or_else(|_| "{}".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_supported_uris_and_cli_commands() {
        assert_eq!(
            parse_external_command("opentaskbar://open-settings"),
            Ok(ExternalCommand::OpenSettings { section: None })
        );
        assert_eq!(
            parse_external_command("open-settings"),
            Ok(ExternalCommand::OpenSettings { section: None })
        );
        assert_eq!(
            parse_external_command("opentaskbar://open-settings/widgets"),
            Ok(ExternalCommand::OpenSettings {
                section: Some(SettingsSection::Widgets)
            })
        );
        assert_eq!(
            parse_external_command("OPENTASKBAR://Open-Settings/General/"),
            Ok(ExternalCommand::OpenSettings {
                section: Some(SettingsSection::Preferences)
            })
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-flyout/weather"),
            Ok(ExternalCommand::ToggleFlyout {
                widget_id: "Weather".to_owned()
            })
        );
        assert_eq!(
            parse_external_command("toggle-flyout/stats"),
            Ok(ExternalCommand::ToggleFlyout {
                widget_id: "SystemStats".to_owned()
            })
        );
        assert_eq!(
            parse_external_command("toggle-flyout/quicksettings"),
            Ok(ExternalCommand::ToggleFlyout {
                widget_id: "QuickSettings".to_owned()
            })
        );
        assert_eq!(
            parse_external_command("toggle-flyout/netspeed"),
            Ok(ExternalCommand::ToggleFlyout {
                widget_id: "NetSpeed".to_owned()
            })
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-flyout/custom:my-widget_1"),
            Ok(ExternalCommand::ToggleFlyout {
                widget_id: "custom:my-widget_1".to_owned()
            })
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-dock"),
            Ok(ExternalCommand::ToggleDock)
        );
        assert_eq!(
            parse_external_command("show-dock"),
            Ok(ExternalCommand::ShowDock)
        );
        assert_eq!(
            parse_external_command("hide-dock"),
            Ok(ExternalCommand::HideDock)
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-focus"),
            Ok(ExternalCommand::ToggleFocus)
        );
        assert_eq!(
            parse_external_command("opentaskbar://reload-settings"),
            Ok(ExternalCommand::ReloadSettings)
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-island"),
            Ok(ExternalCommand::ToggleIsland)
        );
        assert_eq!(
            parse_external_command("opentaskbar://quit"),
            Ok(ExternalCommand::Quit)
        );
    }

    #[test]
    fn wire_and_uri_round_trip() {
        let samples = [
            ExternalCommand::OpenSettings { section: None },
            ExternalCommand::OpenSettings {
                section: Some(SettingsSection::Widgets),
            },
            ExternalCommand::ToggleFlyout {
                widget_id: "Weather".to_owned(),
            },
            ExternalCommand::ToggleDock,
            ExternalCommand::ShowDock,
            ExternalCommand::HideDock,
            ExternalCommand::ToggleFocus,
            ExternalCommand::ReloadSettings,
            ExternalCommand::ToggleIsland,
            ExternalCommand::Quit,
        ];
        for cmd in samples {
            assert_eq!(
                parse_external_command(&cmd.to_wire_payload()),
                Ok(cmd.clone())
            );
            assert_eq!(parse_external_command(&cmd.to_canonical_uri()), Ok(cmd));
        }
    }

    #[test]
    fn rejects_invalid_schemes_control_chars_oversized_and_unsafe_payloads() {
        assert_eq!(parse_external_command(""), Err(ExternalCommandError::Empty));
        assert_eq!(
            parse_external_command("   "),
            Err(ExternalCommandError::Empty)
        );
        assert_eq!(
            parse_external_command("opentaskbar://"),
            Err(ExternalCommandError::Empty)
        );
        assert_eq!(
            parse_external_command("http://open-settings"),
            Err(ExternalCommandError::InvalidScheme)
        );
        assert_eq!(
            parse_external_command("javascript:alert(1)"),
            Err(ExternalCommandError::InvalidScheme)
        );
        assert_eq!(
            parse_external_command("file:///C:/Windows/cmd.exe"),
            Err(ExternalCommandError::InvalidScheme)
        );
        let oversized = format!(
            "opentaskbar://toggle-flyout/{}",
            "a".repeat(MAX_COMMAND_BYTES)
        );
        assert!(matches!(
            parse_external_command(&oversized),
            Err(ExternalCommandError::PayloadTooLarge { .. })
        ));
        assert_eq!(
            parse_external_command("opentaskbar://quit\n"),
            Err(ExternalCommandError::ControlCharacter)
        );
        assert_eq!(
            parse_external_command("opentaskbar://quit\0"),
            Err(ExternalCommandError::ControlCharacter)
        );
        assert_eq!(
            parse_external_command("opentaskbar://open-settings?foo=bar"),
            Err(ExternalCommandError::UnsafeCharacters)
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-flyout/../secret"),
            Err(ExternalCommandError::UnsafeCharacters)
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-flyout/weather\\bad"),
            Err(ExternalCommandError::UnsafeCharacters)
        );
        assert_eq!(
            parse_external_command("opentaskbar://unknown-action"),
            Err(ExternalCommandError::UnknownCommand)
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-flyout"),
            Err(ExternalCommandError::MissingArgument)
        );
        assert_eq!(
            parse_external_command("opentaskbar://toggle-flyout/not-a-real-widget"),
            Err(ExternalCommandError::InvalidArgument)
        );
        assert_eq!(
            parse_external_command("opentaskbar://open-settings/nonexistent-page"),
            Err(ExternalCommandError::InvalidArgument)
        );
        assert_eq!(
            parse_external_command("opentaskbar://quit/extra"),
            Err(ExternalCommandError::InvalidArgument)
        );
    }

    #[test]
    fn parses_cli_actions_and_settings_section_args() {
        assert_eq!(
            parse_cli_action(["--list-commands"]),
            CliAction::ListCommands
        );
        assert_eq!(
            parse_cli_action(["--export-commands"]),
            CliAction::ListCommands
        );
        assert_eq!(
            parse_cli_action(["--command", "toggle-focus"]),
            CliAction::Command(Ok(ExternalCommand::ToggleFocus))
        );
        assert_eq!(
            parse_cli_action(["--command=toggle-flyout/audio"]),
            CliAction::Command(Ok(ExternalCommand::ToggleFlyout {
                widget_id: "Audio".to_owned()
            }))
        );
        assert_eq!(
            parse_cli_action(["opentaskbar://open-settings/widgets"]),
            CliAction::Command(Ok(ExternalCommand::OpenSettings {
                section: Some(SettingsSection::Widgets)
            }))
        );
        assert_eq!(
            parse_cli_action(["--command"]),
            CliAction::Command(Err(ExternalCommandError::MissingArgument))
        );
        assert_eq!(parse_cli_action(["--settings"]), CliAction::None);

        assert_eq!(
            parse_settings_section_arg(["--settings", "--settings-section", "widgets"]),
            Some(SettingsSection::Widgets)
        );
        assert_eq!(
            parse_settings_section_arg(["--settings-section=island"]),
            Some(SettingsSection::DynamicIsland)
        );
        assert_eq!(
            parse_settings_section_arg(["--settings-section=unknown"]),
            None
        );
    }

    #[test]
    fn commands_catalog_json_is_valid_and_complete() {
        let raw = commands_catalog_json();
        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["uri_scheme"], "opentaskbar");
        assert_eq!(parsed["cli_flag"], "--command");
        let commands = parsed["commands"].as_array().unwrap();
        assert!(commands.len() >= 9);
        assert!(commands.iter().any(|c| c["id"] == "open-settings"));
        assert!(commands.iter().any(|c| c["id"] == "toggle-flyout"));
        assert!(commands.iter().any(|c| c["id"] == "toggle-dock"));
        assert!(commands.iter().any(|c| c["id"] == "toggle-focus"));
        assert!(commands.iter().any(|c| c["id"] == "toggle-island"));
        assert!(commands.iter().any(|c| c["id"] == "quit"));
    }
}
