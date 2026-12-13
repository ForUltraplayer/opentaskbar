#![allow(unused_imports)]
use crate::ui::settings::*;

#[derive(Clone)]
pub struct ThemeCardSpec {
    pub(crate) id: Option<String>,
    pub(crate) title: String,
    pub(crate) is_built_in: bool,
    pub(crate) swatches: ThemePreviewSwatches,
}

// Modularized facade: implementation lives in the sibling `mod` files below.
mod accent;
mod animations;
mod brush_picker;
mod cards;
mod page;
mod presets;
mod preview;
mod studio;

pub use self::accent::*;
pub use self::animations::*;
pub use self::brush_picker::*;
pub use self::cards::*;
pub use self::page::*;
pub use self::presets::*;
pub use self::preview::*;
pub use self::studio::*;
