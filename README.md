# OpenTaskbar

[English](README.md) · [Deutsch](README.de-DE.md) · [Español](README.es-ES.md) · [Français](README.fr-FR.md) · [Italiano](README.it-IT.md) · [日本語](README.ja-JP.md) · [한국어](README.ko-KR.md) · [Nederlands](README.nl-NL.md) · [Polski](README.pl-PL.md) · [Português (Brasil)](README.pt-BR.md) · [Русский](README.ru-RU.md) · [Türkçe](README.tr-TR.md) · [Українська](README.uk-UA.md) · [简体中文（中国）](README.zh-CN.md) · [繁體中文（台灣）](README.zh-TW.md) · [العربية](README.ar.md) · [Български](README.bg-BG.md) · [हिन्दी](README.hi-IN.md) · [Bahasa Indonesia](README.id-ID.md) · [සිංහල](README.si-LK.md) · [Српски (ћирилица)](README.sr-Cyrl-RS.md) · [Srpski (latinica)](README.sr-Latn-RS.md) · [Svenska](README.sv-SE.md) · [தமிழ்](README.ta-LK.md) · [粵語 (香港)](README.yue-Hant-HK.md)

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="resources/assets/brand/readme-cover-transparent-dark.svg" />
  <img src="resources/assets/brand/readme-cover-transparent-light.svg" alt="OpenTaskbar — A dock for Windows, like the one on macOS." width="100%" />
</picture>

