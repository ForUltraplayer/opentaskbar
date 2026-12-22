# Agent Guidelines

These rules apply to all automated contributors and all changes in this repository.

## Attribution and commit messages

- **NEVER add an AI agent, assistant, model, bot, or AI service as a co-author.** Do not add AI `Co-authored-by:` trailers, generated-by signatures, promotional footers, or equivalent self-attribution to commits, squash messages, PR descriptions, or source files.
- Check generated commit and squash messages before submission. Disable automatic AI attribution where supported. Do not fabricate human authorship, change Git identity, remove legitimate human attribution, or rewrite existing shared history to enforce this rule.
- Use the authorized Git identity and concise, descriptive commit messages.

## Isolation and file organization

- Fetch the latest upstream state before starting. Read relevant code, tests, repository instructions and overlapping PRs before editing.
- Use a dedicated detached worktree and isolated Cargo target directory for each independent parallel task. Never modify another agent's worktree, stash, branch or build outputs.
- Incremental compilation is configured per Cargo profile in `Cargo.toml` (`[profile.dev]` and `[profile.release-fast]` have `incremental = true`; `[profile.release]` has `incremental = false`). CI disables incremental compilation with `CARGO_INCREMENTAL=0`. Do not override the release profile policy with `CARGO_INCREMENTAL=1`.
- Before removing your worktree, run `cargo clean` while no Cargo build is running so stale `build/` and `deps/` outputs are reclaimed (note: `cargo xtask target gc --yes` only removes `incremental/` caches). Do not delete another agent's target or incremental cache.
- Never create temporary files in the repository root. Use ignored directories such as `tmp/`, `.tmp/`, `build/`, `dist/`, `.cache/` or `logs/` as appropriate; follow existing repository conventions.
- All agents and subagents must store reports, research findings, benchmark outputs, and diagnostic files produced during OpenTaskbar development under the main repository's `.reports/` directory. Do not create scattered report directories outside the repository.
- Never discard unrelated changes, force-push shared branches, or use destructive cleanup commands. Remove only your own clean worktree after verifying its changes are integrated and cleanup is authorized.

## Branch, worktree and integration workflow

- `master` is the single permanent development and integration branch on the remote; do not create long-lived feature branches.
- Parallel work happens in up to four temporary worktrees created with `git worktree add --detach <path> master`. Keep them outside the repository in one central directory (`D:\projects\OpenTaskbar-worktrees\agent-01` … `agent-04` on Windows); reuse an empty worktree for a new task instead of creating unlimited new ones.
- Never create a new branch inside a worktree; agents commit on the detached HEAD.
- The coordinating agent is the only writer to `master`: it verifies each worktree commit, orders the changes by dependency, cherry-picks them onto `master` in order, resolves conflicts semantically (never by dropping hunks), and re-runs every required check on the integrated result.
- Agents never push, never create or merge pull requests, and never modify branch protection. Remote `master` is pushed only after independent review and explicit user approval.
- No two agents edit the same files concurrently; if tasks overlap, serialize them.
- A worktree is not reset or removed until its commits are cherry-picked and verified on `master`.
- Uncommitted work is snapshotted (patch in an ignored directory such as `tmp/`) before any ref or worktree operation that could discard it.

## Batch integration and cleanup

- Merge multiple PRs in a dedicated integration worktree, in dependency order, using `git merge --no-ff` on the PR refs. Resolve every conflict semantically and re-run the full combined check suite on the integrated tree before updating `master`.
- Never merge a draft or aggregate PR that reintroduces deleted files or reverts recently integrated work. Compare `git diff --stat master..pr` with the individually merged result and verify that removed code stays removed.
- When merged PRs change locale catalogs, derive the single combined key count from the merged catalogs and update all contract tests plus `xtask locale` together. Do not take either side's stale count.
- After integration, run `git worktree list`, confirm a worktree is clean and `git rev-list --count master..HEAD` is zero (or its commits are verified on master), and check source/index write times. Remove only idle, clean worktrees; never touch dirty or recently active ones.
- Close a superseded PR only after its unique commits are either merged or proven superseded on master, and state exactly what the PR would revert in the closing comment.
- A direct push to `master` requires explicit user approval for that push. If branch protection warns that a PR flow or required check was bypassed, stop, report the bypass, and verify the post-push CI run on the pushed SHA. Never hide the warning.

## Scope and review

