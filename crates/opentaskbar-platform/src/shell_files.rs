//! Shell tabanlı dosya işlemleri: Masaüstüne taşıma/kopyalama, Geri Dönüş Kutusu.
//!
//! Başvuru: `Services/Interop/DesktopFileTransfer.cs` ve `RecycleBin.cs`.
//! `SHFileOperationW` kullanıldığı için Explorer'ın Geri Al (Ctrl+Z), ilerleme
//! penceresi ve çakışma yeniden adlandırma davranışları korunur. Tüm çağrılar
//! `hwnd = 0` ile yapılır; böylece arka planda çalışan bir iş parçacığı
//! progress/conflict diyaloğunda kilitlenmez.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
#![allow(clippy::redundant_closure_for_method_calls)]
#![cfg(windows)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Storage::FileSystem::GetFullPathNameW;
use windows_sys::Win32::UI::Shell::{
    CSIDL_DESKTOPDIRECTORY, SHFILEOPSTRUCTW, SHFileOperationW, SHGetFolderPathW,
};

const FO_MOVE: u32 = 0x0001;
const FO_COPY: u32 = 0x0002;
const FOF_RENAMEONCOLLISION: u16 = 0x0008;
const FOF_ALLOWUNDO: u16 = 0x0040;
const FOF_NOCONFIRMMKDIR: u16 = 0x0200;
const ERROR_CANCELLED: i32 = 0x04C7;

/// Kullanıcının gerçek Masaüstü dizini (OneDrive yeniden yönlendirmesi dahil).
fn desktop_directory() -> Option<String> {
    let mut buffer = vec![0u16; 1024];
    // SAFETY: `SHGetFolderPathW` writes at most `buffer.len()` wide chars into our buffer.
    let hr = unsafe {
        SHGetFolderPathW(
            std::ptr::null_mut(),
            CSIDL_DESKTOPDIRECTORY as i32,
            std::ptr::null_mut(),
            0, // SHGFP_TYPE_CURRENT
            buffer.as_mut_ptr(),
        )
    };
    if hr == 0 {
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let path = String::from_utf16_lossy(&buffer[..end]);
        if !path.trim().is_empty() {
            return Some(path);
        }
    }
    // Son çare: profil altındaki varsayılan dizin.
    let home = std::env::var_os("USERPROFILE")?;
    Some(
        Path::new(&home)
            .join("Desktop")
            .to_string_lossy()
            .into_owned(),
    )
}

/// `Path.GetFullPath` + `TrimEndingDirectorySeparator` karşılığı; var olması gerekmez.
fn normalize_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let input: Vec<u16> = trimmed.encode_utf16().chain(Some(0)).collect();
    let mut buffer = vec![0u16; 260];
    loop {
        // SAFETY: `input` is NUL-terminated and `buffer` outlives the call; lpFilePart is optional.
        let needed = unsafe {
            GetFullPathNameW(
                input.as_ptr(),
                buffer.len() as u32,
                buffer.as_mut_ptr(),
                std::ptr::null_mut(),
            )
        };
        if needed == 0 {
            return None;
        }
        if needed as usize <= buffer.len() {
            let mut path = String::from_utf16_lossy(&buffer[..needed as usize]);
            while path.len() > 1 && (path.ends_with('\\') || path.ends_with('/')) {
                let without_separator = &path[..path.len() - 1];
                if is_drive_root(without_separator) {
                    break;
                }
                path = without_separator.to_owned();
            }
            return Some(path);
        }
        buffer.resize(needed as usize + 1, 0);
    }
}

