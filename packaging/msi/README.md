# OpenTaskbar MSI authoring

`OpenTaskbar.wxs` is built with WiX 5.0.2 as an unsigned, multilingual per-user
installer. `cargo xtask release msi` builds the English base package, creates one
language transform per file in `localization/`, embeds them in `_Storages`, and
updates the summary language template. `cargo xtask gate msi` re-validates the
finished package.

The language builds and transforms run with up to four workers after the base
package is built. Each transform uses its own intermediate directory because
WiX exports fixed-name files while reading MSI databases. All workers finish
before the base package is validated and the transforms are embedded.

The package uses UTF-8 (code page 65001) for the base and all language
transforms so localized strings remain representable in the same database.
WiX UI strings use the requested culture when the WiX extension supplies it.
For cultures without those strings, the installer uses the extension's English
UI text. OpenTaskbar's own messages come from the corresponding localization
file. Windows Installer has limited UTF-8 support, so verify the rendered
installer UI on Windows when adding or changing a culture.

## Design invariants

- **Per-user only.** The default folder is
  `%LOCALAPPDATA%\Programs\OpenTaskbar`. `ALLUSERS` is authored empty and a
  localized launch condition rejects any non-empty `ALLUSERS` value, so an
  administrator cannot turn this package into a per-machine installation.
- **Major upgrades.** `AllowSameVersionUpgrades` is required because MSI ignores
  the fourth version field: `X.Y.Z.0` (dev) and `X.Y.Z.1` (stable) compare equal.
  Any dev or stable build with the same `X.Y.Z` replaces the other; the fourth
  field does not order builds.
- **File replacement on upgrades.** `REINSTALLMODE=amus` is set at execution
  time right after `FindRelatedProducts` (before `CostInitialize`), forcing the
  package's own files to be replaced even when MSI's file-version comparison
  sees an equal or lower version. Without it, `afterInstallExecute` would keep
  the old executable for some same-version dev/stable combinations. Runtime
  authoring avoids ICE40.
- **Rollback-safe removal.** `RemoveExistingProducts` is scheduled after
  `InstallExecute` (`Schedule="afterInstallExecute"`), so the new files are on
  disk before the old product is removed and the removal is still inside the
  install transaction. A failed upgrade leaves the previously installed,
  fully working version in place.
- **Folder preservation.** The chosen install folder is stored in
  `HKCU\Software\OpenTaskbar\MSI\<arch>\InstallFolder` and reused by upgrades,
  repairs and uninstalls. `afterInstallExecute` needs stable component paths, so
  an upgrade always keeps the recorded folder; moving an install remains an
  uninstall + fresh install. A caller-supplied `INSTALLFOLDER` still wins for a
  fresh install.
- **Downgrades.** A related product with a higher version is detected and the
  install is blocked with a localized message.

## ICE61: intentional same-version removal

`AllowSameVersionUpgrades="yes"` makes WiX author an `Upgrade` row with
`VersionMax = ProductVersion`, `VersionMaxInclusive`, and
`ActionProperty=WIX_UPGRADE_DETECTED`. Windows Installer uses that row to remove
an installed product with the same first three version fields. ICE61 warns about
any removal range whose maximum is not below the package version, but this is
exactly the intended behavior here because MSI ignores the fourth version field.

There is no ICE61-clean authoring for "remove an equal version" through the
`Upgrade` table: an `OnlyDetect` row satisfies ICE61 but leaves both products
installed. The build therefore does **not** disable ICE61. It runs the complete
ICE set and `tools/xtask/src/msi_ice.rs` accepts only this exact warning (same
maximum and package version) and fails on any other ICE61 diagnostic. The gate
also inspects the real `Upgrade` table and requires exactly one such removal row
plus one downgrade-detection row.

## ICE91: per-user-only directories

The payload goes to `LocalAppDataFolder`, and shortcuts go to the current user's
Program Menu and Desktop. ICE91 warns that files in per-user-only directories
are not copied to every profile during a per-machine install. Microsoft
documents these warnings as harmless when a package is only installed per-user;
the `ALLUSERS` launch condition makes that a hard invariant. The ICE policy
accepts only the three expected payload warnings (`OpenTaskbarExe`,
`ReadmeFile`, `LicenseFile`) for `INSTALLFOLDER` and fails on any other ICE91
diagnostic.

## Verification

```powershell
cargo xtask release msi --arch x64 --tag v0.3.5-<commit> --install-tool
cargo xtask gate msi --msi-path artifacts/msi-rust/OpenTaskbar-x64.msi --architecture x64 --smoke-install
```

The gate runs `wix msi validate` without `-sice` suppression, checks the
`Upgrade` and `InstallExecuteSequence` tables, verifies the language
inventory, and performs a silent install/uninstall into a custom folder.
Because WiX refuses to open a package whose summary lists multiple languages
(WIX0309), the ICE step validates a temporary copy whose template is reduced to
the base language; the localized transforms only replace strings.
