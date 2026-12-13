//! Widget telemetry providers, media/lyrics state machines, diagnostics,
//! raw UIA helpers, bounded artwork decoding, hover coordinator, ambient
//! palette extraction, and poll snapshot cache.
//!
//! Kept free of `gpui` and dock/flyout rendering so Cargo compiles this crate in
//! parallel with the settings UI dependency tree and lets telemetry/provider unit
//! tests iterate without recompiling `opentaskbar-app`.
#![cfg(windows)]
// Legacy lint debt carried verbatim from `opentaskbar-app/src/main.rs`; new code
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
pub mod lyrics;
pub mod media_ambient;
pub mod media_ext;
pub mod telemetry;
pub mod uia_raw;
pub mod widget_snapshot;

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
