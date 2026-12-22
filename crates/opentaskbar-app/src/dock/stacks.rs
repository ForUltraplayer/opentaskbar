use crate::dock::*;
use crate::ui::flyout::FlyoutButton;
pub use opentaskbar_platform::monitors::strip_display_prefix;

#[derive(Eq, PartialEq)]
pub struct HeapStackEntry {
    pub(crate) key_lower: String,
    pub(crate) entry: layout::StackEntry,
}

impl Ord for HeapStackEntry {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        other
            .entry
            .is_dir
            .cmp(&self.entry.is_dir)
            .then_with(|| {
                if self.entry.is_dir {
                    self.key_lower.cmp(&other.key_lower)
                } else {
                    other
                        .entry
                        .modified_secs
                        .cmp(&self.entry.modified_secs)
                        .then_with(|| self.key_lower.cmp(&other.key_lower))
                }
            })
            .then_with(|| self.entry.name.cmp(&other.entry.name))
            .then_with(|| self.entry.path.cmp(&other.entry.path))
    }
}

impl PartialOrd for HeapStackEntry {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

/// Streams a folder stack directory through a bounded top-`cap` selection while
/// counting all eligible visible entries. Never allocates an unbounded `Vec` for
/// huge directories. `None` when the folder cannot be read.
pub fn read_stack_entries_bounded(
    path: &str,
    cap: usize,
) -> Option<(Vec<layout::StackEntry>, usize)> {
    use std::os::windows::fs::MetadataExt;
    let dir = Path::new(path);
    let entries = std::fs::read_dir(dir).ok()?;
    let mut heap: BinaryHeap<HeapStackEntry> = BinaryHeap::with_capacity(cap.saturating_add(1));
    let mut total_count = 0usize;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let attrs = meta.file_attributes();
        if !layout::stack_entry_visible(
            &name,
            attrs & FILE_ATTRIBUTE_HIDDEN != 0,
            attrs & FILE_ATTRIBUTE_SYSTEM != 0,
        ) {
            continue;
        }
        total_count = total_count.saturating_add(1);
        if cap == 0 {
            continue;
        }
        let modified_secs = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_secs());
        let candidate = HeapStackEntry {
            key_lower: name.to_lowercase(),
            entry: layout::StackEntry {
                path: entry.path().to_string_lossy().into_owned(),
                name,
                is_dir: meta.is_dir(),
                modified_secs,
            },
        };
        if heap.len() < cap {
            heap.push(candidate);
        } else if let Some(worst) = heap.peek()
            && candidate < *worst
        {
            heap.pop();
            heap.push(candidate);
        }
    }
    let ordered = heap
        .into_sorted_vec()
        .into_iter()
        .map(|item| item.entry)
        .collect();
    Some((ordered, total_count))
}

/// Canonical string key for a folder stack path (pure string normalization, zero disk I/O).
pub fn canonical_folder_key(path: &str) -> String {
    path.trim()
        .trim_end_matches(['\\', '/'])
        .to_ascii_lowercase()
}

#[derive(Clone, Debug)]
pub struct FolderSnapshot {
    pub(crate) entries: Option<Vec<layout::StackEntry>>,
    pub(crate) total_count: Option<usize>,
    pub(crate) refreshed_at: Instant,
    pub(crate) in_flight: bool,
    pub(crate) last_used_seq: u64,
}

impl FolderSnapshot {
    pub(crate) fn is_fresh(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.refreshed_at) < FOLDER_SNAPSHOT_TTL
    }
}

pub struct FolderSnapshotResult {
    pub(crate) key: String,
    pub(crate) generation: u64,
    pub(crate) entries: Option<Vec<layout::StackEntry>>,
    pub(crate) total_count: usize,
    pub(crate) refreshed_at: Instant,
}

/// In-memory cache of folder stack snapshots keyed by canonical folder path.
/// Uses monotonic request IDs to discard stale completions and bounds inactive
/// entries to a small recent cache alongside active stack pins.
#[derive(Default)]
pub struct FolderSnapshotCache {
    pub(crate) entries: HashMap<String, FolderSnapshot>,
    pub(crate) generations: HashMap<String, u64>,
    pub(crate) in_flight_gens: HashMap<String, u64>,
    pub(crate) next_request_id: u64,
}

impl FolderSnapshotCache {
    pub(crate) fn alloc_id(&mut self) -> u64 {
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        self.next_request_id
    }

