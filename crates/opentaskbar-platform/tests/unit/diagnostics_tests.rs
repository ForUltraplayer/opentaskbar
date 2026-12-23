//! Behavioral tests for the diagnostic engine: privacy exclusions, bounded
//! reads, malformed inputs, reparse points, archive failures and rotation.

use std::fs;
use std::path::{Path, PathBuf};

use opentaskbar_core::settings::{self, DockSettings};
use serde_json::{Value, json};

use super::collect;
use super::collect::DiagnosticSources;
use super::*;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "opentaskbar-diagnostics-{tag}-{}-{stamp}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn test_sources(root: &Path) -> DiagnosticSources {
    let app_data = root.join("OpenTaskbar");
    fs::create_dir_all(&app_data).expect("app data");
    DiagnosticSources {
        settings_path: app_data.join("settings.json"),
        log_path: app_data.join("log.txt"),
        rotated_log_path: app_data.join("log.old.txt"),
        app_data_dir: app_data,
        redaction: RedactionTerms::new(
            Some("testuser"),
            Some("TEST-PC"),
            Some(Path::new(r"C:\Users\testuser")),
            Some(Path::new(r"C:\Users\testuser\AppData\Local")),
            None,
            None,
        ),
    }
}

fn payload_sections() -> SectionSet {
    SectionSet::all().without(Section::SystemInfo)
}

