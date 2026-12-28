# Changelog

All notable changes to the Rust workspace are recorded here. Versions follow the
`version` in the root `Cargo.toml`; the release tag and the MSIX identity are
gated against it by `cargo xtask gate version`.

## Unreleased

### Screen Time Icons Only look

- Add a seventh Screen Time widget look, Icons Only, showing up to 3 overlapping top app icons with no duration text. When no app data or icons are available, the clock icon is shown instead. The tooltip and accessible name keep the total time. The six existing looks, their order and the default stay unchanged.

### Dock glass controls

- The blur, vibrancy, readability, grain, smart glass and dock opacity controls now affect the Thin Clear, Lens Edge and Light Frost dock looks too, while default values keep each look unchanged. Existing non-default slider values will now apply to clear docks after updating, and a dock opacity below 90% now softens the rim of clear looks slightly.
- Controls that cannot affect the dock or any active glass surface in the current look or display state (non-glass dock background, Bare dock style, 100% opacity on Original glass, high contrast, turned-off transparency or energy saver, OLED glow reduction, no rim, Smart glass replacing readability, and cursor edge reflection when no active glass surface uses it) now explain why or are disabled instead of doing nothing.

### Glass stability

- The Light Frost, Thin Clear and Lens Edge dock looks no longer stack blurred copies of the desktop at the rim, which could crash the desktop compositor in 0.3.7 and 0.3.8.
- Shutting down from a frozen or black screen no longer marks a new glass look as safe. The dock starts plain the next time instead of repeating the freeze.
- With energy saver on or transparency effects off, glass keeps a solid enough body for its text. The dock, island and Settings follow the change while they run.
- The original glass blurs the backdrop once instead of twice, which halves its blur work on the GPU.
- Dragging a glass slider no longer makes the dock rebuild its glass effect up to 30 times a second.

### Widget and menu updates

- Light and dark flyouts keep readable backgrounds when glass is disabled or unavailable. Battery tabs no longer repeat the selected source.
- Network panels omit unavailable totals and empty graphs. Market panels wait for usable history before drawing a line. Twitch and Kick distinguish setup, loading, unavailable counts and real zeros.
- The clipboard chip shows a count without copied text. Task checkboxes reflect pending work, and period percentages use the same rounding on the dock and in details.
- Notes now opens both text notes and checklists. Existing sticky note pins and files remain available without migration.
- Brightness and power controls use simpler layouts. The battery preview respects missing hardware and network history starts with real samples.
- Profiles can be removed from the profile menu after confirmation. The active profile is excluded. Empty app groups open the creation dialog directly.

### Motion, app volume, look files and smart glass

- Micro animations fade menus in and out and give notification badges a short motion when they appear, rise and clear. They follow the animation switch and the system's reduced-motion preference, and nothing runs while the dock is idle.
- Change the volume of one app from its dock icon with Ctrl + wheel, or mute it with Ctrl + middle click. With the icon focused, Ctrl + Up, Ctrl + Down and Ctrl + M do the same. Only audio sessions that certainly belong to that app are touched; when one process serves several apps, nothing changes.
- Export the look of the dock to a file and import one from someone else. The file holds visual preferences only; Settings lists every change before it is applied, and the import can be undone.
- Smart glass adjusts the original glass to the brightness behind each pixel so text stays readable. High contrast and turned-off transparency keep their existing look.
- Icons, badges and tray images are scaled several times faster with an identical result, and scaling no longer needs a temporary copy of the whole image.
- The new effects and controls are off by default, and existing settings files keep their look.

### Wi-Fi connections

- Connecting to a Wi-Fi network from the dock now works for networks with a password, networks already saved on this PC, encrypted networks without a password and hidden networks.
- The network row shows that a connection is being made and, if it fails, why: wrong password, out of range, no response, missing location permission or a sign-in only the system can complete.
- A network joined while a wired connection is active is shown as connected.
- An attempt ends after about a minute and stops at once when you pick another network or disconnect. A failed attempt leaves your saved networks as they were.

