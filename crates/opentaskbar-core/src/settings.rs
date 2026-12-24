//! Persisted settings compatible with OpenTaskbar's `settings.json`.
//!
//! Every `DockSettings` property has either a typed field here or a serde alias that feeds one.
//! Unknown fields (and all reference profile properties that the port does not consume) are preserved in
//! `extra`/`DockProfile::extra` so switching between the reference and Rust builds never drops data.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::hotkey::{HotkeyBinding, HotkeyChoice};
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

// ---- WIP helpers kept from the pre-integration port ----

mod ai_appearances;
mod animation;
mod app_groups;
mod chip_looks;
mod flags;
mod helpers;
mod icon_styles;
mod media_style;
mod model;
mod personalization;
mod schema;
mod validate;
mod weather;
mod widget_appearances;
mod widget_insights;
mod widget_presets;

pub use self::ai_appearances::*;
pub use self::animation::*;
pub use self::app_groups::*;
pub use self::chip_looks::*;
pub use self::flags::*;
pub use self::helpers::*;
pub use self::icon_styles::*;
pub use self::media_style::*;
pub use self::model::*;
pub use self::personalization::*;
pub use self::schema::*;
pub use self::validate::*;
pub use self::weather::*;
pub use self::widget_appearances::*;
pub use self::widget_insights::*;
pub use self::widget_presets::*;

#[cfg(test)]
#[path = "../tests/unit/settings_tests.rs"]
mod tests;
