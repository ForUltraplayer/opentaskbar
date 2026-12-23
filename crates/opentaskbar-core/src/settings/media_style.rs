//! Visual style and title-width preferences for the Media taskbar widget.
//!
//! Stored in `DockSettings::extra` so legacy JSON files without these keys
//! transparently deserialize to `MediaChipStyle::Original` and
//! `MediaTitleWidth::Standard`, preserving existing layout and controls.

use super::DockSettings;

/// Visual layout style for the dock Media widget chip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MediaChipStyle {
    /// Existing upstream Media chip with cover art, title/artist, seekable
    /// bottom timeline row, and 3 transport controls.
    #[default]
    Original,
    /// Album cover, 2-line title/artist, and 3 transport controls.
    CoverControls,
    /// Mini cover, paused indicator dot, and 3 compact transport controls.
    CompactControls,
    /// Generous single-line title + artist strip with a single Play/Pause button.
    WideTitle,
    /// Cover, title, elapsed/duration time, Play/Pause, and a static bottom progress strip.
    ProgressStrip,
    /// Circular cover inside a static progress ring, title/artist, and Play/Pause + Next.
    CoverRing,
    /// Progress-filled ambient capsule with cover, title, elapsed + percent, and 3 controls.
    AmbientCapsule,
}

impl MediaChipStyle {
    pub const ALL: [Self; 7] = [
        Self::Original,
        Self::CoverControls,
        Self::CompactControls,
        Self::WideTitle,
        Self::ProgressStrip,
        Self::CoverRing,
        Self::AmbientCapsule,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::CoverControls => "cover-controls",
            Self::CompactControls => "compact-controls",
            Self::WideTitle => "wide-title",
            Self::ProgressStrip => "progress-strip",
            Self::CoverRing => "cover-ring",
            Self::AmbientCapsule => "ambient-capsule",
        }
    }

    #[must_use]
    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cover-controls" | "cover_controls" => Self::CoverControls,
            "compact-controls" | "compact_controls" => Self::CompactControls,
            "wide-title" | "wide_title" => Self::WideTitle,
            "progress-strip" | "progress_strip" => Self::ProgressStrip,
            "cover-ring" | "cover_ring" => Self::CoverRing,
            "ambient-capsule" | "ambient_capsule" => Self::AmbientCapsule,
            _ => Self::Original,
        }
    }

    #[must_use]
    pub const fn title_locale_key(self) -> &'static str {
        match self {
            Self::Original => "MediaStyleOriginal",
            Self::CoverControls => "MediaStyleCoverControls",
            Self::CompactControls => "MediaStyleCompactControls",
            Self::WideTitle => "MediaStyleWideTitle",
            Self::ProgressStrip => "MediaStyleProgressStrip",
            Self::CoverRing => "MediaStyleCoverRing",
            Self::AmbientCapsule => "MediaStyleAmbientCapsule",
        }
    }

    #[must_use]
    pub const fn description_locale_key(self) -> &'static str {
        match self {
            Self::Original => "MediaStyleOriginalDescription",
            Self::CoverControls => "MediaStyleCoverControlsDescription",
            Self::CompactControls => "MediaStyleCompactControlsDescription",
            Self::WideTitle => "MediaStyleWideTitleDescription",
            Self::ProgressStrip => "MediaStyleProgressStripDescription",
            Self::CoverRing => "MediaStyleCoverRingDescription",
            Self::AmbientCapsule => "MediaStyleAmbientCapsuleDescription",
        }
    }
}

/// Maximum text-column width preset for Media widget styles that display track titles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MediaTitleWidth {
    Narrow,
    #[default]
    Standard,
    Wide,
}

impl MediaTitleWidth {
    pub const ALL: [Self; 3] = [Self::Narrow, Self::Standard, Self::Wide];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Narrow => "narrow",
            Self::Standard => "standard",
            Self::Wide => "wide",
        }
    }

    #[must_use]
    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "narrow" => Self::Narrow,
            "wide" => Self::Wide,
            _ => Self::Standard,
        }
    }

    #[must_use]
    pub const fn max_width_dips(self) -> f32 {
        match self {
            Self::Narrow => 112.0,
            Self::Standard => 156.0,
            Self::Wide => 216.0,
        }
    }

    #[must_use]
    pub const fn locale_key(self) -> &'static str {
        match self {
            Self::Narrow => "MediaTitleWidthNarrow",
            Self::Standard => "MediaTitleWidthStandard",
            Self::Wide => "MediaTitleWidthWide",
        }
    }
}

