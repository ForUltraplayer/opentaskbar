use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use image::ImageEncoder;
use opentaskbar_core::local_widget_data::{
    ClipboardEntryContent, MAX_CLIPBOARD_IMAGE_BASE64_CHARS, MAX_CLIPBOARD_TEXT_CHARS,
};
use std::mem::size_of;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{HANDLE, HWND};
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardOwner, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

use crate::dock::DockState;

pub use opentaskbar_platform::clipboard_history::{
    MAX_DIB_BYTES, MAX_IMAGE_SIDE, clipboard_payload, content_format, decode_bounded_png,
    png_to_dib_v5, write_clipboard_entry, write_i32, write_u16, write_u32,
};

pub(crate) const WM_CLIPBOARDUPDATE: u32 = 0x031D;
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_DIBV5: u32 = 17;

#[derive(Clone, Copy)]
struct ProtectedClipboardFormats {
    exclude_monitor_processing: u32,
    include_in_history: u32,
    viewer_ignore: u32,
}

static PROTECTED_FORMATS: OnceLock<Option<ProtectedClipboardFormats>> = OnceLock::new();

impl DockState {
    pub(crate) fn sync_clipboard_history_listener(&mut self) {
        // Clipboard history is process-wide: the main dock owns it even when the
        // user placed that dock on a non-primary display.
        let should_listen = self.settings.clipboard_history_enabled() && !self.is_secondary;
        self.set_clipboard_history_listener(should_listen);
    }

    pub(crate) fn set_clipboard_history_listener(&mut self, enabled: bool) {
        if self.clipboard_history_listener_registered == enabled {
            return;
        }
        // SAFETY: registration is scoped to the live main dock HWND and is removed
        // before that window is destroyed. Only one main dock window exists.
        let registered = unsafe {
            if enabled {
                AddClipboardFormatListener(self.hwnd as HWND) != 0
            } else {
                RemoveClipboardFormatListener(self.hwnd as HWND) != 0
            }
        };
        if registered {
            self.clipboard_history_listener_registered = enabled;
            if !enabled
                && !self.settings.is_widget_enabled("quicknotes")
                && !self.settings.is_widget_enabled("todo")
                && !self.settings.is_widget_enabled("filedrop")
                && let Ok(mut store) = self.widget_runtime.local_widget_store.lock()
            {
                store.unload();
            }
        } else {
            opentaskbar_core::log::warn("Could not update the local Clipboard History listener.");
        }
    }

    pub(crate) fn capture_clipboard_history(&mut self) -> bool {
        if !self.settings.clipboard_history_enabled() || !self.clipboard_history_listener_registered
        {
            return false;
        }
        let excluded_apps = self.settings.clipboard_excluded_apps();
        let Some((content, source_app)) = capture_clipboard(self.hwnd as HWND, &excluded_apps)
        else {
            return false;
        };
        let now = current_unix_millis();
        let result = self
            .widget_runtime
            .local_widget_store
            .lock()
            .map_err(|_| std::io::Error::other("local widget store is unavailable"))
            .and_then(|mut store| {
                store.transact(|data| {
                    data.prune_clipboard_history(now, self.settings.clipboard_retention_days());
                    data.add_clipboard_entry(
                        content,
                        source_app,
                        now,
                        self.settings.clipboard_max_items(),
                    )
                })
            });
        if result.is_err() {
            return false;
        }
        self.refresh_widgets();
        self.update_visuals();
        true
    }
}

fn source_app_excluded(source_app: Option<&str>, excluded_apps: &[String]) -> bool {
    !excluded_apps.is_empty()
        && source_app.is_none_or(|source| {
            excluded_apps
                .iter()
                .any(|excluded| excluded.eq_ignore_ascii_case(source))
        })
}

