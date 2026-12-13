//! Compatibility shim for the Win32 helpers the flyout/menu/prompt layer
//! calls: monitor enumeration/capture probes from `opentaskbar-platform`'s
//! `monitors` module plus the small query helpers from `win32_helpers`.
//!
//! These used to live in the app crate's `platform::win32` glue module; the
//! shim keeps the call sites unchanged while the canonical definitions stay
//! in `opentaskbar-platform`.

pub use opentaskbar_platform::monitors::*;
pub use opentaskbar_platform::win32_helpers::{
    caret_blink_period, client_area_animations_enabled, dpi_scale, extract_dropped_files,
    extract_dropped_files_bounded, forced_colors_enabled, forced_window_colors, primary_screen_px,
};