    pub(crate) fn generation(&self, path: &str) -> u64 {
        let key = canonical_folder_key(path);
        self.generations.get(&key).copied().unwrap_or(0)
    }

    pub(crate) fn get(&self, path: &str) -> Option<&FolderSnapshot> {
        let key = canonical_folder_key(path);
        self.entries.get(&key)
    }

    pub(crate) fn mark_in_flight(&mut self, path: &str) -> Option<u64> {
        let key = canonical_folder_key(path);
        if self.in_flight_gens.contains_key(&key) {
            return None;
        }
        let scan_gen = self.alloc_id();
        self.generations.insert(key.clone(), scan_gen);
        self.in_flight_gens.insert(key.clone(), scan_gen);
        if let Some(snap) = self.entries.get_mut(&key) {
            snap.in_flight = true;
            snap.last_used_seq = scan_gen;
        }
        Some(scan_gen)
    }

    pub(crate) fn clear_in_flight(&mut self, path: &str, scan_gen: u64) {
        let key = canonical_folder_key(path);
        if self.in_flight_gens.get(&key).copied() == Some(scan_gen) {
            self.in_flight_gens.remove(&key);
            if let Some(snap) = self.entries.get_mut(&key) {
                snap.in_flight = false;
            }
        }
    }

    pub(crate) fn complete(&mut self, result: FolderSnapshotResult) -> bool {
        let current_gen = self.generations.get(&result.key).copied().unwrap_or(0);
        if result.generation != current_gen {
            return false;
        }
        if self.in_flight_gens.get(&result.key).copied() == Some(result.generation) {
            self.in_flight_gens.remove(&result.key);
        }
        let (entries, total_count) = match result.entries {
            Some(entries) => (Some(entries), Some(result.total_count)),
            None => (None, None),
        };
        let touch_seq = self.alloc_id();
        self.entries.insert(
            result.key,
            FolderSnapshot {
                entries,
                total_count,
                refreshed_at: result.refreshed_at,
                in_flight: false,
                last_used_seq: touch_seq,
            },
        );
        true
    }

    pub(crate) fn invalidate(&mut self, path: &str) {
        let key = canonical_folder_key(path);
        let next_gen = self.alloc_id();
        self.generations.insert(key.clone(), next_gen);
        self.entries.remove(&key);
        self.in_flight_gens.remove(&key);
    }

    /// Retains snapshots for all active pins (and in-flight scans) plus at most
    /// `FOLDER_SNAPSHOT_RECENT_CAP` recently used inactive folders.
    pub(crate) fn prune(&mut self, active_paths: &[String]) {
        let active: HashSet<String> = active_paths
            .iter()
            .map(|p| canonical_folder_key(p))
            .filter(|k| !k.is_empty())
            .collect();
        let mut inactive: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter(|(k, _)| !active.contains(*k) && !self.in_flight_gens.contains_key(*k))
            .map(|(k, snap)| (snap.last_used_seq, k.clone()))
            .collect();
        if inactive.len() > FOLDER_SNAPSHOT_RECENT_CAP {
            inactive.sort_by_key(|(seq, _)| *seq);
            let drop_count = inactive.len() - FOLDER_SNAPSHOT_RECENT_CAP;
            for (_, key) in inactive.into_iter().take(drop_count) {
                self.entries.remove(&key);
            }
        }
        if self.generations.len() > active.len() + FOLDER_SNAPSHOT_RECENT_CAP * 4 {
            self.generations.retain(|k, _| {
                active.contains(k)
                    || self.entries.contains_key(k)
                    || self.in_flight_gens.contains_key(k)
            });
        }
    }
}

/// Stable row-ID table for an open stack flyout so an async refresh arriving
/// mid-open never shifts IDs or launches the wrong file.
pub struct StackRowIds {
    pub(crate) next_id: u32,
    pub(crate) by_path: HashMap<String, u32>,
    pub(crate) by_id: HashMap<u32, PathBuf>,
}

impl StackRowIds {
    pub(crate) fn new() -> Self {
        Self {
            next_id: STACK_FLYOUT_ROW_ID_BASE,
            by_path: HashMap::new(),
            by_id: HashMap::new(),
        }
    }

