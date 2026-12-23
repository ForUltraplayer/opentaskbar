//! Shared sizing, layout geometry, and hit-testing for the Media widget styles.
//!
//! Keeps dock width calculation, Direct2D painting, hover highlights, and
//! direct click command dispatch driven by one authoritative geometry model.

use opentaskbar_core::settings::{MediaChipStyle, MediaTitleWidth};

/// Transport action triggered by clicking a Media chip button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaButtonAction {
    Prev,
    PlayPause,
    Next,
}

/// Rectangular button slot in chip-relative DIP coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaButtonSlot {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub sub_index: u8,
    pub action: MediaButtonAction,
    pub is_primary: bool,
}

impl MediaButtonSlot {
    #[must_use]
    pub fn contains_x(self, rel_x: f32) -> bool {
        rel_x >= self.left && rel_x <= self.right
    }
}

/// Computed layout for any of the 6 non-Original Media widget styles.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaStyleLayout {
    pub art_left: f32,
    pub art_top: f32,
    pub art_size: f32,
    pub text_left: f32,
    pub text_right: f32,
    pub paused_dot_center: Option<(f32, f32)>,
    pub buttons: [Option<MediaButtonSlot>; 3],
    pub button_count: usize,
    /// Top Y of the bottom progress strip for `ProgressStrip`, in DIP.
    pub bottom_strip_top: Option<f32>,
}

/// Base chip width in DIP for a Media widget style and title-width preset.
#[must_use]
pub fn media_chip_width_dips(
    style: MediaChipStyle,
    title_width: MediaTitleWidth,
    has_media: bool,
) -> f32 {
    if style == MediaChipStyle::Original {
        return 244.0;
    }
    if !has_media {
        return match style {
            MediaChipStyle::CompactControls => 116.0,
            _ => 188.0,
        };
    }
    let tw = title_width.max_width_dips();
    match style {
        MediaChipStyle::Original => 244.0,
        MediaChipStyle::CoverControls => (118.0 + tw * 0.82).round(),
        MediaChipStyle::CompactControls => 124.0,
        MediaChipStyle::WideTitle => (76.0 + (tw + 48.0).min(260.0)).round(),
        MediaChipStyle::ProgressStrip => (78.0 + tw * 0.88).round(),
        MediaChipStyle::CoverRing => (100.0 + tw * 0.85).round(),
        MediaChipStyle::AmbientCapsule => (116.0 + (tw - 16.0).max(88.0) * 0.88).round(),
    }
}

/// Computes the exact chip-relative DIP geometry for any of the 6 new styles.
#[must_use]
pub fn media_style_layout(
    style: MediaChipStyle,
    width_dips: f32,
    height_dips: f32,
    has_media: bool,
    playing: bool,
) -> MediaStyleLayout {
    let w = width_dips.max(48.0);
    let h = height_dips.max(20.0);
    let bottom_strip_top =
        (style == MediaChipStyle::ProgressStrip && has_media).then_some((h - 2.5).max(h * 0.85));
    let content_h = bottom_strip_top.map_or(h, |top| top.max(16.0));
    let cy = content_h * 0.5;

    let art_left = 7.0_f32;
    let art_size = if style == MediaChipStyle::CoverRing && has_media {
        26.0_f32.min(content_h - 6.0).max(16.0)
    } else {
        24.0_f32.min(content_h - 8.0).max(16.0)
    };
    let art_top = (cy - art_size * 0.5).max(2.0);

    let btn_sz = 22.0_f32.min(content_h - 6.0).max(16.0);
    let btn_gap = 2.0_f32;
    let right_pad = 7.0_f32;
    let btn_top = (cy - btn_sz * 0.5).max(2.0);
    let btn_bottom = btn_top + btn_sz;

    let specs: &[(u8, MediaButtonAction, bool)] = if !has_media {
        &[(1, MediaButtonAction::PlayPause, true)]
    } else {
        match style {
            MediaChipStyle::Original
            | MediaChipStyle::CoverControls
            | MediaChipStyle::CompactControls
            | MediaChipStyle::AmbientCapsule => &[
                (0, MediaButtonAction::Prev, false),
                (1, MediaButtonAction::PlayPause, true),
                (2, MediaButtonAction::Next, false),
            ],
            MediaChipStyle::WideTitle | MediaChipStyle::ProgressStrip => {
                &[(1, MediaButtonAction::PlayPause, true)]
            }
            MediaChipStyle::CoverRing => &[
                (1, MediaButtonAction::PlayPause, true),
                (2, MediaButtonAction::Next, false),
            ],
        }
    };

    let count = specs.len();
    let total_btns_w = btn_sz * (count as f32) + btn_gap * (count.saturating_sub(1) as f32);
    let min_controls_l = art_left + art_size + 6.0;
    let controls_l = (w - right_pad - total_btns_w).max(min_controls_l);

    let mut buttons = [None; 3];
    for (idx, &(sub_index, action, is_primary)) in specs.iter().enumerate() {
        let bx = controls_l + (idx as f32) * (btn_sz + btn_gap);
        buttons[idx] = Some(MediaButtonSlot {
            left: bx,
            top: btn_top,
            right: bx + btn_sz,
            bottom: btn_bottom,
            sub_index,
            action,
            is_primary,
        });
    }

    let text_left = art_left + art_size + 8.0;
    let text_right = (controls_l - 6.0).max(text_left);
    let paused_dot_center = (style == MediaChipStyle::CompactControls && has_media && !playing)
        .then(|| {
            let dot_x = ((art_left + art_size) + controls_l) * 0.5;
            (dot_x, cy)
        });

    MediaStyleLayout {
        art_left,
        art_top,
        art_size,
        text_left,
        text_right,
        paused_dot_center,
        buttons,
        button_count: count,
        bottom_strip_top,
    }
}

