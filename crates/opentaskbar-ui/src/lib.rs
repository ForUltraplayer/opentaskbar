//! Shared native popup layer for OpenTaskBar: the `DockFlyout` window host,
//! popup menus, prompts, text-input helpers, touch gestures, launcher
//! coexistence policy, and the atmosphere scenes/motifs flyouts can carry.
//!
//! Kept free of `gpui` by default (only `text_input::blinking_caret` needs it,
//! behind the `gpui` feature) so the native dock path compiles without the
//! GPUI dependency tree, mirroring `opentaskbar-design`.
#![cfg(windows)]
// Legacy Win32/DirectComposition FFI glue carried over from `opentaskbar-app`;
// new code must satisfy the workspace lints.
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::bool_to_int_with_if)]
#![allow(clippy::borrow_as_ptr, clippy::ref_as_ptr)]
#![allow(clippy::duplicated_attributes)]
// Two `syn` majors come from third-party build/proc-macro dependencies; the
// workspace dependency versions are outside this crate's control.
#![allow(clippy::multiple_crate_versions)]
// Tests exercise failure paths by design: `unwrap`/`expect`/`panic!` keep assertions
// terse, and `let _ = ...` is best-effort cleanup of temp files/directories.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

// Bare `design::` uniform paths in the moved flyout/menu code resolve to the
// design crate through this root alias (same pattern the app used pre-split).
#[allow(unused_imports)]
use opentaskbar_design as design;

pub mod atmosphere;
pub mod atmosphere_motif;
pub mod chip_spec;
pub mod context_menu;
#[cfg(feature = "gpui")]
pub mod drag;
pub mod file_thumbnail;
pub mod flyout;
pub mod host;
pub mod hotkey_capture;
pub mod launcher_compat;
pub mod layout;
pub mod menu;
pub mod motion;
pub mod prompt;
pub mod settings_search;
pub mod text_input;
pub mod touch;
pub mod win32;

pub use host::{ModalStep, modal_loop, next_modal_message, register_popup_class};