fn files_as_text(snapshot: &DiagnosticSnapshot) -> String {
    snapshot
        .files()
        .iter()
        .map(|file| format!("{}\n{}", file.name, String::from_utf8_lossy(&file.bytes)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn write_valid_settings(sources: &DiagnosticSources) {
    let mut settings = DockSettings {
        weather_city: "Secret City".to_owned(),
        leetcode_username: "secret-handle".to_owned(),
        ..DockSettings::default()
    };
    settings
        .extra
        .insert("ApiKey".to_owned(), json!("sk-hidden-value"));
    settings::save_to(&sources.settings_path, &settings).expect("save settings");
}

fn write_logs(sources: &DiagnosticSources) {
    let mut log = Vec::new();
    log.extend_from_slice(
        b"[1.000] [INFO] EVENT SessionStart parent_pid=1 exe=OpenTaskBar.exe\r\n",
    );
    log.extend_from_slice(
        br"[1.100] [ERROR] failed to open C:\Users\testuser\secret.txt token=abc1234567890
",
    );
    log.extend_from_slice(b"[1.200] [WARN] host TEST-PC\r\n");
    log.extend_from_slice(b"[1.300] [INFO] invalid utf8 follows: ");
    log.extend_from_slice(&[0xFF, 0xFE]);
    log.extend_from_slice(b"\r\n[1.400] [ERROR] PANIC in dock thread\r\n");
    fs::write(&sources.log_path, &log).expect("write log");
    fs::write(
        &sources.rotated_log_path,
        b"[0.900] [INFO] previous session watchdog clean exit\n",
    )
    .expect("write rotated log");
}

fn write_journals(sources: &DiagnosticSources) {
    fs::write(
        sources.app_data_dir.join(collect::TASKBAR_STATE_JOURNAL),
        b"1",
    )
    .expect("state journal");
    fs::write(
        sources.app_data_dir.join(collect::TASKBAR_CONTENT_JOURNAL),
        b"3",
    )
    .expect("content journal");
    fs::write(
        sources.app_data_dir.join(collect::FLYOUT_POSITIONS_JOURNAL),
        b"0,0,100,100|Secret Window Title\n1,1,2,2|Another\n",
    )
    .expect("flyout journal");
    fs::write(
        sources.app_data_dir.join(collect::SHUTDOWN_MARKER),
        br"update from C:\Users\testuser\Downloads",
    )
    .expect("shutdown marker");
}

#[test]
fn full_package_is_redacted_and_preview_equals_archive() {
    let dir = TempDir::new("full");
    let sources = test_sources(&dir.0);
    write_valid_settings(&sources);
    write_logs(&sources);
    write_journals(&sources);

    let snapshot = DiagnosticSnapshot::collect_from(&sources, payload_sections()).expect("collect");
    let text = files_as_text(&snapshot);
    for forbidden in [
        "testuser",
        "TEST-PC",
        "abc1234567890",
        "Secret City",
        "secret-handle",
        "sk-hidden-value",
        "Secret Window Title",
    ] {
        assert!(
            !text.contains(forbidden),
            "package leaked {forbidden}:\n{text}"
        );
    }
    assert!(text.contains("<user>") || text.contains("<home>"), "{text}");
    assert!(text.contains("<machine>"), "{text}");
    assert!(text.contains("token=<redacted>"), "{text}");
    assert!(text.contains('\u{fffd}'), "invalid UTF-8 should be lossy");
    assert!(text.contains("<path>") || text.contains("<home>"), "{text}");

    let journal: Value = serde_json::from_slice(
        &snapshot
            .file("recovery-journal.json")
            .expect("journal file")
            .bytes,
    )
    .expect("journal json");
    assert_eq!(journal["pendingTaskbarReplacement"], true);
    let files = journal["files"].as_array().expect("journal files");
    assert_eq!(files.len(), 4);
    assert_eq!(files[0]["summary"]["state"], 1);
    assert_eq!(files[2]["summary"]["lineCount"], 2);
    assert!(!journal.to_string().contains("Secret Window Title"));

    let crash: Value = serde_json::from_slice(
        &snapshot
            .file("crash-summary.json")
            .expect("crash file")
            .bytes,
    )
    .expect("crash json");
    assert!(crash["errorLines"].as_u64().unwrap_or(0) >= 2);
    assert!(crash["panicLines"].as_u64().unwrap_or(0) >= 1);

    let manifest: Value =
        serde_json::from_slice(&snapshot.file(MANIFEST_FILE_NAME).expect("manifest").bytes)
            .expect("manifest json");
    assert_eq!(manifest["schema"], MANIFEST_SCHEMA);
    assert_eq!(manifest["networkAccess"], "none");
    assert_eq!(manifest["privacy"]["settingsProjection"], "typed-allowlist");
    assert!(
        manifest["generatedAtUtc"]
            .as_str()
            .is_some_and(|stamp| stamp.ends_with('Z') && stamp.len() == 20)
    );
    for entry in manifest["files"].as_array().expect("manifest files") {
        let path = entry["path"].as_str().expect("path");
        let file = snapshot.file(path).expect("listed file exists");
        assert_eq!(entry["bytes"], file.bytes.len());
        assert_eq!(entry["sha256"], sha256_hex(&file.bytes));
    }
    assert_eq!(
        manifest["files"].as_array().unwrap().len(),
        snapshot.files().len() - 1
    );

    // The archive is built from the same snapshot bytes the preview exposes.
    let archive = snapshot.archive_bytes().expect("archive bytes");
    assert_eq!(
        archive,
        snapshot.archive_bytes().expect("deterministic archive")
    );
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).expect("zip");
    assert_eq!(zip.len(), snapshot.files().len());
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).expect("entry");
        let name = entry.name().expect("name").into_owned();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).expect("read entry");
        assert_eq!(bytes, snapshot.file(&name).expect("snapshot file").bytes);
    }
}

#[test]
fn malformed_settings_never_copy_raw_content() {
    let dir = TempDir::new("malformed");
    let sources = test_sources(&dir.0);
    fs::write(
        &sources.settings_path,
        br#"{ "ApiKey": "sk-must-not-leak", "broken": "#,
    )
    .expect("write malformed settings");
    let snapshot =
        DiagnosticSnapshot::collect_from(&sources, SectionSet::empty().with(Section::Settings))
            .expect("collect");
    let text = files_as_text(&snapshot);
    assert!(!text.contains("sk-must-not-leak"), "{text}");
    let settings: Value = serde_json::from_slice(
        &snapshot
            .file("settings-snapshot.json")
            .expect("settings file")
            .bytes,
    )
    .expect("settings json");
    assert_eq!(settings["available"], false);
    assert_eq!(settings["reason"], "invalid");
}