fn root_of(path: &str) -> Option<String> {
    let root = Path::new(path).ancestors().last()?;
    let text = root.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn is_drive_root(path: &str) -> bool {
    let trimmed = path.trim_end_matches(['\\', '/']);
    root_of(trimmed).is_some_and(|root| trimmed.eq_ignore_ascii_case(&root))
}

fn eq_ignore_ascii_case(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// `child`, `parent` ile aynı sürücü/dizin ağacındaysa ve onun altındaysa doğru.
fn is_under(parent: &str, child: &str) -> bool {
    child.len() > parent.len()
        && child
            .as_bytes()
            .get(parent.len())
            .is_some_and(|b| *b == b'\\' || *b == b'/')
        && child[..parent.len()].eq_ignore_ascii_case(parent)
}

fn parent_of(path: &str) -> Option<String> {
    let parent = Path::new(path).parent()?;
    Some(
        parent
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_owned(),
    )
}

/// Sürükle-bırak yollarını Masaüstü aktarımı için filtreler ve normalize eder.
///
/// - Var olmayan, boş, sürücü kökü, tekrar eden yollar atılır.
/// - Masaüstünün kendisi veya bir üst dizini asla içine taşınmaz.
/// - Taşımada Masaüstünün doğrudan çocuğu zaten orada olduğu için atlanır;
///   kopyalamada çakışma adıyla yeni bir kopya oluşması için korunur.
fn filter_transfer_paths(paths: &[String], desktop: &str, copy: bool) -> Vec<String> {
    let Some(normalized_desktop) = normalize_path(desktop) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for candidate in paths {
        let Some(full) = normalize_path(candidate) else {
            continue;
        };
        if !seen.insert(full.to_lowercase()) || is_drive_root(&full) {
            continue;
        }
        if std::fs::metadata(&full).is_err() {
            continue;
        }
        if eq_ignore_ascii_case(&full, &normalized_desktop) || is_under(&full, &normalized_desktop)
        {
            continue;
        }
        if !copy
            && parent_of(&full)
                .is_some_and(|parent| eq_ignore_ascii_case(&parent, &normalized_desktop))
        {
            continue;
        }
        result.push(full);
    }
    result
}

/// SHFileOperationW için çift NUL ile sonlandırılmış UTF-16 tamponu kurar.
fn double_null(values: &[String]) -> Vec<u16> {
    let mut buffer = Vec::new();
    for value in values {
        buffer.extend(value.encode_utf16());
        buffer.push(0);
    }
    buffer.push(0);
    buffer
}

fn run_file_operation(from: &[u16], to: Option<&[u16]>, function: u32, flags: u16) -> (i32, bool) {
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: function,
        pFrom: from.as_ptr(),
        pTo: to.map_or(std::ptr::null(), |buffer| buffer.as_ptr()),
        fFlags: flags,
        ..Default::default()
    };
    // SAFETY: operation buffers outlive this synchronous call; hwnd = 0 avoids cross-thread modality.
    let result = unsafe { SHFileOperationW(&mut operation) };
    (result, operation.fAnyOperationsAborted != 0)
}

/// Dosyaları/klasörleri Explorer üzerinden Masaüstüne taşır veya kopyalar.
///
/// `Ok(())` işlemin tamamlandığı (veya filtre sonrası yapılacak iş kalmadığı)
/// anlamına gelir. Kullanıcı iptal ederse `"cancelled"`, shell hatasında
/// hex hata kodu döner.
pub fn transfer_to_desktop(paths: &[String], copy: bool) -> Result<(), String> {
    let Some(desktop) = desktop_directory() else {
        return Err("ErrorDesktopDropFailed".to_owned());
    };
    let filtered = filter_transfer_paths(paths, &desktop, copy);
    if filtered.is_empty() {
        return Ok(());
    }
    let from = double_null(&filtered);
    let to = double_null(&[desktop]);
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR | FOF_RENAMEONCOLLISION;
    let (result, aborted) = run_file_operation(
        &from,
        Some(&to),
        if copy { FO_COPY } else { FO_MOVE },
        flags,
    );
    if result == 0 && !aborted {
        Ok(())
    } else if aborted || result == ERROR_CANCELLED {
        Err("cancelled".to_owned())
    } else {
        Err(format!("SHFileOperation failed: 0x{result:X}"))
    }
}

#[cfg(test)]
#[path = "../tests/unit/shell_files_tests.rs"]
mod tests;

// ---------------------------------------------------------------------------
// validated shell copy/move/delete with cancellation parity.
// ---------------------------------------------------------------------------

/// Outcome of a shell copy/move/delete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileOperationOutcome {
    Success,
    Cancelled,
    Failed(i32),
}

/// UIOption parity: `AllDialogs` shows progress and error dialogs, `OnlyErrorDialogs` does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UIOption {
    AllDialogs,
    OnlyErrorDialogs,
}

