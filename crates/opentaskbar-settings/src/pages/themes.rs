#![allow(unused_imports)]
use crate::*;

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
mod icon_appearance;
mod page;
mod studio;

pub use self::accent::*;
pub use self::animations::*;
pub use self::brush_picker::*;
pub use self::cards::*;
pub use self::page::*;
pub use self::studio::*;

/// Resolves an editor token (or the theme manager override) to RGBA, falling
/// back to the supplied palette colour. Used by the Theme Studio swatches.
pub(crate) fn resolved_theme_token_rgba(key: &str, fallback: (u8, u8, u8)) -> TokenRgba {
    ThemeManager::resolve(key)
        .and_then(|v| opentaskbar_design::theme::token_rgba(&v))
        .unwrap_or_else(|| TokenRgba::from_rgb(fallback.0, fallback.1, fallback.2))
}
