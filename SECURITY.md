# Security Policy

## Supported Versions

Security fixes are provided for the latest stable release only. Development
builds and older releases are not supported; please reproduce the issue on the
latest stable release before reporting it.

| Version | Supported |
| ------- | --------- |
| Latest stable release (currently 0.3.6-stable) | :white_check_mark: |
| Older stable releases | :x: |
| Development builds (`vX.Y.Z-<8-character SHA>`) | :x: |

Microsoft Store installations are an official distribution channel and receive
updates through the Store. GitHub Releases and portable builds can update from
the in-app update check or by downloading the latest release.

## Reporting a Vulnerability

The OpenTaskbar project takes security and user privacy seriously. If you discover a security vulnerability, please report it privately rather than opening a public issue.

### Preferred Reporting Method

Use **[GitHub Private Vulnerability Reporting](https://github.com/alztrk/opentaskbar/security/advisories/new)**:

1. Navigate to the **Security** tab of the repository.
2. Click **Report a vulnerability** under Security Advisories.
3. Provide a detailed summary, reproduction steps and potential impact.

### What to Include in Your Report

- A clear description of the vulnerability and its potential impact.
- Step-by-step instructions or a proof of concept.
- The OpenTaskbar version, Windows build number and CPU architecture.
- Any mitigation or patch suggestions you have.

Please do not include live credentials, tokens or personal data in a report.

### Response Timeline

- **Initial response:** we aim to acknowledge receipt within 48 hours.
- **Triage and status updates:** we will keep you informed of validation progress and the intended remediation timeline.
- **Coordinated disclosure:** we ask maintainers and reporters to allow reasonable time to address the issue before public disclosure.

## Scope and Hardening Notes

- The application is a Rust workspace with 10 members: `opentaskbar-core`, `opentaskbar-design`, `opentaskbar-shell`, `opentaskbar-settings`, `opentaskbar-ui`, `opentaskbar-widgets-ui`, `opentaskbar-platform`, `opentaskbar-widgets`, `opentaskbar-app`, and `tools/xtask`. Reports about the root workspace and these crates are in scope.
- Provider credentials live only in local CLI/keyring stores or DPAPI-protected files under `%LOCALAPPDATA%\OpenTaskbar\secrets\`. They are never logged, passed on a command line or exported in backups.
- Approved custom widgets can only request DPAPI-encrypted secrets in their own `widget:<slug>:<key>` namespace that are explicitly declared in that widget's `widget.json` `"secrets"` allowlist (omitting `"secrets"` grants none); requests for other or undeclared names are refused. Re-approving an edited manifest restarts the sidecar with the new code.
- Theme/backup imports reject path traversal, absolute paths and unexpected entries; widget token overrides are capped and typed.
- New release artifacts (`OpenTaskbar-{x64,x86}.exe/.msi`, `OpenTaskbar-{x64,x86}-portable.zip`) are covered by generated `checksums.txt`, a schemaVersion 4 `release-manifest.json` (retained as a CI technical artifact, not a published asset), SLSA provenance via `actions/attest` and an optional report-only VirusTotal scan. Each architecture ships one app EXE with its watchdog embedded. Only downloads from the official [Releases page](https://github.com/alztrk/opentaskbar/releases) or the [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8) are supported.

General bug reports that are not security-sensitive belong in the [issue tracker](https://github.com/alztrk/opentaskbar/issues).
