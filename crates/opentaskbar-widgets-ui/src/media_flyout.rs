//! Media widget flyout builder (`DockFlyout` presentation adapter over `opentaskbar_widgets::media_ext`).

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;

use opentaskbar_ui::atmosphere::SurfaceAtmosphere;
use opentaskbar_ui::flyout::{BarTone, FlyoutBlock, FlyoutSpec};

use super::media_ambient::AmbientPalette;
use super::media_ext::{AudioAppSession, MediaDetails, format_time, progress_ratio, seek_ratio};

/// Player wash for the current cover: its most vivid dominant color, from the palette the
/// chip's adaptive backdrop already extracts. `None` for a monochrome cover, with nothing
/// playing, or when the media color intensity is turned off.
#[must_use]
pub fn media_cover_atmosphere(
    palette: Option<&AmbientPalette>,
    details: &MediaDetails,
    settings: &DockSettings,
) -> Option<SurfaceAtmosphere> {
    if settings.media_color_intensity() == 0 || details.title.is_empty() {
        return None;
    }
    palette
        .filter(|palette| !palette.is_monochrome)
        .and_then(|palette| {
            palette.colors.into_iter().max_by_key(|&(r, g, b)| {
                let hi = r.max(g).max(b);
                let lo = r.min(g).min(b);
                hi - lo
            })
        })
        .map(|rgb| SurfaceAtmosphere::MediaCover { rgb })
}

