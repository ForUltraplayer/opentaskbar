//! OpenTaskBar (Rust Hybrid: DirectComposition Dock + GPUI Settings) library.
//!
//! Modes:
//! - `--extract-icons`: short-lived icon extractor worker (zero log/mutex/UI).
//! - `--settings`: on-demand GPUI Settings window (frees 100% RAM/VRAM on close).
//! - `--restore`: restores Explorer's taskbar from the recovery journal and exits.
//! - `--net-monitor`: elevated per-process network traffic helper (see
//!   `opentaskbar_platform::net_monitor`); `--net-monitor-setup install|uninstall`
//!   installs or removes it.
//! - `--uninstall-cleanup`: closes a running dock, restores the taskbar and removes
//!   the per-user startup entries (invoked by the MSI on uninstall).
//! - default: acquires single-instance lock, loads settings, and runs the native dock.
//!
//! All data locations go through the `opentaskbar_core::paths` contract; the
//! settings/cfg workstream's shared `%LOCALAPPDATA%\OpenTaskbar` layout is now
//! compiled into this crate.
#![allow(clippy::duplicated_attributes)]
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::bool_to_int_with_if)]
// Best-effort flyout reposition and theme-pack installation: a failed attempt
// must never abort startup.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Two `syn` majors come from third-party build/proc-macro dependencies; the
// workspace dependency versions are outside this crate's control.
#![allow(clippy::multiple_crate_versions)]
// Tests exercise failure paths by design: `unwrap`/`expect`/`panic!` keep assertions
// terse, and `let _ = ...` is best-effort cleanup of temp files/directories.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

// Bundled resource paths, anchored to the crate manifest instead of a chain of
// `../..`. The TypeScript-style `@/` equivalent for this repository; paths are
// relative to `resources/` at the repository root:
//   crate::resource!("themes/nord") -> &'static str            (runtime paths)
//   include_bytes!(concat!(crate::resource!("fonts/Inter-Bold.ttf")))
// `include_bytes!` cannot expand a wrapping `macro_rules!` directly, but it
// does accept a `concat!` whose argument is this macro.
#[cfg(windows)]
macro_rules! resource {
    ($path:literal) => {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources/", $path)
    };
}
#[cfg(windows)]
pub(crate) use resource;

#[cfg(windows)]
use opentaskbar_design as design;
#[cfg(windows)]
mod dock;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod preview_renderer;
mod runtime_mode;
mod startup_options;
#[cfg(windows)]
mod taskbar_consent;
#[cfg(windows)]
use opentaskbar_ui::touch;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod uninstall_cleanup;
#[cfg(windows)]
use opentaskbar_widgets_ui as widgets;

/// Narrow integration-test surface used by `crates/opentaskbar-app/tests/`.
///
/// Keeps `opentaskbar_app`'s public API minimal (`run()` plus this hidden
/// facade) without making internal application modules broadly `pub`.
#[cfg(windows)]
#[doc(hidden)]
pub mod testing {
    pub use crate::design::active_palette;
    pub use crate::design::spatial_glass::SpatialGlassConfig;
    pub use crate::design::theme::{
        self, ThemeManager, apply_pack_tokens_to_palette, apply_token_overrides,
        has_active_theme_customization, sync_from_settings, theme_surface_tint,
    };
    pub use crate::design::tokens::TokenMap;
    pub use crate::design::widget_pack::WidgetPackManifest;
    pub use crate::dock::dynamic_island::{
        group_content_width, island_detail_layout, island_header_layout, island_side_cluster_dips,
        island_width_for_content, pack_strip_pages, strip_max_width_dips,
    };
    pub use crate::dock::{DockSlot, build_slots_for};
    pub use crate::dock::{
        compute_target_fps, effective_dock_background, target_fps_for_hz, widget_shrink_factors,
    };

    /// Structural change verdict between two slot reconciliations, mirroring
    /// the dock's own `sync_slots` detection (without the animation-only
    /// indicator part). Unchanged app groups must report `false`.
    pub fn dock_slots_report_change(next: &[DockSlot], prev: &[DockSlot]) -> bool {
        next.len() != prev.len()
            || next
                .iter()
                .zip(prev.iter())
                .any(|(a, b)| crate::dock::slot_identity_changed(a, b))
    }

    /// (icon_source, rep_hwnd, icon_candidates) of one group member, the
    /// fields the dock's change detection compares across ticks.
    pub type GroupMemberIdentity = (String, Option<isize>, Vec<String>);

    /// Identity summary of the first four group members of every group slot.
    pub fn dock_group_member_identities(slots: &[DockSlot]) -> Vec<Vec<GroupMemberIdentity>> {
        slots
            .iter()
            .filter(|slot| slot.group_index.is_some())
            .map(|slot| {
                slot.group_members
                    .iter()
                    .take(4)
                    .map(|member| {
                        (
                            member.icon_source.clone(),
                            member.rep_hwnd,
                            member.icon_candidates.clone(),
                        )
                    })
                    .collect()
            })
            .collect()
    }
    pub use crate::platform::hud_monitor::HudMonitor;
    pub use crate::platform::icon_cache::WORKER_ARG as ICON_CACHE_WORKER_ARG;
    pub use crate::platform::notification_listener::{
        MAX_BODY_CHARS, MAX_NOTIFICATIONS, NotificationMirror,
    };

    pub fn run_jump_list_worker_for_test(
        exe: &std::path::Path,
        window_hwnd: usize,
        shortcut_path: &str,
    ) -> Option<Vec<u8>> {
        crate::platform::win32::run_jump_list_worker_for_test(exe, window_hwnd, shortcut_path)
    }

    pub use crate::platform::theme_packs::{
        self, ThemePack, ThemePackManifest, preview_swatches, save_custom_theme, widgets_override,
    };
    pub use crate::ui::components::UiTheme;
    pub use crate::widgets::lyrics::{LyricsCache, MAX_CACHED_TRACKS, SyncedLyrics};
    pub use crate::widgets::registry::BUILTINS as WIDGET_BUILTINS;
    pub use crate::widgets::{WidgetRuntime, catalog_widgets, resolved_ai_usage_ring};