fn capture_clipboard(
    owner: HWND,
    excluded_apps: &[String],
) -> Option<(ClipboardEntryContent, Option<String>)> {
    // SAFETY: the owner HWND is live on the dock thread. CloseClipboard is called
    // below before any data is persisted or another window operation runs.
    if unsafe { OpenClipboard(owner) } == 0 {
        return None;
    }
    let _guard = ClipboardGuard;
    // Read the clipboard owner only after opening the clipboard so the exclusion
    // check matches the same contents we are about to read.
    let source_path = crate::dock::exe_path_from_hwnd(unsafe { GetClipboardOwner() });
    let source_app = std::path::Path::new(&source_path)
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned);
    if source_app_excluded(source_app.as_deref(), excluded_apps) {
        return None;
    }
    let formats = (*PROTECTED_FORMATS.get_or_init(register_protected_formats))?;
    // SAFETY: the clipboard is open and these IDs were registered by this process.
    if unsafe { IsClipboardFormatAvailable(formats.exclude_monitor_processing) } != 0
        || (formats.viewer_ignore != 0
            && unsafe { IsClipboardFormatAvailable(formats.viewer_ignore) } != 0)
    {
        return None;
    }
    // SAFETY: this registered marker is a clipboard-owned HGLOBAL DWORD.
    if unsafe { IsClipboardFormatAvailable(formats.include_in_history) } != 0 {
        let marker = unsafe { GetClipboardData(formats.include_in_history) };
        let value = read_global_dword(marker)?;
        if value == 0 {
            return None;
        }
    }
    // Prefer plain Unicode text when an app exposes text and rich formats together.
    if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } != 0
        && let Some(text) = read_clipboard_text()
    {
        return Some((ClipboardEntryContent::Text(text), source_app));
    }
    for format in [CF_DIBV5, CF_DIB] {
        if unsafe { IsClipboardFormatAvailable(format) } != 0
            && let Some(encoded) = read_clipboard_image(format)
        {
            return Some((ClipboardEntryContent::PngBase64(encoded), source_app));
        }
    }
    None
}

struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: this guard is created only after OpenClipboard succeeds.
        unsafe { CloseClipboard() };
    }
}

fn register_protected_formats() -> Option<ProtectedClipboardFormats> {
    let exclude_monitor_processing =
        register_format("ExcludeClipboardContentFromMonitorProcessing");
    let include_in_history = register_format("CanIncludeInClipboardHistory");
    let viewer_ignore = register_format("Clipboard Viewer Ignore");
    (exclude_monitor_processing != 0 && include_in_history != 0).then_some(
        ProtectedClipboardFormats {
            exclude_monitor_processing,
            include_in_history,
            viewer_ignore,
        },
    )
}

fn register_format(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: the buffer is null-terminated and lives for this call.
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}

fn read_global_dword(memory: HANDLE) -> Option<u32> {
    if memory.is_null() || unsafe { GlobalSize(memory) } < size_of::<u32>() {
        return None;
    }
    // SAFETY: `memory` belongs to the open clipboard and GlobalSize proved at
    // least four readable bytes are available.
    let pointer = unsafe { GlobalLock(memory) };
    if pointer.is_null() {
        return None;
    }
    let value = (|| {
        // SAFETY: GlobalSize proved four bytes are available from this locked block.
        let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size_of::<u32>()) };
        Some(u32::from_ne_bytes(bytes.try_into().ok()?))
    })();
    // SAFETY: this function acquired exactly one lock on `memory` above.
    unsafe { GlobalUnlock(memory) };
    value
}

fn read_clipboard_text() -> Option<String> {
    let memory = unsafe { GetClipboardData(CF_UNICODETEXT) };
    if memory.is_null() {
        return None;
    }
    let size = unsafe { GlobalSize(memory) };
    if !(2..=(MAX_CLIPBOARD_TEXT_CHARS + 1) * 2).contains(&size) {
        return None;
    }
    // SAFETY: the clipboard is open, and the handle was returned for CF_UNICODETEXT.
    let pointer = unsafe { GlobalLock(memory) };
    if pointer.is_null() {
        return None;
    }
    let text = (|| {
        // SAFETY: GlobalSize proved the locked block contains `size / 2` UTF-16 units.
        let units = unsafe { std::slice::from_raw_parts(pointer.cast::<u16>(), size / 2) };
        let end = units.iter().position(|unit| *unit == 0)?;
        String::from_utf16(&units[..end]).ok()
    })();
    // SAFETY: this function acquired exactly one lock on `memory` above.
    unsafe { GlobalUnlock(memory) };
    valid_clipboard_text(text?)
}

fn valid_clipboard_text(text: String) -> Option<String> {
    (!text.trim().is_empty() && text.chars().count() <= MAX_CLIPBOARD_TEXT_CHARS).then_some(text)
}

fn read_clipboard_image(format: u32) -> Option<String> {
    let memory = unsafe { GetClipboardData(format) };
    if memory.is_null() {
        return None;
    }
    let size = unsafe { GlobalSize(memory) };
    if !(40..=MAX_DIB_BYTES).contains(&size) {
        return None;
    }
    // SAFETY: the clipboard is open, and GlobalSize bounds the DIB allocation.
    let pointer = unsafe { GlobalLock(memory) };
    if pointer.is_null() {
        return None;
    }
    let png = {
        // SAFETY: GlobalSize bounded the locked DIB block to `size` readable bytes.
        let dib = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) };
        dib_to_png(dib)
    };
    // SAFETY: this function acquired exactly one lock on `memory` above.
    unsafe { GlobalUnlock(memory) };
    let png = png?;
    let encoded = BASE64.encode(png);
    (encoded.len() <= MAX_CLIPBOARD_IMAGE_BASE64_CHARS).then_some(encoded)
}

fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    let header_size = read_u32(dib, 0)? as usize;
    if !(40..=dib.len()).contains(&header_size) {
        return None;
    }
    let width = read_i32(dib, 4)?;
    let signed_height = read_i32(dib, 8)?;
    let height = signed_height.checked_abs()?;
    let planes = read_u16(dib, 12)?;
    let bit_count = read_u16(dib, 14)?;
    let compression = read_u32(dib, 16)?;
    if width <= 0
        || height <= 0
        || planes != 1
        || width as u32 > MAX_IMAGE_SIDE
        || height as u32 > MAX_IMAGE_SIDE
        || !matches!(bit_count, 24 | 32)
        || !matches!(compression, 0 | 3 | 6)
        || (bit_count == 24 && compression != 0)
    {
        return None;
    }
    let width = width as usize;
    let height = height as usize;
    let row_bytes = width.checked_mul(usize::from(bit_count / 8))?;
    let stride = row_bytes.checked_add(3)? & !3;
    let pixel_bytes = stride.checked_mul(height)?;
    let pixel_offset = dib_pixel_offset(dib, header_size, compression, bit_count)?;
    if pixel_offset.checked_add(pixel_bytes)? > dib.len() || pixel_bytes > MAX_DIB_BYTES {
        return None;
    }
    let masks = if bit_count == 32 && compression != 0 {
        Some((
            read_u32(dib, 40)?,
            read_u32(dib, 44)?,
            read_u32(dib, 48)?,
            read_u32(dib, 52).unwrap_or(0),
        ))
    } else {
        None
    };
    let output_bytes = width.checked_mul(height)?.checked_mul(4)?;
    if output_bytes > MAX_DIB_BYTES {
        return None;
    }
    let mut rgba = vec![0; output_bytes];
    for y in 0..height {
        let source_y = if signed_height < 0 { y } else { height - 1 - y };
        let row = &dib[pixel_offset + source_y * stride..][..row_bytes];
        for x in 0..width {
            let destination = (y * width + x) * 4;
            if bit_count == 24 {
                let source = x * 3;
                rgba[destination..destination + 4].copy_from_slice(&[
                    row[source + 2],
                    row[source + 1],
                    row[source],
                    255,
                ]);
            } else if let Some((red_mask, green_mask, blue_mask, alpha_mask)) = masks {
                let source = x * 4;
                let pixel = u32::from_le_bytes(row[source..source + 4].try_into().ok()?);
                rgba[destination..destination + 4].copy_from_slice(&[
                    channel_from_mask(pixel, red_mask)?,
                    channel_from_mask(pixel, green_mask)?,
                    channel_from_mask(pixel, blue_mask)?,
                    if alpha_mask == 0 {
                        255
                    } else {
                        channel_from_mask(pixel, alpha_mask)?
                    },
                ]);
            } else {
                let source = x * 4;
                rgba[destination..destination + 4].copy_from_slice(&[
                    row[source + 2],
                    row[source + 1],
                    row[source],
                    255,
                ]);
            }
        }
    }
    let image = image::RgbaImage::from_raw(width as u32, height as u32, rgba)?;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(
            image.as_raw(),
            width as u32,
            height as u32,
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(png)
}

fn dib_pixel_offset(
    dib: &[u8],
    header_size: usize,
    compression: u32,
    bit_count: u16,
) -> Option<usize> {
    if header_size == 40 {
        let masks_bytes = match compression {
            3 => 12,
            6 => 16,
            _ => 0,
        };
        let color_table_bytes = (read_u32(dib, 32)? as usize).checked_mul(4)?;
        header_size
            .checked_add(masks_bytes)?
            .checked_add(color_table_bytes)
    } else if bit_count <= 8 {
        let colors = read_u32(dib, 32)? as usize;
        header_size.checked_add(colors.checked_mul(4)?)
    } else {
        Some(header_size)
    }
}

