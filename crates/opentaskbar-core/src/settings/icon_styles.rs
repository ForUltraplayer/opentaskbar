//! App icon appearance styles and per-app overrides.
//!
//! `IconStyle::Original` preserves the exact icon provided by the app. Per-app
//! overrides in [`DockSettings::app_icon_styles`] may also store
//! [`IconStyle::Original`] explicitly so a single app stays untouched on a
//! styled dock.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::settings::{DockSettings, ordinal_ignore_case_key};

/// Maximum number of per-app icon look overrides retained in settings.
pub const MAX_APP_ICON_STYLES: usize = 256;

/// Visual treatment baked onto dock app icons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IconStyle {
    /// The icon exactly as the app provides it.
    #[default]
    #[serde(alias = "original", alias = "default")]
    Original,
    /// Shades of gray matched to the dock tone.
    #[serde(alias = "monochrome")]
    Monochrome,
    /// Matte, milky tile with the icon's colors behind it.
    #[serde(alias = "frosted-glass", alias = "frosted_glass")]
    FrostedGlass,
    /// Clear lens with bright, bending edges.
    #[serde(alias = "liquid-glass", alias = "liquid_glass")]
    LiquidGlass,
    /// Glowing outlines in the icon's own color.
    #[serde(alias = "neon")]
    Neon,
    /// Every icon framed in a full circle.
    #[serde(alias = "round")]
    Round,
    /// Every icon on a soft tile with smooth corners.
    #[serde(alias = "squircle")]
    Squircle,
    /// Outline drawing with one line weight.
    #[serde(alias = "minimal-line", alias = "minimal_line")]
    MinimalLine,
    /// Unrecognised value written by another build; behaves as [`Self::Original`].
    #[serde(other)]
    Unknown,
}

impl IconStyle {
    /// Ordered user-selectable icon looks shown in settings and menus.
    pub const ALL: [Self; 8] = [
        Self::Original,
        Self::Monochrome,
        Self::FrostedGlass,
        Self::LiquidGlass,
        Self::Neon,
        Self::Round,
        Self::Squircle,
        Self::MinimalLine,
    ];

    /// Resolves [`Self::Unknown`] to [`Self::Original`].
    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Original,
            other => other,
        }
    }

    /// Locale key for the look's short display name.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "IconStyleOriginal",
            Self::Monochrome => "IconStyleMonochrome",
            Self::FrostedGlass => "IconStyleFrostedGlass",
            Self::LiquidGlass => "IconStyleLiquidGlass",
            Self::Neon => "IconStyleNeon",
            Self::Round => "IconStyleRound",
            Self::Squircle => "IconStyleSquircle",
            Self::MinimalLine => "IconStyleMinimalLine",
        }
    }

    /// Locale key for the look's concise description.
    #[must_use]
    pub const fn desc_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "IconStyleOriginalDescription",
            Self::Monochrome => "IconStyleMonochromeDescription",
            Self::FrostedGlass => "IconStyleFrostedGlassDescription",
            Self::LiquidGlass => "IconStyleLiquidGlassDescription",
            Self::Neon => "IconStyleNeonDescription",
            Self::Round => "IconStyleRoundDescription",
            Self::Squircle => "IconStyleSquircleDescription",
            Self::MinimalLine => "IconStyleMinimalLineDescription",
        }
    }
}

/// Per-app icon look override stored in [`DockSettings::app_icon_styles`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AppIconStyle {
    /// Launch spec identifying the app (matched case-insensitively).
    pub app: String,
    /// Look override for this app (`Original` is kept as an explicit opt-out).
    pub style: IconStyle,
}

/// Trims app specs, drops blank entries, deduplicates case-insensitively
/// (first entry wins), preserves [`IconStyle::Unknown`], and caps the list at
/// [`MAX_APP_ICON_STYLES`].
pub(super) fn normalize_app_icon_styles(styles: &mut Vec<AppIconStyle>) {
    let mut seen = BTreeSet::new();
    let mut normalized = Vec::with_capacity(styles.len().min(MAX_APP_ICON_STYLES));
    for entry in std::mem::take(styles) {
        if normalized.len() >= MAX_APP_ICON_STYLES {
            break;
        }
        let trimmed = entry.app.trim();
        if !trimmed.is_empty() && seen.insert(ordinal_ignore_case_key(trimmed)) {
            normalized.push(AppIconStyle {
                app: trimmed.to_owned(),
                style: entry.style,
            });
        }
    }
    *styles = normalized;
}

impl DockSettings {
    /// Returns the stored icon look override for `app`, matched case-insensitively.
    #[must_use]
    pub fn app_icon_style(&self, app: &str) -> Option<IconStyle> {
        let trimmed = app.trim();
        if trimmed.is_empty() {
            return None;
        }
        let key = ordinal_ignore_case_key(trimmed);
        self.app_icon_styles
            .iter()
            .find(|entry| ordinal_ignore_case_key(entry.app.trim()) == key)
            .map(|entry| entry.style)
    }

    /// Sets or replaces the icon look override for `app`.
    ///
    /// Returns `true` when the list changed. Refuses blank specs and refuses to
    /// add a new entry once [`MAX_APP_ICON_STYLES`] is reached.
    pub fn set_app_icon_style(&mut self, app: &str, style: IconStyle) -> bool {
        let trimmed = app.trim();
        if trimmed.is_empty() {
            return false;
        }
        let key = ordinal_ignore_case_key(trimmed);
        if let Some(existing) = self
            .app_icon_styles
            .iter_mut()
            .find(|entry| ordinal_ignore_case_key(entry.app.trim()) == key)
        {
            if existing.style == style {
                return false;
            }
            existing.style = style;
            return true;
        }
        if self.app_icon_styles.len() >= MAX_APP_ICON_STYLES {
            return false;
        }
        self.app_icon_styles.push(AppIconStyle {
            app: trimmed.to_owned(),
            style,
        });
        true
    }

    /// Removes the per-app icon look override for `app`, returning `true` if one existed.
    pub fn reset_app_icon_style(&mut self, app: &str) -> bool {
        let trimmed = app.trim();
        if trimmed.is_empty() {
            return false;
        }
        let key = ordinal_ignore_case_key(trimmed);
        let before = self.app_icon_styles.len();
        self.app_icon_styles
            .retain(|entry| ordinal_ignore_case_key(entry.app.trim()) != key);
        self.app_icon_styles.len() != before
    }
}

#[cfg(test)]
#[path = "../../tests/unit/icon_style_tests.rs"]
mod tests;