### App icon looks

- Choose how app icons are drawn on the dock: Original (default), Monochrome, Frosted glass, Liquid Glass, Neon, Round, Squircle or Minimal line. Any app can have its own look, from Settings or from its right-click menu, and can go back to the shared one.
- Each icon is processed once in the background and kept in memory only. Nothing runs per frame, app files and shortcuts stay untouched, and high contrast always shows the original icons.

### More interface fonts

- The interface font list in Settings > Themes also offers 132 open source families from Google Fonts. A family is downloaded when you pick it, applies to Settings, the Dock, flyouts and menus without a restart, and works offline afterwards.
- If a download fails, the current font stays in use and you can retry. Inter remains the default, and existing settings files keep their font.

### Widget personalization

- Choose which parts a widget chip shows (icon, label, value, graph) and in which order.
- Let several widgets take turns in one place on the Dock, by time, mouse wheel or Page Up / Page Down.
- Expand a chip with its details on hover or keyboard focus. On a full or vertical Dock the details appear in its tooltip instead.
- The screenshot chip expands through a small arrow beside it and offers the last capture's name, copy and folder, so its capture buttons never move under the pointer.
- Put the quick settings buttons in any order. Clicks, tooltips, looks and the keyboard follow it: Down enters the buttons, Left and Right walk them, Enter presses one and Up leaves.
- Power mode, keep awake and Bluetooth battery chips keep their animations when their parts are rearranged.
- Show a widget only while a condition holds, such as the battery below 30%, activity or a time of day.
- Give a widget its own glass color and opacity.
- Try ready-made gaming, work, minimal, streamer and developer profiles with a preview and undo that keeps your later edits. Accounts are never touched.
- All of these are off by default, and existing settings files keep their look.

### Show Desktop

- `Win + D` can now minimize and restore only one monitor at a time: keep the native Windows Show Desktop (default), target the monitor under the cursor, or target the active window's monitor. Each monitor keeps its own restore session, already-minimized windows are never touched, and the native behavior stays the default.

### Clear glass

- Themes > Dock offers three colourless looks for a glass Dock: Thin Clear, Lens Edge and Light Frost. Original stays the default, and existing settings keep their look.
- With one of these looks selected, glass menus, their submenus and the glass Settings window use a readable frosted body. High contrast keeps the system colours, and the live backdrop is dropped when transparency effects are off or energy saver is on.

### Wireless battery devices

- Read the battery of more wireless mice, keyboards and headsets. Receivers that push their state are only listened to, and a device is queried only when its exact ID and collection have a documented protocol.

### Windows taskbar recovery

- Sequence the live-tray spy and taskbar reconciliation behind Explorer's taskbar content, and never broadcast `TaskbarCreated` without a real relay target.
- Wait for the taskbar content on the logon launch instead of only a responsive `Shell_TrayWnd`.
- At sign-in, wait until Explorer has finished launching the other startup apps (10 seconds without a new one, 60 seconds at most) before replacing the taskbar. This also covers the launch from the Run key, which did not wait at all.
- Record monotonic startup marks for the logon wait, tray spy start, replacement start and process start.
- Verify native taskbar content before replacement and after restoration, including the Windows 11 XAML Start button.
- Re-assert the recorded taskbar state after the final restore reveal and invalidate the taskbar and its children, so a verified restore cannot leave a stale, unrendered bar.
- Retain recovery state through failed shell operations and recheck it after final process exit.
- Recover a dock whose UI remains unresponsive, and preserve newer dock sessions during recovery.
- Place the Dock beside a native taskbar that stays visible instead of drawing over it, and move it back once the replacement is active.
- Restoring the taskbar from Settings asks a running Dock to close first, so the taskbar is not hidden again at once.

### Dock interaction

