//! Windows platform interop, app pin discovery, background icon extraction,
//! audio endpoints, notifications, radios, tray hosting, and wireless battery probes.
//!
//! Kept free of `gpui` so Cargo compiles this crate in parallel with the settings
//! UI dependency tree and lets platform unit tests iterate without recompiling
//! `opentaskbar-app`.
#![cfg(windows)]
// must satisfy the workspace lints.
#![allow(clippy::duplicated_attributes)]
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::bool_to_int_with_if)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Two `syn` majors come from third-party build/proc-macro dependencies; the
// workspace dependency versions are outside this crate's control.
#![allow(clippy::multiple_crate_versions)]
// Tests exercise failure paths by design: `unwrap`/`expect`/`panic!` keep assertions
// terse, and `let _ = ...` is best-effort cleanup of temp files/directories.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod app_identity;
pub mod brightness;
pub mod clipboard;
pub mod clipboard_history;
pub mod com;
pub mod command_bridge;
pub mod connectivity;
pub mod core_audio;
pub mod country_city;
pub mod cursor_auth;
pub mod diagnostics;
pub mod explorer_tray;
pub mod file_dialog;
pub mod google_auth;
pub mod http;
pub mod hud_monitor;
pub mod icon_cache;
pub mod icon_style;
pub mod installed_apps;
pub mod jumplist;
pub mod keep_awake;
pub mod live_tray;
pub mod logon_task;
pub mod monitors;
pub mod net_monitor;
pub mod notification_listener;
pub mod outlook_auth;
pub mod pins;
pub mod power_mode;
pub mod privacy_dots;
pub mod quick_network;
pub mod radio;
pub mod render_mode;
pub mod screen_time;
pub mod session_state;
pub mod shell_files;
pub mod shell_shortcuts_ex;
pub mod start_menu_state;
pub mod startup_registration;
pub mod taskbar_overlay;
pub mod taskbar_pin_monitor;
pub mod toast;
pub mod tray_host;
pub mod update;
pub mod update_manifest;
pub mod uri_protocol;
pub mod volume_watch;
pub mod win32_ex;
pub mod win32_helpers;
pub mod wireless_battery;
pub mod wireless_vendors_ext;