    pub fn developer_setting_target_ids() -> Vec<&'static str> {
        crate::widgets::telemetry::DeveloperWidget::ALL
            .into_iter()
            .filter_map(crate::widgets::telemetry::DeveloperWidget::secret_key)
            .chain(crate::ui::settings::DEVELOPER_ACCOUNT_FIELDS)
            .collect()
    }

    pub struct SearchCatalogItem {
        pub row_id: String,
        pub title: String,
        pub section: String,
        pub keywords: String,
    }

    pub struct SettingsSearchCatalog(Vec<crate::ui::settings_search::SettingsSearchEntry>);

    impl SettingsSearchCatalog {
        pub fn load() -> Self {
            // Test-support snapshot with default settings and a selected
            // display, so every conditionally rendered row is listed.
            Self(crate::ui::settings_search::catalog(
                &opentaskbar_core::settings::DockSettings::default(),
                true,
                &crate::ui::search_widget_refs(),
                crate::platform::uri_protocol::is_supported(),
            ))
        }

        pub fn items(&self) -> Vec<SearchCatalogItem> {
            self.0
                .iter()
                .map(|entry| SearchCatalogItem {
                    row_id: entry.row_id.clone(),
                    title: entry.title.clone(),
                    section: entry.section.clone(),
                    keywords: entry.keywords.clone(),
                })
                .collect()
        }

        pub fn search_len(&self, query: &str) -> usize {
            crate::ui::settings_search::search(&self.0, query).len()
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compute_popover_placement(
        trigger_top: f32,
        trigger_right: f32,
        trigger_h: f32,
        menu_w: f32,
        menu_h: f32,
        vp_w: f32,
        vp_h: f32,
        gap: f32,
        margin: f32,
        top_clearance: f32,
    ) -> (f32, f32, bool) {
        crate::ui::components::compute_popover_placement(
            trigger_top,
            trigger_right,
            trigger_h,
            menu_w,
            menu_h,
            vp_w,
            vp_h,
            gap,
            margin,
            top_clearance,
        )
    }

    pub const fn themes_resource_dir() -> &'static str {
        crate::resource!("themes")
    }

    pub fn refresh_widget_poll_snapshot(runtime: &mut WidgetRuntime) {
        runtime.poll_snapshot().refresh();
    }

    pub fn widget_lazy_subsystems_allocated(runtime: &WidgetRuntime) -> usize {
        runtime.lazy_subsystems_allocated()
    }
}

#[cfg(windows)]
fn enable_dpi_awareness() {
    use windows_sys::Win32::UI::HiDpi::{
        AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        GetThreadDpiAwarenessContext, SetProcessDpiAwarenessContext,
    };

    // SAFETY: This process-wide setting is requested before creating any UI.
    if unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } != 0 {
        return;
    }
    let error = std::io::Error::last_os_error();
    // SAFETY: The current thread context can be compared with the requested context.
    let matches = unsafe {
        AreDpiAwarenessContextsEqual(
            GetThreadDpiAwarenessContext(),
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    } != 0;
    // A manifest may already have established the requested context.
    if !matches {
        opentaskbar_core::log::warn(format!("Could not set per-monitor DPI awareness: {error}"));
    }
}

/// Cheap, non-blocking shell-change callback for the WinEvent watcher.
#[cfg(windows)]
fn on_shell_change() {
    opentaskbar_core::log::event("ShellChanged", &[]);
    if shell_identity_changed() {
        dock::notify_shell_restarted();
    }
}

#[cfg(windows)]
static SHELL_IDENTITY_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
fn shell_identity_changed() -> bool {
    static IDENTITY: std::sync::Mutex<Option<(usize, u32)>> = std::sync::Mutex::new(None);
    let Some(tray) = opentaskbar_shell::native_tray::try_acquire() else {
        SHELL_IDENTITY_PENDING.store(true, std::sync::atomic::Ordering::Release);
        return false;
    };
    let Ok(mut identity) = IDENTITY.lock() else {
        return false;
    };
    let current = (tray.hwnd, tray.pid);
    let pending = SHELL_IDENTITY_PENDING.swap(false, std::sync::atomic::Ordering::AcqRel);
    let changed = identity.is_some_and(|previous| previous != current) || pending;
    *identity = Some(current);
    changed
}

#[cfg(windows)]
pub(crate) fn recover_pending_shell_identity() {
    if SHELL_IDENTITY_PENDING.load(std::sync::atomic::Ordering::Acquire) && shell_identity_changed()
    {
        dock::notify_shell_restarted();
    }
}

/// Wires the native Search and Control Center flyouts to the same per-monitor
/// dock anchors as Start. The dock posts `WM_APP_SHELL_FLYOUT` from every open
/// path; this handler resolves the anchor on the UI thread and hands the actual
/// move to `reposition_flyout`, which runs it on a background worker.
///
/// Start is deliberately excluded: its verified-open hook stays in
/// `platform::start_menu_state::on_opened`, and each `FlyoutKind` owns its own
/// generation, so scheduling Search/CC never bumps (or is bumped by) Start.
/// `owner_hwnd` identifies the originating dock, independently of the native
/// flyout's initial monitor. The worker discovers the native HWND separately.
#[cfg(windows)]
pub(crate) fn on_shell_flyout_opened(
    kind: opentaskbar_shell::flyout_reposition::FlyoutKind,
    owner_hwnd: usize,
) {
    use opentaskbar_shell::flyout_reposition::{Anchor, FlyoutKind, reposition_flyout};

    if kind == FlyoutKind::Start {
        return;
    }
    let (left, top, right, bottom) = dock::shell_button_anchor_for(owner_hwnd, kind);
    let anchor = Anchor {
        left,
        top,
        right,
        bottom,
    };
    if kind == FlyoutKind::Search {
        // Same synchronous-first principle as Start: move the cloaked
        // Search window before queueing the stability worker, so it does
        // not flash at its resting position on fast reopens.
        let _ = opentaskbar_shell::flyout_reposition::apply_cached_search_window(anchor);
    }
    // The originating dock is not the native flyout HWND. Let the worker
    // discover the native window independently.
    let hwnd = 0;
    let _ = reposition_flyout(kind, anchor, hwnd);
}

/// Single switch for native Start-flyout repositioning. PascalCase is the
/// legacy settings key; the snake_case key is canonical. When neither key is
/// set, the feature defaults to on in **both** channels (portable and
/// packaged): feature parity is a product requirement, and an explicitly
/// stored user preference (`false`) is always honoured. The dock only
/// repositions flyouts while it replaces the taskbar, which itself is a
/// user-visible Settings toggle (`ReplaceWindowsTaskbar`).
#[cfg(windows)]
pub(crate) fn native_flyout_reposition_enabled(
    settings: &opentaskbar_core::settings::DockSettings,
) -> bool {
    native_flyout_reposition_enabled_for(
        settings,
        opentaskbar_platform::app_identity::is_packaged(),
    )
}

