//! Reusable UI surfaces: GPUI design system, Settings window, shared DockFlyout, and popup menu.
//! The native popup layer (flyout host, menu, prompt, hotkey capture, text
//! input, modal-loop host primitives) now lives in `opentaskbar-ui`; this
//! module re-exports it alongside the app-local GPUI settings surface so
//! existing `crate::ui::*` paths keep resolving.
// Legacy Win32/DirectComposition/GPUI FFI glue; new unsafe blocks must carry SAFETY comments.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]

pub mod components;
pub mod flyout;
pub mod settings;
pub mod settings_search;

pub use opentaskbar_ui::host::register_popup_class;
pub use opentaskbar_ui::{hotkey_capture, menu, prompt, text_input};
