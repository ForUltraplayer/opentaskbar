//! One-time elevated installation of the network monitor and the unelevated
//! controls the dock uses to start and stop it.
//!
//! Installing copies the running executable into Program Files, where only
//! administrators may change it, and registers a per-user on-demand task that
//! runs that copy with the highest privileges. The dock can then start the
//! helper without a UAC prompt, while no unelevated process can swap the file
//! the task runs. Installing and removing go through one UAC prompt each.

use std::path::{Path, PathBuf};
use std::time::Duration;

use opentaskbar_core::log;
use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    EVENT_MODIFY_STATE, GetExitCodeProcess, INFINITE, OpenEventW, OpenMutexW,
    SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

use super::helper::HELPER_ARG;
use super::{Handle, INSTANCE_MUTEX_NAME, STOP_EVENT_NAME, wide};
use crate::com::ComApartment;
use crate::logon_task::{
    current_user_id, delete_task, escape_xml, register_task_xml, root_folder, run_task,
    task_exists, user_task_name,
};

/// Command-line flag of the elevated install/uninstall process.
pub const SETUP_ARG: &str = "--net-monitor-setup";

/// Stable task identifier (not display text), suffixed per user.
const TASK_BASE_NAME: &str = "OpenTaskbar-NetMonitor";
const INSTALL_DIR_NAME: &str = "OpenTaskbar NetMonitor";
const HELPER_FILE_NAME: &str = "OpenTaskbar-NetMonitor.exe";
/// Records the executables that installed the helper, one per line, so the
/// helper's self-cleanup can tell "the dock was closed" apart from "every
/// install of the dock was uninstalled". Multiple installs (portable +
/// Store, or either moved) coexist as separate lines; a line is dropped
/// only when its path strictly stops existing. Lives next to the helper
/// copy; read back with a size cap.
const OWNER_FILE_NAME: &str = "owner.txt";
/// Backup copies of the previous install's files, taken before this install
/// overwrites them so a failed install can restore the previous working
/// installation exactly instead of deleting it. Removed on success and on
/// rollback; [`remove_own_files`] knows them so a crashed install's backups
/// are still cleaned up by a later uninstall.
const HELPER_BACKUP_FILE_NAME: &str = ".OpenTaskbar-NetMonitor.exe.bak";
const OWNER_BACKUP_FILE_NAME: &str = ".owner.txt.bak";
/// Upper bound on recorded owner paths (bounded file, bounded memory).
const MAX_OWNER_ENTRIES: usize = 8;
/// Package family prefixes of the identities that can own this helper: the
/// Store package (`Identity Name` + `_` + publisher hash) and the independent
/// sparse package (its own `Identity Name`, deliberately unchanged).
const PACKAGE_FAMILY_PREFIXES: &[&str] =
    &["Alicanztrk.OpenTaskbar_", "Alicanztrk.OpenTaskbar.Sparse_"];
/// How long installing waits for a running helper to release its file.
const HELPER_EXIT_WAIT: Duration = Duration::from_secs(5);

/// What the elevated setup process does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupAction {
    Install,
    Uninstall,
}

impl SetupAction {
    fn arg(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Uninstall => "uninstall",
        }
    }

    /// Parses the argument following [`SETUP_ARG`].
    pub fn from_arg(arg: &str) -> Option<Self> {
        match arg {
            "install" => Some(Self::Install),
            "uninstall" => Some(Self::Uninstall),
            _ => None,
        }
    }
}

fn install_dir() -> Option<PathBuf> {
    // The native Program Files folder, also from a 32-bit build on 64-bit Windows.
    ["ProgramW6432", "ProgramFiles"]
        .iter()
        .find_map(|name| std::env::var_os(name).filter(|value| !value.is_empty()))
        .map(|root| PathBuf::from(root).join(INSTALL_DIR_NAME))
}

fn task_name() -> String {
    user_task_name(TASK_BASE_NAME)
}

