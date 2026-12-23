//! Opt-in dock chip appearances for the AI usage widgets other than OpenCode.
//!
//! Providers report three different shapes of data, so each one offers only the
//! layouts its own telemetry can fill (see [`AiWidgetFamily`]). A provider without a
//! stored style keeps [`AiChipAppearance::Original`]: the existing painter and width.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::{DockSettings, canonical_builtin_widget_id};

/// Shape of the usage data an AI provider reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AiWidgetFamily {
    /// 5-hour and weekly quota windows (Claude, Codex).
    DualQuota,
    /// One long billing-cycle quota (Copilot, Cursor).
    CycleQuota,
    /// Prepaid balance with a known allowance, so a remaining share exists
    /// (OpenRouter, Ollama).
    CreditBalance,
    /// Prepaid balance only (DeepSeek, Kimi).
    Balance,
}

impl AiWidgetFamily {
    /// Family of an AI usage widget; `None` for OpenCode, which has its own
    /// appearance settings, and for every other widget.
    #[must_use]
    pub fn for_widget(id: &str) -> Option<Self> {
        match canonical_builtin_widget_id(id)? {
            "AiUsageClaude" | "AiUsageCodex" => Some(Self::DualQuota),
            "AiUsageCopilot" | "AiUsageCursor" => Some(Self::CycleQuota),
            "AiUsageOpenRouter" | "AiUsageOllama" => Some(Self::CreditBalance),
            "AiUsageDeepSeek" | "AiUsageKimi" => Some(Self::Balance),
            _ => None,
        }
    }

    /// Appearances offered in Settings, in display order.
    #[must_use]
    pub const fn appearances(self) -> &'static [AiChipAppearance] {
        use AiChipAppearance as Look;
        match self {
            Self::DualQuota => &[
                Look::Original,
                Look::Focus,
                Look::Rings,
                Look::Columns,
                Look::Capsules,
                Look::Reset,
            ],
            Self::CycleQuota => &[
                Look::Original,
                Look::Rings,
                Look::Gauge,
                Look::Segments,
                Look::Capsules,
                Look::Reset,
            ],
            Self::CreditBalance => &[
                Look::Original,
                Look::Headline,
                Look::Split,
                Look::Badge,
                Look::Rings,
                Look::Segments,
            ],
            Self::Balance => &[Look::Original, Look::Headline, Look::Split, Look::Badge],
        }
    }

    /// Whether the provider can report quota windows with reset times. Ollama reports
    /// either a balance or such windows, depending on the plan.
    #[must_use]
    pub fn reports_reset(id: &str) -> bool {
        match Self::for_widget(id) {
            Some(Self::DualQuota | Self::CycleQuota) => true,
            Some(Self::CreditBalance) => canonical_builtin_widget_id(id) == Some("AiUsageOllama"),
            Some(Self::Balance) | None => false,
        }
    }
}

/// Dock chip visual appearance of an AI usage widget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AiChipAppearance {
    /// Existing layout of the provider.
    #[default]
    Original,
    /// Priority window with a large percentage and one bar.
    Focus,
    /// Nested rings for two windows, or one ring around the logo.
    Rings,
    /// One vertical column per window.
    Columns,
    /// Capsules filled to the quota level.
    Capsules,
    /// Percentage beside a reset countdown pill.
    Reset,
    /// Half dial.
    Gauge,
    /// Ten-step meter.
    Segments,
    /// Balance in large type.
    Headline,
    /// Currency in a tile, large whole amount and small decimals.
    Split,
    /// Provider name with a tinted balance badge.
    Badge,
    /// Unrecognised value written by another build; behaves as [`Self::Original`].
    #[serde(other)]
    Unknown,
}

impl AiChipAppearance {
    #[must_use]
    pub const fn is_original(self) -> bool {
        matches!(self, Self::Original | Self::Unknown)
    }

    /// Localized title and description keys, worded for the data of `family`.
    #[must_use]
    pub const fn text_keys(self, family: AiWidgetFamily) -> (&'static str, &'static str) {
        match self {
            Self::Original | Self::Unknown => ("ClockAppearanceOriginal", "AiStyleOriginalDesc"),
            Self::Focus => ("OpenCodeAppearanceFocus", "OpenCodeAppearanceFocusDesc"),
            Self::Rings if matches!(family, AiWidgetFamily::DualQuota) => {
                ("OpenCodeAppearanceRings", "OpenCodeAppearanceRingsDesc")
            }
            Self::Rings => ("AiStyleLogoRing", "AiStyleLogoRingDesc"),
            Self::Columns => ("OpenCodeAppearanceColumns", "OpenCodeAppearanceColumnsDesc"),
            Self::Capsules => (
                "OpenCodeAppearanceCapsules",
                "OpenCodeAppearanceCapsulesDesc",
            ),
            Self::Reset => ("OpenCodeAppearanceReset", "OpenCodeAppearanceResetDesc"),
            Self::Gauge => ("AiStyleGauge", "AiStyleGaugeDesc"),
            Self::Segments => ("AiStyleSegments", "AiStyleSegmentsDesc"),
            Self::Headline => ("AiStyleHeadline", "AiStyleHeadlineDesc"),
            Self::Split => ("AiStyleSplit", "AiStyleSplitDesc"),
            Self::Badge => ("AiStyleBadge", "AiStyleBadgeDesc"),
        }
    }
}

/// Stored chip preferences of one AI usage widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AiWidgetStyle {
    pub appearance: AiChipAppearance,
    /// Show the time until the quota resets (opt-in quota appearances only).
    pub show_reset: bool,
}

impl Default for AiWidgetStyle {
    fn default() -> Self {
        Self {
            appearance: AiChipAppearance::Original,
            show_reset: true,
        }
    }
}

/// Reads the style map entry by entry, so one malformed style falls back to its
/// default instead of rejecting the whole settings document.
pub(super) fn deserialize_ai_widget_styles<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, AiWidgetStyle>, D::Error>
where
    D: Deserializer<'de>,
{
    let Value::Object(entries) = Value::deserialize(deserializer)? else {
        return Ok(BTreeMap::new());
    };
    Ok(entries
        .into_iter()
        .filter_map(|(id, style)| Some((id, serde_json::from_value(style).ok()?)))
        .collect())
}

impl DockSettings {
    /// Effective chip style of an AI usage widget. An appearance the provider's data
    /// cannot fill resolves to [`AiChipAppearance::Original`].
    #[must_use]
    pub fn ai_widget_style(&self, id: &str) -> AiWidgetStyle {
        let (Some(key), Some(family)) = (
            canonical_builtin_widget_id(id),
            AiWidgetFamily::for_widget(id),
        ) else {
            return AiWidgetStyle::default();
        };
        let mut style = self.ai_widget_styles.get(key).copied().unwrap_or_default();
        if !family.appearances().contains(&style.appearance) {
            style.appearance = AiChipAppearance::Original;
        }
        style
    }

    /// Stores the chip style of an AI usage widget; the default style is not persisted.
    pub fn set_ai_widget_style(&mut self, id: &str, style: AiWidgetStyle) {
        let Some(key) = canonical_builtin_widget_id(id) else {
            return;
        };
        if style == AiWidgetStyle::default() {
            self.ai_widget_styles.remove(key);
        } else if AiWidgetFamily::for_widget(id).is_some() {
            self.ai_widget_styles.insert(key.to_owned(), style);
        }
    }
}
