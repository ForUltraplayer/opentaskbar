//! Pure logic and native sampling behind the opt-in widget extras.
//!
//! Nothing here starts on its own: `opentaskbar-widgets-ui::insights` calls in
//! only while the matching `WidgetInsight` setting is on.

pub mod ai;
pub mod finance;
pub mod focus;
pub mod github;
pub mod network;
pub mod storage;
pub mod system;
pub mod weather;
pub mod wireless;
