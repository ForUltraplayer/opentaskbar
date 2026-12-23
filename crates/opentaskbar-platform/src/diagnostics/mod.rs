//! On-demand diagnostic package engine.
//!
//! Collection runs only when a caller asks for it (the `--export-diagnostics`
//! CLI action or the Settings troubleshooting page). There is no worker,
//! timer or watcher: a package is a bounded, synchronous snapshot of local
//! files and read-only system APIs.
//!
//! Privacy posture (see `PRIVACY-THREAT-MODEL.md`):
//! - settings are reduced through a typed allowlist ([`allowlist`]);
//! - free-form text is best-effort redacted ([`redact`]);
//! - only fixed file names below the OpenTaskbar data directory are read;
//! - reparse points are rejected before every read and write;
//! - nothing is sent over the network.
//!
//! Redaction is pattern matching, not a guarantee. The manifest and UI tell
//! the user to review the package before sharing it.

use std::fmt;
use std::path::Path;

use serde::Serialize;

pub mod allowlist;
pub mod archive;
pub mod collect;
pub mod redact;

pub use crate::app_identity::InstallChannel;
pub use collect::{CrashSummary, RecoveryJournal, SystemInfo};
pub use redact::RedactionTerms;

/// Largest single file written into a package.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Largest uncompressed payload of one package.
pub const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024;
/// Largest ZIP archive accepted or produced.
pub const MAX_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024;
/// Manifest schema identifier.
pub const MANIFEST_SCHEMA: &str = "opentaskbar-diagnostics/1";
/// Manifest file name inside the archive.
pub const MANIFEST_FILE_NAME: &str = "manifest.json";

/// One selectable part of a diagnostic package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    SystemInfo,
    Settings,
    Logs,
    CrashSummary,
    RecoveryJournal,
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::SystemInfo,
        Self::Settings,
        Self::Logs,
        Self::CrashSummary,
        Self::RecoveryJournal,
    ];

    /// Stable identifier used by the manifest and the UI.
    pub const fn id(self) -> &'static str {
        match self {
            Self::SystemInfo => "system",
            Self::Settings => "settings",
            Self::Logs => "logs",
            Self::CrashSummary => "crash-summary",
            Self::RecoveryJournal => "recovery-journal",
        }
    }
}

/// Bitset of [`Section`] values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SectionSet(u8);

impl SectionSet {
    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn all() -> Self {
        Self(0b1_1111)
    }

    pub const fn with(self, section: Section) -> Self {
        Self(self.0 | (1 << section as u8))
    }

    pub const fn without(self, section: Section) -> Self {
        Self(self.0 & !(1 << section as u8))
    }

    pub const fn contains(self, section: Section) -> bool {
        self.0 & (1 << section as u8) != 0
    }

    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = Section> {
        Section::ALL
            .into_iter()
            .filter(move |section| self.contains(*section))
    }
}

/// Failure of one collection or archive step.
#[derive(Debug)]
pub enum DiagnosticError {
    Io(std::io::Error),
    /// A path component is a symlink, junction or other reparse point.
    UnsafePath(std::path::PathBuf),
    InvalidEntry(String),
    Archive(String),
    TooLarge {
        what: &'static str,
        actual: u64,
        limit: u64,
    },
    Serialize(String),
}

impl fmt::Display for DiagnosticError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "I/O error: {error}"),
            Self::UnsafePath(path) => write!(
                f,
                "refusing to follow a reparse point at {}",
                path.display()
            ),
            Self::InvalidEntry(name) => write!(f, "invalid archive entry name: {name}"),
            Self::Archive(error) => write!(f, "archive error: {error}"),
            Self::TooLarge {
                what,
                actual,
                limit,
            } => write!(f, "{what} is too large: {actual} bytes (limit {limit})"),
            Self::Serialize(error) => write!(f, "serialization error: {error}"),
        }
    }
}

impl std::error::Error for DiagnosticError {}