fn channel_from_mask(pixel: u32, mask: u32) -> Option<u8> {
    if mask == 0 {
        return None;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    let value = (pixel & mask) >> shift;
    Some(((u64::from(value) * 255 + u64::from(max / 2)) / u64::from(max)) as u8)
}

fn read_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        bytes.get(offset..offset + 2)?.try_into().ok()?,
    ))
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn read_i32(bytes: &[u8], offset: usize) -> Option<i32> {
    Some(i32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

fn current_unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            duration.as_millis().min(u128::from(u64::MAX)) as u64
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder, RgbaImage};

    #[test]
    fn clipboard_text_payload_is_null_terminated_utf16() {
        let payload = clipboard_payload(&ClipboardEntryContent::Text("Açık".to_owned()))
            .expect("valid clipboard text should encode");
        let units = payload
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| u16::from_ne_bytes([bytes[0], bytes[1]]))
            .collect::<Vec<_>>();
        assert_eq!(
            String::from_utf16(&units[..units.len() - 1]).expect("encoded UTF-16 should be valid"),
            "Açık"
        );
        assert_eq!(units.last(), Some(&0));
        assert!(clipboard_payload(&ClipboardEntryContent::Text("bad\0text".to_owned())).is_none());
        assert_eq!(
            valid_clipboard_text("  preserved text  \n".to_owned()),
            Some("  preserved text  \n".to_owned())
        );
        assert!(valid_clipboard_text(" \r\n\t".to_owned()).is_none());
    }

    #[test]
    fn clipboard_dib_conversion_preserves_rgb_pixels() {
        let mut dib = vec![0; 44];
        write_u32(&mut dib, 0, 40).expect("header size fits");
        write_i32(&mut dib, 4, 1).expect("width fits");
        write_i32(&mut dib, 8, 1).expect("height fits");
        write_u16(&mut dib, 12, 1).expect("one plane");
        write_u16(&mut dib, 14, 24).expect("24-bit pixels");
        write_u32(&mut dib, 20, 4).expect("pixel size fits");
        dib[40..44].copy_from_slice(&[30, 20, 10, 0]);

        let png = dib_to_png(&dib).expect("valid 24-bit DIB should decode");
        let decoded = image::load_from_memory(&png)
            .expect("DIB output should be a PNG")
            .to_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0, [10, 20, 30, 255]);
    }

    #[test]
    fn clipboard_png_and_v5_dib_round_trip_with_alpha() {
        let source = RgbaImage::from_raw(2, 1, vec![10, 20, 30, 40, 50, 60, 70, 80])
            .expect("two RGBA pixels");
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(source.as_raw(), 2, 1, image::ExtendedColorType::Rgba8)
            .expect("PNG should encode");

        let dib = png_to_dib_v5(&png).expect("bounded PNG should convert to DIBV5");
        let restored = dib_to_png(&dib)
            .and_then(|bytes| image::load_from_memory(&bytes).ok())
            .map(|image| image.to_rgba8())
            .expect("DIBV5 should convert back to PNG");
        assert_eq!(restored, source);
    }

    #[test]
    fn clipboard_dib_parser_rejects_invalid_geometry_and_masks() {
        let mut dib = vec![0; 44];
        write_u32(&mut dib, 0, 40).expect("header size fits");
        write_i32(&mut dib, 4, -1).expect("width fits");
        write_i32(&mut dib, 8, 1).expect("height fits");
        write_u16(&mut dib, 12, 1).expect("one plane");
        write_u16(&mut dib, 14, 24).expect("24-bit pixels");
        write_u32(&mut dib, 20, 4).expect("pixel size fits");
        assert!(dib_to_png(&dib).is_none());

        assert!(
            clipboard_payload(&ClipboardEntryContent::PngBase64(
                BASE64.encode(b"not a png")
            ))
            .is_none()
        );

        let oversized = RgbaImage::from_raw(
            MAX_IMAGE_SIDE + 1,
            1,
            vec![0; ((MAX_IMAGE_SIDE + 1) * 4) as usize],
        )
        .expect("oversized test image has a complete pixel row");
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                oversized.as_raw(),
                MAX_IMAGE_SIDE + 1,
                1,
                image::ExtendedColorType::Rgba8,
            )
            .expect("oversized test image should encode");
        assert!(decode_bounded_png(&png).is_none());
    }

    #[test]
    fn source_app_excluded_matches_case_insensitively_and_rejects_unknown() {
        let excluded = vec!["KeePass.exe".to_owned()];
        assert!(source_app_excluded(Some("keepass.exe"), &excluded));
        assert!(source_app_excluded(None, &excluded));
        assert!(!source_app_excluded(Some("notepad.exe"), &excluded));
        assert!(!source_app_excluded(None, &[]));
    }
}
