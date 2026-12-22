use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Idle,
    Downloading,
    Verifying,
    AwaitingShutdown,
    Installing,
    VerifyingStartup,
    Completed,
    Failed,
    RollingBack,
    RolledBack,
}

impl Phase {
    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "Idle" => Self::Idle,
            "Downloading" => Self::Downloading,
            "Verifying" => Self::Verifying,
            "AwaitingShutdown" => Self::AwaitingShutdown,
            "Installing" => Self::Installing,
            "VerifyingStartup" => Self::VerifyingStartup,
            "Completed" => Self::Completed,
            "Failed" => Self::Failed,
            "RollingBack" => Self::RollingBack,
            "RolledBack" => Self::RolledBack,
            _ => return None,
        })
    }

    pub(super) fn terminal(self) -> bool {
        matches!(
            self,
            Self::Idle | Self::Completed | Self::Failed | Self::RolledBack
        )
    }

    fn name(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Downloading => "Downloading",
            Self::Verifying => "Verifying",
            Self::AwaitingShutdown => "AwaitingShutdown",
            Self::Installing => "Installing",
            Self::VerifyingStartup => "VerifyingStartup",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::RollingBack => "RollingBack",
            Self::RolledBack => "RolledBack",
        }
    }
}

/// Resolve only after the caller has verified a running dock and the image's
/// version and digest. Unknown images remain pending for manual recovery.
pub(super) fn resolve_started_image(
    phase: Phase,
    original: bool,
    installed: bool,
) -> Option<(Phase, &'static str, &'static str)> {
    match phase {
        Phase::Verifying | Phase::AwaitingShutdown if original => {
            Some((Phase::Failed, "failure", "installation_failed"))
        }
        Phase::Installing | Phase::VerifyingStartup | Phase::RollingBack if installed => {
            Some((Phase::Completed, "success", "none"))
        }
        Phase::Installing | Phase::VerifyingStartup | Phase::RollingBack if original => {
            Some((Phase::RolledBack, "failure", "installation_failed"))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Transaction {
    pub phase: Phase,
    pub id: String,
    pub current: String,
    pub target: String,
    pub result: String,
    pub error: String,
    pub backup_pid: u32,
    pub sha256: String,
    pub previous_sha256: String,
    pub helper_sha256: String,
}

fn field<'a>(line: Option<&'a str>, name: &str) -> Option<&'a str> {
    line?.strip_prefix(name).filter(|value| !value.is_empty())
}

fn hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn version(value: &str) -> bool {
    value.len() <= 80
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-+".contains(&byte))
}

fn parse(data: &str) -> Option<Transaction> {
    if !data.ends_with('\n') || data.contains(['\r', '\0']) {
        return None;
    }
    let mut lines = data.lines();
    if lines.next()? != "protocol=1" {
        return None;
    }
    let phase = Phase::parse(field(lines.next(), "phase=")?)?;
    let id = field(lines.next(), "id=")?;
    let current = field(lines.next(), "current=")?;
    let target = field(lines.next(), "target=")?;
    let result = field(lines.next(), "result=")?;
    let error = field(lines.next(), "error=")?;
    let pid_text = field(lines.next(), "backup_pid=")?;
    if !pid_text.bytes().all(|byte| byte.is_ascii_digit()) || pid_text.starts_with('0') {
        return None;
    }
    let backup_pid = pid_text.parse::<u32>().ok()?;
    let sha256 = field(lines.next(), "sha256=")?;
    let previous_sha256 = field(lines.next(), "previous_sha256=")?;
    let helper_sha256 = field(lines.next(), "helper_sha256=")?;
    if lines.next().is_some()
        || !hex(id, 32)
        || !hex(sha256, 64)
        || !hex(previous_sha256, 64)
        || !hex(helper_sha256, 64)
        || !version(current)
        || !version(target)
        || backup_pid == 0
        || !valid_outcome(phase, result, error)
    {
        return None;
    }
    Some(Transaction {
        phase,
        id: id.into(),
        current: current.into(),
        target: target.into(),
        result: result.into(),
        error: error.into(),
        backup_pid,
        sha256: sha256.into(),
        previous_sha256: previous_sha256.into(),
        helper_sha256: helper_sha256.into(),
    })
}

fn valid_outcome(phase: Phase, result: &str, error: &str) -> bool {
    match phase {
        Phase::Idle
        | Phase::Downloading
        | Phase::Verifying
        | Phase::AwaitingShutdown
        | Phase::Installing
        | Phase::VerifyingStartup => result == "pending" && error == "none",
        Phase::RollingBack => result == "pending" && error == "startup_failed",
        Phase::Completed => result == "success" && error == "none",
        Phase::Failed => {
            result == "failure"
                && matches!(
                    error,
                    "startup_failed"
                        | "shutdown_failed"
                        | "installation_failed"
                        | "download_failed"
                        | "verification_failed"
                )
        }
        Phase::RolledBack => {
            result == "failure" && matches!(error, "startup_failed" | "installation_failed")
        }
    }
}

pub(super) fn path(target: &Path) -> PathBuf {
    let mut path = target.as_os_str().to_os_string();
    path.push(".update-state");
    path.into()
}

pub(super) fn read(target: &Path) -> io::Result<Option<Transaction>> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path(target))
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "reparse update record",
        ));
    }
    let mut data = String::new();
    file.take(1025).read_to_string(&mut data)?;
    if data.len() > 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "update record exceeds size limit",
        ));
    }
    parse(&data)
        .map(Some)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid update record"))
}