    pub(crate) fn id_for(&mut self, path: &str) -> u32 {
        let key = path.to_ascii_lowercase();
        if let Some(&id) = self.by_path.get(&key) {
            return id;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.by_path.insert(key, id);
        self.by_id.insert(id, PathBuf::from(path));
        id
    }

    pub(crate) fn path_for(&self, id: u32) -> Option<&Path> {
        self.by_id.get(&id).map(PathBuf::as_path)
    }
}

pub enum StackHydrationMsg {
    Snapshot(Option<Vec<layout::StackEntry>>),
    Icons(HashMap<String, (u32, u32, Vec<u8>)>),
}

#[derive(Clone, Copy)]
pub enum StackEntriesState<'a> {
    Loading,
    Ready(&'a [layout::StackEntry]),
    Unreadable,
}

pub fn flyout_icon_from_tuple((width, height, bgra): (u32, u32, Vec<u8>)) -> FlyoutIcon {
    FlyoutIcon {
        width,
        height,
        bgra: bgra.into(),
    }
}

pub fn flyout_icon_from_raw(raw: RawIcon) -> FlyoutIcon {
    FlyoutIcon {
        width: raw.width,
        height: raw.height,
        bgra: raw.pixels,
    }
}

pub fn build_stack_flyout_spec(
    label: &str,
    path: &str,
    state: StackEntriesState<'_>,
    resolved_icons: &HashMap<String, FlyoutIcon>,
    row_ids: &mut StackRowIds,
) -> FlyoutSpec {
    let mut blocks = Vec::with_capacity(match state {
        StackEntriesState::Ready(list) => list.len() + 3,
        StackEntriesState::Loading | StackEntriesState::Unreadable => 3,
    });
    match state {
        StackEntriesState::Loading => {
            blocks.push(FlyoutBlock::Note(std::borrow::Cow::Borrowed(loc::t(
                loc::Key::QuickLoading,
            ))));
        }
        StackEntriesState::Unreadable => {
            blocks.push(FlyoutBlock::Note(std::borrow::Cow::Borrowed(loc::t(
                loc::Key::SystemDataUnavailable,
            ))));
        }
        StackEntriesState::Ready([]) => {
            blocks.push(FlyoutBlock::Note(std::borrow::Cow::Borrowed(loc::t(
                loc::Key::StackEmpty,
            ))));
        }
        StackEntriesState::Ready(shown) => {
            for entry in shown {
                let icon = resolved_icons
                    .get(&entry.path)
                    .cloned()
                    .or_else(|| {
                        icon_cache::lookup_memory_cached(&entry.path, icon_cache::ICON_PX)
                            .map(flyout_icon_from_tuple)
                    })
                    .or_else(|| {
                        icon_cache::instant_generic_icon_for_path(
                            Path::new(&entry.path),
                            entry.is_dir,
                        )
                        .map(flyout_icon_from_raw)
                    });
                blocks.push(FlyoutBlock::ActionRow {
                    id: row_ids.id_for(&entry.path),
                    // `T3 Code (Beta).lnk` reads as `T3 Code (Beta)`; launching
                    // still uses `entry.path` (the full shortcut path).
                    title: stack_entry_display_name(&entry.name),
                    subtitle: entry
                        .is_dir
                        .then(|| loc::t(loc::Key::FolderLabel).to_owned()),
                    badge: None,
                    icon,
                    destructive: false,
                });
            }
        }
    }
    blocks.push(FlyoutBlock::Separator);
    blocks.push(FlyoutBlock::ButtonBar(vec![FlyoutButton::new(
        STACK_FLYOUT_OPEN_FOLDER_ID,
        loc::t(loc::Key::OpenFolderInExplorer),
        false,
    )]));
    FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Owned(label.to_owned()),
        subtitle: Some(path.to_owned()),
        width_dips: 320.0,
        blocks,
    }
}

pub fn open_folder_in_explorer(path: &str) {
    pins::launch_with_args("explorer.exe".to_owned(), format!("\"{path}\""));
}

/// Folder-stack row title: the file name without a shortcut's `.lnk` / `.url`
/// extension (case-insensitive). The row keeps the full path for launching.
pub fn stack_entry_display_name(name: &str) -> String {
    for ext in [".lnk", ".url"] {
        if name.len() > ext.len()
            && let Some(stem) = name.get(..name.len() - ext.len())
            && name[stem.len()..].eq_ignore_ascii_case(ext)
        {
            return stem.to_owned();
        }
    }
    name.to_owned()
}