/// Task running `executable` elevated in the user's interactive session,
/// without a time limit and regardless of battery state. The logon trigger
/// exists for one reason: if the dock was uninstalled while the helper was
/// not running, the next logon still starts the helper once so its owner
/// check can delete the task and the installed copy instead of leaving
/// them behind forever. With an owner present it exits immediately when
/// the dock starts it on demand as usual.
fn task_xml(executable: &str, user_id: &str) -> String {
    let executable = escape_xml(executable);
    let user_id = escape_xml(user_id);
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user_id}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user_id}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <Enabled>true</Enabled>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{executable}"</Command>
      <Arguments>{HELPER_ARG}</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// Whether a network monitor helper runs in this session.
pub fn is_running() -> bool {
    let name = wide(INSTANCE_MUTEX_NAME);
    // SAFETY: null-terminated name; the handle is closed at once.
    let mutex = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) };
    if mutex.is_null() {
        return false;
    }
    drop(Handle(mutex));
    true
}

/// Asks a running helper to exit. Returns false when none was running.
pub fn stop() -> bool {
    let name = wide(STOP_EVENT_NAME);
    // SAFETY: null-terminated name; the handle is closed at once.
    let event = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
    if event.is_null() {
        return false;
    }
    let event = Handle(event);
    // SAFETY: live event handle opened with EVENT_MODIFY_STATE.
    unsafe { SetEvent(event.0) != 0 }
}

