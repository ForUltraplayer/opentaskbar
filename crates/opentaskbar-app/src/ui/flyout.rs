//! Shim module: the shared `DockFlyout` host now lives in `opentaskbar-ui`;
//! the Dynamic Island card popup host (`island_card`) stays in the app
//! because it drives dock-owned DComposition island surfaces. Both layers
//! are re-exported here so every `crate::ui::flyout::*` path keeps resolving.

pub use opentaskbar_ui::flyout::*;

mod island_card;
pub use island_card::*;