/// True for `\\.\` (device) and `\\?\` (extended NT) paths, which must be rejected.
pub fn is_device_path(path: &str) -> bool {
    let p = path.trim_start_matches('"');
    p.starts_with(r"\\.\")
        || p.starts_with(r"\\?\")
        || p.starts_with("//./")
        || p.starts_with("//?/")
}

/// Validates a source/destination list: no device paths, no empty entries.
pub fn validate_paths(paths: &[String]) -> Result<(), &'static str> {
    if paths.is_empty() {
        return Err("empty");
    }
    for path in paths {
        let path = path.trim();
        if path.is_empty() {
            return Err("empty-entry");
        }
        if is_device_path(path) {
            return Err("device-path");
        }
    }
    Ok(())
}

/// Double-NUL terminator required by `windows_sys::Win32::UI::Shell::SHFILEOPSTRUCTW::pFrom` / `pTo`.
pub fn double_nul(paths: &[String]) -> Vec<u16> {
    let mut out = Vec::new();
    for p in paths {
        out.extend(p.trim().encode_utf16());
        out.push(0);
    }
    out.push(0);
    out
}

/// Classifies a `windows_sys::Win32::UI::Shell::SHFileOperationW` return code and `fAnyOperationsAborted` flag.
pub fn classify_result(hr: i32, aborted: bool) -> FileOperationOutcome {
    // 0x4C = ERROR_CANCELLED; DE_OPCANCELLED is surfaced through `fAnyOperationsAborted`.
    if aborted || hr == 0x4C {
        FileOperationOutcome::Cancelled
    } else if hr == 0 {
        FileOperationOutcome::Success
    } else {
        FileOperationOutcome::Failed(hr)
    }
}

fn shell_operation(
    operation: u32,
    from: &[String],
    to: &[String],
    ui: UIOption,
) -> FileOperationOutcome {
    if let Err(_reason) = validate_paths(from) {
        return FileOperationOutcome::Failed(-1);
    }
    if (operation == FO_COPY || operation == FO_MOVE)
        && let Err(_reason) = validate_paths(to)
    {
        return FileOperationOutcome::Failed(-1);
    }
    let from_w = double_nul(from);
    let to_w = if to.is_empty() {
        Vec::new()
    } else {
        double_nul(to)
    };
    let mut flags = FOF_ALLOWUNDO
        | windows_sys::Win32::UI::Shell::FOF_NOCONFIRMATION as u16
        | windows_sys::Win32::UI::Shell::FOF_NOCONFIRMMKDIR as u16;
    if ui == UIOption::OnlyErrorDialogs {
        // AllDialogs keeps the progress UI; OnlyErrorDialogs suppresses it.
        flags |= windows_sys::Win32::UI::Shell::FOF_SILENT as u16;
    }
    let mut op: windows_sys::Win32::UI::Shell::SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.hwnd = std::ptr::null_mut();
    op.wFunc = operation;
    op.pFrom = from_w.as_ptr();
    op.pTo = if to_w.is_empty() {
        std::ptr::null()
    } else {
        to_w.as_ptr()
    };
    op.fFlags = flags;
    let hr = unsafe { windows_sys::Win32::UI::Shell::SHFileOperationW(&mut op) };
    classify_result(hr, op.fAnyOperationsAborted != 0)
}

pub fn copy_files(from: &[String], to: &[String], ui: UIOption) -> FileOperationOutcome {
    shell_operation(FO_COPY, from, to, ui)
}

pub fn move_files(from: &[String], to: &[String], ui: UIOption) -> FileOperationOutcome {
    shell_operation(FO_MOVE, from, to, ui)
}

/// Resolves a destination folder for a drop, rejecting device paths early.
pub fn resolve_destination(base: &str, name: &str) -> Option<PathBuf> {
    if is_device_path(base) || is_device_path(name) {
        return None;
    }
    let mut path = PathBuf::from(base);
    path.push(Path::new(name).file_name()?);
    Some(path)
}

#[cfg(test)]
#[path = "../tests/unit/shell_files_ws_g_tests.rs"]
mod ws_g_tests;