fn stop_and_wait() {
    if !stop() {
        return;
    }
    let deadline = std::time::Instant::now() + HELPER_EXIT_WAIT;
    while is_running() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Records `me` among the previous owners, evicting the *oldest* entries
/// when the cap binds. Truncating the tail (the previous behaviour) dropped
/// the entry just pushed, so the 9th install never recorded itself and the
/// helper could later self-clean while that install was still alive.
fn record_owner(mut owners: Vec<String>, me: &str) -> Vec<String> {
    if !owners.iter().any(|entry| entry.eq_ignore_ascii_case(me)) {
        owners.push(me.to_owned());
    }
    let excess = owners.len().saturating_sub(MAX_OWNER_ENTRIES);
    if excess > 0 {
        owners.drain(..excess);
    }
    owners
}

/// Pre-install state needed to undo exactly this install's writes.
///
/// Before overwriting anything, the previous helper copy and owner file are
/// copied to backup names (a failed backup aborts the install before the
/// previous files are touched). On failure the backups are restored,
/// keeping a previously working installation working, or, on a fresh
/// install, the files this install created are removed. Backups are
/// discarded on success.
struct InstallRollback {
    dir: PathBuf,
    target: PathBuf,
    owner_path: PathBuf,
    backup_target: PathBuf,
    backup_owner: PathBuf,
    target_existed: bool,
    owner_existed: bool,
    dir_existed: bool,
}

impl InstallRollback {
    fn capture(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            target: dir.join(HELPER_FILE_NAME),
            owner_path: dir.join(OWNER_FILE_NAME),
            backup_target: dir.join(HELPER_BACKUP_FILE_NAME),
            backup_owner: dir.join(OWNER_BACKUP_FILE_NAME),
            target_existed: std::fs::symlink_metadata(dir.join(HELPER_FILE_NAME)).is_ok(),
            owner_existed: std::fs::symlink_metadata(dir.join(OWNER_FILE_NAME)).is_ok(),
            dir_existed: std::fs::symlink_metadata(dir).is_ok(),
        }
    }

    /// Snapshots the previous files. Fails before anything was overwritten
    /// when a previous file exists but its backup copy cannot be made.
    fn backup_previous(&self) -> Result<(), String> {
        if self.target_existed {
            std::fs::copy(&self.target, &self.backup_target).map_err(|error| error.to_string())?;
        }
        if self.owner_existed {
            std::fs::copy(&self.owner_path, &self.backup_owner)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn discard_backups(&self) {
        let _ = std::fs::remove_file(&self.backup_target);
        let _ = std::fs::remove_file(&self.backup_owner);
    }

    /// Restores the previous installation, or removes this install's files
    /// on a fresh install. Only files this install wrote are touched.
    fn rollback(&self) {
        restore_or_remove(&self.target, &self.backup_target, self.target_existed);
        restore_or_remove(&self.owner_path, &self.backup_owner, self.owner_existed);
        self.discard_backups();
        if !self.dir_existed {
            let _ = std::fs::remove_dir(&self.dir);
        }
    }
}

fn restore_or_remove(dest: &Path, backup: &Path, existed: bool) {
    if !existed {
        let _ = std::fs::remove_file(dest);
        return;
    }
    let _ = std::fs::remove_file(dest);
    if std::fs::rename(backup, dest).is_err() {
        // Rename across a locked destination can fail; fall back to a copy
        // and keep the backup in place for the next attempt if that fails.
        let _ = std::fs::copy(backup, dest);
    }
}

fn install(dir: &Path) -> Result<(), String> {
    let source = std::env::current_exe().map_err(|error| error.to_string())?;
    let rollback = InstallRollback::capture(dir);
    stop_and_wait();
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    // Snapshot the previous working install before overwriting it; a backup
    // failure leaves the previous files untouched and aborts here.
    if let Err(error) = rollback.backup_previous() {
        rollback.discard_backups();
        return Err(error);
    }
    if let Err(error) = std::fs::copy(&source, &rollback.target) {
        rollback.rollback();
        return Err(error.to_string());
    }
    // Record this install's executable for the helper's self-cleanup owner
    // check, preserving any other install's line (portable + Store may
    // coexist). Bounded, plain path text; read back with a size cap.
    let owners = record_owner(
        read_owner_entries(&rollback.owner_path),
        &source.to_string_lossy(),
    );
    let _ = std::fs::write(&rollback.owner_path, owners.join("\n").as_bytes());
    let register_result = (|| -> Result<(), String> {
        let user_id = current_user_id().ok_or("the current user name is unavailable")?;
        let xml = task_xml(&rollback.target.to_string_lossy(), &user_id);
        let _com = ComApartment::mta().ok_or("COM initialization failed")?;
        root_folder()
            .and_then(|folder| register_task_xml(&folder, &task_name(), &xml))
            .map_err(|error| error.to_string())
    })();
    if let Err(error) = register_result {
        // Half-install rollback: restore the previous working installation
        // (or remove this install's files on a fresh install) instead of
        // deleting files the still-registered task may be running from.
        rollback.rollback();
        return Err(error);
    }
    rollback.discard_backups();
    Ok(())
}

/// Removes only this setup's own verified files inside `dir`.
///
/// Safety contract: `dir` must be the canonical `OpenTaskbar NetMonitor`
/// directory directly under a Program Files root, must not itself be a
/// reparse point, and only the known file names are ever removed.
/// Symbolic links are refused. The directory itself is removed only when
/// empty afterwards (`remove_dir` fails otherwise), so foreign files placed
/// there are never deleted recursively.
fn remove_own_files(dir: &Path) -> Result<(), String> {
    let metadata = match std::fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.to_string()),
    };
    if metadata.file_type().is_symlink() {
        return Err("install directory is a symbolic link".to_owned());
    }
    if dir.file_name().is_none_or(|name| name != INSTALL_DIR_NAME) {
        return Err("install directory name mismatch".to_owned());
    }
    let canonical_dir = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    let canonical_parent = dir.parent().ok_or("install directory has no parent")?;
    let canonical_parent = std::fs::canonicalize(canonical_parent).map_err(|e| e.to_string())?;
    if canonical_dir.parent() != Some(canonical_parent.as_path()) {
        return Err("install directory escaped its parent".to_owned());
    }
    for name in [
        HELPER_FILE_NAME,
        OWNER_FILE_NAME,
        HELPER_BACKUP_FILE_NAME,
        OWNER_BACKUP_FILE_NAME,
    ] {
        let path = dir.join(name);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!("refusing to remove symbolic link {name}"));
            }
            Ok(_) => {
                std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    // Only succeeds when the directory is now empty.
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

fn uninstall(dir: &Path) -> Result<(), String> {
    stop_and_wait();
    let _com = ComApartment::mta().ok_or("COM initialization failed")?;
    delete_task(&task_name()).map_err(|error| error.to_string())?;
    if other_user_task_exists() {
        log::info("Network monitor uninstall: another user's task keeps the shared helper copy.");
        return Ok(());
    }
    remove_own_files(dir)
}

/// Bounded read of the multi-owner file (one absolute path per line).
fn read_owner_entries(owner_file: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(owner_file) else {
        return Vec::new();
    };
    if bytes.len() > 4096 {
        return Vec::new();
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && Path::new(line).is_absolute())
        .take(MAX_OWNER_ENTRIES)
        .map(str::to_owned)
        .collect()
}

/// Whether a Store/sparse package registration is *actually present* for
/// this user, via the real package-manager API (`PackageManager::
/// FindPackagesByUserSecurityId` filtered by our family-name prefix).
/// Unlike a filesystem probe this cannot mistake a leftover folder for a
/// live registration. Any failure is treated as "present" (keep files) so
/// cleanup never removes a copy another install still needs.
fn package_registration_present() -> bool {
    use windows::Management::Deployment::PackageManager;
    let Some(user_sid) = crate::win32_helpers::current_user_sid() else {
        return true;
    };
    let Ok(manager) = PackageManager::new() else {
        return true;
    };
    let Ok(packages) = manager.FindPackagesByUserSecurityId(&user_sid.into()) else {
        return true;
    };
    let Ok(iterable) = windows::core::Interface::cast::<
        windows_collections::IIterable<windows::ApplicationModel::Package>,
    >(&packages) else {
        return true;
    };
    let Ok(iterator) = iterable.First() else {
        return true;
    };
    loop {
        let Ok(has_current) = iterator.HasCurrent() else {
            return true;
        };
        if !has_current {
            break;
        }
        let Ok(package) = iterator.Current() else {
            return true;
        };
        let Ok(id) = package.Id() else {
            return true;
        };
        let Ok(family) = id.FamilyName() else {
            return true;
        };
        let family = family.to_string();
        if PACKAGE_FAMILY_PREFIXES
            .iter()
            .any(|prefix| family.starts_with(prefix))
        {
            return true;
        }
        if iterator.MoveNext().is_err() {
            return true;
        }
    }
    false
}

/// Whether any install of the dock still owns the helper: a running dock
/// (single-instance mutex), any recorded installing executable still on
/// disk, or a registered Store/sparse package for this user (real package
/// registration query, not a filesystem guess). The helper runs in the
/// installing user's session, so these signals are per-user; a second
/// user's install signals through its own task (see
/// [`other_user_task_exists`]).
pub(crate) fn owner_present() -> bool {
    let dock = wide(opentaskbar_core::single_instance::MUTEX_NAME);
    // SAFETY: null-terminated name; the handle, if any, is closed at once.
    let mutex = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, dock.as_ptr()) };
    if !mutex.is_null() {
        drop(Handle(mutex));
        return true;
    }
    if let Some(dir) = install_dir() {
        let owners = read_owner_entries(&dir.join(OWNER_FILE_NAME));
        if owners.iter().any(|entry| Path::new(entry).is_file()) {
            return true;
        }
    }
    package_registration_present()
}