- Make minimal, focused changes. Separate unrelated features, bug fixes, design changes, dependency changes and mechanical text cleanup into independently reviewable commits or PRs.
- Preserve existing behavior, public settings, defaults and design intent unless the task explicitly changes them. Do not silently redesign settings, change global tokens, remove preview features, or alter workspace build profiles.
- Resolve overlapping PRs semantically against current master; never blindly choose one side or revert a whole commit without checking later dependencies.
- Before closing a superseded PR, verify its intended behavior exists on master; a matching commit message alone is insufficient.
- Pushing, creating pull requests, and merging require explicit user approval, required checks and independent review. When authorized, push to the designated branch (never directly to `master`), use squash merge, and check the final message for prohibited attribution.
- Review actual code and final diff, not just the PR description or agent report. Report confirmed defects separately from hypotheses.

## Clean code and minimal implementation

- Prefer the smallest correct, readable implementation that preserves all required functionality. Reuse or simplify existing code before adding new code; remove obsolete paths when safe.
- Minimize total production code and maintenance burden, not merely the number of lines in a diff. Never compress code into unreadable expressions or sacrifice correctness, error handling, accessibility, tests or safety to reduce line count.
- Apply KISS, YAGNI, DRY and single responsibility pragmatically. Do not abstract coincidentally similar code or introduce speculative extensibility.
- Use descriptive names, cohesive functions and modules, early returns and straightforward control flow. Avoid deep nesting, magic values and duplicated business rules.
- Search for existing helpers, components and APIs before creating replacements. Avoid unnecessary wrappers, traits, modules, structs, fallback paths and dependencies.
- Keep one authoritative source for each state or policy. Separate data acquisition, business logic, presentation, layout and platform integration.
- Fix root causes rather than hiding symptoms. Remove dead code, unused imports and superseded implementations; do not leave parallel legacy paths without a justified compatibility requirement.
- Comments should explain intent, invariants, safety and non-obvious trade-offs, not restate the code. Avoid arbitrary file/function line limits and mechanical file splitting.
- Do not measure success by lines added, number of files changed or abstractions introduced.

## Rust and architecture

- Follow existing Rust conventions and workspace lint policy. Reuse existing libraries, utilities, design tokens and typed abstractions before adding new ones.
- Prefer typed enums and explicit states over magic strings, ambiguous booleans and sentinel values. Distinguish missing, loading, unavailable, failed and valid zero values.
- Keep ownership and lifetimes explicit. Avoid unnecessary clones, allocations, repeated calculations, global mutable hints, permanent leaks and unbounded caches or reads.
- Share pure presentation, geometry and policy calculations across renderers where appropriate; keep GPUI, Direct2D and DirectComposition backend responsibilities separate. Do not introduce a new framework or broad refactor without approval.
- Normalize settings at configuration boundaries; preserve backward compatibility and validate non-finite/out-of-range inputs.
- Handle errors and worker/timer creation failures explicitly. Do not silently discard meaningful errors. Keep UI-facing errors localized and diagnostic logging bounded.
- Do not leave debug statements or temporary instrumentation in production code.

- Prefer borrowing and appropriate ownership over cloning to satisfy the borrow checker. Use `Arc`, `Mutex` and heap allocations only when justified by ownership, concurrency or data requirements.
- Avoid unjustified `unwrap()`, `expect()`, panics and `Box::leak()` in production paths. Use explicit error propagation or recovery; document proven invariants where applicable.
- Keep `unsafe` narrowly scoped and document its safety contract, especially for Win32 and COM boundaries. Prefer safe existing wrappers.
- Keep visibility as narrow as practical. Avoid needless public APIs and lint suppressions.

## Dependencies

- Prefer the standard library and existing dependencies. Add a dependency only when its benefit outweighs maintenance, binary size, memory, security and licensing costs.
- Enable only required features. Avoid unrelated dependency upgrades, lockfile churn and large frameworks for small features.

## UI, layout and localization

- Preserve the established visual language and shared radius, typography, spacing, color and interaction tokens. Do not replace theme-dependent colors with arbitrary hardcoded values.
- Keep layout, rendering and hit-testing consistent using the same geometry snapshot. Verify minimum/maximum sizes, negative spacing, magnification, clipping, scroll, DPI, orientation and multi-monitor behavior where relevant.
- Reuse common icon and animation behavior for applications, folder stacks and shell buttons where semantics match.
- Settings previews must remain informative without live telemetry. Use deterministic, configuration-aware fixtures explicitly separated from real data; never replace valid zero readings with fake samples. Do not start extra telemetry workers, network requests or sidecars merely to render a preview.
- Keep enabled, expanded, hovered, focused, pressed, disabled and loading states distinct. Respect accessibility, keyboard navigation, contrast and reduced motion.
- Localize all user-facing text using the existing catalog and maintain parity across all supported locales. Do not use localized display strings as internal identifiers or shell detection heuristics. Do not add broad lint exceptions to hide hardcoded text.

- Reuse shared buttons, controls, typography roles, spacing and motion tokens. Maintain optical icon alignment and consistent interaction states across surfaces.
- Do not impose personal aesthetic preferences or introduce unrelated redesigns.