[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows)](https://github.com/alztrk/opentaskbar)
[![Runtime](https://img.shields.io/badge/Rust-1.100%2B-orange?style=flat-square&logo=rust)](https://github.com/alztrk/opentaskbar)
[![Architecture](https://img.shields.io/badge/Architecture-x64%20%7C%20x86-blue?style=flat-square)](https://github.com/alztrk/opentaskbar)
[![License](https://img.shields.io/badge/License-MIT-green?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-cargo%20test-brightgreen?style=flat-square)](crates/opentaskbar-core/tests)
[![Listed on Rustyard](https://rustyard.store/badge.svg)](https://rustyard.store/apps/opentaskbar/)

[![Get it from Microsoft Store](https://get.microsoft.com/images/en-us%20dark.svg)](https://apps.microsoft.com/detail/9p9f67j3q5h8)

<img src="docs/guides/screenshots/hero-desktop-2026-11.jpg" alt="OpenTaskbar on the desktop" width="100%" />
<img src="docs/guides/screenshots/hero-dock-crop-2026-11.png" alt="The floating dock" width="100%" />

</div>

OpenTaskbar replaces the Windows taskbar with a floating row of app icons. Hover over an icon and it grows; click it and the app opens. It works on Windows 10 and 11. Get it from the [Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8), use the MSI installer to put it in whichever folder you want, or just run the portable EXE — neither option needs administrator rights.

## What you can do with it

- **See what's open.** Hover over an app icon to see its open windows. Click a window to switch to it, or use the × on its preview to close it.
- **Keep your apps handy.** Drag an app onto the dock to pin it. Move icons around, put related apps in a group, or make a folder stack. Drag an icon off the dock to unpin it.
- **Reach Windows controls.** Start, Search, Task View and the Recycle Bin have their own buttons. Give the Start, Search and Task View icons their own colors, or leave them matching your theme. The Recycle Bin is the same size as your app icons and magnifies and animates like them. Right-click an app to see its Windows Jump List (pinned tasks and recent files).
- **Hide it when you want.** Choose to keep it always visible, hide it when a window covers it, or hide it until you move your mouse to its edge. It also gets out of the way for fullscreen games and videos.
- **Make it look like yours.** Move it to the bottom, left or right of your screen; change its size, corners and see-through look; pick one of 12 color themes or add your own. Make the dock much smaller or larger, size its icons separately and pull them closer together — see [Customize your dock](#customize-your-dock). You can even change the app icons — see [Themes](docs/guides/themes.md).
- **Animate your icons.** Tune how much icons magnify, and choose what happens when you point at, open, restore or close an app, or when an app needs attention.
- **See useful things at a glance.** 62 built-in widgets appear in the catalog (65 total including dock-only helpers Folder Stacks and App Groups, and the Show Desktop shell action), including clock & date, weather, day progress, stopwatch, countdown, system stats, net speed, battery, Bluetooth battery, storage, nine AI quota providers, media, audio, quick settings, keyboard layout, focus, screen time, power mode, and screenshot. You can also [add custom widgets](docs/guides/custom-widgets.md), which are loaded dynamically. Turn on **Compact AI usage** to shrink each AI quota to its logo and what is left of the 5 hour limit; point at one to expand it. **Compact media** does the same for the media widget: it shrinks to the album art and a sound wave that moves with the music, and opens to the title, artist and time left.
- **Use your whole screen.** With the dock at the bottom, maximized windows end right at its top, even when the dock is shorter than the Windows taskbar, and follow it when you resize it.
- **Use every screen.** Have a dock on each monitor, or use the optional strip at the top of the screen.
- **Touch and pen work too.** Tap to open, long-press for the context menu, drag to reorder, two-finger pan and flick to scroll on the dock, the Dynamic Island and the flyouts. Pens act as precise contacts, including hover. The Settings window keeps the classic touch-as-mouse behavior.
- **Never lose your taskbar.** If OpenTaskbar closes or crashes, the normal Windows taskbar comes back by itself. You can also restore it any time with `OpenTaskbar.exe --restore`.

<div align="center">

| Dock settings | Themes |
| :---: | :--- |
| <img src="docs/guides/screenshots/settings-general.jpg" alt="Dock settings" width="460" /> | <img src="docs/guides/screenshots/settings-themes.jpg" alt="Theme gallery" width="460" /> |

</div>

## Customize your dock

Changes apply while the dock is running.

| Setting | Where | What you can choose |
| :--- | :--- | :--- |
| **Dock size** | Settings → Dock | Extra small, Small, Compact, Medium, Large or Extra large |
| **Taskbar scale** | Settings → Dock | 50% to 150% of the chosen size, in 1% steps. Docks thinner than the standard one shrink widgets, spacing and indicators along with them |
| **Icon size** | Settings → Dock | 70% to 120%, without changing the size of the dock |
| **Icon spacing** | Settings → Dock | Down to -16 px, which brings icons closer without letting them touch |
| **Compact AI usage** | Settings → Dock | Collapses AI quota widgets until you point at them. Off by default |
| **Compact media** | Settings → Dock | Collapses the media widget to its album art and a sound wave that follows what is playing. Point at it to see the title, artist and time left, and the playback buttons. Off by default |
| **Start, Search and Task View colors** | Settings → Dock, under **Start Button & Mouse** | Any color. **×** or **Reset** goes back to **Auto**, which follows your theme |
| **Hover magnification** | Settings → Animations | Magnified size (up to 200%), spread to nearby icons, speed and lift |
| **Click press** | Settings → Animations | How far an icon presses in, or not at all |
| **Mouse-over, launch, window restore and attention effects** | Settings → Animations | None, hop, bounce, pulse, swing, spin, jelly, shake or blink, each with strength, duration and repeat. A mouse-over effect can also repeat while you hover |
| **New and closing icon effects** | Settings → Animations | New icons can grow and rise, fade, pop or spin; closing icons can shrink and fade, fade, drop or spin. Either can be turned off |
| **Genie window transition** | Settings → Animations | Optional window animation when minimizing from the dock. A recent Genie minimize can also animate the same window back. Windows handles the action normally when there is no usable frame |

The Settings window itself has a flat, neutral look: small corners, grey focus and selection colors, and themes listed with samples of their colors.

## Mouse shortcuts

| Do this | It does |
| :--- | :--- |
| `Shift + mouse wheel` over the dock | Scroll sideways through icons |
| `Ctrl + mouse wheel` over the dock | Scroll sideways, more precisely |
| `Middle mouse button + drag` | Move through icons that don't fit |
| `Alt + F4` | Close a window preview |
| `Esc` | Close an open menu or popup |

## Get it running

### Microsoft Store

[Install OpenTaskbar from the Microsoft Store](https://apps.microsoft.com/detail/9p9f67j3q5h8).

### GitHub Releases

1. Go to [GitHub Releases](https://github.com/alztrk/opentaskbar/releases) and download the MSI installer: [`OpenTaskbar-x64.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi) (most PCs) or [`OpenTaskbar-x86.msi`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x86.msi) (32-bit Windows).
2. Double-click it and pick any folder you like on the **Destination Folder** page. It installs for your user only, adds a Start Menu shortcut, and can be removed from Settings → Apps. No admin rights or extra software needed.

Prefer not to install anything? Download [`OpenTaskbar-x64.exe`](https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.exe) (or the x86 build) instead and double-click it — it runs from wherever you put it. The portable build checks for new versions itself. Releases also include a portable ZIP, a Store-ready MSIX package and `checksums.txt` (SHA-256) for verification.

You need Windows 10 (version 2004 or newer) or Windows 11. See [Installing](docs/guides/installing.md) for language transforms, silent deployment and package-manager notes, and [Distribution](docs/guides/distribution.md) for every official channel (Microsoft Store, GitHub Releases, WinGet sources) and the status of third-party catalogs.

To change the language or the look, open **Settings → Appearance**. There are 25 languages, including Traditional Chinese (Taiwan); see [Languages](docs/guides/localization.md).

If you have trouble restoring windows that run as administrator, the MSI and portable builds offer an optional sign-in prompt. In **Settings → Preferences**, enable **Start with Windows**, then **Request administrator privileges at sign-in**. Windows asks for approval at each sign-in. Decline to start with standard permissions. Leave this off unless needed, as apps launched by an elevated dock may inherit its privileges. Manual launches are unchanged.

## Privacy and license

OpenTaskbar doesn't collect anything about you. The portable build checks for updates by default; turn that off in Settings if you don't want the check. Otherwise it only goes online when you turn on a feature that needs it, such as weather, and your credentials stay on your computer. See [PRIVACY.md](PRIVACY.md). It's free under the MIT license — see [LICENSE](LICENSE).

<details>
<summary><strong>Technical details (for developers)</strong></summary>

Version **v0.3.7-stable** (stable channel; development releases use `vX.Y.Z-<8-character Git HEAD SHA>`). The repository root is a Cargo workspace; run all commands below from there.

### Build and check it

```powershell
git clone https://github.com/alztrk/opentaskbar.git
cd opentaskbar

cargo run --bin OpenTaskBar                 # start the dock
cargo run --bin OpenTaskBar -- --settings   # open Settings only

# Dev and test builds omit debug info (`debug = 0`, see `[profile.dev]`). For a full debugger session use:
cargo build --profile debugging              # output: artifacts/cargo/debugging/

# Same gates as CI
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo xtask gate locale
cargo xtask gate source
cargo xtask gate version
```

Building needs Rust 1.100+ (edition 2024, MSVC on Windows) and WiX 5.0.2 / Windows SDK for installers. Generated build and package files are kept under `artifacts/`: Cargo intermediates in `artifacts/cargo/`, portable and versioned release files in `artifacts/release/`, MSI packages in `artifacts/msi-rust/`, and MSIX work and packages in `artifacts/msix-rust/`.

```bash
cargo xtask release --help
cargo xtask release doctor
cargo xtask release tag
cargo xtask release all --install-tool --dry-run
cargo xtask release all --install-tool

# Individual operations (build the portable payload before MSI/MSIX).
cargo xtask release build --arch x64
cargo xtask release msi --arch x64 --install-tool
cargo xtask release msix --arch x64
cargo xtask release package
cargo xtask release manifests
cargo xtask release verify --complete
cargo xtask release validate-manifests
cargo xtask release clean --dry-run
# cargo xtask release clean --yes  # removes release outputs, not Cargo cache

# Cargo target size and stale-profile cleanup (dry-run unless --yes).
cargo xtask target status
cargo xtask target clean --dry-run
```

Development releases automatically use `vX.Y.Z-<8-character Git HEAD SHA>` (for example `v0.3.5-0123abcd`); stable releases retain `vX.Y.Z-stable`. The workspace uses `X.Y.Z-dev` or `X.Y.Z-stable`; older `dev.N` tags remain accepted for compatibility. The Release workflow accepts an empty tag input. Explicit tags must match the numeric workspace version, channel, MSIX identity and, for commit tags, Git HEAD. No source version is automatically incremented. The shipped app embeds the release tag and compares same-base development updates by GitHub publication time, not SHA order. Windows paths are normalized for external packaging tools; UPX operates on a relative staging filename and verifies the packed executable before promotion. The native release CLI fails fast and writes outputs under artifacts/. Both architectures are built by all. MSI includes 24 language transforms (25 languages total including en-US) per architecture; MSIX remains unsigned for Microsoft Store submission. Portable EXEs and MSI installers are unsigned. The manifest generator derives package-manager hashes from verified release checksums; the release manifest and the WinGet/Scoop descriptors are kept in a 90-day CI technical artifact rather than published as release assets (the descriptors are regenerable from `checksums.txt` and the tag). Publication is still an owner-authorized GitHub Actions operation; the CLI does not publish releases. Git is located automatically from PATH, the Git for Windows registry, standard installation directories and common portable/package-manager locations (including GitHub Desktop). For an unusual installation, set `OPENTASKBAR_GIT` to the absolute executable path. `cargo xtask release doctor` reports the resolved executable and version. A clean Git checkout is required: the release manifest records the source commit, tag and each artifact's SHA-256. Packaging verifies every artifact and promotes a verified staging directory; on failure the previous tagged release bundle is kept. Do not run concurrent release commands. If an interrupted run leaves artifacts/release.backup or artifacts/release.lock, verify that no release process is active before recovering the backup or removing the stale lock. Test the full pipeline without publishing via Actions → Manual Packaging → full_release on the branch under review. WinGet validation uses the installed winget client; if unavailable on CI, run validate-manifests locally. The old PowerShell packaging scripts have been retired.

Tests cover deterministic settings/i18n/shell-recovery logic; real Windows behavior needs the manual checks in [docs/development/windows-reliability-audit.md](docs/development/windows-reliability-audit.md). Design notes: [docs/development/windows-taskbar-model.md](docs/development/windows-taskbar-model.md).

### Work area

A bottom dock reserves only its visible bar and bottom gap, on every monitor it is on. Windows will not reserve less than the native taskbar's height while that taskbar is merely hidden, so OpenTaskbar also switches the hidden taskbar to auto-hide while the dock runs, including when the dock itself stays visible. The original state is recorded in the recovery journal first, and is restored by the watchdog or `--restore`.

### Command line

| Argument | Effect |
| :--- | :--- |
| *(none)* | Acquire the single-instance lock, repair a pending journal, load settings, run the dock |
| `--settings` | Open only the Settings window; exit when it closes |
| `--restore` | Replay the taskbar/flyout recovery journal and exit |
| `--safe-mode` | Read-only troubleshooting session: no taskbar replacement, no global input hooks, no widgets, default theme; settings are never written |
| `--disable-hooks` | Start without global input hooks, hotkeys or the 3D Alt+Tab switcher |
| `--disable-widgets` | Start without widgets or the Dynamic Island |
| `--no-hide-taskbar` | Keep the native Windows taskbar visible (no replacement, no consent prompt) |
| `--export-diagnostics[=PATH]` | Write a redacted diagnostic package (default: `diagnostics\` folder) and exit |
| `--extract-icons` | Icon extractor worker driven over stdin/stdout |
| `--software-render` | Force software rendering for this launch |
| `--uninstall-cleanup` | Remove app startup/data artifacts during uninstall |
| `--read-jumplist` | Helper worker invoked to read an app's Jump List |
| `--update*` / `action=update*` | Update-toast activation arguments handled by the in-app updater |

There are no file-manager or panel launch modes.

### Where data is stored

Everything lives in `%LOCALAPPDATA%\OpenTaskbar\`:

| Path | Contents |
| :--- | :--- |
| `settings.json` | Preferences, dock geometry, pins, widget IDs, profiles |
| `widget-data.json` | Quick Notes, recoverable note drafts, Todo tasks and File Drop path references |
| `log.txt` | Diagnostics; rotated to `log.old.txt` |
| `diagnostics\` | Default folder for exported diagnostic packages (user-chosen on save) |
| `Themes\` | Installed theme packs |
| `secrets\` | DPAPI-protected provider credentials |
| `rust-cache\icon-cache\` | Extracted icons |
| `taskbar-state.txt`, `flyout-positions.txt` | Recovery journals |
| `OpenTaskbarWatchdog.exe` | Runtime watchdog extracted from the app EXE for crash recovery |

Unknown settings keys are preserved on save, invalid JSON is backed up before defaults are restored, and no secret is written to the log or to `.otbackup` archives. The old separate-folder layout is retired; import a full backup to migrate from it.

### Widget catalog

The built-in catalog is generated from `crates/opentaskbar-widgets-ui/src/registry.rs` and contains 62 built-in catalog widgets (65 total including dock-only helpers Folder Stacks and App Groups, and the Show Desktop shell action). Custom widgets run as separate local processes and are added to the catalog dynamically.

### Code layout

| Crate | Responsibility |
| :--- | :--- |
| `opentaskbar-core` | Settings schema, i18n (25 OTL4 catalogs), paths, logging, deterministic logic |
| `opentaskbar-design` | Design tokens, palettes, theme packs, typography, icons, Clear Crystal glass |
| `opentaskbar-shell` | Taskbar journal, AppBar reservation, flyout repositioning, watchdog |
| `opentaskbar-platform` | Win32/WinRT platform helpers, icons, monitors, updater, tray, wireless battery |
| `opentaskbar-ui` | Shared native UI rendering, menus, prompts, flyouts, motion |
| `opentaskbar-widgets` | Widget telemetry providers, media/audio/AI/network/developer integrations |
| `opentaskbar-widgets-ui` | Widget registry, runtime, custom widget sidecar host, flyout UI |
| `opentaskbar-settings` | GPUI Settings UI, Theme Studio, group editor, backup/restore |
| `opentaskbar-app` | DirectComposition dock, Dynamic Island, Alt+Tab, executable entry point |
| `tools/xtask` | Build, locale/source/version gates, and native release packaging CLI |

Bundled resources live in `resources/fonts/`, `resources/assets/` and `resources/themes/`; the root also holds `packaging/msix/`, and `tools/watchdog/`. User guides are in `docs/guides/`, engineering notes in `docs/development/`. CI lives in `.github/workflows/`: `ci.yml` (fmt, clippy, tests, debug build, x86 check, MSRV, dependency policy, source and locale gates) and `release.yml` (packaging with SLSA attestation and an optional VirusTotal scan).

### Feature flags

Flags are read from `DockSettings.extra`; defaults match the code.

| Flag | Default | Effect |
| :--- | :--- | :--- |
| `enable_live_tray_host` | `false` | Registry discovery and tray strip leave the native tray untouched |
| `native_flyout_reposition` | `true` | Generation-cancelled Start/Search/Control Center positioning; `false` uses journal-only legacy positioning |
| `enable_vertical_dock` | `true` | Left/right edges enabled; `false` forces Bottom |

The theme editor, vendor battery reading and AI sign-in flows are always
available; they are not gated by settings flags.

</details>