/// Pure form of [`native_flyout_reposition_enabled`]: stored preference wins,
/// otherwise the shared default (`true`) applies regardless of channel.
/// The `packaged` argument is retained for call-site symmetry and ignored.
///
/// Taskbar replacement is the consent boundary: flyouts are only moved
/// while replacement itself is on (`replace_windows_taskbar`, which the
/// first-run consent dialog writes). A user who declined replacement or
/// turns it off keeps fully native flyout positions even if a stale
/// stored flyout preference says otherwise.
#[cfg(windows)]
pub(crate) fn native_flyout_reposition_enabled_for(
    settings: &opentaskbar_core::settings::DockSettings,
    _packaged: bool,
) -> bool {
    if !settings.replace_windows_taskbar {
        return false;
    }
    settings
        .extra
        .get("native_flyout_reposition")
        .or_else(|| settings.extra.get("NativeFlyoutReposition"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
}

/// Applies the same value to both shell writers so a disabled setting cannot
/// leave the window-writer active while the reposition thread is stopped.
#[cfg(windows)]
pub(crate) fn apply_native_flyout_reposition(settings: &opentaskbar_core::settings::DockSettings) {
    let enabled =
        taskbar_consent::replacement_enabled() && native_flyout_reposition_enabled(settings);
    opentaskbar_shell::flyout_writer::set_enabled(Some(enabled));
    opentaskbar_shell::flyout_reposition::set_enabled(Some(enabled));
    // The Start/Search fast paths run on the UI thread before the worker is
    // queued; hand them the edge from this snapshot instead of a disk read.
    opentaskbar_shell::flyout_reposition::set_configured_edge(settings.edge);
}

/// Shared startup wiring for the Settings process and the dock process.
#[cfg(windows)]
fn apply_startup_context(settings: &opentaskbar_core::settings::DockSettings) {
    // The selected theme pack is installed (or refreshed) on demand inside the
    // sync, so only a built-in selection touches the themes folder here. The
    // Settings process installs the full bundled set separately for its gallery.
    crate::design::theme::sync_from_settings(settings);
}

#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
enum StartupAcquireError {
    LogonReadinessUnavailable,
    AlreadyRunning,
}

#[cfg(windows)]
fn acquire_after_logon_readiness<T>(
    is_logon_launch: bool,
    ensure_ready: impl FnOnce() -> bool,
    acquire: impl FnOnce() -> Option<T>,
) -> Result<T, StartupAcquireError> {
    if is_logon_launch && !ensure_ready() {
        return Err(StartupAcquireError::LogonReadinessUnavailable);
    }
    acquire().ok_or(StartupAcquireError::AlreadyRunning)
}

/// Covers a dock's teardown and the watchdog, which keeps the session name for up to 5 s
/// while it restores the taskbar of a dock that did not exit cleanly.
#[cfg(windows)]
const PREVIOUS_EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// Takes the session name, waiting while it only belongs to a dock that is on its way out.
/// A dock that is really running owns the command window and ends the wait at once.
#[cfg(windows)]
fn acquire_after_previous_exit<T>(
    acquire: impl Fn() -> Option<T>,
    dock_running: impl Fn() -> bool,
    wait: std::time::Duration,
) -> Option<T> {
    let deadline = std::time::Instant::now() + wait;
    loop {
        if let Some(lock) = acquire() {
            return Some(lock);
        }
        if dock_running() || std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(RESTORE_DOCK_EXIT_POLL);
    }
}

/// How a manual `--restore` left the running dock.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RestoreHandoff {
    /// No dock held the session mutex.
    NoDock,
    /// A dock was asked to quit and released the session mutex.
    DockStopped,
    /// A dock still holds the session mutex (unreachable or did not exit).
    DockRunning,
}

/// Bounded wait for a dock that accepted the quit command.
#[cfg(windows)]
const RESTORE_DOCK_EXIT_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
#[cfg(windows)]
const RESTORE_DOCK_EXIT_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// Whether a manual `--restore` still has to replay the journal after the
/// optional dock handoff.
///
/// A dock that stopped cleanly already verified its own restore and cleared
/// the journal; replaying again would only rebroadcast `TaskbarCreated`. When
/// no dock is running this is the only restore, and when a dock refused to
/// stop the replay is still the best emergency effort (it may fight the dock,
/// exactly as before this handoff existed).
#[cfg(windows)]
#[must_use]
const fn restore_replays_journal(handoff: RestoreHandoff, journal_pending: bool) -> bool {
    match handoff {
        RestoreHandoff::NoDock | RestoreHandoff::DockRunning => true,
        RestoreHandoff::DockStopped => journal_pending,
    }
}

/// Whether the manual restore may use the terminate backstop. Only a dock that
/// ignored the quit handoff qualifies: a dock that already stopped must never
/// be killed, and a launch with no dock has no process to end.
const fn terminate_after_handoff(handoff: RestoreHandoff) -> bool {
    matches!(handoff, RestoreHandoff::DockRunning)
}

/// Hands `--restore` to a running dock before touching the shell state.
///
/// `--restore` does not acquire the single-instance mutex, so it used to run
/// its journal replay in a second process while the dock kept replacing the
/// taskbar, kept its input hooks installed and immediately re-hid what the
/// replay had just shown. Asking the dock to quit makes the command mean what
/// its users (and the issue report) expect: restore and exit.
#[cfg(windows)]
fn stop_running_dock_for_restore() -> RestoreHandoff {
    use opentaskbar_core::single_instance::{MUTEX_NAME, SingleInstance};
    // A free name means no dock owns the session; release it immediately.
    if let Some(lease) = SingleInstance::acquire(MUTEX_NAME) {
        drop(lease);
        return RestoreHandoff::NoDock;
    }
    if !platform::command_bridge::send_command_to_running_dock(
        &opentaskbar_core::external_command::ExternalCommand::Quit,
    ) {
        return RestoreHandoff::DockRunning;
    }
    let deadline = std::time::Instant::now() + RESTORE_DOCK_EXIT_WAIT;
    while std::time::Instant::now() < deadline {
        if let Some(lease) = SingleInstance::acquire(MUTEX_NAME) {
            drop(lease);
            return RestoreHandoff::DockStopped;
        }
        std::thread::sleep(RESTORE_DOCK_EXIT_POLL);
    }
    RestoreHandoff::DockRunning
}

/// PID of the process owning the dock command window, when it is not this
/// process. The class is the same one the command bridge delivers `Quit` to,
/// so this identifies exactly the dock that ignored the handoff.
#[cfg(windows)]
fn running_dock_pid() -> Option<u32> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

    let class =
        opentaskbar_core::wide(opentaskbar_core::external_command::DOCK_COMMAND_WINDOW_CLASS);
    // SAFETY: `class` is NUL-terminated; a null title matches any window of that class.
    let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0;
    // SAFETY: `hwnd` is a live window and `pid` is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd, &raw mut pid) };
    (pid != 0 && pid != std::process::id()).then_some(pid)
}

