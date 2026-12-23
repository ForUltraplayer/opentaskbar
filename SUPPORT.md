# Support

Thank you for using OpenTaskbar. Use the channels below to get help, report bugs, or suggest features.

## Where to Get Help

- **Installation & setup:** Read [`docs/guides/installing.md`](docs/guides/installing.md) for MSI, portable EXE/ZIP, silent deployment, and package-manager instructions.
- **Distribution channels & download verification:** See [`docs/guides/distribution.md`](docs/guides/distribution.md) for the official Microsoft Store, GitHub Releases and WinGet sources, plus the status of third-party catalogs.
- **Troubleshooting:** See [`docs/guides/troubleshooting.md`](docs/guides/troubleshooting.md) for taskbar recovery, rendering problems and log locations.
- **Themes & custom widgets:** Check [`docs/guides/themes.md`](docs/guides/themes.md) and [`docs/guides/custom-widgets.md`](docs/guides/custom-widgets.md).
- **Bug reports:** Open an issue using the [Bug Report](https://github.com/alztrk/opentaskbar/issues/new?template=bug_report.yml) form.
- **Feature requests:** Open an issue using the [Feature Request](https://github.com/alztrk/opentaskbar/issues/new?template=feature_request.yml) form.
- **Security vulnerabilities:** Do **not** open a public issue. Follow the private reporting process in [`SECURITY.md`](SECURITY.md).

## Helpful Details for Bug Reports

When reporting a bug, including these details helps maintainers reproduce and diagnose the issue faster:

- OpenTaskbar version (e.g. `v0.3.6-stable` or commit hash)
- Installation method (MSI, portable EXE, portable ZIP, or Microsoft Store MSIX)
- Architecture (`x64` or `x86`)
- Windows version and build number
- Monitor setup, resolution, and DPI scaling
- GPU (useful for rendering or fullscreen issues)
- Clear reproduction steps, expected behavior, and actual behavior
- Sanitized excerpts from `%LOCALAPPDATA%\OpenTaskbar\log.txt` (previous session: `log.old.txt`)

Please review your logs and screenshots before posting and remove any personal tokens, API keys, email addresses, or private paths.

## Restoring the Native Windows Taskbar

If the Windows taskbar does not reappear after an unexpected exit, run this command in PowerShell. The MSI installs to `%LOCALAPPDATA%\Programs\OpenTaskbar` by default:

```powershell
& "$env:LOCALAPPDATA\Programs\OpenTaskbar\OpenTaskBar.exe" --restore
```

For a portable copy or a custom install folder, use that path instead (for example, `.\OpenTaskBar.exe --restore` from the executable's folder, or `& "C:\path\to\OpenTaskBar.exe" --restore`). You can also restart Windows Explorer from Task Manager or disable taskbar replacement in Settings (`ReplaceWindowsTaskbar`).

## Safety Notice for GitHub Issues

Never run unsolicited PowerShell commands or download scripts posted in GitHub issue comments (especially obfuscated commands claiming to fix crashes or display issues). Only install OpenTaskbar from official distribution channels—such as the [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) page or the [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8). For GitHub Releases downloads, verify files against `checksums.txt` (SHA-256) and SLSA provenance attestations; Microsoft Store packages are signed by the Store during distribution.
