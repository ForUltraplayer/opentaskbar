//! Small JSON files the dock keeps for widgets under `%LOCALAPPDATA%\OpenTaskbar`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use opentaskbar_core::{log, paths, settings};

static TMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);

/// `%LOCALAPPDATA%\OpenTaskbar\<file_name>`.
pub fn data_path(file_name: &str) -> PathBuf {
    paths::shared_app_data_dir().join(file_name)
}

/// The file's text; `None` when it does not exist or cannot be read.
pub fn read(path: &Path) -> Option<String> {
    match settings::read_to_string_with_retry(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            log::warn(format!("Reading {} failed: {error}", path.display()));
            set_aside(path);
            None
        }
    }
}

/// Copies a file that could not be used to `<name>.invalid-<ms>`, so the next
/// save cannot destroy the only copy of the user's data.
pub fn set_aside(path: &Path) {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let mut backup = path.as_os_str().to_owned();
    backup.push(format!(".invalid-{stamp}"));
    match std::fs::copy(path, &backup) {
        Ok(_) => log::warn(format!(
            "{} was unusable; kept a copy as {}",
            path.display(),
            Path::new(&backup).display()
        )),
        Err(error) => log::warn(format!(
            "Keeping a copy of {} failed: {error}",
            path.display()
        )),
    }
}

/// Writes `text` through a temporary sibling, so a crash mid-write leaves the
/// previous file intact.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let seq = TMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.{seq}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let written = std::fs::File::create(&tmp).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    settings::replace_file_with_retry(&tmp, path)
}

/// A document the dock keeps as one JSON file.
pub trait JsonDocument: Default {
    fn to_json(&self) -> String;
    /// `None` when the text is not this kind of document.
    fn from_json(text: &str) -> Option<Self>;
}

/// A JSON document read on first use and written back on [`JsonFile::save`].
#[derive(Debug)]
pub struct JsonFile<T> {
    path: PathBuf,
    doc: Option<T>,
    write_lock: Arc<Mutex<()>>,
}

impl<T: JsonDocument> JsonFile<T> {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            doc: None,
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    /// The document if already loaded, without performing disk I/O.
    pub fn loaded(&self) -> Option<&T> {
        self.doc.as_ref()
    }

    /// The document, read on first use. A file that is not this kind of
    /// document is set aside and the document starts empty.
    pub fn get(&mut self) -> &mut T {
        let path = &self.path;
        self.doc.get_or_insert_with(|| {
            let Some(text) = read(path) else {
                return T::default();
            };
            T::from_json(&text).unwrap_or_else(|| {
                set_aside(path);
                T::default()
            })
        })
    }

    /// Writes the document synchronously; a failure is logged and leaves it changed in memory.
    pub fn save(&mut self) -> io::Result<()> {
        let text = self.get().to_json();
        let _guard = self.write_lock.lock();
        let saved = write(&self.path, &text);
        if let Err(error) = &saved {
            log::warn(format!("Saving {} failed: {error}", self.path.display()));
        }
        saved
    }

    /// Serializes the document now and persists it on a background thread so UI ticks never
    /// block on `sync_all()`. Serialized by `write_lock` to preserve write ordering.
    pub fn save_background(&mut self) {
        let text = self.get().to_json();
        let path = self.path.clone();
        let lock = Arc::clone(&self.write_lock);
        let spawned = std::thread::Builder::new()
            .name("otb-local-store-save".to_owned())
            .spawn(move || {
                let _guard = lock.lock();
                if let Err(error) = write(&path, &text) {
                    log::warn(format!("Saving {} failed: {error}", path.display()));
                }
            })
            .is_ok();
        if !spawned {
            let fallback_text = self.get().to_json();
            let _guard = self.write_lock.lock();
            if let Err(error) = write(&self.path, &fallback_text) {
                log::warn(format!("Saving {} failed: {error}", self.path.display()));
            }
        }
    }
}
