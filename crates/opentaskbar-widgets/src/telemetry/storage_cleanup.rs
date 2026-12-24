//! Storage flyout cleanup scan/categories and drive media-type detection.
//!
//! Every directory walk uses [`std::fs::symlink_metadata`], so symlinks, directory
//! junctions and other reparse points are never followed. Scans and cleanups are bounded
//! by [`MAX_SCAN_DEPTH`] and [`MAX_SCAN_ENTRIES`] so a deep or huge tree cannot stall the
//! caller. Locked or in-use files are skipped instead of failing the whole cleanup.

use crate::telemetry::*;
use std::path::{Component, Prefix};

/// Deepest directory level a scan or cleanup descends into (the drive root is depth 0).
const MAX_SCAN_DEPTH: usize = 8;
/// Upper bound on visited directory entries per walk, keeping worst-case work bounded.
const MAX_SCAN_ENTRIES: usize = 25_000;
/// `FILE_ATTRIBUTE_REPARSE_POINT`: set on symlinks, junctions and mount points.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// `IOCTL_STORAGE_QUERY_PROPERTY` control code for storage property queries.
pub(crate) const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
/// `StorageDeviceProperty` (device descriptor, carries the storage bus type).
const STORAGE_DEVICE_PROPERTY: u32 = 0;
/// `StorageDeviceSeekPenaltyProperty` (rotational/seek-penalty hint).
const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;
/// `BusTypeNvme` from `STORAGE_DEVICE_DESCRIPTOR.BusType`.
const BUS_TYPE_NVME: u32 = 17;

pub(crate) const FILE_SHARE_READ: u32 = 0x1;
pub(crate) const FILE_SHARE_WRITE: u32 = 0x2;
pub(crate) const OPEN_EXISTING: u32 = 3;
/// `CreateFileW` failure sentinel (`(HANDLE)-1`).
pub(crate) const INVALID_HANDLE_VALUE: isize = -1;

// These kernel32 entry points are not exposed by the enabled `windows-sys` feature set,
// so they are declared locally. Signatures mirror the documented Win32 ABI.
#[link(name = "kernel32")]
unsafe extern "system" {
    pub(crate) fn CreateFileW(
        lp_file_name: *const u16,
        dw_desired_access: u32,
        dw_share_mode: u32,
        lp_security_attributes: *const c_void,
        dw_creation_disposition: u32,
        dw_flags_and_attributes: u32,
        h_template_file: *mut c_void,
    ) -> *mut c_void;
    pub(crate) fn DeviceIoControl(
        h_device: *mut c_void,
        dw_io_control_code: u32,
        lp_in_buffer: *const c_void,
        n_in_buffer_size: u32,
        lp_out_buffer: *mut c_void,
        n_out_buffer_size: u32,
        lp_bytes_returned: *mut u32,
        lp_overlapped: *mut c_void,
    ) -> i32;
}

/// `STORAGE_PROPERTY_QUERY` header. `AdditionalParameters` is a flexible array, but only
/// the fixed header is ever sent for these property IDs, so a single placeholder byte is
/// enough to keep the ABI size at 12 bytes.
#[repr(C)]
struct StoragePropertyQuery {
    property_id: u32,
    query_type: u32,
    additional_parameters: [u8; 1],
}

/// `DEVICE_SEEK_PENALTY_DESCRIPTOR`: `incurs_seek_penalty == 0` marks solid-state media.
#[repr(C)]
#[derive(Default)]
struct DeviceSeekPenaltyDescriptor {
    version: u32,
    size: u32,
    incurs_seek_penalty: u8,
}

const _: () = assert!(size_of::<StoragePropertyQuery>() == 12);
const _: () = assert!(size_of::<DeviceSeekPenaltyDescriptor>() == 12);

/// A storage-cleanup category surfaced by the Storage flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CleanupCategoryKind {
    TempFiles,
    ThumbnailCache,
    CrashDumps,
    RecycleBin,
}

impl CleanupCategoryKind {
    /// Localization key for the category label. The label itself is resolved by the UI.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::TempFiles => "StorageCatTempFiles",
            Self::ThumbnailCache => "StorageCatThumbnails",
            Self::CrashDumps => "StorageCatCrashDumps",
            Self::RecycleBin => "StorageCatRecycleBin",
        }
    }
}

/// One measured cleanup category on a drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanupCategory {
    pub kind: CleanupCategoryKind,
    pub bytes: u64,
    pub file_count: u64,
}

/// Result of scanning a single drive for reclaimable space.
#[derive(Clone, Debug)]
pub struct DriveCleanupScan {
    pub drive: char,
    pub categories: Vec<CleanupCategory>,
    pub scanned_at: Instant,
}