## Internationalization (i18n/l10n)

- All application-owned user-facing text, including English labels, tooltips, errors, accessibility names and empty states, must use the existing localization system. External provider content, technical identifiers and diagnostic logs are not translation keys.
- Reuse existing keys when their semantics match. Add new keys to every supported locale (currently 25 catalogs: en-US source plus 24 translations); preserve placeholder names, types and meaning.
- Keep stable identifiers, enum variants, configuration values and protocol tokens independent of translated display text. Never identify shell actions or windows by hardcoded lists of translated titles; prefer reliable OS identifiers and APIs.
- Translate complete messages with named placeholders using existing formatting facilities. Avoid sentence fragments assembled by concatenation; account for pluralization and grammatical ordering.
- Use locale-aware date, time, number, percentage and unit formatting where supported. Keep machine-readable formats stable and locale-independent.
- Account for long translations, CJK text, Unicode boundaries, font fallback, clipping and text scaling. Do not assume English string lengths or byte counts equal visible character counts.
- Do not silently fall back to hardcoded English for missing translations. Follow the existing locale fallback policy and verify catalog parity.

## Performance and resource lifecycle

- OpenTaskbar is a lightweight native Windows application. Treat idle CPU, private memory, GPU resources, binary size and responsiveness as first-class constraints.
- Compute shared layout once per update when possible. Avoid duplicate vector allocations, repeated settings normalization, synchronous disk I/O in render paths and unnecessary surface rebuilds or GPU uploads.
- Prefer bounded caches, revision-based invalidation, coalesced updates and compositor transforms/opacity over CPU-driven per-frame rendering. Do not add continuous workers or high-frequency timers without a demonstrated need.
- Stop unnecessary timers, animations and subscriptions when hidden, disabled, suspended or idle as appropriate. Release resources on teardown, device loss and relevant state transitions. Handle partially failed COM operations and restore a consistent state.
- Use bounded retry/backoff, generation guards and cancellation for asynchronous work. Disabled widgets and obsolete sessions must not publish stale results or re-register subscriptions.
- Distinguish media timeline validity from current transport capabilities. Preserve valid same-session data only for a bounded period; never carry stale data across track/source changes or treat missing duration alone as proof of a live stream. Respect current seek support.
- Do not claim measured CPU/GPU/memory improvements from source inspection or theoretical surface sizes. Report actual measurements and conditions, or explicitly state that they were not measured.

## Windows integration and recovery

- Treat native taskbar, AppBar, Explorer and work-area changes as safety-critical. Verify recovery readiness and OS state changes before taking over native shell behavior.
- Handle failed registrations, state changes, timers and partial transitions with safe fallback or rollback. Preserve the user's original taskbar state and avoid duplicate work-area reservations.
- Consider normal exit, crash, watchdog recovery, Explorer restart, display/DPI changes, multiple monitors, sleep/resume and auto-hide when changing shell integration.
- Do not claim Windows runtime behavior is verified by compilation or source-level tests alone.

## Test quality

- Prefer deterministic behavioral tests over brittle source-text assertions. Retain source-level checks only where they enforce a genuine structural or repository policy.
- Cover success, failure, boundary conditions, concurrency and lifecycle transitions as applicable. Inject clocks, spawners or providers where needed rather than relying on sleeps or live services.
- Keep fixtures representative and independent of production implementation details. Do not change production semantics solely to satisfy tests.

## Verification and completion

- Write behavior-focused regression tests for confirmed bugs and new functionality, including failure paths, boundary values, stale results and lifecycle transitions where applicable.
- Run applicable repository checks, including `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, workspace tests and current xtask i18n, locale, policy and other repository gates. Read current CI definitions for the exact commands.
- Never weaken assertions, delete valid tests, suppress warnings, skip required checks or bypass workflow approval merely to obtain green CI.
- Verify required GitHub Actions checks on the final PR revision. A pending, skipped or approval-required workflow is not a successful required check.
- Report the branch/worktree, changed behavior, commit/PR SHA, tests actually run and their results, CI status, unresolved risks, assumptions and manual verification still required.
- Keep automated checks, manual Windows tests and performance measurements separate. Do not invent results or claim a task is fully verified when the environment cannot run the necessary checks.
- Do not publish a public release without explicit authorization and required release validation.

## Definition of done

Before declaring a task complete, verify that the root cause or requested behavior is addressed, existing implementations were considered, the solution is minimal and readable, compatibility and localization are preserved, errors and resources are handled, applicable regression tests and required checks pass, the final diff contains no unrelated changes or AI attribution, and all unverified behavior is explicitly reported. If a criterion cannot be met, report the blocker instead of claiming completion.