- Removing a widget from its right-click menu no longer blanks the other widgets until the next refresh. Chips that stay keep their painted surface.
- Background Apps lists apps that were already running when the dock started (on Windows 10, non-GUID icons and GUID icons previously observed in the same Explorer session; unseen GUID icons appear after their next update because Windows 10 does not expose a GUID-to-app registry mapping). A click there opens the app's own window or menu, also for apps that place it next to their icon.
- Removing an extra weather, prayer time, repository, GitHub account or city chip from its right-click menu drops only that chip.
- Removing the chip of an email account, from the menu or in edit mode, keeps the account connected. Turning the Email widget off and on brings the chip back; only Settings disconnects accounts.
- Background Apps shows icons at the size apps provide them, so they are no longer blurry, with seven icons per row.
- Background Apps is a single icon grid without buttons below it. Hold `Ctrl` while right-clicking an icon to pin, close or end an app that has its own menu; the button's tooltip says so.
- **Sleep** in the power menu now works on PCs that only support Modern Standby (S0), where Windows rejects the classic suspend request. A failed attempt logs the Windows error.
- The line between pull request and issue counts is quieter. High contrast keeps it unchanged.
- Black or white single-color icons in Background Apps are drawn in the text color when they would disappear into the panel.
- Labels use plain punctuation instead of em dashes, and missing values share one short dash.
- Hover over a running app while dragging to activate its window. For apps with multiple windows, hover over a thumbnail to activate the selected window.
- Dragging a widget from a Dock onto the Dynamic Island now works while the island rests hidden: it reveals on approach, stays open until the drop, and the drag activates on either axis.
- Keep a loaded icon while a better source is still resolving, publish each icon as soon as it is ready and stop reloading failed icons on every poll.
- Pick sharper window and file icons before falling back to a scaled one.
- With **Reveal dock on Win key** enabled, the first `Win` shortcut (such as `Win+E`) after unlocking Windows, dismissing a UAC prompt, or switching away from an elevated window now works on the first press.

### Multi-monitor behavior

- Keep the custom Alt+Tab selection available when foreground focus is declined, forward the final Alt release through its input owner, and verify the selected target before starting Genie.
- Preview incoming widgets in the destination Dock and save the selected position in its combined item order.
- Keep running-window indicators and previews on their owning monitor when the Dock is mirrored.
- Support moving windows between Docks and dragging widgets between Docks and Dynamic Islands, while preserving independent widget placements.
- Preserve per-monitor fullscreen suppression while using the custom Alt+Tab switcher, and keep the switcher open when a window closes.
- Improve AppBar monitor geometry and use a bounded, process-scoped placement fallback for newly launched windows when the Shell ignores the monitor hint.
- Align the secondary Dock's bottom reservation with the painted pill and report per-monitor maximized frames and DPI separately from Dock scaling.

### Background Apps

- Background Apps lists the notification icons of apps that were started from the dock.

### Performance

- Fewer idle wakeups and less polled work by coalescing polls, parking workers and reusing handles across the dock, shell, widgets and platform layers: no idle CPU regression measured against master (p50 unchanged) and fewer worker threads.
- Screen Time, widget flyouts and the Dynamic Island reuse cached layout, text and icon work instead of redoing it per frame.
- The dock starts faster in warm runs (ready 0.44-0.66 s vs 0.62-0.89 s in the balanced measurement).

## 0.3.6-stable

### Widgets and flyouts

- Bluetooth battery values retained after a failed refresh now appear subdued, making cached readings distinct from live device status.
- GitHub PR & Issues keeps the audio widget's minimum width when the dock is crowded and has slightly wider count spacing.
- Redesigned flyouts now respect the configured glass transparency instead of forcing a mostly opaque gradient layer.

### Settings

- The Settings window now only writes when you press Save. Theme pack apply,
  theme pack deletion, widget credentials (stock market, GitHub, email) and the
  Cursor sign-in state are staged like every other field, so Cancel discards
  them instead of some edits being persisted behind the dialog.

### Touchpad gestures