/// Outcome of a cleanup: how much was freed and how many files could not be removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanupResult {
    pub freed_bytes: u64,
    pub skipped_files: u64,
}

/// Owns a volume handle and closes it exactly once, even on early return.
pub(crate) struct VolumeHandle(pub(crate) *mut c_void);

impl Drop for VolumeHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful `CreateFileW` and is closed only here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Opens a volume for metadata-only queries. Access mask `0` needs no elevation.
pub(crate) fn open_volume(drive: char) -> Option<VolumeHandle> {
    let path: Vec<u16> = format!("\\\\.\\{drive}:")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `path` is a live NUL-terminated UTF-16 volume path; metadata-only access needs
    // no security attributes and no template file.
    let handle = unsafe {
        CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle.is_null() || handle as isize == INVALID_HANDLE_VALUE {
        None
    } else {
        Some(VolumeHandle(handle))
    }
}

/// Issues one `IOCTL_STORAGE_QUERY_PROPERTY` request, returning the returned byte count.
fn query_property(
    handle: *mut c_void,
    property_id: u32,
    output: *mut c_void,
    output_len: u32,
) -> Option<u32> {
    let query = StoragePropertyQuery {
        property_id,
        query_type: 0,
        additional_parameters: [0],
    };
    let mut returned = 0u32;
    // SAFETY: `query` and the caller-provided `output` buffer are live for the call, and the
    // sizes passed match their allocations.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            std::ptr::from_ref(&query).cast(),
            size_of::<StoragePropertyQuery>() as u32,
            output,
            output_len,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(returned)
}

/// Detects the physical media type of a drive letter, or `None` when it cannot be
/// determined with certainty (virtual drive, network share, unsupported controller).
pub fn detect_drive_media_type(letter: char) -> Option<&'static str> {
    if !letter.is_ascii_alphabetic() {
        return None;
    }
    let handle = open_volume(letter.to_ascii_uppercase())?;

    let mut descriptor = [0u8; 512];
    if let Some(returned) = query_property(
        handle.0,
        STORAGE_DEVICE_PROPERTY,
        descriptor.as_mut_ptr().cast(),
        descriptor.len() as u32,
    ) && returned >= 32
    {
        // `STORAGE_DEVICE_DESCRIPTOR.BusType` is a `DWORD` at byte offset 28.
        let bus_type = u32::from_le_bytes([
            descriptor[28],
            descriptor[29],
            descriptor[30],
            descriptor[31],
        ]);
        if bus_type == BUS_TYPE_NVME {
            return Some("NVMe SSD");
        }
    }

    let mut seek = DeviceSeekPenaltyDescriptor::default();
    if let Some(returned) = query_property(
        handle.0,
        STORAGE_DEVICE_SEEK_PENALTY_PROPERTY,
        std::ptr::from_mut(&mut seek).cast(),
        size_of::<DeviceSeekPenaltyDescriptor>() as u32,
    ) && returned >= 9
    {
        return Some(if seek.incurs_seek_penalty == 0 {
            "SSD"
        } else {
            "HDD"
        });
    }

    None
}

/// Recycle Bin size and item count for one drive, or `(0, 0)` on failure.
pub fn query_drive_recycle_bin_bytes(letter: char) -> (u64, u64) {
    if !letter.is_ascii_alphabetic() {
        return (0, 0);
    }
    let drive = letter.to_ascii_uppercase();
    let root: Vec<u16> = format!("{drive}:\\")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `SHQUERYRBINFO` is a plain POD struct, so an all-zero value is valid.
    let mut info: SHQUERYRBINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHQUERYRBINFO>() as u32;
    // SAFETY: `root` is a live NUL-terminated UTF-16 drive root and `info` is a valid
    // `SHQUERYRBINFO` with its `cbSize` set as the API requires.
    let ok = unsafe { SHQueryRecycleBinW(root.as_ptr(), &raw mut info) } == 0;
    if ok {
        (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64)
    } else {
        (0, 0)
    }
}

#[derive(Default)]
struct ScanAccumulator {
    bytes: u64,
    files: u64,
    entries: usize,
}

#[derive(Default)]
struct CleanupAccumulator {
    result: CleanupResult,
    entries: usize,
}

/// Whether metadata marks the entry as a reparse point (symlink, junction, mount point).
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Sums the byte size and count of matching regular files under `root`.
///
/// Reparse points are skipped rather than followed, and the walk is bounded by `max_depth`
/// and [`MAX_SCAN_ENTRIES`].
fn scan_dir_matching(root: &Path, max_depth: usize, filter: impl Fn(&Path) -> bool) -> (u64, u64) {
    let mut acc = ScanAccumulator::default();
    scan_walk(root, 0, max_depth, &filter, &mut acc);
    (acc.bytes, acc.files)
}

