# Installing OpenTaskbar

OpenTaskbar ships three ways to run the dock. All of them work on Windows 10
(2004+) and Windows 11 without administrator rights.

| Asset | What it is | When to use it |
| :--- | :--- | :--- |
| `OpenTaskbar-x64.msi` | Per-user installer (x64) | Most people; choose any install folder |
| `OpenTaskbar-x86.msi` | Per-user installer (32-bit Windows) | 32-bit systems |
| `OpenTaskbar-x64.exe` | Portable executable | No install at all; run from any folder |
| `OpenTaskbar-x64-portable.zip` | Portable EXE + README + LICENSE | Archiving, Scoop, manual deployment |
| `OpenTaskbar_X.Y.Z.0_{x64,x86}.msix` | Store-ready package | Store / sideloading workflows |

The version is part of the download URL (`.../releases/download/<tag>/<asset>`),
not the file name: `OpenTaskbar-x64.msi` under any release tag is that release's
build, and the latest stable build is always at
`https://github.com/alztrk/opentaskbar/releases/latest/download/OpenTaskbar-x64.msi`.
Older releases keep their historical (versioned) file names; they are not renamed.

Downloads are on the [releases page](https://github.com/alztrk/opentaskbar/releases).
For every official channel and the current status of package-manager and
third-party listings, see [Distribution and availability](distribution.md).

## Using the MSI installer

1. Download the MSI that matches your Windows (x64 for almost every modern PC).
2. Double-click it and follow the wizard. On the **Destination Folder** page,
   click **Browse** to install into any folder you can write to.
3. Optionally leave **Launch OpenTaskbar** checked on the last page to start the
   dock immediately.

The installer adds a Start Menu entry **and** a desktop shortcut, and registers
OpenTaskbar under Settings → Apps → Installed apps for repair or uninstall. The
default destination is `%LOCALAPPDATA%\Programs\OpenTaskbar`; nothing is written
to `Program Files`, so no elevation prompt appears. Your settings, themes and
watchdog still live in the shared `%LOCALAPPDATA%\OpenTaskbar\` folder.

Installing a newer build (dev or stable) replaces the older one automatically.
The installer keeps the folder you chose and installs the new files before
removing the old product, so a failed upgrade leaves the previous version
installed. User data is not removed by upgrades or uninstalls.

OpenTaskbar is per-user only. The installer rejects `ALLUSERS=1` or `ALLUSERS=2`
with a localized message; install it while signed in as the user who will run
the dock.

## Installer language

The MSI carries all supported installer languages as transforms embedded in
the package itself (English plus Arabic, Bulgarian, German, Spanish, French,
Hindi, Indonesian, Italian, Japanese, Korean, Dutch, Polish, Portuguese,
Russian, Sinhala, Serbian Cyrillic, Serbian Latin, Swedish, Tamil, Turkish,
Ukrainian, Cantonese/Traditional Chinese (Hong Kong), Simplified Chinese and
Traditional Chinese (Taiwan) at the time of writing). Windows Installer selects
the language matching the system automatically - no
separate `.mst` file is downloaded or applied. (Releases before the embedded
transforms shipped separate `.mst` assets next to the MSI; those historical
files are unchanged.)

## Silent installation (IT / scripts)

Run this from the folder containing the downloaded MSI, or set `$msi` to its
full path first:

```powershell
$msi = "$env:USERPROFILE\Downloads\OpenTaskbar-x64.msi"
msiexec /i $msi /qn /norestart INSTALLFOLDER='D:\Apps\OpenTaskbar'
```

Use the same `INSTALLFOLDER` value when uninstalling; the installer records the
chosen folder in the registry so cleanup removes the right files. The MSI is
per-user, so it must be run as the user who will use the dock.

## Package managers

WinGet has two independent sources, and they are not interchangeable:

- **Microsoft Store source (`msstore`).** OpenTaskbar is published in the
  Microsoft Store, so the Store-backed source can install it:

  ```powershell
  winget install --id 9P9F67J3Q5H8 --source msstore
  ```

  This resolves to the official Store package (updated automatically by the
  Store), not to a manifest in the community WinGet repository.
- **Community repository (`winget-pkgs`).** Not yet published, so
  `winget install --id OpenTaskbar.OpenTaskbar` does not work yet. The
  manifests are generated during packaging, but submission is manual.
- **Scoop.** Not yet published to a bucket.

The three winget manifests (`OpenTaskbar.OpenTaskbar.yaml`,
`OpenTaskbar.OpenTaskbar.installer.yaml`,
`OpenTaskbar.OpenTaskbar.locale.en-US.yaml`) and the Scoop manifest
(`opentaskbar.json`) are generated during packaging with hashes taken from
`checksums.txt`. They are kept in a CI technical artifact (90-day retention)
rather than published as release assets. After that artifact expires they
remain deterministically regenerable from the published `checksums.txt` and
the release tag: place `checksums.txt` in `artifacts/release/` and run
`cargo xtask release manifests --tag <tag>`. Submission to
[winget-pkgs](https://github.com/microsoft/winget-pkgs) and a Scoop bucket is
manual.

## Troubleshooting

- **Windows SmartScreen warns about an unsigned installer.** The project generates unsigned MSIX packages for Store submission; Microsoft Store signs distributed packages. Community MSI and portable EXE files are unsigned.
  Verify the download source and compare its SHA-256 with `checksums.txt` before deciding whether to run it.
- **"Destination Folder" is greyed out during repair/uninstall.** That is
  expected; the folder is restored from the recorded value. To move the app,
  uninstall it and install again into the new folder.
- **The dock disappeared.** Replay the recovery journal with the installed
  executable, then see [Troubleshooting](troubleshooting.md#windows-taskbar-does-not-reappear)
  if the taskbar stays hidden:

  ```powershell
  & "$env:LOCALAPPDATA\Programs\OpenTaskbar\OpenTaskBar.exe" --restore
  ```

  That is the MSI default folder; use the folder you chose, or the portable
  EXE's path, if it is installed elsewhere. You can also simply restart
  OpenTaskbar; the native taskbar is restored automatically when the app exits.
- **I want no installer at all.** Use the portable EXE from the same release;
  it behaves identically and has its own update check.
