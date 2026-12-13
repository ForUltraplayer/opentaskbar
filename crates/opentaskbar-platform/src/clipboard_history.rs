//! Clipboard history payload encoding and entry writing (text + PNG/DIBv5).
//!
//! Split out of the dock's clipboard-history listener so widget actions in
//! other crates can write entries without depending on dock internals. The
//! capture/listener side stays in the app.
// Legacy Win32 clipboard FFI glue; new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]

use std::io::Cursor;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use opentaskbar_core::local_widget_data::{
    ClipboardEntryContent, MAX_CLIPBOARD_IMAGE_BASE64_CHARS, MAX_CLIPBOARD_TEXT_CHARS,
};
use windows_sys::Win32::Foundation::{GlobalFree, HWND};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

/// Maximum accepted DIB payload size when writing clipboard images.
pub const MAX_DIB_BYTES: usize = 16 * 1024 * 1024;
/// Maximum accepted clipboard image side length in pixels.
pub const MAX_IMAGE_SIDE: u32 = 2_048;
const CF_UNICODETEXT: u32 = 13;
const CF_DIBV5: u32 = 17;

/// Writes `content` to the clipboard owned by `owner` (any top-level window
/// handle usable with `OpenClipboard`).
///
/// # Safety
/// `owner` must be a live top-level window handle owned by the calling
/// thread (or null for the implicit current owner).
pub unsafe fn write_clipboard_entry(owner: HWND, content: &ClipboardEntryContent) -> bool {
    let Some(payload) = clipboard_payload(content) else {
        return false;
    };
    // SAFETY: the movable global block remains owned here until SetClipboardData succeeds.
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, payload.len()) };
    if memory.is_null() {
        return false;
    }
    // SAFETY: `memory` is a new global block with at least `payload.len()` bytes.
    let destination = unsafe { GlobalLock(memory) };
    if destination.is_null() {
        // SAFETY: ownership has not been transferred to the clipboard.
        unsafe { GlobalFree(memory) };
        return false;
    }
    // SAFETY: the locked allocation is large enough for the complete payload.
    unsafe {
        std::ptr::copy_nonoverlapping(payload.as_ptr(), destination.cast::<u8>(), payload.len());
        let _ = GlobalUnlock(memory);
    }
    // SAFETY: all clipboard calls are paired with CloseClipboard. On successful
    // SetClipboardData, Windows owns `memory`; otherwise this function frees it.
    unsafe {
        if OpenClipboard(owner) == 0 {
            GlobalFree(memory);
            return false;
        }
        let emptied = EmptyClipboard() != 0;
        let transferred = emptied && !SetClipboardData(content_format(content), memory).is_null();
        CloseClipboard();
        if !transferred {
            GlobalFree(memory);
        }
        transferred
    }
}

pub fn content_format(content: &ClipboardEntryContent) -> u32 {
    match content {
        ClipboardEntryContent::Text(_) => CF_UNICODETEXT,
        ClipboardEntryContent::PngBase64(_) => CF_DIBV5,
    }
}

pub fn clipboard_payload(content: &ClipboardEntryContent) -> Option<Vec<u8>> {
    match content {
        ClipboardEntryContent::Text(text) => {
            if text.chars().count() > MAX_CLIPBOARD_TEXT_CHARS || text.contains('\0') {
                return None;
            }
            let mut bytes = Vec::with_capacity((text.encode_utf16().count() + 1) * 2);
            for unit in text.encode_utf16().chain(std::iter::once(0)) {
                bytes.extend_from_slice(&unit.to_ne_bytes());
            }
            Some(bytes)
        }
        ClipboardEntryContent::PngBase64(encoded) => {
            if encoded.len() > MAX_CLIPBOARD_IMAGE_BASE64_CHARS {
                return None;
            }
            let png = BASE64.decode(encoded).ok()?;
            png_to_dib_v5(&png)
        }
    }
}

pub fn png_to_dib_v5(png: &[u8]) -> Option<Vec<u8>> {
    let image = decode_bounded_png(png)?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 || width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
        return None;
    }
    let pixels = image.as_raw();
    let total = 124usize.checked_add(pixels.len())?;
    if total > MAX_DIB_BYTES {
        return None;
    }
    let mut dib = vec![0; total];
    write_u32(&mut dib, 0, 124)?;
    write_i32(&mut dib, 4, i32::try_from(width).ok()?)?;
    write_i32(&mut dib, 8, -i32::try_from(height).ok()?)?;
    write_u16(&mut dib, 12, 1)?;
    write_u16(&mut dib, 14, 32)?;
    write_u32(&mut dib, 16, 3)?;
    write_u32(&mut dib, 20, u32::try_from(pixels.len()).ok()?)?;
    write_u32(&mut dib, 40, 0x00FF_0000)?;
    write_u32(&mut dib, 44, 0x0000_FF00)?;
    write_u32(&mut dib, 48, 0x0000_00FF)?;
    write_u32(&mut dib, 52, 0xFF00_0000)?;
    write_u32(&mut dib, 56, 0x7352_4742)?;
    for (rgba, bgra) in pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dib[124..].as_chunks_mut::<4>().0.iter_mut())
    {
        bgra.copy_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
    }
    Some(dib)
}

pub fn decode_bounded_png(png: &[u8]) -> Option<image::RgbaImage> {
    let reader = image::ImageReader::new(Cursor::new(png))
        .with_guessed_format()
        .ok()?;
    if reader.format() != Some(image::ImageFormat::Png) {
        return None;
    }
    let (width, height) = reader.into_dimensions().ok()?;
    if width == 0 || height == 0 || width > MAX_IMAGE_SIDE || height > MAX_IMAGE_SIDE {
        return None;
    }

    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    limits.max_alloc = u64::try_from(MAX_DIB_BYTES).ok()?.checked_mul(2);
    let mut reader = image::ImageReader::new(Cursor::new(png))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    reader.decode().ok().map(|image| image.to_rgba8())
}

pub fn write_u16(bytes: &mut [u8], offset: usize, value: u16) -> Option<()> {
    bytes
        .get_mut(offset..offset + 2)?
        .copy_from_slice(&value.to_le_bytes());
    Some(())
}

pub fn write_u32(bytes: &mut [u8], offset: usize, value: u32) -> Option<()> {
    bytes
        .get_mut(offset..offset + 4)?
        .copy_from_slice(&value.to_le_bytes());
    Some(())
}

pub fn write_i32(bytes: &mut [u8], offset: usize, value: i32) -> Option<()> {
    bytes
        .get_mut(offset..offset + 4)?
        .copy_from_slice(&value.to_le_bytes());
    Some(())
}