/// Use the same exclusive, delete-on-close lock as the native updater.
pub(super) fn lock(target: &Path) -> io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let mut path = target.as_os_str().to_os_string();
    path.push(".update-lock");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(PathBuf::from(path))
}

pub(super) fn executable_digest(target: &Path) -> io::Result<String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(target)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "reparse executable",
        ));
    }
    digest_file(file)
}

fn digest_file(file: std::fs::File) -> io::Result<String> {
    let mut input = file.take(128 * 1024 * 1024 + 1);
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        size += count as u64;
        if size > 128 * 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "executable exceeds size limit",
            ));
        }
        hash.update(&buffer[..count]);
    }
    Ok(hex_digest(&hash.finalize()))
}

/// Delete only the verified file opened without write or delete sharing.
pub(super) fn remove_verified(target: &Path, expected: &str) -> io::Result<()> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::GENERIC_READ;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
    };
    let file = std::fs::OpenOptions::new()
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(target)?;
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || !digest_file(file.try_clone()?)?.eq_ignore_ascii_case(expected)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "update file does not match",
        ));
    }
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the file remains open and the disposition points to a valid structure.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle().cast(),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(super) fn recovery_path(target: &Path, suffix: &str, id: &str) -> PathBuf {
    let mut path = target.as_os_str().to_os_string();
    path.push(format!(".{suffix}.{id}"));
    if suffix == "update-recovery" {
        path.push(".exe");
    }
    path.into()
}

pub(super) fn backup_path(target: &Path, pid: u32) -> PathBuf {
    let mut path = target.as_os_str().to_os_string();
    path.push(format!(".bak.{pid}"));
    path.into()
}

pub(super) fn hex_digest(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len() * 2);
    let hex = b"0123456789abcdef";
    for &byte in bytes {
        encoded.push(char::from(hex[usize::from(byte >> 4)]));
        encoded.push(char::from(hex[usize::from(byte & 15)]));
    }
    encoded
}

/// Publish a terminal record while holding the update lock.
pub(super) fn finish(
    target: &Path,
    record: &Transaction,
    phase: Phase,
    result: &str,
    error: &str,
) -> io::Result<()> {
    if !phase.terminal() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected terminal update phase",
        ));
    }
    let mut next = record.clone();
    next.phase = phase;
    next.result = result.into();
    next.error = error.into();
    persist(target, &next)
}