fn scan_walk<F: Fn(&Path) -> bool>(
    root: &Path,
    depth: usize,
    max_depth: usize,
    filter: &F,
    acc: &mut ScanAccumulator,
) {
    if depth > max_depth || acc.entries >= MAX_SCAN_ENTRIES {
        return;
    }
    let Ok(root_meta) = std::fs::symlink_metadata(root) else {
        return;
    };
    if is_reparse_point(&root_meta) || !root_meta.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if acc.entries >= MAX_SCAN_ENTRIES {
            break;
        }
        acc.entries += 1;
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if is_reparse_point(&meta) {
            continue;
        }
        if meta.is_dir() {
            scan_walk(&path, depth + 1, max_depth, filter, acc);
        } else if meta.is_file() && filter(&path) {
            acc.files += 1;
            acc.bytes = acc.bytes.saturating_add(meta.len());
        }
    }
}

/// Removes matching regular files under `root`, optionally deleting emptied subdirectories.
///
/// Reparse points are never followed. Locked or in-use files are counted as skipped rather
/// than aborting the cleanup.
fn clean_dir_matching(
    root: &Path,
    max_depth: usize,
    filter: impl Fn(&Path) -> bool,
    remove_empty_subdirs: bool,
) -> CleanupResult {
    let Ok(root_meta) = std::fs::symlink_metadata(root) else {
        return CleanupResult::default();
    };
    if is_reparse_point(&root_meta) || !root_meta.is_dir() {
        return CleanupResult::default();
    }
    let mut acc = CleanupAccumulator::default();
    clean_walk(root, 0, max_depth, &filter, remove_empty_subdirs, &mut acc);
    acc.result
}

fn clean_walk<F: Fn(&Path) -> bool>(
    root: &Path,
    depth: usize,
    max_depth: usize,
    filter: &F,
    remove_empty_subdirs: bool,
    acc: &mut CleanupAccumulator,
) {
    if depth > max_depth || acc.entries >= MAX_SCAN_ENTRIES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        if acc.entries >= MAX_SCAN_ENTRIES {
            break;
        }
        acc.entries += 1;
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if is_reparse_point(&meta) {
            continue;
        }
        if meta.is_dir() {
            clean_walk(
                &path,
                depth + 1,
                max_depth,
                filter,
                remove_empty_subdirs,
                acc,
            );
            if remove_empty_subdirs {
                // Bottom-up: children were just processed, so an emptied subdir can go.
                let _ = std::fs::remove_dir(&path);
            }
        } else if meta.is_file() && filter(&path) {
            match std::fs::remove_file(&path) {
                Ok(()) => {
                    acc.result.freed_bytes = acc.result.freed_bytes.saturating_add(meta.len());
                }
                Err(_) => acc.result.skipped_files += 1,
            }
        }
    }
}

/// Extracts the uppercase ASCII drive letter from a path prefix.
///
/// Both `C:\...` and verbatim `\\?\C:\...` prefixes are recognized; relative paths yield
/// `None`.
pub(crate) fn path_drive_letter(path: &Path) -> Option<char> {
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    let letter = if let Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) = prefix.kind() {
        letter
    } else {
        return None;
    };
    let ch = char::from(letter);
    ch.is_ascii_alphabetic().then_some(ch.to_ascii_uppercase())
}

fn push_category(
    categories: &mut Vec<CleanupCategory>,
    kind: CleanupCategoryKind,
    bytes: u64,
    file_count: u64,
) {
    if bytes > 0 {
        categories.push(CleanupCategory {
            kind,
            bytes,
            file_count,
        });
    }
}

fn local_appdata_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

fn explorer_cache_dir() -> Option<PathBuf> {
    local_appdata_dir().map(|base| base.join("Microsoft").join("Windows").join("Explorer"))
}

fn crash_dumps_dir() -> Option<PathBuf> {
    local_appdata_dir().map(|base| base.join("CrashDumps"))
}

/// Whether the file name is an Explorer thumbnail/icon cache database (`*.db`).
fn is_thumbnail_cache_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    (lower.starts_with("thumbcache_") || lower.starts_with("iconcache_"))
        && path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
}

