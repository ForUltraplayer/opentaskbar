# Troubleshooting

This guide covers common issues when installing or running OpenTaskbar on Windows 10 (2004+) and Windows 11, along with safe recovery steps and how to collect useful logs for bug reports.

## Windows Taskbar Does Not Reappear

OpenTaskbar records the native Windows taskbar state in a recovery journal before hiding it and attempts to restore it automatically on exit or crash via its embedded watchdog. Automatic recovery is not guaranteed in every failure scenario (for example, after an Explorer hang or unexpected shell state).

If the native taskbar stays hidden or visually blank after an exit:

1. Replay the recovery journal manually in PowerShell from the folder containing the OpenTaskbar executable:
   ```powershell
   .\OpenTaskBar.exe --restore
   ```
   If the executable is located in another folder, provide the full path (for example, `& "C:\path\to\OpenTaskBar.exe" --restore`).
2. If the taskbar strip still appears blank, restart Windows Explorer from **Task Manager** (`explorer.exe`). Note that restarting Explorer will briefly close the desktop shell and may close or refresh open File Explorer windows.
3. To keep the native Windows taskbar visible while still using the dock, disable taskbar replacement in Settings (`ReplaceWindowsTaskbar`).

## Settings Window or Dock Fails to Render Properly

If you hit GPU driver glitches, blank windows, or rendering issues, run the following commands in PowerShell from the folder containing the OpenTaskbar executable (or use the full path if it is in another directory):

- Launch with software rendering to isolate GPU-specific problems:
  ```powershell
  .\OpenTaskBar.exe --software-render
  ```
- Open only the Settings window without starting the dock:
  ```powershell
  .\OpenTaskBar.exe --settings
  ```

If software rendering avoids the issue, include your GPU model, driver version, monitor count, resolution, and DPI scaling when reporting the bug.

## Safe Mode and Diagnostic Packages

Safe Mode starts a read-only troubleshooting session: the native Windows taskbar stays visible, no global input hooks, hotkeys, widgets or Dynamic Island run, and the default theme is used. Settings are never written during the session, so a broken configuration is not made worse.

```powershell
.\OpenTaskBar.exe --safe-mode
```

The individual pieces can be disabled separately with `--disable-hooks`, `--disable-widgets` and `--no-hide-taskbar`. A previously hidden taskbar is restored by the normal startup recovery before the dock starts; `--restore` still works afterwards.

To collect data for a bug report, open **Settings ▸ Troubleshooting** and choose which sections to include, create a preview, review the exact file contents, and save the package where you want. The same package can be produced without the UI:

```powershell
.\OpenTaskBar.exe --export-diagnostics
.\OpenTaskBar.exe --export-diagnostics D:\tmp\opentaskbar-diagnostics.zip
```

A package contains system information, an allowlisted settings snapshot, redacted log files, a crash summary and a recovery-journal summary. Secrets, clipboard history, notes, todo data, personal documents, unknown settings keys and personal paths are excluded by design, and redaction is best-effort: **review the package before sharing it**. Nothing is uploaded automatically.

## Windows SmartScreen or Antivirus Warnings

- Community **MSI**, **portable EXE**, and **portable ZIP** downloads from [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) are currently unsigned and may trigger Windows SmartScreen or antivirus heuristics (historically more common on `x86` builds).
- Packages installed from the [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8) are signed by the Store during distribution.
- Always verify GitHub Releases downloads against the release's `checksums.txt` (SHA-256) and SLSA provenance attestations:
  ```powershell
  Get-FileHash .\OpenTaskbar-x64.msi -Algorithm SHA256
  ```
- See [`distribution.md`](distribution.md) for official download channels and verification details.

## MSI Repair or Uninstall Behavior

- **Destination Folder is greyed out during repair or uninstall:** This is expected; the installer reuses the recorded per-user install folder. To move OpenTaskbar to another directory, uninstall it and reinstall into the new folder.
- **Per-user only:** The MSI installer does not support machine-wide installs (`ALLUSERS=1` or `ALLUSERS=2`). Run it as the user who will run the dock.
- User data under `%LOCALAPPDATA%\OpenTaskbar\` is preserved across upgrades and uninstalls.

## Locating Logs and Data Files

OpenTaskbar stores its configuration, themes, and logs in `%LOCALAPPDATA%\OpenTaskbar\`:

| Path | Purpose |
| :--- | :--- |
| `log.txt` | Current session diagnostics |
| `log.old.txt` | Previous session diagnostics |
| `settings.json` | Preferences, dock geometry, pins, and widget settings |
| `taskbar-state.txt`, `flyout-positions.txt` | Recovery journals for the native taskbar and flyouts |
| `Themes\` | Installed theme packs |
| `secrets\` | DPAPI-protected provider credentials (do not share) |

Before attaching logs or screenshots to a GitHub issue, remove any personal tokens, API keys, email addresses, or private file paths. Never share anything from the `secrets\` directory.

## Reporting a Bug Safely

Use the [Bug Report](https://github.com/alztrk/opentaskbar/issues/new?template=bug_report.yml) form and include:

- OpenTaskbar version (e.g. from the release tag or executable properties)
- Installation method (MSI, portable EXE, portable ZIP, or Microsoft Store MSIX)
- Architecture (`x64` or `x86`)
- Windows version and build number
- Monitor setup, resolution, DPI scaling, and GPU
- Clear reproduction steps, expected behavior, and actual behavior
- Sanitized excerpts from `log.txt` / `log.old.txt`

> **Safety reminder:** Never run unsolicited PowerShell commands or scripts posted in GitHub issue comments claiming to fix crashes or taskbar issues.