/// Terminates a dock that ignored the quit handoff. The target is validated
/// twice: the pid comes from the dock command window, and its image must be
/// this executable before anything is terminated. Returns whether the process
/// was ended.
#[cfg(windows)]
fn terminate_running_dock(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
    };

    // SAFETY: `pid` is a live process id from the dock command window and is
    // never our own; the handle is closed exactly once before returning.
    unsafe {
        let handle = OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION,
            0,
            pid,
        );
        if handle.is_null() {
            return false;
        }
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let queried = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &raw mut len) != 0;
        let same_executable = queried
            && std::env::current_exe().is_ok_and(|own| {
                String::from_utf16_lossy(&buffer[..len as usize])
                    .eq_ignore_ascii_case(&own.to_string_lossy())
            });
        let terminated = same_executable && TerminateProcess(handle, 0) != 0;
        if terminated {
            let _ = WaitForSingleObject(handle, 2000);
        }
        CloseHandle(handle);
        terminated
    }
}

/// Tells the user that --restore could not stop the dock. The CLI line is
/// always emitted; the dialog is the only visible notice when --restore was
/// launched without a console.
#[cfg(windows)]
fn notify_restore_still_running() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };

    // This path does not load settings, so the system language is the best
    // available locale. Both strings already exist in every catalog.
    opentaskbar_core::i18n::init(None);
    let title = opentaskbar_core::i18n::t("RestoreWindowsTaskbar");
    let body = opentaskbar_core::i18n::t("ErrorAppTerminateFailed");
    let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let body: Vec<u16> = body.encode_utf16().chain(Some(0)).collect();
    // SAFETY: both strings are NUL-terminated and live for the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            body.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

/// Runs the elevated network monitor helper or its setup when `args` ask for
/// either; returns the process exit code, or `None` for every other mode.
#[cfg(windows)]
fn run_net_monitor_mode(args: &[String]) -> Option<i32> {
    use opentaskbar_platform::net_monitor::{helper, setup};
    let mode = args
        .iter()
        .position(|a| a == helper::HELPER_ARG || a == setup::SETUP_ARG)?;
    opentaskbar_core::log::init(opentaskbar_core::paths::rust_log_path());
    if args[mode] == helper::HELPER_ARG {
        return Some(helper::run());
    }
    let action = args
        .get(mode + 1)
        .and_then(|arg| setup::SetupAction::from_arg(arg));
    Some(action.map_or(2, setup::run_elevated))
}

/// Collects and writes a diagnostic package for `--export-diagnostics`.
/// Returns a process exit code; this is a one-shot mode with no dock or
/// background state.
#[cfg(windows)]
fn export_diagnostics(
    launch: &startup_options::LaunchOptions,
    request: &startup_options::DiagnosticExportRequest,
) -> i32 {
    use opentaskbar_platform::diagnostics::{DiagnosticSnapshot, SectionSet};

    let path = launch.export_path(request);
    if let Err(error) = startup_options::ensure_default_export_dir(&path, request.output.is_none())
    {
        let message = format!(
            "Diagnostic export failed: cannot create directory for {} ({error}).",
            path.display()
        );
        opentaskbar_core::log::error(&message);
        platform::command_bridge::write_cli_stdout(&message);
        return 1;
    }
    if !startup_options::export_path_is_usable(&path) {
        let message = format!(
            "Diagnostic export failed: cannot write to {} (missing parent directory or a directory was selected).",
            path.display()
        );
        opentaskbar_core::log::error(&message);
        platform::command_bridge::write_cli_stdout(&message);
        return 1;
    }
    let snapshot = match DiagnosticSnapshot::collect(SectionSet::all()) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            let message = format!(
                "Diagnostic collection failed: {}",
                opentaskbar_platform::diagnostics::RedactionTerms::from_environment()
                    .redact(&error.to_string())
            );
            opentaskbar_core::log::error(&message);
            platform::command_bridge::write_cli_stdout(&message);
            return 1;
        }
    };
    match snapshot.write_archive(&path) {
        Ok(()) => {
            let message = format!(
                "Diagnostic package written to {} ({} files, {} bytes). Redaction is best-effort: review before sharing.",
                path.display(),
                snapshot.files().len(),
                snapshot.total_bytes()
            );
            opentaskbar_core::log::info(&message);
            platform::command_bridge::write_cli_stdout(&message);
            0
        }
        Err(error) => {
            let message = format!(
                "Diagnostic export failed: {}",
                opentaskbar_platform::diagnostics::RedactionTerms::from_environment()
                    .redact(&error.to_string())
            );
            opentaskbar_core::log::error(&message);
            platform::command_bridge::write_cli_stdout(&message);
            1
        }
    }
}