/// Reject redirected ancestors as well as the final directory. A matching drive
/// prefix alone does not rule out junctions, mount points or drive-relative paths.
fn category_root_on_drive(path: &Path, drive: char) -> bool {
    path.is_absolute()
        && path.file_name().is_some()
        && path_drive_letter(path) == Some(drive)
        && !path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
        && path.ancestors().all(|ancestor| {
            std::fs::symlink_metadata(ancestor)
                .is_ok_and(|meta| meta.is_dir() && !is_reparse_point(&meta))
        })
}

/// Only walk a dedicated temporary directory. A misconfigured environment can
/// otherwise point the temporary-file category at a profile or a drive root.
fn temp_root_on_drive(path: &Path, drive: char) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("temp") || name.eq_ignore_ascii_case("tmp"))
        && category_root_on_drive(path, drive)
}

/// Scans one drive for reclaimable cleanup categories. Empty categories are omitted.
pub fn scan_drive_cleanup(letter: char) -> DriveCleanupScan {
    let drive = letter.to_ascii_uppercase();
    let mut categories = Vec::new();
    if !letter.is_ascii_alphabetic() {
        return DriveCleanupScan {
            drive,
            categories,
            scanned_at: Instant::now(),
        };
    }

    let temp = std::env::temp_dir();
    if temp_root_on_drive(&temp, drive) {
        let (bytes, file_count) = scan_dir_matching(&temp, MAX_SCAN_DEPTH, |_| true);
        push_category(
            &mut categories,
            CleanupCategoryKind::TempFiles,
            bytes,
            file_count,
        );
    }

    if let Some(dir) = explorer_cache_dir()
        && category_root_on_drive(&dir, drive)
    {
        let (bytes, file_count) = scan_dir_matching(&dir, 1, is_thumbnail_cache_file);
        push_category(
            &mut categories,
            CleanupCategoryKind::ThumbnailCache,
            bytes,
            file_count,
        );
    }

    if let Some(dir) = crash_dumps_dir()
        && category_root_on_drive(&dir, drive)
    {
        let (bytes, file_count) = scan_dir_matching(&dir, MAX_SCAN_DEPTH, |_| true);
        push_category(
            &mut categories,
            CleanupCategoryKind::CrashDumps,
            bytes,
            file_count,
        );
    }

    let (bytes, file_count) = query_drive_recycle_bin_bytes(drive);
    push_category(
        &mut categories,
        CleanupCategoryKind::RecycleBin,
        bytes,
        file_count,
    );

    DriveCleanupScan {
        drive,
        categories,
        scanned_at: Instant::now(),
    }
}

/// Cleans the requested categories on one drive, aggregating the freed/skipped totals.
///
/// Categories that live on another drive are ignored so a scan of one drive never deletes
/// files belonging to another.
pub fn clean_drive_categories(letter: char, kinds: &[CleanupCategoryKind]) -> CleanupResult {
    if !letter.is_ascii_alphabetic() {
        return CleanupResult::default();
    }
    let drive = letter.to_ascii_uppercase();
    let mut total = CleanupResult::default();
    for kind in kinds {
        let partial = clean_one_category(drive, *kind);
        total.freed_bytes = total.freed_bytes.saturating_add(partial.freed_bytes);
        total.skipped_files = total.skipped_files.saturating_add(partial.skipped_files);
    }
    total
}