- Fixed three-finger swipes in community and portable builds. Swiping down
  shows the desktop and swiping back up restores the windows when those
  gestures are enabled in Windows.

### Windows Start menu

- Fixed Start opening partly off-screen on scaled and mixed-resolution displays
  (#487). The dock now measures the visible Start region, fits it to the button's
  monitor and verifies placement again when the panel changes during opening.

### Packaging and distribution

- Release assets switched to fixed short names: `OpenTaskbar-{x64,x86}.exe`,
  `OpenTaskbar-{x64,x86}.msi` and `OpenTaskbar-{x64,x86}-portable.zip` (the MSIX
  packages keep their versioned `OpenTaskbar_<version>.0_<arch>.msix` names and
  Store identity). The tag remains in the download URL path, so older releases
  keep working under their historical names and the latest stable build is at
  `releases/latest/download/<asset>`. The in-app updater selects assets by
  architecture suffix and GitHub digest, so it accepts both namings.
- The public release now uploads exactly 9 assets (8 packages plus
  `checksums.txt`). `release-manifest.json` (schemaVersion 4) and the generated
  WinGet/Scoop descriptors are retained in a 90-day CI technical artifact
  instead of the release asset list; descriptors remain deterministically
  regenerable from `checksums.txt` and the tag after that artifact expires.
- Release notes now start with a download table (full GitHub URLs) and a
  verification section.
- Installer language transforms are embedded in the MSI
  (`_Storages`); the earlier standalone `.mst` assets are no longer produced.

## 0.3.5-stable

### New widgets and integrations

- Added Keep Awake (Caffeine), Shutdown Timer, Sticky Notes, and per-app Network Speed breakdown.
- Added Finance category with 8 revenue widgets (Total Revenue, Stripe, Polar, Lemon Squeezy, Paddle, Gumroad, Dodo, Shopify) and Markets (Crypto/FX/Gold).
- Added Site Uptime Monitor, Eyedropper Color Picker with crosshair loupe, Calendar & Next Meeting (ICS with ETag caching), Studio Mic Mute & Privacy Guard, and Zero-login Kick Live & Followers widgets.
- Added instant Screenshot & Screen Record flyout actions, Developer widget redesign with `gh auth token` support and brand atmosphere headers, YouTube Data API v3 flyout refresh and 429 backoff, and World Clock UTC+13/+14 support.
- Expanded the built-in catalog to **65 widgets** (67 supported widget IDs including hidden legacy aliases).

### Localization and stability

- Added Traditional Chinese (Taiwan, `zh-TW`) as the 15th bundled locale across all **2825 Rust catalog keys** and **1134 frozen reference keys**, including MSIX resource declaration.
- Hardened taskbar AppBar deduplication, `SpyYieldGuard`, async shell broadcasts, log I/O, brightness worker shutdown, and Dynamic Island placement limits.

### Core and platform

- Added an optional Genie window transition for eligible single-window dock actions. The effect uses a short-lived window capture and respects the Windows animation preference.
- Refined the Genie transition so the edge nearest the dock forms a curved neck before the rest of the window follows into the icon.
- Fresh installs and existing settings without a saved consent answer now ask before hiding the Windows taskbar. Declining keeps the native taskbar and runs the dock next to it.
- Flyout repositioning now follows the taskbar-replacement consent: it only moves the Windows Start, Search and Quick Settings flyouts while taskbar replacement itself is on (fresh installs record the choice explicitly), and declined users keep fully native flyout positions in every channel.
- The low-level keyboard hooks are now scoped: the Escape hook runs only during a dock item drag, and the Win-key hook only while Win-key reveal, the Dynamic Island volume OSD or the `Win+1..9` dock shortcuts (taskbar replacement only) need it.
- The crash watchdog restores a hidden Windows taskbar with default settings even when its recovery journal is missing, and no longer resets the user's own auto-hide preference when the taskbar is already visible.
- Uninstalling the MSI now closes a running OpenTaskbar, restores the Windows taskbar and removes the per-user Run entry and logon task (`OpenTaskbar.exe --uninstall-cleanup`). The shortcut description is now trademark-neutral.

- Development release tags now default to the first eight characters of Git HEAD (e.g. `v0.3.5-0123abcd`). Stable tags remain `vX.Y.Z-stable`; legacy `dev` and `dev.N` tags remain supported. Release binaries embed their exact tag, and the updater compares same-base commit builds by publication date rather than hash order.

- Hardened the Rust release CLI with clean-commit provenance, staged package promotion, strict options, doctor/clean commands, validated WinGet manifests and native release workflows. Removed the superseded PowerShell release scripts.

### Packaging and build outputs

- Consolidated Cargo, portable release, MSIX and CI build outputs under `artifacts/`.
- Release packages now ship one app executable per architecture; the architecture-checked watchdog remains embedded and is extracted at runtime for crash recovery. The release manifest is schema version 3 and no longer lists a separate watchdog executable.
- Added a per-user WiX v5 MSI installer per architecture (`OpenTaskbar-vX.Y.Z-stable-win-{x64,x86}.msi`) with a Destination Folder page so the app can be installed into any directory. It adds Start Menu and desktop shortcuts, an optional "Launch OpenTaskbar" checkbox, appears in Settings → Apps for uninstall, and leaves the portable EXE unchanged. Newer dev/stable builds replace older ones with the same `X.Y.Z`; the fourth MSI version field records the channel. `cargo xtask release msi`, `cargo xtask gate msi` and `packaging/msi/OpenTaskbar.wxs` build and verify it, including a silent install/uninstall smoke test into a custom folder in `manual-packaging.yml` and `release.yml`; MSI assets are included in checksums and SLSA attestation.
- The English MSI is accompanied by 13 small language transforms (`.mst`, one per remaining app locale) built from the same package; applying one localizes the wizard without shipping 13 more 24 MB installers.
- Stable releases include generated winget manifests (`installer`, `defaultLocale` and `version`, matching the winget-pkgs layout) and a Scoop manifest, all with hashes from `checksums.txt`; `cargo xtask release manifests` and `cargo xtask gate manifests` generate and verify them. Submission to winget-pkgs / Scoop buckets remains manual.
- Added [Installing](docs/guides/installing.md) covering the wizard, language transforms, silent/custom-folder deployment and package-manager status.

### Removed features and stale code paths

- Removed the eight-step Getting Started onboarding guide, its first-run launch and Preferences replay entry. Older settings files discard the retired onboarding progress when loaded.
- Removed the bundled file manager, per-monitor top bar and Wi-Fi panel, including their launch modes, settings toggles, dock menu entries and 50 panel-only locale keys. The Rust catalog gate is now **2407 keys** in each of 14 languages; the frozen reference snapshots are at 1134 keys.
- Removed the remaining outdated documentation, history and source-path references. Documentation now describes the root workspace first (`Cargo.toml`, `crates/`, `scripts/`), alongside `docs/`, `resources/`, `packaging/`, `tests/` and `tools/`, plus the shared `%LOCALAPPDATA%\OpenTaskbar` data folder.

### Repository and pipeline

- Flattened the Rust workspace into the repository root: `Cargo.toml`, `Cargo.lock`, `crates/` and the merged README now live at the top level; bundled data lives in `resources/fonts/`, `resources/assets/` and `resources/themes/`. CI path filters, packaging scripts, docs and test helpers resolve paths from the new root.
- MSIX packaging uses `packaging/msix/AppxManifest.Rust.xml`; the release workflow builds x64/x86 Rust EXEs, ZIPs and MSI installers from the same portable payload.
- Local `dev` and `test` builds now keep only line tables for workspace crates and drop debug info for dependencies, which shrinks the debug PDB and target directory. Full debug info is available with `cargo build --profile debugging`; see `.github/CONTRIBUTING.md`.

### Behavior and UI

- Restored the shared `%LOCALAPPDATA%\OpenTaskbar\log.txt` diagnostics path (rotated to `log.old.txt`) so users, support instructions and the bug-report template all point at one file. An existing `opentaskbar.log` from the Rust-only build is moved over on first run.
- Dynamic Island navigation chevrons, page dots, expand and pin controls are hidden at rest so widget chips fill the capsule; they reappear on hover, and an expanded detail card or pinned island keeps its controls reachable. The outer capsule width stays fixed while the viewport clip, chip layout and hit testing follow the same visibility state.
- Improved primary button text contrast for stock and custom accents and made native DirectWrite surfaces use the selected font family. Custom themes should use `SurfaceDanger` for danger colors; `WidgetFocusAccent` no longer changes that role.
- Task and AI agent previews now show their actual widget state; when their data is not initialized, the chip reports it as unavailable.
- Widget previews use density-adjusted widths, active palette colors and proportional meter fills. Clipboard and shelf previews show live state, and unavailable AI quota windows no longer appear as zero usage. Corrected UI Automation client identifiers and improved switch and dropdown interaction targets.
- Custom widgets show an unavailable state after a failed poll instead of presenting cached values as current; a later successful poll restores the latest data.
- Improved bundled Solarized dark text contrast on Settings backgrounds and controls. Existing installed theme files are preserved and are not automatically replaced.
- Added keyboard traversal and control-specific activation to widget flyouts, kept Dynamic Island selection through strip regrouping, and corrected low-battery fill and Focus Mode motion.
- Added local Quick Notes and Todo widgets with atomically stored records, pinned and recent notes, recoverable drafts, task completion tracking and localized flyouts.
- Added File Drop with bounded local path references, Dock and flyout drop targets, stale-reference feedback, and shelf clearing that leaves original files untouched.
- Added Clipboard History with a bounded, locally stored list of copied text and an opt-in clipboard listener that is stopped when the widget is disabled.
- Added Currency (ECB reference rates), Crypto (Kraken spot prices), Stock Market and Git Status widgets with localized settings, manual refresh and explicit unavailable states.
- Added GitHub Activity and Outlook Email widgets. GitHub Activity reads the authenticated account's review requests; Email requests only account identifiers and the Inbox unread count through Microsoft Graph.
- Added an eight-step interactive Getting Started guide with deterministic sample content, keyboard navigation and a replay entry in Preferences.
- Added a vertical Dock layout for the left and right screen edges, sharing one axis-aware layout, hit-testing and DirectComposition chip implementation with the horizontal Dock.
- Added keyboard focus traversal across Dock items and widget content, with focus revealed on screen while scrolling.
- Made the Notch statistics details scrollable and applied the shared typography roles to flyouts and settings surfaces.
- Network speed now distinguishes unavailable samples from zero traffic and uses a shared chart scale. If network counters reset, incomplete session totals are shown as unavailable until the next application session.
- Kept Background Apps pins in a compact strip beside the Background Apps button with overflow in the flyout, and fixed opening a pin so it restores a window instead of launching helper executables.
- Fixed launching Store/packaged apps and helper-process apps such as Steam from the dock; shortcuts can also be dropped onto the dock.
- Refreshed Settings and Background Apps panels with coordinated light/dark styling, responsive navigation and inline pin/window controls.
- Applied active theme and theme-pack tokens, including Dynamic Island background color and opacity controls.
- Read playback progress from a matching LibreWolf tab when Windows omits the media timeline; show an unavailable-duration state when no usable timeline exists.
- Added transition/error states for Wi-Fi and Bluetooth radio toggles and placed Night Light and Windows quick-settings shortcuts together in Quick Settings.
- Simplified the system metrics widget and its flyouts; removed the duplicate Show Desktop widget in favor of the permanent taskbar edge strip.

### Localization

- Translated the 188 remaining English fallbacks in the `ru-RU` catalog (Dynamic Island, dock spacing, theme editor fields, borders, date formats, speed test, focus break, seek and Start menu labels). The remaining en-US-identical values are units, placeholder-only templates, format examples and product names (`Wi-Fi`, `Bluetooth`, `VPN`, `Dynamic Island`, `Windows`, `GPU`). The regression budget drops from 211 to 30 in both `cargo xtask gate locale` and `crates/opentaskbar-core/tests/i18n_parity.rs`.

### Documentation

- Refreshed `README.md`, `PRIVACY.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `docs/**` and `.github/*.md` against the current Rust implementation: CLI modes, 34 catalog widgets, 14 languages / 2407 keys, theme packs, and journal/watchdog recovery.

## 0.3.5 - 2026-11-27

### Rust-only application

- OpenTaskbar is now a Rust-only GPUI application. Source lives in `crates/opentaskbar-core`, `crates/opentaskbar-shell` and `crates/opentaskbar-app` under the repository-root Cargo workspace; portable EXEs, MSIX packages and release ZIPs are all produced from that workspace.
- `ci.yml` is the baseline gate (fmt, clippy, tests, release build); `rust-ci.yml` adds the watchdog/x86 and locale-parity checks. CodeQL analyses the Rust workspace and the native C watchdog (`tools/watchdog/watchdog.c`) on every branch and PR.
- `release.yml` builds only Rust x64/x86 EXEs and ZIPs plus `checksums.txt`, a schemaVersion 2 `release-manifest.json` and `release-notes.md`, with SLSA attestation, optional report-only VirusTotal scanning and the protected `release` environment. There is no performance-baseline workflow; a Rust benchmark suite does not exist yet.
- Dependabot tracks Cargo and GitHub Actions, and dependency review watches the Rust lockfiles.

### Recovery and reliability

- `crates/opentaskbar-shell/build.rs` compiles the watchdog for the exact target architecture, verifies its PE machine (x64 `0x8664`, x86 `0x014C`) and embeds it via `include_bytes!`. The watchdog runs as a separate process with a 1 s heartbeat and restores Explorer's taskbar after three missed 4 s timeouts.
- The taskbar journal records only the supported AppBar state bits, rejects invalid/stale values and is cleared only after the primary and secondary taskbars are visible. `OpenTaskbar.exe --restore` replays the journal manually.
- Auto-hide re-evaluates fullscreen state per monitor from real app windows, filters shell overlays and keeps the dock visible while flyouts are open. Flyout journals preserve generation/identity across Explorer restarts.

### Settings, themes and localization

- All settings are stored in `%LOCALAPPDATA%\OpenTaskbar\settings.json` with a shared PascalCase schema; unknown keys are preserved, invalid JSON is backed up before defaults are restored, and profiles round-trip without data loss.
- Added a fourth per-surface material, True black (OLED), plus independent display-care settings: reduced glow, burn-in shift, low-battery/Night Light triggers, ambient mode and an animation frame cap. The 17 new locale keys are translated into all 14 catalogs.
- All 14 Rust locale catalogs contain **1687 keys** with identical key sets; the frozen reference snapshots under `tests/reference/locales` stay at 1046 keys. the locale gate (`cargo xtask gate locale`) and `crates/opentaskbar-core/tests/i18n_parity.rs` enforce both counts, required keys, non-empty values and placeholder retention.
- Six bundled theme packs are installed into `%LOCALAPPDATA%\OpenTaskbar\Themes`. Widget packs resolve typed design tokens with a 256-token limit; unknown or wrongly typed values are skipped, and user surface settings always win over theme colors.

### Version gate

- Release tag ↔ Cargo workspace version `0.3.5` ↔ MSIX identity `0.3.5.0` must match before any build. `cargo xtask release package` generates the versioned x64/x86 EXE and ZIP names (`OpenTaskbar-v0.3.5-win-{x64,x86}.exe/.zip`), records each watchdog's architecture/PE machine/SHA-256 and verifies every checksum row against disk before attestation.