/// Hit-tests a chip-relative `rel_x` against the Media chip's transport buttons,
/// returning `(hover_sub_index, action)` when a button is hit.
#[must_use]
pub fn media_hit_button(
    style: MediaChipStyle,
    width_dips: f32,
    height_dips: f32,
    has_media: bool,
    rel_x: f32,
) -> Option<(u8, MediaButtonAction)> {
    if style == MediaChipStyle::Original {
        if !has_media {
            return (rel_x >= (width_dips - 38.0).max(0.0))
                .then_some((2, MediaButtonAction::PlayPause));
        }
        let controls_l = (width_dips - 88.0).max(0.0);
        if rel_x < controls_l {
            return None;
        }
        if rel_x < controls_l + 26.0 {
            return Some((0, MediaButtonAction::Prev));
        }
        if rel_x >= controls_l + 27.0 && rel_x < controls_l + 55.0 {
            return Some((1, MediaButtonAction::PlayPause));
        }
        if rel_x >= controls_l + 56.0 && rel_x < controls_l + 82.0 {
            return Some((2, MediaButtonAction::Next));
        }
        return None;
    }

    let layout = media_style_layout(style, width_dips, height_dips, has_media, true);
    for slot in layout.buttons.into_iter().flatten() {
        if slot.contains_x(rel_x) {
            return Some((slot.sub_index, slot.action));
        }
    }
    None
}

/// Returns whether a chip-relative `rel_x` lands on the album-art session-cycle target.
#[must_use]
pub fn media_art_hit(
    style: MediaChipStyle,
    width_dips: f32,
    height_dips: f32,
    has_media: bool,
    rel_x: f32,
) -> bool {
    if style == MediaChipStyle::Original {
        let art = 28.0_f32.min(height_dips - 8.0).max(20.0);
        return (3.0..=art + 10.0).contains(&rel_x);
    }
    let layout = media_style_layout(style, width_dips, height_dips, has_media, true);
    (3.0..=layout.art_left + layout.art_size + 3.0).contains(&rel_x)
}

