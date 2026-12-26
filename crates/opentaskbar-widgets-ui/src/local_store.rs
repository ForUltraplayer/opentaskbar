//! Small JSON files the dock keeps for widgets under `%LOCALAPPDATA%\OpenTaskbar`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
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
/// When `path` is `None`, the document is strictly in-memory (fail-closed: no
/// disk reads, no disk writes, and no background writer thread).
#[derive(Debug)]
pub struct JsonFile<T> {
    path: Option<PathBuf>,
    doc: Option<T>,
    queue: Arc<WriteQueue>,
    writer: Option<JoinHandle<()>>,
}

/// Orders the writes of one [`JsonFile`]: at most one text waits in `pending`
/// (a newer snapshot supersedes older ones) and only the single writer thread
/// performs it, so an older snapshot can never be written after a newer one.
#[derive(Debug, Default)]
struct WriteQueue {
    state: Mutex<WriteQueueState>,
    /// Signals the writer that `pending`/`stopping` changed, and wakes a
    /// synchronous save waiting for the in-flight write to finish.
    changed: Condvar,
}

#[derive(Debug, Default)]
struct WriteQueueState {
    pending: Option<String>,
    writing: bool,
    stopping: bool,
}

impl WriteQueue {
    fn lock(&self) -> MutexGuard<'_, WriteQueueState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Single writer thread for one [`JsonFile`]: drains the newest queued text and
/// exits only once `stopping` is set with nothing left to write.
fn run_writer(path: &Path, queue: &WriteQueue) {
    loop {
        let text = {
            let mut state = queue.lock();
            loop {
                if let Some(text) = state.pending.take() {
                    state.writing = true;
                    break text;
                }
                if state.stopping {
                    return;
                }
                state = queue
                    .changed
                    .wait(state)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        let saved = write(path, &text);
        {
            let mut state = queue.lock();
            state.writing = false;
        }
        queue.changed.notify_all();
        // Logged without the queue lock held so a slow logger never blocks saves.
        if let Err(error) = saved {
            log::warn(format!("Saving {} failed: {error}", path.display()));
        }
    }
}

impl<T: JsonDocument> JsonFile<T> {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            doc: None,
            queue: Arc::new(WriteQueue::default()),
            writer: None,
        }
    }

    /// Creates an isolated in-memory document with no backing file path.
    /// Edits stay strictly in memory (ephemeral for the session) with no disk
    /// reads, disk writes, or background writer thread.
    pub fn in_memory(doc: T) -> Self {
        Self {
            path: None,
            doc: Some(doc),
            queue: Arc::new(WriteQueue::default()),
            writer: None,
        }
    }

    /// True when this document is strictly in-memory with no backing file path.
    #[must_use]
    pub const fn is_in_memory(&self) -> bool {
        self.path.is_none()
    }

    /// The document if already loaded, without performing disk I/O.
    pub fn loaded(&self) -> Option<&T> {
        self.doc.as_ref()
    }

    /// The document, read on first use. A file that is not this kind of
    /// document is set aside and the document starts empty.
    pub fn get(&mut self) -> &mut T {
        let path = self.path.as_deref();
        self.doc.get_or_insert_with(|| {
            let Some(path) = path else {
                return T::default();
            };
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
    /// Isolated in-memory documents keep edits ephemeral without touching disk.
    pub fn save(&mut self) -> io::Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let text = self.get().to_json();
        // Queued text predates `text`, and waiting for the in-flight write
        // before writing keeps this save the last word on disk.
        let mut state = self.queue.lock();
        state.pending = None;
        while state.writing {
            state = self
                .queue
                .changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        let saved = write(&path, &text);
        drop(state);
        if let Err(error) = &saved {
            log::warn(format!("Saving {} failed: {error}", path.display()));
        }
        saved
    }

    /// Serializes the document now and persists it on the writer thread so UI ticks never
    /// block on `sync_all()`. Only the newest queued text is written after the one in
    /// flight, so a slower older save can never overwrite a newer one.
    pub fn save_background(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let text = self.get().to_json();
        if self.writer.is_none() {
            self.writer = self.spawn_writer(&path);
        }
        let mut state = self.queue.lock();
        if self.writer.is_some() {
            state.pending = Some(text);
            drop(state);
            self.queue.changed.notify_one();
        } else {
            // Thread creation failed: persist on this thread instead of dropping the change.
            let saved = write(&path, &text);
            drop(state);
            if let Err(error) = saved {
                log::warn(format!("Saving {} failed: {error}", path.display()));
            }
        }
    }

    fn spawn_writer(&self, path: &Path) -> Option<JoinHandle<()>> {
        let path = path.to_path_buf();
        let queue = Arc::clone(&self.queue);
        std::thread::Builder::new()
            .name("otb-local-store-save".to_owned())
            .spawn(move || run_writer(&path, &queue))
            .ok()
    }
}

impl<T> Drop for JsonFile<T> {
    fn drop(&mut self) {
        {
            let mut state = self.queue.lock();
            state.stopping = true;
        }
        self.queue.changed.notify_one();
        if let Some(writer) = self.writer.take()
            && writer.join().is_err()
        {
            // The writer panicked: don't leave the newest queued text unwritten.
            if let Some(path) = &self.path
                && let Some(text) = self.queue.lock().pending.take()
                && let Err(error) = write(path, &text)
            {
                log::warn(format!("Saving {} failed: {error}", path.display()));
            }
        }
    }
}