/// Full media flyout: cover + tint header, C2 `SeekSlider`, transport controls, vertical volume
/// section and interactive per-app sessions.
pub fn build_media_flyout(
    details: &MediaDetails,
    sessions: &[AudioAppSession],
    _settings: &DockSettings,
) -> FlyoutSpec {
    // Player-style header: large centered cover (music-note placeholder without artwork).
    const COVER_DIPS: f32 = 160.0;
    let mut blocks = Vec::new();
    if !details.title.is_empty() {
        blocks.push(FlyoutBlock::Image {
            glyph: 0xE93C, // MusicNote
            path: details.cover_path.clone(),
            pixels: details.cover_pixels.clone(),
            size_dips: COVER_DIPS,
            centered: true,
        });
    }
    blocks.push(FlyoutBlock::Hero {
        value: if details.title.is_empty() {
            loc::t("MediaNothingPlaying")
        } else {
            details.title.clone()
        },
        caption: if details.title.is_empty() {
            Some(loc::t("MediaStartPlaybackHint"))
        } else if !details.artist.is_empty() {
            Some(details.artist.clone())
        } else if !details.app_name.is_empty() {
            Some(details.app_name.clone())
        } else {
            None
        },
        centered: true,
        large: false,
        right_meta: None,
    });
    if details.timeline_status.is_ready() && details.duration_secs_f64 > 0.0 {
        let ratio = progress_ratio(details.position_secs_f64, details.duration_secs_f64);
        if details.can_seek {
            // C2 FlyoutBlock::SeekSlider + LiveEvent::Seek.
            blocks.push(FlyoutBlock::SeekSlider {
                id: 50,
                label: String::new(),
                position_secs: details.position_secs as u32,
                duration_secs: details.duration_secs as u32,
                ratio,
            });
        } else {
            blocks.push(FlyoutBlock::ProgressBar {
                label: format_time(details.position_secs),
                value_text: format_time(details.duration_secs),
                ratio,
                tone: BarTone::Accent,
            });
        }
        if details.can_seek {
            blocks.push(FlyoutBlock::StatRow {
                label: format_time(details.position_secs),
                value: format_time(details.duration_secs),
            });
        }
    } else if details.timeline_status.is_live() {
        blocks.push(FlyoutBlock::StatRow {
            label: loc::t("MediaLive"),
            value: if details.position_secs > 0 {
                format_time(details.position_secs)
            } else {
                String::new()
            },
        });
    } else if details.duration_secs > 0 {
        // Legacy callers populating only `duration_secs` without `timeline_status`.
        blocks.push(FlyoutBlock::SeekSlider {
            id: 50,
            label: String::new(),
            position_secs: details.position_secs as u32,
            duration_secs: details.duration_secs as u32,
            ratio: seek_ratio(details.position_secs, details.duration_secs),
        });
        blocks.push(FlyoutBlock::StatRow {
            label: format_time(details.position_secs),
            value: format_time(details.duration_secs),
        });
    }
    // Icon transport row as music players draw it: previous, a filled play / pause
    // disc, next.
    blocks.push(FlyoutBlock::TransportBar(vec![
        (1, 0xE892, false),
        (2, if details.playing { 0xE769 } else { 0xE768 }, true),
        (3, 0xE893, false),
    ]));

    // Vertical volume popover (`MediaWidget.VolumeFlyout`), stacked as an AudioSliderSection.
    blocks.push(FlyoutBlock::Separator);
    blocks.push(FlyoutBlock::AudioSliderSection {
        label: loc::t("Volume"),
        device_name: details.app_name.clone(),
        value_text: if details.muted {
            loc::t("AudioMuted")
        } else {
            super::format_percent(details.volume)
        },
        ratio: details.volume as f32 / 100.0,
        muted: details.muted,
        mute_id: 60,
        slider_id: 51,
        icon: None,
        compact: false,
    });

    // Per-app session volumes (reference per-app mixer). Slider/mute ids start at 120 so they never
    // collide with the transport / master volume ids above.
    if !sessions.is_empty() {
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::StatRow {
            label: loc::t("MediaAppVolumes"),
            value: String::new(),
        });
        for (i, session) in sessions.iter().take(6).enumerate() {
            let slot = i as u32;
            let icon = session.exe_path.as_deref().and_then(|exe| {
                opentaskbar_platform::icon_cache::extract_process_icon_cached(exe).map(|raw| {
                    opentaskbar_ui::flyout::FlyoutIcon {
                        width: raw.width,
                        height: raw.height,
                        bgra: raw.pixels.to_vec(),
                    }
                })
            });
            blocks.push(FlyoutBlock::AudioSliderSection {
                label: String::new(),
                device_name: session.app_name.clone(),
                value_text: if session.muted {
                    loc::t("AudioMuted")
                } else {
                    super::format_percent(session.volume)
                },
                ratio: session.volume as f32 / 100.0,
                muted: session.muted,
                mute_id: 120 + slot * 2,
                slider_id: 121 + slot * 2,
                icon,
                compact: true,
            });
        }
        if sessions.len() > 6 {
            blocks.push(FlyoutBlock::Note(format!("+{}", sessions.len() - 6)));
        }
    }
    FlyoutSpec {
        atmosphere: None,
        title: loc::t("DynamicIslandShortMedia"),
        subtitle: None,
        width_dips: 312.0,
        blocks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette(colors: [(u8, u8, u8); 3], is_monochrome: bool) -> AmbientPalette {
        AmbientPalette {
            colors,
            accent: colors[0],
            is_monochrome,
        }
    }

    #[test]
    fn cover_wash_takes_the_most_vivid_cover_color_and_respects_the_intensity() {
        let details = MediaDetails {
            title: "Song".to_owned(),
            ..MediaDetails::default()
        };
        let mut settings = DockSettings::default();
        settings.set_media_color_intensity(60);
        let vivid = palette([(40, 40, 44), (96, 40, 200), (120, 110, 100)], false);
        assert_eq!(
            media_cover_atmosphere(Some(&vivid), &details, &settings),
            Some(SurfaceAtmosphere::MediaCover { rgb: (96, 40, 200) })
        );
        // Monochrome covers, no palette, nothing playing or intensity 0 keep the plain flyout.
        let mono = palette([(30, 30, 30), (90, 90, 90), (200, 200, 200)], true);
        assert_eq!(
            media_cover_atmosphere(Some(&mono), &details, &settings),
            None
        );
        assert_eq!(media_cover_atmosphere(None, &details, &settings), None);
        assert_eq!(
            media_cover_atmosphere(Some(&vivid), &MediaDetails::default(), &settings),
            None
        );
        settings.set_media_color_intensity(0);
        assert_eq!(
            media_cover_atmosphere(Some(&vivid), &details, &settings),
            None
        );
    }
}