impl From<std::io::Error> for DiagnosticError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// One named file inside a package.
#[derive(Clone, Debug)]
pub struct DiagnosticFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl DiagnosticFile {
    #[must_use]
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

/// Machine-readable package index. Contains no user or machine identity.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticManifest {
    pub schema: &'static str,
    pub generated_at_utc: String,
    pub generated_at_unix: u64,
    pub opentaskbar_version: String,
    pub install_channel: InstallChannel,
    pub process_architecture: &'static str,
    pub sections: Vec<&'static str>,
    pub network_access: &'static str,
    pub privacy: PrivacyManifest,
    pub limits: LimitsManifest,
    pub files: Vec<ManifestFile>,
    pub errors: Vec<String>,
    pub truncated: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyManifest {
    pub settings_projection: &'static str,
    pub redaction: Vec<&'static str>,
    pub excluded_categories: Vec<&'static str>,
    pub guarantee: &'static str,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsManifest {
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    pub max_archive_bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFile {
    pub path: String,
    pub bytes: usize,
    pub sha256: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// `YYYY-MM-DDTHH:MM:SSZ` from Unix seconds, without pulling a date crate.
#[must_use]
pub fn utc_timestamp(unix_seconds: u64) -> String {
    let seconds = i64::try_from(unix_seconds).unwrap_or(i64::MAX);
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Howard Hinnant's days-to-civil algorithm, with day 0 at 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

/// Immutable package snapshot. The bytes previewed by the UI are the bytes
/// written by [`Self::write_archive`]; saving never re-collects anything.
#[derive(Clone, Debug)]
pub struct DiagnosticSnapshot {
    files: Vec<DiagnosticFile>,
    manifest: DiagnosticManifest,
}

impl DiagnosticSnapshot {
    /// Collects from the current process environment.
    pub fn collect(sections: SectionSet) -> Result<Self, DiagnosticError> {
        Self::collect_from(&collect::DiagnosticSources::from_environment(), sections)
    }

    /// Collects from explicit paths and redaction terms.
    pub fn collect_from(
        sources: &collect::DiagnosticSources,
        sections: SectionSet,
    ) -> Result<Self, DiagnosticError> {
        if sections.is_empty() {
            return Err(DiagnosticError::Serialize(
                "at least one diagnostic section is required".to_owned(),
            ));
        }
        let generated_at_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        let mut files = Vec::new();
        let mut errors = Vec::new();
        let mut truncated = Vec::new();
        let mut manifest_channel = collect::current_install_channel();

        if sections.contains(Section::SystemInfo) {
            let info = collect::system_info();
            manifest_channel = info.opentaskbar.install_channel;
            push_json(&mut files, "system-info.json", &info, &mut errors);
        }

        if sections.contains(Section::Settings) {
            match collect::settings_snapshot(sources) {
                Ok(bytes) => files.push(DiagnosticFile {
                    name: "settings-snapshot.json".to_owned(),
                    bytes,
                }),
                Err(error) => errors.push(redact_error(sources, "settings", &error)),
            }
        }

        let needs_logs = sections.intersects(
            SectionSet::empty()
                .with(Section::Logs)
                .with(Section::CrashSummary),
        );
        let logs = if needs_logs {
            match collect::log_files(sources) {
                Ok(logs) => logs,
                Err(error) => {
                    errors.push(redact_error(sources, "logs", &error));
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        if sections.contains(Section::Logs) {
            for log in &logs {
                if log.truncated {
                    truncated.push(log.name.clone());
                }
                files.push(DiagnosticFile {
                    name: log.name.clone(),
                    bytes: log.text.as_bytes().to_vec(),
                });
            }
        }
        if sections.contains(Section::CrashSummary) {
            let summary = collect::crash_summary(&logs);
            push_json(&mut files, "crash-summary.json", &summary, &mut errors);
        }

        if sections.contains(Section::RecoveryJournal) {
            match collect::recovery_journal(sources) {
                Ok(journal) => {
                    push_json(&mut files, "recovery-journal.json", &journal, &mut errors);
                }
                Err(error) => errors.push(redact_error(sources, "recovery-journal", &error)),
            }
        }

        for file in &files {
            if file.bytes.len() as u64 > MAX_FILE_BYTES {
                return Err(DiagnosticError::TooLarge {
                    what: "diagnostic file",
                    actual: file.bytes.len() as u64,
                    limit: MAX_FILE_BYTES,
                });
            }
        }
        let total_payload: u64 = files.iter().map(|file| file.bytes.len() as u64).sum();
        if total_payload > MAX_TOTAL_BYTES {
            return Err(DiagnosticError::TooLarge {
                what: "diagnostic package",
                actual: total_payload,
                limit: MAX_TOTAL_BYTES,
            });
        }

        let manifest_files = files
            .iter()
            .map(|file| ManifestFile {
                path: file.name.clone(),
                bytes: file.bytes.len(),
                sha256: sha256_hex(&file.bytes),
            })
            .collect();
        let manifest = DiagnosticManifest {
            schema: MANIFEST_SCHEMA,
            generated_at_utc: utc_timestamp(generated_at_unix),
            generated_at_unix,
            opentaskbar_version: crate::update::DISPLAY_VERSION.to_owned(),
            install_channel: manifest_channel,
            process_architecture: std::env::consts::ARCH,
            sections: sections.iter().map(Section::id).collect(),
            network_access: "none",
            privacy: PrivacyManifest {
                settings_projection: "typed-allowlist",
                redaction: vec![
                    "identity-terms",
                    "home-and-appdata-paths",
                    "drive-paths",
                    "unc-paths",
                    "url-userinfo",
                    "url-fragments",
                    "url-query-secrets",
                    "sensitive-assignments",
                ],
                excluded_categories: vec![
                    "dpapi-secrets",
                    "api-keys-and-tokens",
                    "clipboard-history",
                    "quick-notes",
                    "todo-data",
                    "personal-documents",
                    "widget-runtime-data",
                    "screen-time",
                    "browser-history",
                    "installed-app-inventory",
                    "app-group-and-pin-paths",
                    "monitor-device-paths",
                    "unknown-settings-keys",
                ],
                guarantee: "Best-effort pattern redaction, not a privacy guarantee. Review the package before sharing it.",
            },
            limits: LimitsManifest {
                max_file_bytes: MAX_FILE_BYTES,
                max_total_bytes: MAX_TOTAL_BYTES,
                max_archive_bytes: MAX_ARCHIVE_BYTES,
            },
            files: manifest_files,
            errors,
            truncated,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|error| DiagnosticError::Serialize(error.to_string()))?;
        files.push(DiagnosticFile {
            name: MANIFEST_FILE_NAME.to_owned(),
            bytes: manifest_bytes,
        });
        let total: u64 = files.iter().map(|file| file.bytes.len() as u64).sum();
        if total > MAX_TOTAL_BYTES {
            return Err(DiagnosticError::TooLarge {
                what: "diagnostic package",
                actual: total,
                limit: MAX_TOTAL_BYTES,
            });
        }
        Ok(Self { files, manifest })
    }

    #[must_use]
    pub fn files(&self) -> &[DiagnosticFile] {
        &self.files
    }

    #[must_use]
    pub fn file(&self, name: &str) -> Option<&DiagnosticFile> {
        self.files.iter().find(|file| file.name == name)
    }

    #[must_use]
    pub fn manifest(&self) -> &DiagnosticManifest {
        &self.manifest
    }

    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes.len() as u64).sum()
    }

    /// ZIP bytes for exactly this snapshot, in preview order.
    pub fn archive_bytes(&self) -> Result<Vec<u8>, DiagnosticError> {
        let entries: Vec<(String, Vec<u8>)> = self
            .files
            .iter()
            .map(|file| (file.name.clone(), file.bytes.clone()))
            .collect();
        let bytes = archive::zip_entries(&entries)?;
        if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
            return Err(DiagnosticError::TooLarge {
                what: "archive",
                actual: bytes.len() as u64,
                limit: MAX_ARCHIVE_BYTES,
            });
        }
        Ok(bytes)
    }

    /// Writes the snapshot to `path`. Refuses reparse-point destinations.
    pub fn write_archive(&self, path: &Path) -> Result<(), DiagnosticError> {
        let bytes = self.archive_bytes()?;
        archive::write_archive_bytes(path, &bytes, MAX_ARCHIVE_BYTES)
    }
}

fn push_json<T: Serialize>(
    files: &mut Vec<DiagnosticFile>,
    name: &str,
    value: &T,
    errors: &mut Vec<String>,
) {
    match serde_json::to_vec_pretty(value) {
        Ok(bytes) => files.push(DiagnosticFile {
            name: name.to_owned(),
            bytes,
        }),
        Err(error) => errors.push(format!("{name}: serialization failed: {error}")),
    }
}

fn redact_error(
    sources: &collect::DiagnosticSources,
    section: &str,
    error: &DiagnosticError,
) -> String {
    sources.redaction.redact(&format!("{section}: {error}"))
}

#[cfg(test)]
#[path = "../../tests/unit/diagnostics_tests.rs"]
mod tests;

#[cfg(test)]
mod format_tests {
    use super::*;

    #[test]
    fn timestamp_matches_known_utc_instants() {
        assert_eq!(utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_timestamp(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(utc_timestamp(1_735_689_600), "2025-01-01T00:00:00Z");
    }

    #[test]
    fn section_set_round_trips_bits() {
        let set = SectionSet::empty()
            .with(Section::Logs)
            .with(Section::Settings);
        assert!(set.contains(Section::Logs));
        assert!(set.contains(Section::Settings));
        assert!(!set.contains(Section::SystemInfo));
        assert_eq!(
            set.iter().collect::<Vec<_>>(),
            vec![Section::Settings, Section::Logs]
        );
        assert_eq!(set.without(Section::Logs).iter().count(), 1);
        assert!(SectionSet::all().intersects(set));
        assert!(SectionSet::empty().is_empty());
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
