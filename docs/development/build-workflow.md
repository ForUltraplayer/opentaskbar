# Build and validation workflow

Run `cargo xtask gate source` to validate locale catalogs, localized UI text and
repository policy in one process. The `locale`, `i18n` and `policy` gates remain
available individually. Cargo rebuilds `xtask` when its inputs change before
running it. The development profile optimizes only the `xtask` package to keep
source and catalog checks responsive.

For repeated measurements, build the current tool first with
`cargo build --locked -p opentaskbar-xtask`, then run
`artifacts/cargo/debug/opentaskbar-xtask.exe gate source` on Windows. Rebuild
after changing the tool, its dependencies or Cargo configuration. Direct
execution does not perform Cargo's freshness check. Use the Cargo alias for
normal development. The configured target directory can be overridden by Cargo
configuration, so adjust the executable path if the target directory differs.

`cargo xtask check changed` runs a focused host `cargo check --locked
--all-targets` for working-tree Rust source changes and their workspace
dependents. It compares tracked files with `HEAD`, includes untracked files,
and also checks the xtask test targets that read application sources directly.
Changes outside crate `src` directories, ignored files in `crates`, sparse or
assume-unchanged index entries, an empty change list, or unavailable Git or Cargo
metadata cause a full workspace check.
Cargo determines compilation freshness on every run. This convenience command
does not run tests, formatting, repository gates, other targets, or all feature
combinations. Run the full checks in CI or locally before integration.

`cargo xtask gate all --tag TAG --msi-path PATH` runs the source gates plus
version, portable, manifests, MSI and readiness checks. It requires the release
artifacts and WiX used by the individual gates. Use `--output-dir`,
`--executable-name`, `--architecture`, `--wix-path`, `--wix-version` and
`--transform` to select the corresponding artifacts or tools. The portable gate
runs the executable's icon-worker smoke test. The batch never installs an MSI.
Readiness reports tracked approval blockers and can fail independently of
packaging checks. Run the individual gates when only a subset applies.

Portable release builds still run Cargo's freshness check. The portable
executable is reused only when the source executable matches the hashes in
`artifacts/portable-cache/<arch>.stamp`. Changed or missing inputs and corrupt
outputs cause a new copy and validation. The stamp is local build output and
can be regenerated.

MSI packaging can reuse an unsigned, previously validated installer from
`artifacts/msi-rust`. The local stamp in `artifacts/msi-cache` covers the clean
generator, tag, architecture, payload, installer sources and localization files,
README, license, WiX executable and managed tool files, UI extension files,
and installed .NET runtime versions. A clean Git checkout is still required.
The installer hash is checked on each reuse. Missing or changed inputs trigger a full build and ICE
validation. WiX installations outside the supported .NET tool layout still use
the full build. Store MSIX packaging remains separate.