/// Entry point invoked by the thin `OpenTaskBar` binary wrapper.
pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch = startup_options::LaunchOptions::parse(&args);

    // Initialize the shared log before every exit path (worker modes,
    // `--restore`, Settings and the dock), so a spawned helper or test
    // binary always leaves a SessionStart record (pid/parent/args) in the
    // shared file instead of acting invisibly. Later init calls with the
    // same path are silent no-ops. Isolated `--preview` disables file logging
    // completely so it never touches `%LOCALAPPDATA%\OpenTaskbar\log.txt`.
    if launch.preview.is_some() {
        opentaskbar_core::log::init_disabled();
    } else {
        opentaskbar_core::log::init(opentaskbar_core::paths::rust_log_path());
    }

    #[cfg(windows)]
    if let Some(request) = launch.export_diagnostics.as_ref() {
        let code = export_diagnostics(&launch, request);
        std::process::exit(code);
    }

    #[cfg(windows)]
    if let Some(code) = run_net_monitor_mode(&args) {
        std::process::exit(code);
    }

    #[cfg(windows)]
    {
        // Establish the elevated trust boundary once, before any custom
        // widget can be scanned or launched. First call wins process-wide.
        // Only a confirmed non-elevated token is trusted; `Unknown` fails
        // closed for both user content and the watchdog location. Isolated
        // `--preview` always disables user content scanning.
        let elevation = opentaskbar_platform::win32_helpers::process_elevation();
        let confirmed_not_elevated =
            elevation == opentaskbar_platform::win32_helpers::ProcessElevation::NotElevated;
        widgets::custom_widgets::set_user_content_trusted(
            confirmed_not_elevated && launch.preview.is_none(),
        );
        opentaskbar_shell::watchdog::set_elevated_install(!confirmed_not_elevated);
        match opentaskbar_core::external_command::parse_cli_action(&args) {
            opentaskbar_core::external_command::CliAction::ListCommands => {
                platform::command_bridge::write_cli_stdout(
                    &opentaskbar_core::external_command::commands_catalog_json(),
                );
                return;
            }
            opentaskbar_core::external_command::CliAction::Command(Ok(cmd)) => {
                // `opentaskbar://` deep links honour the shared enablement
                // setting in every channel, identically to the portable
                // build. `--command` CLI invocations (typed by the user in
                // a terminal or script) are intentional local actions and
                // are not gated by it.
                if crate::platform::uri_protocol::is_uri_argument(&args)
                    && !crate::platform::uri_protocol::uri_enabled_from_settings()
                {
                    opentaskbar_core::log::info(
                        "Ignoring opentaskbar:// deep link: URI protocol is disabled in Settings.",
                    );
                    return;
                }
                if platform::command_bridge::send_command_to_running_dock(&cmd) {
                    return;
                }
                // If another dock instance holds the mutex, exit cleanly without launching
                // a duplicate dock. If no dock is running, still honor `open-settings`
                // directly and exit cleanly for dock-only commands.
                if let opentaskbar_core::external_command::ExternalCommand::OpenSettings {
                    section,
                } = cmd
                {
                    ui::settings::spawn_settings_window_for_section(section);
                } else {
                    opentaskbar_core::log::init(opentaskbar_core::paths::rust_log_path());
                    opentaskbar_core::log::warn(format!(
                        "External command '{}' was not delivered (no responsive dock window found)",
                        cmd.to_wire_payload()
                    ));
                }
                return;
            }
            opentaskbar_core::external_command::CliAction::Command(Err(error)) => {
                opentaskbar_core::log::init(opentaskbar_core::paths::rust_log_path());
                opentaskbar_core::log::warn(format!(
                    "Ignoring invalid external command argument: {error}"
                ));
                return;
            }
            opentaskbar_core::external_command::CliAction::None => {}
        }
        platform::render_mode::apply_cli_args(&args);
        platform::render_mode::apply();
        if let Some(arg) = args
            .iter()
            .find(|a| a.starts_with("--update") || a.starts_with("action=update"))
            && platform::toast::handle_activation_argument(arg)
        {
            return;
        }
        if args.iter().any(|a| a == platform::icon_cache::WORKER_ARG) {
            platform::icon_cache::run_worker();
            return;
        }
        if args.iter().any(|a| a == platform::jumplist::WORKER_ARG) {
            platform::jumplist::run_worker();
            return;
        }
        if args.iter().any(|a| a == "--restore") {
            // A live dock owns the taskbar replacement and its input hooks;
            // replaying the journal underneath it would be undone by its next
            // hide pass and would leave the hooks installed. Hand it the quit
            // command first, exactly like the in-app "Restore taskbar" action.
            let mut handoff = stop_running_dock_for_restore();
            let journal_pending = opentaskbar_shell::journal::has_pending();
            opentaskbar_core::log::info(format!(
                "Manual restore: dock handoff {handoff:?}, journal pending {journal_pending}."
            ));
            let mut still_running = false;
            if terminate_after_handoff(handoff) {
                // The dock ignored the quit for three seconds. While it runs,
                // its global low-level hooks keep the session's input delayed,
                // so this explicit --restore may end it - but only after the
                // pid from the dock command window and its executable image
                // both identify the dock.
                if running_dock_pid().is_some_and(terminate_running_dock) {
                    opentaskbar_core::log::warn(
                        "Manual restore: the running dock did not quit within 3 s and was terminated.",
                    );
                    platform::command_bridge::write_cli_stdout(
                        "OpenTaskbar dock did not exit within 3 s; it was terminated and the taskbar recovery journal will be replayed.",
                    );
                    // The dock is gone; the journal decides whether a second
                    // restore pass is still needed.
                    handoff = RestoreHandoff::DockStopped;
                } else {
                    still_running = true;
                    opentaskbar_core::log::error(
                        "Manual restore: the running dock is still alive and could not be terminated.",
                    );
                    platform::command_bridge::write_cli_stdout(
                        "OpenTaskbar dock is still running; the Windows taskbar may stay hidden. Quit OpenTaskbar from its tray icon, then run --restore again.",
                    );
                }
            }
            if restore_replays_journal(handoff, journal_pending) {
                opentaskbar_shell::taskbar::restore_from_journal();
            }
            if still_running {
                notify_restore_still_running();
            }
            return;
        }
        if let Some(code) = run_net_monitor_mode(&args) {
            std::process::exit(code);
        }
        if args
            .iter()
            .any(|a| a == uninstall_cleanup::UNINSTALL_CLEANUP_ARG)
        {
            uninstall_cleanup::run();
            return;
        }
        enable_dpi_awareness();
        if args
            .iter()
            .any(|a| a == opentaskbar_core::settings::APP_GROUP_EDITOR_ARG)
        {
            opentaskbar_core::log::init(opentaskbar_core::paths::rust_log_path());
            std::panic::set_hook(Box::new(|info| {
                let bt = std::backtrace::Backtrace::force_capture();
                opentaskbar_core::log::error(format!("APP GROUP EDITOR PANIC: {info}\n{bt}"));
            }));
            let settings =
                opentaskbar_core::settings::load_from(&opentaskbar_core::paths::settings_path());
            opentaskbar_core::i18n::init(Some(&settings.language));
            design::fonts::apply_settings(&settings);
            let editor_args =
                opentaskbar_core::settings::AppGroupEditorArgs::parse(args.iter().cloned())
                    .unwrap_or_else(|| {
                        opentaskbar_core::log::warn(
                            "App group editor: malformed arguments; opening in create mode",
                        );
                        opentaskbar_core::settings::AppGroupEditorArgs::default()
                    });
            ui::settings::run_app_group_editor(editor_args, settings);
            design::fonts::release_inter_fonts();
            return;
        }
        if let Some(preview) = launch.preview.clone() {
            // Isolated preview: never read user settings.json, never write log.txt,
            // never read HKCU accent/theme registry, and never touch `%LOCALAPPDATA%\Themes`.
            opentaskbar_core::log::init_disabled();
            let mut settings = opentaskbar_core::settings::DockSettings::default();
            "en-US".clone_into(&mut settings.language);
            settings.theme = opentaskbar_core::settings::AppTheme::Dark;
            if let Some(locale) = preview.locale.as_deref()
                && !locale.trim().is_empty()
            {
                locale.clone_into(&mut settings.language);
            }
            let is_dark = if preview
                .theme
                .as_deref()
                .is_some_and(|theme| theme.eq_ignore_ascii_case("light"))
            {
                settings.theme = opentaskbar_core::settings::AppTheme::Light;
                false
            } else {
                settings.theme = opentaskbar_core::settings::AppTheme::Dark;
                true
            };
            opentaskbar_core::i18n::init(Some(&settings.language));
            design::fonts::apply_settings_isolated(&settings);
            design::theme::sync_from_settings_isolated(&settings, is_dark);
            preview_renderer::install_studio();
            opentaskbar_settings::run_preview_studio(
                settings,
                opentaskbar_settings::PreviewStudioOptions {
                    surface: preview.surface,
                    theme: preview.theme,
                    locale: preview.locale,
                    scale: preview.scale,
                    filter: preview.filter,
                },
            );
            dock::dcomp::release_thread_resources();
            design::fonts::release_inter_fonts();
            return;
        }
        if args.iter().any(|a| {
            a == ui::settings::SETTINGS_ARG
                || a == "--settings-widget"
                || a == opentaskbar_core::external_command::CLI_SETTINGS_SECTION_ARG
                || a.starts_with("--settings-section=")
        }) {
            opentaskbar_core::log::init(opentaskbar_core::paths::rust_log_path());
            std::panic::set_hook(Box::new(|info| {
                let bt = std::backtrace::Backtrace::force_capture();
                opentaskbar_core::log::error(format!("SETTINGS PANIC: {info}\n{bt}"));
            }));
            let startup = opentaskbar_core::settings::load_with_recovery(
                &opentaskbar_core::paths::settings_path(),
            );
            let settings = startup.settings;
            opentaskbar_core::i18n::init(Some(&settings.language));
            design::fonts::apply_settings(&settings);
            // The theme gallery lists every bundled pack, so the Settings
            // process keeps the full install; the dock installs only its
            // selected pack on demand.
            let _ = platform::theme_packs::install_bundled();
            apply_startup_context(&settings);
            preview_renderer::install();
            opentaskbar_settings::install_preview_host_callbacks(
                std::sync::Arc::new(crate::dock::spawn_settings_for_widget),
                std::sync::Arc::new(crate::dock::post_genie_window_action),
                std::sync::Arc::new(crate::dock::notify_widget_data_ready),
            );
            ui::settings::run_settings_window(settings, startup.unreadable);
            dock::dcomp::release_thread_resources();
            design::fonts::release_inter_fonts();
            return;
        }
    }

    opentaskbar_core::log::init(opentaskbar_core::paths::rust_log_path());
    // The dock is the long-lived owner of the installation: short-lived helper
    // processes must not pay this directory scan and transaction read. Remove
    // zero-byte release/updater leftovers beside the exe (issue #405) and
    // report an in-flight update transaction once here; the shutdown sweep
    // below covers what the background watcher leaves behind.
    // Run the stray-artifact sweep and transaction check off the startup
    // critical path so directory I/O cannot delay the first dock frame.
    // Safe Mode skips background release-artifact writes altogether.
    let _startup_sweep = (!launch.safe_mode).then(|| {
        std::thread::Builder::new()
            .name("otb-startup-sweep".to_owned())
            .spawn(|| {
                platform::update::cleanup_stray_empty_release_artifacts();
                platform::update::inspect_update_transaction();
            })
            .ok()
    });

    // Never restore Explorer from the hook: it can run on worker threads (no COM apartment) while the
    // dock is still alive, which unregisters a live AppBar and clears the recovery journal. The main
    // thread handles restoration after `dock::run` unwinds; other threads are left to the watchdog.
    std::panic::set_hook(Box::new(|info| {
        let bt = std::backtrace::Backtrace::force_capture();
        opentaskbar_core::log::error(format!("PANIC: {info}\n{bt}"));
    }));

    #[cfg(windows)]
    {
        // A logon-task launch can precede Explorer's taskbar. Wait before taking
        // the process mutex so a user-started instance is not silently rejected
        // while this background launch waits for Explorer.
        let is_logon_launch = args.iter().any(|a| a == platform::logon_task::LOGON_ARG)
            || args.as_slice() == [platform::startup_registration::PROMPT_ARG];
        opentaskbar_core::log::startup_mark(
            "ProcessStarted",
            &[("logon", is_logon_launch.to_string())],
        );
        let _lock = match acquire_after_logon_readiness(
            is_logon_launch,
            platform::logon_task::should_continue_logon_launch,
            || {
                // The Run entry starts the dock in the middle of Explorer's startup apps.
                platform::startup_registration::wait_for_startup_apps(is_logon_launch);
                let acquire =
                    || platform::startup_registration::acquire_dock(is_logon_launch, &args);
                if is_logon_launch {
                    return acquire();
                }
                acquire_after_previous_exit(
                    acquire,
                    || running_dock_pid().is_some(),
                    PREVIOUS_EXIT_WAIT,
                )
            },
        ) {
            Ok(lock) => lock,
            Err(StartupAcquireError::LogonReadinessUnavailable) => return,
            Err(StartupAcquireError::AlreadyRunning) => {
                if launch.safe_mode {
                    opentaskbar_core::log::warn(
                        "Safe Mode: another OpenTaskBar instance is already running. Close it first; --settings and --export-diagnostics still work.",
                    );
                } else {
                    opentaskbar_core::log::info("Another OpenTaskBar instance is already running.");
                }
                return;
            }
        };

        let recovery_pending = opentaskbar_shell::journal::has_pending();
        // A leftover marker means the previous process ended before restoring
        // the native taskbar (deadline backstop, crash or updater handoff).
        let shutdown_marker = opentaskbar_core::paths::journal_path(dock::SHUTDOWN_MARKER);
        if let Ok(reason) = std::fs::read_to_string(&shutdown_marker) {
            opentaskbar_core::log::warn(format!(
                "Previous shutdown did not complete (reason: {}); recovery journal pending: {recovery_pending}.",
                reason.trim()
            ));
        }
        if recovery_pending {
            opentaskbar_shell::taskbar::restore_from_journal();
            // Keep the out-of-process recovery active if Explorer could not yet
            // verify the restore; ordinary sessions do not need a watchdog.
            if opentaskbar_shell::journal::has_pending() {
                opentaskbar_shell::watchdog::arm();
            }
        }

        let settings_path = opentaskbar_core::paths::settings_path();
        // Safe Mode and the individual override flags are read-only sessions:
        // block every settings writer before loading, so a rejected file is not
        // backed up and a runtime migration cannot persist the in-memory overrides.
        if launch.applies_session_overrides() {
            opentaskbar_core::settings::set_settings_writes_blocked(true);
        }
        let startup = opentaskbar_core::settings::load_with_recovery(&settings_path);
        // The dock keeps the untouched startup snapshot as its merge baseline:
        // the consent answer below may change (and persist) the running copy.
        let mut settings = startup.settings.clone();
        launch.apply_to_settings(&mut settings);
        runtime_mode::install(&launch);
        opentaskbar_core::i18n::init(Some(&settings.language));
        design::fonts::apply_settings(&settings);
        apply_startup_context(&settings);
        // Ask before the Windows taskbar is ever hidden (fresh installs only),
        // and before the watchdog is armed so a slow answer cannot look like a
        // hung dock. Safe Mode / `--no-hide-taskbar` keep the native taskbar
        // without prompting and without recording an answer.
        if launch.taskbar_replacement_allowed() {
            taskbar_consent::resolve_at_startup(&mut settings);
        } else {
            taskbar_consent::keep_native_taskbar();
        }
        // Materialize and verify the watchdog image on a worker now that the
        // replacement decision is known. `begin_replacement` stays the
        // fail-closed arming point, but its gate no longer pays for the image
        // preparation. A declined consent starts no preparation at all.
        if taskbar_consent::replacement_enabled() {
            opentaskbar_shell::watchdog::prepare();
        }
        if launch.safe_mode {
            opentaskbar_core::log::info(
                "Safe Mode: taskbar replacement, global input hooks and widgets are disabled; settings are read-only.",
            );
        } else {
            platform::startup_registration::sync_on_startup(false, false);
        }
        apply_native_flyout_reposition(&settings);
        // UNCLOAKED Start flyout: pin it above the dock Start button. If the
        // reposition thread cannot anchor it, `evaluate_auto_hide` hides the dock.
        platform::start_menu_state::on_opened(|hwnd, dock_hwnd| {
            // Invalidate the previous anchor first, even when no dock anchor is
            // available yet, so cached anchored state never hides a fresh menu.
            opentaskbar_shell::flyout_reposition::mark_opened();
            // Multi-monitor: prefer the dock that was actually clicked. Its
            // press-time button rect (published by `toggle_start_menu`) wins
            // over a monitor guess from the Start window.
            let (left, top, right, bottom) = dock::start_button_anchor_for_dock(hwnd, dock_hwnd);
            if right <= left || bottom <= top {
                return false;
            }
            let anchor = opentaskbar_shell::flyout_reposition::Anchor {
                left,
                top,
                right,
                bottom,
            };
            // Synchronous fast apply on this (UNCLOAKED) callback turn, before
            // queueing the worker: the canvas uncloaked at its centered
            // resting origin, and the queue+monitor-exit latency used to
            // leave that centered panel visible for up to ~250 ms. The
            // queued worker still verifies and monitors afterwards.
            let _ = opentaskbar_shell::flyout_reposition::apply_cached_start_canvas(anchor);
            opentaskbar_shell::flyout_reposition::reposition_start(anchor, hwnd)
        });
        // Wake hidden docks the instant Start opens/closes: registered
        // before installing the WinEvent hooks so no initial transition is lost,
        // and covers elevated fullscreen apps whose UIPI block stops the LL hook.
        platform::start_menu_state::on_state_changed(dock::notify_start_menu_state_changed);
        platform::start_menu_state::on_foreground(dock::notify_external_foreground);
        // Safe Mode skips taskbar replacement, shell hooks, and read-only pin
        // watching so troubleshooting launches fewer threads, hooks and handles.
        // In normal mode, pin watching and the update watcher start inside
        // `apply_deferred_startup` once the first dock frame is on screen.
        if !launch.safe_mode {
            platform::start_menu_state::install_hook();
        }
        // Only start the WinRT radio poll loop when widgets are active and the
        // Quick Settings widget can read it; `radio::set_monitor_enabled` toggles
        // it on settings reload.
        if runtime_mode::widgets_enabled() && settings.is_widget_enabled("quicksettings") {
            platform::radio::install_state_monitor();
        }
        let _ = shell_identity_changed();
        if !launch.safe_mode {
            opentaskbar_shell::session::install_shell_hooks(on_shell_change);
        }
        if launch.safe_mode {
            opentaskbar_core::log::info("Safe Mode: background update watcher not started.");
        }
        opentaskbar_core::log::info("Starting OpenTaskBar hybrid dock.");
        let runtime_options = startup_options::DockRuntimeOptions::from_launch(&launch);
        let panicked =
            std::panic::catch_unwind(|| dock::run(settings, startup, runtime_options)).is_err();
        opentaskbar_core::log::info("Dock stopped; running final shutdown cleanup.");
        opentaskbar_widgets_ui::wireless_battery_flyout::flush_shared_wireless_history();
        // Idempotent backstop for the panic path, where `dock::run` teardown
        // may not have completed: never leave an injected modifier held.
        opentaskbar_shell::taskbar::release_held_keys_for_shutdown();
        // `end_replacement` restores the native taskbar first and only then
        // publishes the verified clean-exit signal to the watchdog.
        dock::end_replacement_for_shutdown();
        // Stop the process-wide singleton workers. Every join is bounded, so a
        // wedged worker is detached instead of delaying shutdown.
        let worker_deadline = std::time::Instant::now() + std::time::Duration::from_millis(250);
        let remaining_stop =
            || worker_deadline.saturating_duration_since(std::time::Instant::now());
        platform::update::stop_background_watcher(remaining_stop());
        platform::hud_monitor::shutdown_hud_workers(remaining_stop());
        platform::privacy_dots::shutdown_privacy_worker(remaining_stop());
        platform::jumplist::broker::stop_read_broker(remaining_stop());
        opentaskbar_shell::tracker::stop_snapshot_worker(remaining_stop());
        widgets::custom_widgets::shutdown_watchdog(remaining_stop());
        // Sweep again at shutdown: the background watcher may have applied
        // (or attempted) an update after the startup scan (issue #405).
        platform::update::cleanup_stray_empty_release_artifacts();
        if panicked {
            dock::restore_show_desktop_on_exit();
            opentaskbar_core::log::error(
                "Dock panicked on the UI thread; restoring taskbar from journal.",
            );
            if opentaskbar_shell::journal::has_pending() {
                opentaskbar_shell::taskbar::restore_from_journal();
            }
        }
        platform::start_menu_state::uninstall_hook();
        platform::taskbar_pin_monitor::stop_watch();
        // Stop the process-wide media worker so its COM apartment is released
        // deterministically instead of being abandoned at process exit.
        opentaskbar_widgets::telemetry::shutdown_media_worker(std::time::Duration::from_millis(
            500,
        ));
        // Refuse new telemetry jobs, drain the queue and let the pool's workers
        // exit (bounded: a worker still blocked in a fetch is detached).
        opentaskbar_widgets::telemetry::shutdown_worker_pool(std::time::Duration::from_millis(250));
        // Bounded, idempotent teardown of the shared on-demand worker pool.
        // A worker still blocked in a job is detached at the deadline.
        if !opentaskbar_core::threads::shutdown_shared(std::time::Duration::from_millis(250)) {
            opentaskbar_core::log::warn(
                "Shared worker pool did not stop within the shutdown budget; detaching.",
            );
        }
        // The session font table outlives this process; drop the references
        // this process added now that no window can render text anymore.
        design::fonts::release_inter_fonts();
        drop(_lock);
        std::process::exit(if panicked { 1 } else { 0 });
    }
}