/// Whether a *different* user's helper task exists. The Program Files copy
/// is machine-wide, so it must survive while any other user's task does.
/// Any enumeration failure is treated as "another user exists" (keep files).
fn other_user_task_exists() -> bool {
    let Some(_com) = ComApartment::mta() else {
        return true;
    };
    let Ok(folder) = root_folder() else {
        return true;
    };
    // SAFETY: COM apartment held by `_com`; folder is a live interface.
    let Ok(tasks) = (unsafe { folder.GetTasks(0) }) else {
        return true;
    };
    // SAFETY: COM apartment held by `_com`; collection/task pointers are
    // live interface references owned by the caller for this scope.
    let Ok(count) = (unsafe { tasks.Count() }) else {
        return true;
    };
    let own = task_name();
    for index in 1..=count {
        // SAFETY: same COM apartment and collection lifetime as above.
        let Ok(task) = (unsafe { tasks.get_Item(&index.into()) }) else {
            return true;
        };
        // SAFETY: same COM apartment and task lifetime as above.
        let Ok(name) = (unsafe { task.Name() }) else {
            return true;
        };
        let name = name.to_string();
        if name.starts_with(TASK_BASE_NAME) && name != own {
            return true;
        }
    }
    false
}

/// Prunes owner entries whose installing executable no longer exists, so a
/// moved portable exe does not keep the helper chain alive forever. Entries
/// are dropped only on strict non-existence (metadata error kind NotFound
/// or canonicalize failure with the path absent); any other state keeps the
/// entry. Rewrites the file only when something actually changed.
fn prune_stale_owners(dir: &Path) {
    let owner_file = dir.join(OWNER_FILE_NAME);
    let entries = read_owner_entries(&owner_file);
    let kept: Vec<String> = entries
        .into_iter()
        .filter(|entry| {
            let path = Path::new(entry);
            path.is_file()
                || std::fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_file())
        })
        .collect();
    let before = read_owner_entries(&owner_file);
    if kept.len() != before.len() {
        let _ = std::fs::write(&owner_file, kept.join("\n").as_bytes());
    }
}

