# Microsoft Store submission notes

Working notes for the Microsoft Store (MSIX) submission, mapped to the
[Microsoft Store Policies](https://learn.microsoft.com/en-us/windows/apps/publish/store-policies)
(version 7.20, effective 2026-10-22) and the
[app capability declarations](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/app-capability-declarations).
Last reviewed against those documents: 2026-12-10.

The repository keeps the mechanical side honest with
`cargo xtask gate policy`, whose store-compliance section inventories the
manifest capabilities/extensions, updater and elevated-helper isolation,
literal external-process spawns, privacy-policy coverage, and license
artifacts. This document is the human-readable counterpart: paste-ready
Partner Center texts, the Policy 10.2.8 consent story, and the tester script.

## 1. Package summary

- Full-trust desktop-bridge MSIX (`runFullTrust`, medium-IL, not AppContainer).
- Same application as the GitHub builds, with the compile-time `store`
  feature differences listed in §5.
- Identity/capabilities/extensions are inventoried by the policy gate;
  changing them requires updating the gate inventory in the same commit.

## 2. Capability justifications (Partner Center → Submission options)

### runFullTrust (restricted capability)

> OpenTaskbar is a Win32 desktop application packaged with the Desktop
> Bridge (MSIX). `runFullTrust` is required so the package's executable can
> run outside the AppContainer as a normal desktop shell component: it
> renders its own dock window, registers an AppBar work-area reservation,
> launches user-pinned applications, and reads window/app state locally to
> show running apps and previews. It installs no drivers and no NT
> services, makes no network connections except user-enabled optional
> widgets (§4), and does not run with administrator rights by default.

### userNotificationListener (general-use capability)

Used only by the optional notification-mirroring feature. The app checks
`GetAccessStatus` first; on `Unspecified` it calls `RequestAccessAsync`
once, from the user's own settings flow. On `Denied` the feature disables
itself and the app falls back to shell-only notification badges. No
notification content leaves the device.

### location (device capability, privacy-sensitive)

Requested only when the user taps "Detect location" in the weather
widget's settings (`Geolocator.RequestAccessAsync`); used to resolve the
weather place and then stored in plain text in the user's local settings
(and resent to the weather provider at reduced precision for forecasts).
No background location tracking. See PRIVACY.md for the full flow.

### graphicsCapture (general-use capability, privacy-sensitive)

Declared so the Genie minimize/restore/close animation's window capture is
visible to the user in Windows privacy settings even for this full-trust
app, per Microsoft's guidance to declare privacy-sensitive capabilities
for medium-IL apps too. Capture happens only in direct response to the
user clicking that window's dock icon or close action, never in the
background, and never for windows flagged `WDA_EXCLUDEFROMCAPTURE`. If the
user disables graphics capture in Settings, `IsSupported`/capture simply
fails and the dock falls back to the native Windows animation.

### radios (device capability, privacy-sensitive)

Used by the Quick Settings widget to read/toggle Wi-Fi and Bluetooth radio
state through the supported `Windows.Devices.Radios` APIs, only on user
action from the widget.

## 3. Policy 10.2.8 — consent and supported methods

Replacing the Windows taskbar modifies the user's Windows experience, so
the Store build is built around explicit, revocable consent:

- **First run:** on a brand-new install the app asks before ever hiding
  the native taskbar (see `taskbar_consent::resolve_at_startup`). Declining
  (or the prompt being unavailable, e.g. headless) leaves the native
  taskbar untouched; the dock runs alongside it. The answer is persisted.
- **Instant reversal:** turning "Replace Windows taskbar" off in Settings
  restores the native taskbar immediately. A normal exit restores it too,
  and the packaged watchdog restores it if the dock process dies
  unexpectedly. Uninstalling through Windows Settings removes the package
  and its startup registration.
- **Supported APIs used for shell integration:** `SHAppBarMessage`
  AppBar registration/state APIs (the documented mechanism for reserving
  work area), standard `SetWindowPos`/`ShowWindow` on shell windows,
  `SendInput` chords only in direct response to the user's own dock clicks
  (opening Start/Search), and UI Automation read-only rectangle
  measurement of the Start flyout panel (geometry only — no input is
  injected into flyout content and no settings are changed through it).
- **Undocumented-API inventory:** `tools/xtask/src/policy.rs` pins the
  exact files that mention undocumented shell APIs
  (`UNDOCUMENTED_API_INVENTORY_FILES` / `UNDOCUMENTED_MARKERS`) so the list
  cannot grow silently. Per marker, in the shipped code:
  - `Shell_TrayWnd` — locating/validating Explorer's taskbar window for
    the consented replacement described above.
  - `TaskbandHWND` property tap (overlay icons) — **compiled out in Store
    builds** (`#[cfg(feature = "store")]` no-op in `taskbar_overlay.rs`).
  - `PolicyConfigClient` — undocumented COM interface used only to set
    the default audio output device from the Quick Settings widget
    (`core_audio.rs`). This is the one runtime undocumented dependency;
    if certification objects, the audio-device switcher is the feature to
    drop from the Store build rather than the whole product.
  - `SetWindowCompositionAttribute` — comment-level mention only; the
    runtime path uses documented GPUI/DWM backdrop APIs.
  - `RtlGetVersion` — OS version detection via the supported version
    helper pattern, also used by the read-only diagnostics collector
    (`crates/opentaskbar-platform/src/diagnostics/collect.rs`) to report the
    Windows version and build in a support package. Nothing is changed by
    the call.
- **Flyout anchoring** (Start/Search/Quick Settings following the dock
  button) is a user-facing setting (`native_flyout_reposition`, default
  on) and is additionally gated by the taskbar-replacement consent
  itself: users who declined replacement keep fully native flyout
  positions. Turning replacement on records the flyout choice explicitly
  for fresh installs.

### Window animations (Genie effect)

The Genie minimize/restore/close animation is an opt-in, user-triggered
effect (Settings → `GenieEffect`, also gated by global animations and
Focus Mode). Mechanically it uses only documented APIs:

- `Windows.Graphics.Capture` (`GraphicsCaptureItem` for the target window,
  monitor item as fallback) to snapshot the window the user just acted on.
  Snapshots live only in GPU memory (5-minute TTL, max 8), are never
  written to disk, never logged, and are released immediately when the
  effect is turned off. Windows flagged `WDA_EXCLUDEFROMCAPTURE` are
  skipped entirely.
- `DwmSetWindowAttribute(DWMWA_TRANSITIONS_FORCEDISABLED)` on the target
  window (documented attribute, restored on drop) so the native DWM
  animation does not double-play under the Genie overlay.
- Standard `ShowWindow(SW_MINIMIZE)` / `WM_CLOSE` posting, identity
  verified (hwnd + pid) before every cross-process call.

If any step cannot be performed safely (capture unavailable or excluded,
DWM policy cannot be set, window refuses to close), the transition logs a
`GenieAbort` reason and falls back to the native Windows animation — the
user's action always still takes effect exactly once.

## 4. Privacy questionnaire mapping (Policy 10.5)

- The developer operates no collection service, analytics, telemetry or
  advertising; nothing is transmitted to the developer. Privacy policy URL
  points at `PRIVACY.md` in this repository.
- Personal information processed locally only: window/app titles for
  previews, clipboard history **only if the user enables that widget**
  (stored locally, user-configurable retention), notification content
  **only if the user enables mirroring and grants listener access**,
  location **only on explicit request** (see §2). Optional widgets contact
  their providers only after the user enables and configures them;
  credentials are DPAPI-encrypted at rest.
- Diagnostic log (`%LOCALAPPDATA%\OpenTaskbar\log.txt`, capped at 512 KB
  with one rotated backup) records local operational events — process
  start records (pid, parent pid, exe name, truncated command-line
  arguments), shell/AppBar transitions and widget errors. It is never
  uploaded; deleting the app data folder removes it. API keys are never
  written to settings, logs or backups.

## 5. Store-build behavioral differences (`--features store`)

The MSIX build is the same app with these compile-time differences; the
Store listing copy in `packaging/msix/README.md` describes the same
feature set minus the items below:

- No self-updater (Store updates instead); no GitHub release checks.
- App-overlay badge tap (`TaskbandHWND`) and the live-tray spy/tap are
  compiled out (no-op handles) — unread-badge overlays from other apps are
  not shown by the dock in Store builds.
- The watchdog is the packaged side-by-side `OpenTaskbarWatchdog.exe`,
  never an embedded unsigned PE.
- Startup uses the manifest `windows.startupTask` extension
  (`OpenTaskbarStartup`, shipped disabled); no Run-key writing. The
  `opentaskbar://` protocol is served by the manifest extension.
- Elevated helper (optional per-process network monitor) is unchanged as
  a *separate, user-approved* UAC flow; it is off by default and only
  installs after the user approves a Windows prompt.

## 6. Notes for certification (tester script)

No test account or server is required: the core experience is fully
local, and every network widget is off until the user enables and
configures it. Suggested flow for the tester:

1. Install and launch. On first launch the app asks for consent before
   replacing the Windows taskbar. **Decline** once to verify the native
   taskbar stays untouched and the dock still runs; then enable
   replacement in Settings → the native taskbar hides and the dock
   appears at the screen edge.
2. Click pinned/running app icons to switch apps; click the active app's
   icon to minimize it (genie animation), click again to restore.
   Middle-click or right-click → Close on a running app closes it with
   the same animation.
3. Open Start, Search and Quick Settings from the dock — each flyout
   anchors to its dock button. Press the Start button again to dismiss.
4. Toggle "Replace Windows taskbar" off in Settings — the native
   taskbar returns immediately.
5. Exit the app from the tray/Settings — the native taskbar and work
   area are restored. Uninstall from Windows Settings — the package,
   startup task and protocol registration are removed.

## 7. Pre-submission checklist

- [ ] `cargo xtask gate policy` green (capability inventory, privacy
      markers, spawn allowlist, undocumented-API inventory).
- [ ] `cargo xtask gate portable` green on the exact MSIX payload
      (architecture, sidecars, icon-worker smoke test).
- [ ] WACK run against the Store MSIX; address Supported API /
      Platform Version Launch findings.
- [ ] Sideload the exact Store-feature build (`--features store`),
      run the §6 tester script end-to-end, including uninstall cleanup
      (watchdog files, scheduled task from the optional network monitor,
      startup registration).
- [ ] Confirm the elevated network-monitor helper only ever prompts on
      explicit user action, and that declining leaves no installed task.
- [ ] Privacy policy URL set in Partner Center; §4 answers match the
      manifest capabilities actually shipped.