#[cfg(all(test, windows))]
mod native_flyout_default_tests {
    use super::native_flyout_reposition_enabled_for;
    use opentaskbar_core::settings::DockSettings;

    #[test]
    fn native_flyout_reposition_defaults_on_in_every_channel() {
        let settings = DockSettings::default();
        assert!(native_flyout_reposition_enabled_for(&settings, true));
        assert!(native_flyout_reposition_enabled_for(&settings, false));
    }

    #[test]
    fn declined_taskbar_replacement_disables_flyout_repositioning() {
        // Consent boundary: without taskbar replacement the shell flies
        // out natively, whatever a stale stored flyout preference says.
        fn with(replace_windows_taskbar: bool, flyout: Option<bool>) -> DockSettings {
            let mut settings = DockSettings {
                replace_windows_taskbar,
                ..Default::default()
            };
            if let Some(value) = flyout {
                settings
                    .extra
                    .insert("native_flyout_reposition".to_owned(), value.into());
            }
            settings
        }
        assert!(!native_flyout_reposition_enabled_for(
            &with(false, None),
            true
        ));
        assert!(!native_flyout_reposition_enabled_for(
            &with(false, None),
            false
        ));
        assert!(!native_flyout_reposition_enabled_for(
            &with(false, Some(true)),
            true
        ));
        // Re-enabling replacement restores the stored preference.
        assert!(native_flyout_reposition_enabled_for(
            &with(true, Some(true)),
            true
        ));
    }