/// Self-cleanup after the helper concluded the dock is gone for good:
/// unregister this user's task and, when no other user's task needs the
/// shared copy, remove this setup's own files. Never touches anything else.
pub(crate) fn cleanup_if_unowned() {
    if let Some(dir) = install_dir() {
        prune_stale_owners(&dir);
    }
    if owner_present() {
        return;
    }
    if let Some(_com) = ComApartment::mta()
        && let Err(error) = delete_task(&task_name())
    {
        log::warn(format!(
            "Network monitor self-cleanup task removal: {error}"
        ));
    }
    if other_user_task_exists() {
        log::info(
            "Network monitor self-cleanup: another user's task keeps the shared helper copy.",
        );
        return;
    }
    match install_dir() {
        Some(dir) => {
            if let Err(error) = remove_own_files(&dir) {
                log::warn(format!(
                    "Network monitor self-cleanup file removal failed: {error}"
                ));
            } else {
                log::info("Network monitor self-cleanup removed the helper install.");
            }
        }
        None => log::warn("Network monitor self-cleanup: Program Files is unknown."),
    }
}

/// Body of the elevated `--net-monitor-setup <action>` process; returns its
/// exit code.
pub fn run_elevated(action: SetupAction) -> i32 {
    let Some(dir) = install_dir() else {
        log::warn("Network monitor setup: Program Files is unknown.");
        return 1;
    };
    let result = match action {
        SetupAction::Install => install(&dir),
        SetupAction::Uninstall => uninstall(&dir),
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            log::warn(format!("Network monitor {}: {error}", action.arg()));
            1
        }
    }
}

/// Whether the helper task and its executable are installed for this user.
pub fn is_installed() -> bool {
    let file_present = install_dir().is_some_and(|dir| dir.join(HELPER_FILE_NAME).is_file());
    file_present && ComApartment::mta().is_some_and(|_com| task_exists(&task_name()))
}

/// Starts the installed helper through its task, without a prompt. A helper
/// that already runs keeps running.
pub fn start() -> bool {
    let Some(_com) = ComApartment::mta() else {
        return false;
    };
    match run_task(&task_name()) {
        Ok(()) => true,
        Err(error) => {
            log::warn(format!("Network monitor did not start: {error}"));
            false
        }
    }
}

/// Runs `--net-monitor-setup <action>` elevated and waits for it. Blocks for
/// as long as the UAC prompt is open, so call it off the UI thread. Returns
/// false when the prompt is declined or the setup fails.
pub fn request(action: SetupAction) -> bool {
    let Ok(executable) = std::env::current_exe() else {
        return false;
    };
    // ShellExecuteEx may hand the verb to shell extensions, which expect COM.
    let _com = ComApartment::sta();
    let file = wide(&executable.to_string_lossy());
    let verb = wide("runas");
    let parameters = wide(&format!("{SETUP_ARG} {}", action.arg()));
    // SAFETY: an all-zero SHELLEXECUTEINFOW is valid before the fields below are set.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ptr();
    info.nShow = SW_HIDE;
    // SAFETY: the strings outlive the call; hProcess is closed below.
    if unsafe { ShellExecuteExW(&raw mut info) } == 0 || info.hProcess.is_null() {
        return false;
    }
    // SAFETY: hProcess is the setup process opened by ShellExecuteExW.
    unsafe {
        let finished = WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0;
        let mut code = 1u32;
        let read = GetExitCodeProcess(info.hProcess, &raw mut code) != 0;
        CloseHandle(info.hProcess);
        finished && read && code == 0
    }
}

#[cfg(test)]
#[path = "../../tests/unit/net_monitor_setup_tests.rs"]
mod tests;