fn clean_one_category(drive: char, kind: CleanupCategoryKind) -> CleanupResult {
    match kind {
        CleanupCategoryKind::TempFiles => {
            let temp = std::env::temp_dir();
            if temp_root_on_drive(&temp, drive) {
                clean_dir_matching(&temp, MAX_SCAN_DEPTH, |_| true, true)
            } else {
                CleanupResult::default()
            }
        }
        CleanupCategoryKind::ThumbnailCache => {
            if let Some(dir) = explorer_cache_dir()
                && category_root_on_drive(&dir, drive)
            {
                clean_dir_matching(&dir, 1, is_thumbnail_cache_file, false)
            } else {
                CleanupResult::default()
            }
        }
        CleanupCategoryKind::CrashDumps => {
            if let Some(dir) = crash_dumps_dir()
                && category_root_on_drive(&dir, drive)
            {
                clean_dir_matching(&dir, MAX_SCAN_DEPTH, |_| true, false)
            } else {
                CleanupResult::default()
            }
        }
        CleanupCategoryKind::RecycleBin => {
            let before = query_drive_recycle_bin_bytes(drive).0;
            let root: Vec<u16> = format!("{drive}:\\")
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `root` is a live NUL-terminated UTF-16 drive root; the flags suppress all
            // confirmation, progress and sound UI shown by the shell.
            let _ = unsafe {
                SHEmptyRecycleBinW(
                    std::ptr::null_mut(),
                    root.as_ptr(),
                    SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
                )
            };
            let after = query_drive_recycle_bin_bytes(drive).0;
            CleanupResult {
                freed_bytes: before.saturating_sub(after),
                skipped_files: 0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

    /// Isolated directory under the system temp dir, removed on drop.
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn create(tag: &str) -> std::io::Result<Self> {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let mut path = std::env::temp_dir();
            path.push(format!(
                "opentaskbar-cleanup-{tag}-{}-{seq}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path)?;
            Ok(Self { path })
        }

        fn write(&self, relative: &str, len: usize) -> std::io::Result<PathBuf> {
            let file = self.path.join(relative);
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&file, vec![0u8; len])?;
            Ok(file)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn is_txt(path: &Path) -> bool {
        path.extension() == Some(std::ffi::OsStr::new("txt"))
    }

    /// `alpha.txt` (10 B), `beta.log` (20 B), `sub/gamma.txt` (5 B), `sub/empty/`.
    fn build_sample_tree(dir: &TempDir) -> std::io::Result<()> {
        dir.write("alpha.txt", 10)?;
        dir.write("beta.log", 20)?;
        dir.write("sub/gamma.txt", 5)?;
        std::fs::create_dir_all(dir.path.join("sub").join("empty"))?;
        Ok(())
    }

    #[test]
    fn path_drive_letter_parses_prefixes() {
        assert_eq!(path_drive_letter(Path::new(r"C:\foo\bar")), Some('C'));
        assert_eq!(path_drive_letter(Path::new(r"d:\bar")), Some('D'));
        assert_eq!(path_drive_letter(Path::new(r"\\?\E:\baz")), Some('E'));
        assert_eq!(path_drive_letter(Path::new(r"relative\path")), None);
        assert_eq!(path_drive_letter(Path::new("relative")), None);
    }

    #[test]
    fn category_roots_reject_wrong_drives_and_unsafe_temp_locations() -> std::io::Result<()> {
        let dir = TempDir::create("roots")?;
        let drive = path_drive_letter(&dir.path).expect("local test drive");
        let other = if drive == 'C' { 'D' } else { 'C' };
        let temp = dir.path.join("Temp");
        std::fs::create_dir(&temp)?;
        assert!(temp_root_on_drive(&temp, drive));
        assert!(!temp_root_on_drive(&dir.path, drive));
        assert!(!category_root_on_drive(&temp, other));
        assert!(!category_root_on_drive(
            &temp.join("..").join("Temp"),
            drive
        ));
        assert!(!category_root_on_drive(Path::new(r"C:\"), 'C'));
        assert!(!category_root_on_drive(Path::new(r"C:Temp"), 'C'));
        Ok(())
    }

    #[test]
    fn scan_dir_matching_totals_and_filter() -> std::io::Result<()> {
        let dir = TempDir::create("scan")?;
        build_sample_tree(&dir)?;

        let (all_bytes, all_files) = scan_dir_matching(&dir.path, MAX_SCAN_DEPTH, |_| true);
        assert_eq!(all_bytes, 35);
        assert_eq!(all_files, 3);

        let (txt_bytes, txt_files) = scan_dir_matching(&dir.path, MAX_SCAN_DEPTH, is_txt);
        assert_eq!(txt_bytes, 15);
        assert_eq!(txt_files, 2);
        Ok(())
    }

    #[test]
    fn clean_dir_matching_removes_matching_files_and_empty_subdirs() -> std::io::Result<()> {
        let dir = TempDir::create("clean")?;
        build_sample_tree(&dir)?;

        let result = clean_dir_matching(&dir.path, MAX_SCAN_DEPTH, is_txt, true);
        assert_eq!(result.freed_bytes, 15);
        assert_eq!(result.skipped_files, 0);

        assert!(!dir.path.join("alpha.txt").exists());
        assert!(!dir.path.join("sub").join("gamma.txt").exists());
        assert!(dir.path.join("beta.log").exists());
        assert!(!dir.path.join("sub").exists());
        Ok(())
    }

    #[test]
    fn invalid_drive_letters_return_empty_results() {
        let scan_exclaim = scan_drive_cleanup('!');
        assert_eq!(scan_exclaim.categories.len(), 0);
        let scan_digit = scan_drive_cleanup('1');
        assert_eq!(scan_digit.categories.len(), 0);

        assert_eq!(
            clean_drive_categories('!', &[CleanupCategoryKind::TempFiles]),
            CleanupResult::default()
        );
        assert_eq!(
            clean_drive_categories('1', &[CleanupCategoryKind::RecycleBin]),
            CleanupResult::default()
        );
    }
}