    #[test]
    fn explicit_native_flyout_reposition_choice_wins_over_the_default() {
        for key in ["native_flyout_reposition", "NativeFlyoutReposition"] {
            let mut settings = DockSettings::default();
            settings.extra.insert(key.to_owned(), true.into());
            assert!(native_flyout_reposition_enabled_for(&settings, true));
            settings.extra.insert(key.to_owned(), false.into());
            assert!(!native_flyout_reposition_enabled_for(&settings, false));
        }
    }
}

#[cfg(all(test, windows))]
mod startup_order_tests {
    use super::{StartupAcquireError, acquire_after_logon_readiness, acquire_after_previous_exit};

    #[test]
    fn a_launch_waits_for_an_exiting_dock_but_not_for_a_running_one() {
        use std::cell::Cell;
        use std::time::Duration;

        let tries = Cell::new(0);
        let freed_on_third = || {
            tries.set(tries.get() + 1);
            (tries.get() == 3).then_some(())
        };
        let long = Duration::from_secs(60);
        assert!(acquire_after_previous_exit(freed_on_third, || false, long).is_some());
        assert_eq!(tries.get(), 3);

        tries.set(10);
        assert!(acquire_after_previous_exit(freed_on_third, || true, long).is_none());
        assert_eq!(tries.get(), 11);
        assert!(acquire_after_previous_exit(freed_on_third, || false, Duration::ZERO).is_none());
    }

