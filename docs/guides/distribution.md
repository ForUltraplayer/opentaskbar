# Distribution and Availability

This document is the central reference for where OpenTaskbar is published, how each channel is maintained, and how to verify downloads. Always prefer **official distribution channels** over third-party catalogs.

> Last verified: `2026-12-22`. Release version numbers are intentionally omitted where possible so this guide stays accurate across releases; check [GitHub Releases](https://github.com/alztrk/opentaskbar/releases/latest) for the current stable version.

## Official Distribution Channels

These channels are published and maintained directly by the OpenTaskbar project (`alztrk`).

| Platform | Listing | Status | Architectures | Distribution Method | Publisher | Update Mechanism |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **GitHub Releases** | [alztrk/opentaskbar/releases](https://github.com/alztrk/opentaskbar/releases) | Published (official) | `x64`, `x86` | Per-user MSI installer, portable EXE, portable ZIP, MSIX package, `checksums.txt` | `alztrk` | Built-in update check (portable/MSI) or manual download |
| **Microsoft Store** | [Microsoft Store (`9P9F67J3Q5H8`)](https://apps.microsoft.com/detail/9p9f67j3q5h8) | Published (official) | Per Store package | Store-signed MSIX package | `alztrk` | Automatic via Microsoft Store |

For installer flags, custom-folder deployment, silent installs, and troubleshooting, see [`installing.md`](installing.md).

## Package Managers

Package-manager availability depends on the source repository. **Do not confuse the WinGet Microsoft Store source (`msstore`) with the WinGet Community Repository (`winget-pkgs`).**

| Package Manager / Source | Identifier | Status | Download Source | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **WinGet (`msstore` source)** | `9P9F67J3Q5H8` | Store-backed (not runtime-verified in remote CI) | Microsoft Store | Reflects the official Microsoft Store listing above (`winget install --id 9P9F67J3Q5H8 --source msstore`). |
| **WinGet Community Repository (`winget-pkgs`)** | `OpenTaskbar.OpenTaskbar` | Not yet published (manual submission pending) | GitHub Releases (when accepted) | Manifests are generated during release CI from `checksums.txt`, but submission is manual. Do not advertise `winget install --id OpenTaskbar.OpenTaskbar` as active until accepted. |
| **Scoop** | `opentaskbar` | Not yet published (manual submission pending) | GitHub Releases portable ZIP (when accepted) | Manifest is generated during release CI from `checksums.txt`, but submission to a Scoop bucket is manual. |
| **Chocolatey** | — | Not published / no verified listing | — | No public package found as of `2026-12-22`. |

## Third-Party Software Catalogs

OpenTaskbar is **not** guaranteed to be directly managed or kept up to date by the project on third-party catalogs. Third-party mirrors are not endorsed as primary download sources and may lag behind the latest release or repackage installers.

| Platform | Listing Status | Publisher Shown | Classification | Verification Notes |
| :--- | :--- | :--- | :--- | :--- |
| **Uptodown** | Indexed / listed | `alztrk` | Third-party catalog | Confirmed present across Uptodown Windows desktop and new-releases listings as of `2026-12-22`. The direct product page URL was not independently retrieved in automated verification and is intentionally omitted here rather than guessed. |
| **MajorGeeks** | No verified listing | — | Third-party catalog | Not found in public search as of `2026-12-22`. |
| **FileHorse** | No verified listing | — | Third-party catalog | Not found in public search as of `2026-12-22`. |
| **Filepuma** | No verified listing | — | Third-party catalog | Not found in public search as of `2026-12-22`. |
| **Softpedia** | No verified listing | — | Third-party catalog | Not found in public search as of `2026-12-22`. |
| **Softonic** | No verified listing | — | Third-party catalog | Not found in public search as of `2026-12-22`. |
| **SourceForge** | No verified listing | — | Third-party catalog | Not found in public search as of `2026-12-22`. |
| **FossHub** | No verified listing | — | Third-party catalog | Not found in public search as of `2026-12-22`. |

## Product Discovery Platforms

Discovery platforms help users find OpenTaskbar and compare alternatives. They are not official binary distribution sources.

| Platform | Direct Listing | Status | Classification | Notes |
| :--- | :--- | :--- | :--- | :--- |
| **Rustyard** | [rustyard.store/apps/opentaskbar/](https://rustyard.store/apps/opentaskbar/) | Listed | Third-party discovery | Directory entry for the open-source Rust Windows app; verified `2026-12-22`. |
| **AlternativeTo** | — | No verified listing | Third-party discovery | Not found in public search as of `2026-12-22`. |
| **Product Hunt** | — | No verified listing | Third-party discovery | Not found in public search as of `2026-12-22`. |
| **SaaSHub** | — | No verified listing | Third-party discovery | Not found in public search as of `2026-12-22`. |

## Download Safety

- **Official release verification:** Download binaries only from [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) or the [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8).
- **SHA-256 checksums:** Every GitHub Release includes `checksums.txt`. Compare your downloaded file hash before running it:
  ```powershell
  Get-FileHash .\OpenTaskbar-x64.msi -Algorithm SHA256
  ```
- **SLSA provenance:** GitHub Release artifacts carry SLSA provenance attestations generated by the release workflow.
- **Microsoft Store package signing:** Community MSI and portable EXE downloads from GitHub Releases are unsigned; packages distributed through the Microsoft Store are signed by the Store.
- **Third-party download limitations & outdated mirrors:** Files hosted on third-party software catalogs may be outdated, renamed, or wrapped by third-party downloaders. Always verify the SHA-256 digest against the matching official GitHub Release `checksums.txt`, or download directly from an official channel.
- **Issue-comment safety:** Never execute unsolicited PowerShell commands or scripts posted in GitHub issue comments.

## Maintenance Policy

- Keep all external platform URLs and publication statuses centralized in **this file** rather than duplicating them across localized READMEs or release guides.
- Link to `releases/latest` and platform product pages instead of hardcoding version numbers.
- Never list pending package-manager submissions or unverified third-party mirrors as active download channels.
- Only add a direct URL after verifying that it resolves to the actual OpenTaskbar product page (never link a platform homepage as a substitute).