impl DockSettings {
    pub const MEDIA_CHIP_STYLE_SETTING: &'static str = "MediaChipStyle";
    pub const MEDIA_TITLE_WIDTH_SETTING: &'static str = "MediaTitleWidth";

    #[must_use]
    pub fn media_chip_style(&self) -> MediaChipStyle {
        self.extra
            .get(Self::MEDIA_CHIP_STYLE_SETTING)
            .and_then(serde_json::Value::as_str)
            .map_or(MediaChipStyle::Original, MediaChipStyle::from_raw)
    }

    pub fn set_media_chip_style(&mut self, style: MediaChipStyle) {
        self.extra.insert(
            Self::MEDIA_CHIP_STYLE_SETTING.to_owned(),
            serde_json::json!(style.as_str()),
        );
    }

    #[must_use]
    pub fn media_title_width(&self) -> MediaTitleWidth {
        self.extra
            .get(Self::MEDIA_TITLE_WIDTH_SETTING)
            .and_then(serde_json::Value::as_str)
            .map_or(MediaTitleWidth::Standard, MediaTitleWidth::from_raw)
    }

    pub fn set_media_title_width(&mut self, width: MediaTitleWidth) {
        self.extra.insert(
            Self::MEDIA_TITLE_WIDTH_SETTING.to_owned(),
            serde_json::json!(width.as_str()),
        );
    }

    pub fn reset_media_style_settings(&mut self) {
        self.extra.remove(Self::MEDIA_CHIP_STYLE_SETTING);
        self.extra.remove(Self::MEDIA_TITLE_WIDTH_SETTING);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_json_without_media_style_keys_uses_original_defaults() {
        let legacy: DockSettings = serde_json::from_str("{}").expect("empty legacy JSON");
        assert_eq!(legacy.media_chip_style(), MediaChipStyle::Original);
        assert_eq!(legacy.media_title_width(), MediaTitleWidth::Standard);
        assert_eq!(legacy.media_title_width().max_width_dips(), 156.0);
    }

    #[test]
    fn corrupt_or_unknown_media_style_values_fall_back_safely() {
        let corrupt: DockSettings =
            serde_json::from_str(r#"{"MediaChipStyle":"does-not-exist","MediaTitleWidth":42}"#)
                .expect("corrupt JSON");
        assert_eq!(corrupt.media_chip_style(), MediaChipStyle::Original);
        assert_eq!(corrupt.media_title_width(), MediaTitleWidth::Standard);

        let wrong_type: DockSettings =
            serde_json::from_str(r#"{"MediaChipStyle":true,"MediaTitleWidth":"huge"}"#)
                .expect("wrong type JSON");
        assert_eq!(wrong_type.media_chip_style(), MediaChipStyle::Original);
        assert_eq!(wrong_type.media_title_width(), MediaTitleWidth::Standard);
    }

    #[test]
    fn all_media_styles_and_title_widths_round_trip_and_reset() {
        for style in MediaChipStyle::ALL {
            for width in MediaTitleWidth::ALL {
                let mut settings = DockSettings::default();
                settings.set_media_chip_style(style);
                settings.set_media_title_width(width);
                let json = serde_json::to_string(&settings).expect("serialize");
                let loaded: DockSettings = serde_json::from_str(&json).expect("deserialize");
                assert_eq!(loaded.media_chip_style(), style);
                assert_eq!(loaded.media_title_width(), width);

                let mut resettable = loaded;
                resettable.reset_media_style_settings();
                assert_eq!(resettable.media_chip_style(), MediaChipStyle::Original);
                assert_eq!(resettable.media_title_width(), MediaTitleWidth::Standard);
                assert!(
                    !resettable
                        .extra
                        .contains_key(DockSettings::MEDIA_CHIP_STYLE_SETTING)
                );
                assert!(
                    !resettable
                        .extra
                        .contains_key(DockSettings::MEDIA_TITLE_WIDTH_SETTING)
                );
            }
        }
    }
}
