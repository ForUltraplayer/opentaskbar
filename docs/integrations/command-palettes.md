# External Command Palette & Launcher Integrations

OpenTaskBar is designed to coexist cleanly with dedicated Windows Command Palette and launcher apps instead of duplicating them.

## Automatic Coexistence

When **Settings → Preferences → General → Command Palette compatibility** is enabled (default: **ON**), OpenTaskBar automatically detects when any of the following launchers take foreground focus:

- **PowerToys Command Palette** (`Microsoft.CmdPal.UI.exe`)
- **PowerToys Run** (`PowerToys.PowerLauncher.exe`)
- **Flow Launcher** (`Flow.Launcher.exe`)
- **Raycast for Windows** (`Raycast.exe`)
- **Fluent Search** (`FluentSearch.exe`)
- **Listary** (`Listary.exe`)
- **ueli** (`ueli.exe`)
- **Keypirinha** (`Keypirinha.exe`)
- **Wox** (`Wox.exe`)

> Note: Maximized windows (such as a launcher's full-screen Settings window) and regular file-search windows like **Everything** are intentionally not auto-suppressed so normal desktop browsing never interferes with dock edge-reveal. You can still invoke `opentaskbar://` URIs or `--command` from Everything or any other tool.

While a supported launcher is in the foreground, OpenTaskBar:

1. **Yields Topmost Z-Order** — skips dock and Dynamic Island `HWND_TOPMOST` re-assertion so the launcher is never covered or clipped.
2. **Preserves Focus** — suppresses aggressive edge-hover reveal, hover-intent flyouts, and thumbnail previews while you type.
3. **Auto-Dismisses Popups** — immediately closes any open OpenTaskBar widget flyout, context menu, or window picker so the launcher appears unobstructed.

---

## External Action Bridge (`opentaskbar://` & `--command`)

You can trigger OpenTaskBar actions directly from any launcher, hotkey tool, or script using either **`opentaskbar://` deep-link URIs** or the **`--command` CLI flag**.

### Registering `opentaskbar://`

- **Portable / Installer builds**: enable **Settings → Preferences → General → Register `opentaskbar://` URI protocol** to register the user-scoped `HKCU\Software\Classes\opentaskbar` handler (no administrator privileges required).
- **Microsoft Store builds**: URI protocol registration is managed by the Store package; you can also invoke `OpenTaskBar.exe --command <cmd>` directly from any launcher.

### Supported Commands

| Action | Deep-Link URI | CLI Flag | Description |
| :--- | :--- | :--- | :--- |
| Open Settings | `opentaskbar://open-settings` | `OpenTaskBar.exe --command open-settings` | Opens or focuses the Settings window. |
| Open Settings Section | `opentaskbar://open-settings/<section>` | `OpenTaskBar.exe --command open-settings/widgets` | Opens Settings on a specific page (`dock`, `animations`, `widgets`, `island`, `displays`, `themes`, `ai-accounts`, `shortcuts`, `preferences`, `about`). |
| Toggle Widget Flyout | `opentaskbar://toggle-flyout/<widget_id>` | `OpenTaskBar.exe --command toggle-flyout/weather` | Opens or closes a widget flyout (`weather`, `audio`, `focus`, `quicksettings`, `netspeed`, `stats`, `clock`, `media`, `storage`, `prayer`, `stopwatch`, `countdown`, etc.). |
| Toggle Dock | `opentaskbar://toggle-dock` | `OpenTaskBar.exe --command toggle-dock` | Toggles dock visibility between shown and hidden. |
| Show Dock | `opentaskbar://show-dock` | `OpenTaskBar.exe --command show-dock` | Reveals the dock. |
| Hide Dock | `opentaskbar://hide-dock` | `OpenTaskBar.exe --command hide-dock` | Hides the dock until shown again. |
| Toggle Focus Timer | `opentaskbar://toggle-focus` | `OpenTaskBar.exe --command toggle-focus` | Starts or pauses the Focus timer. |
| Reload Settings | `opentaskbar://reload-settings` | `OpenTaskBar.exe --command reload-settings` | Reloads `settings.json` live without restarting. |
| Toggle Dynamic Island | `opentaskbar://toggle-island` | `OpenTaskBar.exe --command toggle-island` | Expands or collapses the Dynamic Island when enabled. |
| Quit OpenTaskBar | `opentaskbar://quit` | `OpenTaskBar.exe --command quit` | Exits cleanly and restores the Windows taskbar. |

### Exporting the Command Catalog as JSON

To programmatically discover every supported command, section slug, and widget ID from a launcher extension or script:

```powershell
OpenTaskBar.exe --list-commands
# or
OpenTaskBar.exe --export-commands
```

---

## Launcher Setup Examples

### PowerToys Command Palette (CmdPal)

1. Enable **Register `opentaskbar://` URI protocol** in OpenTaskBar Settings.
2. Open PowerToys Command Palette (`Win+Alt+Space`).
3. Run any URI directly via **Run** or pin frequent actions as custom bookmarks/commands:

```text
opentaskbar://open-settings
opentaskbar://open-settings/widgets
opentaskbar://toggle-flyout/weather
opentaskbar://toggle-flyout/quicksettings
opentaskbar://toggle-focus
opentaskbar://toggle-dock
opentaskbar://toggle-island
```

Or invoke via CLI without protocol registration:

```powershell
OpenTaskBar.exe --command toggle-flyout/audio
OpenTaskBar.exe --command reload-settings
```

### Flow Launcher

1. Open **Flow Launcher Settings → Plugins → Shell** (or **Web Searches / Custom Shortcuts**).
2. Add custom shortcuts pointing to `opentaskbar://` URIs (requires protocol registration) or directly to `OpenTaskBar.exe`:

| Keyword / Alias | Action |
| :--- | :--- |
| `ot settings` | `opentaskbar://open-settings` |
| `ot widgets` | `opentaskbar://open-settings/widgets` |
| `ot weather` | `opentaskbar://toggle-flyout/weather` |
| `ot focus` | `opentaskbar://toggle-focus` |
| `ot dock` | `opentaskbar://toggle-dock` |
| `ot island` | `opentaskbar://toggle-island` |

CLI alternative (works even without URI registration):

```powershell
"C:\Program Files\OpenTaskBar\OpenTaskBar.exe" --command toggle-flyout/quicksettings
```

### Raycast for Windows

#### Quicklinks (zero-code setup)

After enabling **Register `opentaskbar://` URI protocol** in OpenTaskBar Settings, create Quicklinks in Raycast:

- **Name**: `OpenTaskBar: Toggle Dock` — **Link**: `opentaskbar://toggle-dock`
- **Name**: `OpenTaskBar: Toggle Focus Timer` — **Link**: `opentaskbar://toggle-focus`
- **Name**: `OpenTaskBar: Weather Flyout` — **Link**: `opentaskbar://toggle-flyout/weather`
- **Name**: `OpenTaskBar: Audio Flyout` — **Link**: `opentaskbar://toggle-flyout/audio`
- **Name**: `OpenTaskBar: Quick Settings` — **Link**: `opentaskbar://toggle-flyout/quicksettings`
- **Name**: `OpenTaskBar: Dynamic Island` — **Link**: `opentaskbar://toggle-island`
- **Name**: `OpenTaskBar: Settings` — **Link**: `opentaskbar://open-settings`
- **Name**: `OpenTaskBar: Widget Settings` — **Link**: `opentaskbar://open-settings/widgets`

#### Dynamic Quicklink (any widget flyout)

- **Name**: `OpenTaskBar: Toggle Widget Flyout`
- **Link**: `opentaskbar://toggle-flyout/{Query}`

#### PowerShell Script Command (CLI fallback)

```powershell
#!/usr/bin/env pwsh
# @raycast.schemaVersion 1
# @raycast.title OpenTaskBar: Toggle Focus Timer
# @raycast.mode silent
# @raycast.packageName OpenTaskBar

& "$env:LOCALAPPDATA\Programs\OpenTaskBar\OpenTaskBar.exe" --command toggle-focus
```
