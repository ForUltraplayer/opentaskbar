//! Widget telemetry providers, media/lyrics state machines, diagnostics,
//! raw UIA helpers, bounded artwork decoding, hover coordinator, ambient
//! palette extraction, and poll snapshot cache.
//!
//! Kept free of `gpui` and dock/flyout rendering so Cargo compiles this crate in
//! parallel with the settings UI dependency tree and lets telemetry/provider unit
//! tests iterate without recompiling `opentaskbar-app`.
#![cfg(windows)]
// must satisfy the workspace lints.
#![allow(clippy::duplicated_attributes)]
#![allow(clippy::undocumented_unsafe_blocks)]
#![allow(clippy::bool_to_int_with_if)]
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Two `syn` majors come from third-party build/proc-macro dependencies; the
// workspace dependency versions are outside this crate's control.
#![allow(clippy::multiple_crate_versions)]
// Tests exercise failure paths by design: `unwrap`/`expect`/`panic!` keep assertions
// terse, and `let _ = ...` is best-effort cleanup of temp files/directories.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod artwork;
pub mod diagnostics;
pub mod hover;
pub mod insights;
pub mod lyrics;
pub mod media_ambient;
pub mod media_ext;
pub mod screen_time;
pub mod telemetry;
pub mod uia_raw;
pub mod widget_snapshot;
pub mod wireless_history;

/// RGB color tuple `(r, g, b)` shared with the design and dock layers.
pub type Rgb = (u8, u8, u8);

/// Normalizes an all-lowercase executable stem (e.g. `"spotify"` -> `"Spotify"`).
pub fn prettify_app_stem(stem: &str) -> String {
    let mut chars = stem.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    if first.is_ascii_lowercase() && !stem.chars().any(|c| c.is_ascii_uppercase()) {
        let mut out = String::with_capacity(stem.len());
        out.push(first.to_ascii_uppercase());
        out.push_str(chars.as_str());
        out
    } else {
        stem.to_owned()
    }
}

/// Horizontal geometry of the media chip's album-art target and transport
/// buttons, shared by the chip painter and the pointer hit-test so a painted
/// control and its clickable area cannot drift apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaChipControls {
    /// Album-art x span.
    pub art: (f32, f32),
    /// Previous, Play/Pause and Next x spans.
    pub buttons: [(f32, f32); 3],
}

/// Computes [`MediaChipControls`] for a chip of `width_dips` with
/// `band_h` usable height (the top band, excluding a timeline row).
/// `bare` selects the compact chip style the Dynamic Island uses.
pub fn media_chip_controls(width_dips: f32, band_h: f32, bare: bool) -> MediaChipControls {
    let band_h = band_h.max(16.0);
    let art = media_chip_art_span(band_h, bare);
    let info_l = art.1 + 8.0;
    let buttons = if bare {
        const GAP: f32 = 5.0;
        let side = 26.0_f32.min(band_h - 2.0).max(18.0);
        let play = 28.0_f32.min(band_h - 1.0).max(20.0);
        let total = side + GAP + play + GAP + side;
        let prev = (width_dips - total - 4.0).max(info_l + 24.0);
        let play_l = prev + side + GAP;
        let next = play_l + play + GAP;
        [
            (prev, prev + side),
            (play_l, play_l + play),
            (next, next + side),
        ]
    } else {
        let controls_l = (width_dips - 88.0).max(info_l + 24.0);
        [
            (controls_l, controls_l + 25.0),
            (controls_l + 27.0, controls_l + 54.0),
            (controls_l + 56.0, controls_l + 81.0),
        ]
    };
    MediaChipControls { art, buttons }
}

/// Album-art x span inside the media chip. `band_h` is the usable chip
/// height; `bare` selects the compact chip style.
pub fn media_chip_art_span(band_h: f32, bare: bool) -> (f32, f32) {
    let band_h = band_h.max(16.0);
    let art_sz = if bare {
        26.0_f32.min(band_h - 4.0).max(18.0)
    } else {
        28.0_f32.min(band_h - 6.0).max(14.0)
    };
    (7.0, 7.0 + art_sz)
}

/// Shared, DPI-independent geometry for the media chip's bottom timeline row
/// (`elapsed | bar | duration`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaTimelineRowLayout {
    pub elapsed_left: f32,
    pub elapsed_right: f32,
    pub duration_left: f32,
    pub duration_right: f32,
    pub text_top: f32,
    pub text_bottom: f32,
    pub bar_left: f32,
    pub bar_top: f32,
    pub bar_width: f32,
    pub bar_height: f32,
}

/// Computes the horizontal and vertical layout for the media chip timeline row.
pub fn media_timeline_row_layout(
    width_dips: f32,
    height_dips: f32,
    measured_elapsed_w: f32,
    measured_duration_w: f32,
) -> MediaTimelineRowLayout {
    const PAD_X: f32 = 8.0;
    const GAP_X: f32 = 5.0;
    const MIN_BAR_W: f32 = 16.0;
    const BAR_H: f32 = 2.5;

    let inner_w = (width_dips - PAD_X * 2.0).max(12.0);
    let raw_elapsed = measured_elapsed_w.clamp(16.0, 56.0);
    let raw_duration = measured_duration_w.clamp(16.0, 56.0);
    let max_labels_w = (inner_w - MIN_BAR_W - GAP_X * 2.0).max(24.0);
    let sum_labels = raw_elapsed + raw_duration;
    let (elapsed_w, duration_w) = if sum_labels > max_labels_w && sum_labels > 0.0 {
        let scale = max_labels_w / sum_labels;
        (
            (raw_elapsed * scale).max(12.0),
            (raw_duration * scale).max(12.0),
        )
    } else {
        (raw_elapsed, raw_duration)
    };

    let elapsed_left = PAD_X;
    let elapsed_right = elapsed_left + elapsed_w;
    let duration_right = (width_dips - PAD_X).max(elapsed_right + 8.0);
    let duration_left = (duration_right - duration_w).max(elapsed_right + 4.0);
    let bar_left = elapsed_right + GAP_X;
    let bar_width = (duration_left - GAP_X - bar_left).max(0.0);

    let row_h = 11.5_f32.min((height_dips * 0.28).max(9.5));
    let text_bottom = (height_dips - 2.0).max(row_h);
    let text_top = (text_bottom - row_h).max(0.0);
    let bar_top = (text_top + text_bottom - BAR_H) * 0.5;

    MediaTimelineRowLayout {
        elapsed_left,
        elapsed_right,
        duration_left,
        duration_right,
        text_top,
        text_bottom,
        bar_left,
        bar_top,
        bar_width,
        bar_height: BAR_H,
    }
}