    #[test]
    fn logon_readiness_runs_before_single_instance_acquisition() {
        let calls = std::cell::RefCell::new(Vec::new());

        let acquired = acquire_after_logon_readiness(
            true,
            || {
                calls.borrow_mut().push("readiness");
                true
            },
            || {
                calls.borrow_mut().push("mutex");
                Some(())
            },
        );

        assert!(acquired.is_ok());
        assert_eq!(*calls.borrow(), ["readiness", "mutex"]);
    }

    #[test]
    fn manual_launch_skips_logon_readiness_and_can_acquire_mutex() {
        let mut mutex_attempted = false;

        let acquired = acquire_after_logon_readiness(
            false,
            || panic!("manual launch must not wait for Explorer"),
            || {
                mutex_attempted = true;
                Some(())
            },
        );

        assert!(acquired.is_ok());
        assert!(mutex_attempted);
    }

    #[test]
    fn unavailable_explorer_stops_logon_before_mutex_acquisition() {
        let mut mutex_attempted = false;

        let acquired = acquire_after_logon_readiness(
            true,
            || false,
            || {
                mutex_attempted = true;
                Some(())
            },
        );

        assert_eq!(
            acquired,
            Err(StartupAcquireError::LogonReadinessUnavailable)
        );
        assert!(!mutex_attempted);
    }

    #[test]
    fn mutex_contention_is_distinct_from_logon_readiness_failure() {
        let result: Result<(), StartupAcquireError> =
            acquire_after_logon_readiness(true, || true, || None);

        assert_eq!(result, Err(StartupAcquireError::AlreadyRunning));
    }
}

#[cfg(all(test, windows))]
mod restore_handoff_tests {
    use super::{RestoreHandoff, restore_replays_journal, terminate_after_handoff};

    #[test]
    fn only_a_dock_that_ignored_the_handoff_may_be_terminated() {
        assert!(!terminate_after_handoff(RestoreHandoff::NoDock));
        assert!(!terminate_after_handoff(RestoreHandoff::DockStopped));
        assert!(terminate_after_handoff(RestoreHandoff::DockRunning));
    }

    #[test]
    fn no_running_dock_always_replays_the_journal() {
        assert!(restore_replays_journal(RestoreHandoff::NoDock, false));
        assert!(restore_replays_journal(RestoreHandoff::NoDock, true));
    }

    #[test]
    fn a_stopped_dock_is_not_restored_twice_unless_recovery_is_pending() {
        // The clean exit already verified the restore and cleared the journal.
        assert!(!restore_replays_journal(RestoreHandoff::DockStopped, false));
        // An unverified restore keeps the journal: the manual pass is the net.
        assert!(restore_replays_journal(RestoreHandoff::DockStopped, true));
    }

    #[test]
    fn a_dock_that_kept_running_still_gets_the_emergency_restore() {
        assert!(restore_replays_journal(RestoreHandoff::DockRunning, false));
        assert!(restore_replays_journal(RestoreHandoff::DockRunning, true));
    }
}