/// Only the Original style draws the dedicated interactive bottom timeline seek row.
#[must_use]
pub const fn media_supports_timeline_scrub(style: MediaChipStyle) -> bool {
    matches!(style, MediaChipStyle::Original)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_style_preserves_upstream_width_and_hit_zones() {
        assert_eq!(
            media_chip_width_dips(MediaChipStyle::Original, MediaTitleWidth::Narrow, true),
            244.0
        );
        assert_eq!(
            media_chip_width_dips(MediaChipStyle::Original, MediaTitleWidth::Wide, false),
            244.0
        );
        assert!(media_supports_timeline_scrub(MediaChipStyle::Original));
        assert!(!media_supports_timeline_scrub(
            MediaChipStyle::ProgressStrip
        ));

        assert_eq!(
            media_hit_button(MediaChipStyle::Original, 244.0, 42.0, true, 165.0),
            Some((0, MediaButtonAction::Prev))
        );
        assert_eq!(
            media_hit_button(MediaChipStyle::Original, 244.0, 42.0, true, 195.0),
            Some((1, MediaButtonAction::PlayPause))
        );
        assert_eq!(
            media_hit_button(MediaChipStyle::Original, 244.0, 42.0, true, 224.0),
            Some((2, MediaButtonAction::Next))
        );
        assert_eq!(
            media_hit_button(MediaChipStyle::Original, 244.0, 42.0, false, 225.0),
            Some((2, MediaButtonAction::PlayPause))
        );
    }

    #[test]
    fn all_six_new_styles_keep_non_overlapping_art_text_and_buttons() {
        for style in MediaChipStyle::ALL {
            if style == MediaChipStyle::Original {
                continue;
            }
            for width_preset in MediaTitleWidth::ALL {
                let w = media_chip_width_dips(style, width_preset, true);
                let layout = media_style_layout(style, w, 40.0, true, false);
                assert!(layout.button_count >= 1 && layout.button_count <= 3);
                let first_btn = layout.buttons[0].expect("at least one button");
                assert!(
                    layout.art_left + layout.art_size < first_btn.left,
                    "{style:?} art overlaps first button"
                );
                assert!(
                    layout.text_right <= first_btn.left,
                    "{style:?} text overlaps buttons"
                );
                for slot in layout.buttons.into_iter().flatten() {
                    let mid = (slot.left + slot.right) * 0.5;
                    assert_eq!(
                        media_hit_button(style, w, 40.0, true, mid),
                        Some((slot.sub_index, slot.action)),
                        "{style:?} button hit mismatch"
                    );
                }
                assert!(media_art_hit(style, w, 40.0, true, layout.art_left + 8.0));
                assert!(!media_art_hit(style, w, 40.0, true, first_btn.left + 8.0));
            }
        }
    }

    #[test]
    fn title_width_presets_scale_text_bearing_styles_monotonically() {
        for style in [
            MediaChipStyle::CoverControls,
            MediaChipStyle::WideTitle,
            MediaChipStyle::ProgressStrip,
            MediaChipStyle::CoverRing,
            MediaChipStyle::AmbientCapsule,
        ] {
            let narrow = media_chip_width_dips(style, MediaTitleWidth::Narrow, true);
            let standard = media_chip_width_dips(style, MediaTitleWidth::Standard, true);
            let wide = media_chip_width_dips(style, MediaTitleWidth::Wide, true);
            assert!(narrow < standard && standard < wide, "{style:?}");
        }
        assert_eq!(
            media_chip_width_dips(
                MediaChipStyle::CompactControls,
                MediaTitleWidth::Narrow,
                true
            ),
            media_chip_width_dips(MediaChipStyle::CompactControls, MediaTitleWidth::Wide, true),
        );
    }

    #[test]
    fn idle_state_exposes_play_button_for_every_style() {
        for style in MediaChipStyle::ALL {
            let w = media_chip_width_dips(style, MediaTitleWidth::Standard, false);
            let hit = media_hit_button(style, w, 40.0, false, w - 16.0);
            assert!(
                matches!(hit, Some((_, MediaButtonAction::PlayPause))),
                "{style:?} idle play hit missing: {hit:?}"
            );
        }
    }

    #[test]
    fn visible_buttons_match_real_commands_and_compact_heights() {
        // WideTitle and ProgressStrip expose only PlayPause; clicking left of it never fires Prev.
        for style in [MediaChipStyle::WideTitle, MediaChipStyle::ProgressStrip] {
            let w = media_chip_width_dips(style, MediaTitleWidth::Standard, true);
            let layout = media_style_layout(style, w, 26.0, true, true);
            assert_eq!(layout.button_count, 1);
            let play = layout.buttons[0].expect("play button");
            assert_eq!(play.action, MediaButtonAction::PlayPause);
            assert_eq!(
                media_hit_button(style, w, 26.0, true, (play.left + play.right) * 0.5),
                Some((play.sub_index, MediaButtonAction::PlayPause))
            );
            assert_eq!(
                media_hit_button(style, w, 26.0, true, play.left - 8.0),
                None
            );
        }

        // CoverRing exposes PlayPause + Next (no Prev).
        let w = media_chip_width_dips(MediaChipStyle::CoverRing, MediaTitleWidth::Standard, true);
        let layout = media_style_layout(MediaChipStyle::CoverRing, w, 26.0, true, true);
        assert_eq!(layout.button_count, 2);
        let play = layout.buttons[0].expect("play");
        let next = layout.buttons[1].expect("next");
        assert_eq!(play.action, MediaButtonAction::PlayPause);
        assert_eq!(next.action, MediaButtonAction::Next);
        assert_eq!(
            media_hit_button(
                MediaChipStyle::CoverRing,
                w,
                26.0,
                true,
                (play.left + play.right) * 0.5
            ),
            Some((1, MediaButtonAction::PlayPause))
        );
        assert_eq!(
            media_hit_button(
                MediaChipStyle::CoverRing,
                w,
                26.0,
                true,
                (next.left + next.right) * 0.5
            ),
            Some((2, MediaButtonAction::Next))
        );
        assert_eq!(
            media_hit_button(MediaChipStyle::CoverRing, w, 26.0, true, play.left - 8.0),
            None
        );
    }
}
