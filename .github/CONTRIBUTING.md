# Contributing to OpenTaskbar

Thank you for your interest in contributing to OpenTaskbar!

## Language Policy

- **All issues, pull requests, commit messages, code comments, and documentation must be written in English.**
- Localization files under `crates/opentaskbar-core/locales/` naturally contain translated user-facing text, but metadata, keys, and pull request descriptions discussing those translations must still be in English.

## Getting Started

### Prerequisites
- Windows 10 (version 19041 or higher) or Windows 11, x64 or x86
- Rust stable toolchain (`rustup`); the minimum version is declared in `Cargo.toml`
- Visual Studio C++ build tools (MSVC) or a GNU C toolchain, used to compile the native helper executables

### Building the Project
```pwsh
cargo build --workspace
```

For local release testing, build the app with more codegen units and without thin LTO:

```pwsh
cargo build --profile release-fast -p opentaskbar-app
```

The executable is written to `artifacts/cargo/release-fast/OpenTaskBar.exe`. Release packaging uses the size-optimized `release` profile.

The release profile keeps thin LTO and size optimization. `opentaskbar-app` uses 16 codegen units in that profile to compile its large crate in parallel; other workspace packages keep the profile's default codegen setting.

Cargo writes compiler output to `artifacts/cargo` (`.cargo/config.toml`). List that directory by profile, then delete only stale profiles. `clean` prints a plan unless `--yes` is present, and it does not run as part of the build. `debug` and `release` stay until you name them. See [docs/development/cargo-target.md](../docs/development/cargo-target.md).

```pwsh
cargo xtask target status
cargo xtask target clean --dry-run
cargo xtask target clean --yes
```

#### Debug information and the `debugging` profile

The root `Cargo.toml` keeps the `dev` profile (and `test`, which inherits from it) light, following the [Cargo Book build-performance guide](https://doc.rust-lang.org/cargo/guide/build-performance.html):

| Profile | Workspace crates | Dependencies | Use it for |
| --- | --- | --- | --- |
| `dev` / `test` (default) | `debug = "line-tables-only"` | `debug = false` | `cargo build`, `cargo run`, `cargo test` |
| `debugging` | `debug = true` (full) | `debug = true` (full) | Stepping, breakpoints and inspecting variables in a debugger |

Optimization level, debug assertions and overflow checks are unchanged. Line tables keep file and line numbers in panic backtraces (`RUST_BACKTRACE=1`) and in debugger call stacks, but local variables and types are not available. Generic dependency code instantiated by a workspace crate (for example `serde_json::from_str::<T>`) keeps its file and line numbers too; frames inside non-generic dependency code show only the function name. When you need more, build the full-debug profile:

```pwsh
cargo build --profile debugging          # artifacts/cargo/debugging/OpenTaskBar.exe + .pdb
cargo test --workspace --profile debugging
```

The `debugging` profile uses its own output directory, so switching between it and `dev` does not invalidate either build. CI already sets `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`, so it is not affected by these defaults.

To produce a portable EXE and verify it:
```pwsh
cargo xtask release build --arch x64
cargo xtask gate portable --executable-name OpenTaskbar-x64.exe
```

### Running Tests
The deterministic behavior, contract and i18n checks live in the Rust workspace:
```pwsh
cargo test --workspace
```

Before submitting a pull request, also run the same gates as CI:
```pwsh
cargo check --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo deny check
cargo xtask gate policy
cargo xtask gate i18n
cargo test --workspace
```

MSRV and repository hygiene are checked by CI's `static-analysis` job (`cargo +1.100 check`, `taplo fmt --check`, `cargo machete`). Run them locally when changing dependencies or manifests.

Locale and release changes have dedicated gates:
```pwsh
cargo xtask gate locale
cargo xtask gate i18n
cargo xtask gate version --tag vX.Y.Z-dev
```

For a single invocation of the locale, i18n and policy gates, run
`cargo xtask gate source`. The individual commands remain available. See
`docs/development/build-workflow.md` for release gate inputs and direct execution.

Ensure all checks pass before submitting a pull request. Live Windows shell behavior still needs a manual smoke run; see `docs/development/windows-reliability-audit.md` and `docs/development/windows-taskbar-model.md`.

## Development Guidelines

1. **Focused Changes:** Keep pull requests focused on a single topic. Avoid scope creep or bundling unrelated changes.
2. **Preserve Compatibility:** Do not introduce breaking configuration or storage format changes without migration safety. User data lives in the shared `%LOCALAPPDATA%\OpenTaskbar\` folder.
3. **Coding Standards:**
   - Follow existing architecture: `opentaskbar-core` (settings/i18n/paths), `opentaskbar-shell` (shell journal, taskbar, watchdog) and `opentaskbar-app` (DirectComposition dock, GPUI Settings UI and Win32 platform layer).
   - Use idiomatic Rust with workspace lint settings; keep platform P/Invoke code isolated in the app crate.
   - Write clear, meaningful comments in English explaining *why*, not just *what*.
   - Never commit credentials, personal data, or build artifacts.
4. **Localization:** Keep all 15 locale catalogs in sync; `cargo xtask gate locale` and `crates/opentaskbar-core/tests/i18n_parity.rs` enforce key parity.

## Submitting a Pull Request

1. Fork the repository and create a branch for your fix or feature.
2. Verify that `cargo fmt`, `cargo clippy` and `cargo test --workspace` succeed, plus the portable EXE check when packaging changes.
3. Fill out the pull request template completely in **English**.
4. `master` is a protected branch: every change must go through a pull request with at least one approving review and a passing `Build & Test (Windows x64)` check. Do not push directly to `master`.
5. Keep your branch current before requesting review (`git fetch origin && git rebase origin/master`) so the branch is mergeable and CI runs against the latest base.
6. Once a pull request is merged, its head branch is deleted automatically (the repository has `delete_branch_on_merge` enabled). Do not leave merged branches behind: prune remote-tracking refs with `git fetch --prune` and remove local ones with `git branch -d <branch>`.
