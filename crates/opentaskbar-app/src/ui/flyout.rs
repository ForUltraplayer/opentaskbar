//! Shim module: the shared `DockFlyout` host lives in `opentaskbar-ui` and is
//! re-exported here so every `crate::ui::flyout::*` path keeps resolving.

pub use opentaskbar_ui::flyout::*;