#[test]
fn oversized_logs_are_truncated_and_reported() {
    let dir = TempDir::new("oversized");
    let sources = test_sources(&dir.0);
    fs::write(
        &sources.log_path,
        vec![b'a'; (MAX_FILE_BYTES + 1024) as usize],
    )
    .expect("big log");
    let snapshot =
        DiagnosticSnapshot::collect_from(&sources, SectionSet::empty().with(Section::Logs))
            .expect("collect");
    let log = snapshot.file("logs/log.txt").expect("log file");
    assert!(log.bytes.len() as u64 <= MAX_FILE_BYTES + 256);
    assert!(String::from_utf8_lossy(&log.bytes).contains("truncated"));
    let manifest: Value =
        serde_json::from_slice(&snapshot.file(MANIFEST_FILE_NAME).expect("manifest").bytes)
            .expect("manifest json");
    assert_eq!(manifest["truncated"], json!(["logs/log.txt"]));
    assert!(snapshot.total_bytes() <= MAX_TOTAL_BYTES);
}

#[test]
fn junction_redirected_logs_are_refused() {
    let dir = TempDir::new("junction");
    let real = dir.0.join("real");
    fs::create_dir_all(&real).expect("real dir");
    fs::write(real.join("log.txt"), b"[0] [ERROR] junction secret").expect("log");
    let link = dir.0.join("link");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&real)
        .status()
        .expect("run mklink");
    if !status.success() {
        eprintln!("skipping junction test: mklink /J unavailable");
        return;
    }

    let mut sources = test_sources(&dir.0);
    sources.log_path = link.join("log.txt");
    sources.rotated_log_path = link.join("log.old.txt");
    let snapshot =
        DiagnosticSnapshot::collect_from(&sources, SectionSet::empty().with(Section::Logs))
            .expect("collect");
    let text = files_as_text(&snapshot);
    assert!(!text.contains("junction secret"), "{text}");
    assert!(snapshot.file("logs/log.txt").is_none());
    let manifest: Value =
        serde_json::from_slice(&snapshot.file(MANIFEST_FILE_NAME).expect("manifest").bytes)
            .expect("manifest json");
    assert!(
        manifest["errors"]
            .to_string()
            .to_lowercase()
            .contains("reparse"),
        "{manifest}"
    );

    // Remove the junction itself before the temp dir is dropped; a recursive
    // delete through it would touch the target directory.
    fs::remove_dir(&link).expect("remove junction");
    assert!(!link.exists());
}

#[test]
fn archive_write_failure_is_reported() {
    let dir = TempDir::new("write-failure");
    let sources = test_sources(&dir.0);
    write_valid_settings(&sources);
    let snapshot =
        DiagnosticSnapshot::collect_from(&sources, SectionSet::empty().with(Section::Settings))
            .expect("collect");
    let error = snapshot
        .write_archive(&dir.0)
        .expect_err("writing over a directory must fail");
    assert!(matches!(
        error,
        DiagnosticError::Io(_) | DiagnosticError::Archive(_)
    ));
}

#[test]
fn concurrent_log_rotation_is_bounded_and_error_free() {
    let dir = TempDir::new("rotation");
    let sources = test_sources(&dir.0);
    fs::write(&sources.log_path, b"[0] [INFO] initial line\n").expect("initial log");
    let log_path = sources.log_path.clone();
    let rotated = sources.rotated_log_path.clone();
    let writer = std::thread::spawn(move || {
        for index in 0..200u32 {
            use std::io::Write as _;
            if let Ok(mut file) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
            {
                let _ = writeln!(file, "[{index}] [INFO] rotating line {}", "x".repeat(64));
            }
            if index % 20 == 0 {
                let _ = fs::remove_file(&rotated);
                let _ = fs::rename(&log_path, &rotated);
            }
        }
    });
    let mut max_seen = 0u64;
    for _ in 0..50 {
        let logs = collect::log_files(&sources).expect("rotation must not fail collection");
        for log in logs {
            max_seen = max_seen.max(log.text.len() as u64);
            assert!(log.text.len() as u64 <= MAX_FILE_BYTES + 256);
        }
    }
    writer.join().expect("writer thread");
    assert!(max_seen > 0);
}