/// Atomically publish a record, including pre-installation phases.
pub(super) fn persist(target: &Path, record: &Transaction) -> io::Result<()> {
    use std::io::Write;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_OPEN_REPARSE_POINT, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        MoveFileExW,
    };
    let path = path(target);
    let data = format!(
        "protocol=1\nphase={}\nid={}\ncurrent={}\ntarget={}\nresult={}\nerror={}\nbackup_pid={}\nsha256={}\nprevious_sha256={}\nhelper_sha256={}\n",
        record.phase.name(),
        record.id,
        record.current,
        record.target,
        record.result,
        record.error,
        record.backup_pid,
        record.sha256,
        record.previous_sha256,
        record.helper_sha256
    );
    if parse(&data).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid update record",
        ));
    }
    let mut opened = None;
    for attempt in 0..8 {
        let mut temporary = path.as_os_str().to_os_string();
        temporary.push(format!(
            ".{}.{}.{}.tmp",
            record.id,
            std::process::id(),
            attempt
        ));
        let temporary = PathBuf::from(temporary);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&temporary)
        {
            Ok(file) => {
                opened = Some((temporary, file));
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    let (temporary, mut file) = opened.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "update record temporary files are occupied",
        )
    })?;
    let written = file
        .write_all(data.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let outcome = written.and_then(|()| {
        let from: Vec<u16> = temporary.as_os_str().encode_wide().chain(Some(0)).collect();
        let to: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: Both paths are NUL-terminated and remain live during the call.
        if unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    });
    if outcome.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(phase: &str) -> String {
        format!(
            "protocol=1\nphase={phase}\nid=0123456789abcdef0123456789abcdef\ncurrent=1.0.0\ntarget=1.1.0\nresult=pending\nerror=none\nbackup_pid=42\nsha256={}\nprevious_sha256={}\nhelper_sha256={}\n",
            "a".repeat(64),
            "b".repeat(64),
            "c".repeat(64)
        )
    }

    #[test]
    fn recognizes_phases_and_rejects_corrupt_records() {
        assert!(
            !parse(&record("Installing"))
                .expect("valid record")
                .phase
                .terminal()
        );
        assert!(
            parse(
                &record("RolledBack")
                    .replace("result=pending", "result=failure")
                    .replace("error=none", "error=startup_failed")
            )
            .expect("valid record")
            .phase
            .terminal()
        );
        assert!(parse(&record("Unknown")).is_none());
        assert!(parse(&record("Completed")).is_none());
        assert!(parse(&record("RollingBack")).is_none());
        assert!(parse(&record("Installing").replace("protocol=1", "protocol=2")).is_none());
        assert!(parse(&record("Installing").replace("id=", "id=Z")).is_none());
        assert!(parse(&record("Installing").replace("backup_pid=42", "backup_pid=0")).is_none());
        assert!(parse(&record("Installing").replace("current=1.0.0", "current=../file")).is_none());
        assert!(parse(&record("Installing").replace("sha256=", "invalid=")).is_none());
        assert!(parse(&record("Installing").replace("previous_sha256=", "invalid=")).is_none());
    }

    #[test]
    fn interrupted_rollback_requires_a_verified_running_image() {
        assert_eq!(
            resolve_started_image(Phase::RollingBack, false, false),
            None
        );
        assert_eq!(
            resolve_started_image(Phase::RollingBack, true, false).map(|result| result.0),
            Some(Phase::RolledBack)
        );
        assert_eq!(
            resolve_started_image(Phase::RollingBack, false, true).map(|result| result.0),
            Some(Phase::Completed)
        );
        assert_eq!(
            resolve_started_image(Phase::AwaitingShutdown, false, true),
            None
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_and_rust_accept_the_same_records() -> io::Result<()> {
        let updater = match (option_env!("OT_UPDATER_EXE"), cfg!(feature = "store")) {
            (Some(updater), _) => updater,
            (None, true) => return Ok(()),
            (None, false) => return Err(io::Error::other("native updater was not built")),
        };
        let directory = std::env::temp_dir().join(format!(
            "opentaskbar-protocol-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_nanos()
        ));
        std::fs::create_dir(&directory)?;
        let path = directory.join("record");
        let cases = [
            record("Idle"),
            record("Downloading"),
            record("Verifying"),
            record("AwaitingShutdown"),
            record("Installing"),
            record("VerifyingStartup"),
            record("RollingBack").replace("error=none", "error=startup_failed"),
            record("Completed").replace("result=pending", "result=success"),
            record("Failed")
                .replace("result=pending", "result=failure")
                .replace("error=none", "error=verification_failed"),
            record("RolledBack")
                .replace("result=pending", "result=failure")
                .replace("error=none", "error=startup_failed"),
            record("Completed"),
            record("Installing").replace("backup_pid=42", "backup_pid=042"),
            record("Installing").replace("protocol=1", "protocol=2"),
            record("Installing").replace("current=1.0.0", "current=../bad"),
            record("Installing").replace("helper_sha256=", "unknown="),
            record("Installing").trim_end().to_owned(),
            format!("{}extra=field\n", record("Installing")),
        ];
        for data in cases {
            std::fs::write(&path, &data)?;
            let mut argument = std::ffi::OsString::from("--validate-record=");
            argument.push(&path);
            let status = std::process::Command::new(updater).arg(argument).status()?;
            assert_eq!(status.success(), parse(&data).is_some(), "{data}");
        }
        std::fs::remove_file(path)?;
        std::fs::remove_dir(directory)
    }

    #[test]
    fn record_publication_and_exclusive_lock() -> io::Result<()> {
        let directory = std::env::temp_dir().join(format!(
            "opentaskbar-transaction-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_nanos()
        ));
        std::fs::create_dir(&directory)?;
        let target = directory.join("app.exe");
        let record =
            parse(&record("Installing")).ok_or_else(|| io::Error::other("invalid fixture"))?;
        persist(&target, &record)?;
        assert!(std::fs::read(path(&target))?.starts_with(b"protocol=1\nphase=Installing\n"));
        assert_eq!(read(&target)?, Some(record.clone()));
        let held = lock(&target)?;
        assert!(lock(&target).is_err());
        finish(
            &target,
            &record,
            Phase::RolledBack,
            "failure",
            "installation_failed",
        )?;
        assert_eq!(
            read(&target)?.map(|entry| entry.phase),
            Some(Phase::RolledBack)
        );
        drop(held);
        std::fs::remove_file(path(&target))?;
        std::fs::remove_dir(directory)
    }

    #[test]
    fn native_updater_rejects_unsafe_paths_and_malformed_args() -> io::Result<()> {
        let updater = match (option_env!("OT_UPDATER_EXE"), cfg!(feature = "store")) {
            (Some(updater), _) => updater,
            (None, true) => return Ok(()),
            (None, false) => return Err(io::Error::other("native updater was not built")),
        };
        let invalid_records = [
            r"\\server\share\record",
            r"\\.\C:\record",
            r"\\?\C:\record",
            "C:/temp/record",
            r"C:\temp\..\record",
            r"C:\temp\record:stream",
            r"C:\temp\CON.txt",
            r"C:\temp\NUL",
            r"C:\temp\record.",
            "relative-record",
        ];
        for bad in invalid_records {
            let status = std::process::Command::new(updater)
                .arg(format!("--validate-record={bad}"))
                .status()?;
            assert_eq!(status.code(), Some(9), "expected reject for {bad}");
        }

        // Recover mode rejects invalid paths (exit 2) and non-helper caller location (exit 8)
        // before creating any lock file.
        for bad in [r"\\server\share\app.exe", r"C:\temp\app.txt"] {
            let status = std::process::Command::new(updater)
                .arg(format!("--recover={bad}"))
                .status()?;
            assert_eq!(status.code(), Some(2), "expected recover reject for {bad}");
        }
        let directory = std::env::temp_dir().join(format!(
            "opentaskbar-recover-guard-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(io::Error::other)?
                .as_nanos()
        ));
        std::fs::create_dir(&directory)?;
        let target = directory.join("OpenTaskbar.exe");
        let lock_path = directory.join("OpenTaskbar.exe.update-lock");
        let status = std::process::Command::new(updater)
            .arg(format!("--recover={}", target.display()))
            .status()?;
        assert_eq!(status.code(), Some(8));
        assert!(!lock_path.exists());
        std::fs::remove_dir(directory)?;

        let zero_digest = "0".repeat(64);
        let valid_src = r"--src=C:\nonexistent\payload.exe";
        let valid_dst = r"--dst=C:\nonexistent\OpenTaskbar.exe";
        let valid_sha = format!("--sha256={zero_digest}");
        let bad_arg_sets: [&[&str]; 13] = [
            &["--pid=1", "--pid=2", valid_src, valid_dst, &valid_sha],
            &["--pid=042", valid_src, valid_dst, &valid_sha],
            &["--pid=abc", valid_src, valid_dst, &valid_sha],
            &["--pid=-1", valid_src, valid_dst, &valid_sha],
            &["--pid=4294967296", valid_src, valid_dst, &valid_sha],
            &["--settings-pid=0", valid_src, valid_dst, &valid_sha],
            &[
                "--pid=1",
                r"--src=C:\nonexistent\other.exe",
                valid_dst,
                &valid_sha,
            ],
            &[
                "--pid=1",
                valid_src,
                r"--dst=C:\nonexistent\app.txt",
                &valid_sha,
            ],
            &[
                "--pid=1",
                r"--src=\\server\share\payload.exe",
                valid_dst,
                &valid_sha,
            ],
            &["--pid=1", valid_src, valid_dst, &valid_sha, "--unknown=1"],
            &["--pid=1", valid_src, valid_dst, &valid_sha, "extra"],
            &["--recover="],
            &[
                r"--recover=C:\nonexistent\OpenTaskbar.exe",
                valid_src,
                valid_dst,
                &valid_sha,
            ],
        ];
        for args in bad_arg_sets {
            let status = std::process::Command::new(updater).args(args).status()?;
            assert_eq!(status.code(), Some(2), "expected arg reject for {args:?}");
        }

        // Settings may invoke the updater with --pid=0 when the dock is not running.
        // That must pass argument validation (exit 2) and fail later at staging lease (exit 4).
        let status = std::process::Command::new(updater)
            .args(["--pid=0", valid_src, valid_dst, &valid_sha])
            .status()?;
        assert_eq!(status.code(), Some(4));
        Ok(())
    }
}
