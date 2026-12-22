//! Direction-aware layout primitives shared by every OpenTaskbar renderer.
//!
//! [`Direction`] is owned by [`opentaskbar_core::i18n`], which derives it from
//! the active locale or from the first strong character of user text. Renderers
//! must resolve logical edges through these helpers instead of branching on a
//! language tag: adding Hebrew, Persian or Urdu later then needs no layout
//! change.
//!
//! Physical concepts stay physical: monitor coordinates, the user's chosen dock
//! edge, window placement and pointer positions are never mirrored here.

pub use opentaskbar_core::i18n::{Direction, direction, direction_for};

/// Semantic direction policy for horizontal sliders and linear progress bars.
///
/// Per Microsoft Fluent Design and Material Design RTL guidelines, scalar
/// controls (volume, brightness, opacity, generic progress) follow the active
/// UI reading direction, while media playback seek timelines stay universally
/// left-to-right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum SliderDirectionPolicy {
    /// Mirrors in RTL (fill grows from inline-start / right edge).
    #[default]
    LocaleInline,
    /// Always left-to-right regardless of active locale (media seek timelines).
    AlwaysLtr,
}

impl SliderDirectionPolicy {
    /// Returns `true` when this control should mirror for the given direction.
    #[inline]
    pub const fn should_mirror_for(self, dir: Direction) -> bool {
        matches!(self, Self::LocaleInline) && dir.is_rtl()
    }

    /// Returns `true` when this control should mirror for the active direction.
    #[inline]
    pub fn should_mirror(self) -> bool {
        self.should_mirror_for(direction())
    }
}

/// Picks `ltr` or `rtl` for `direction`.
pub const fn pick<T: Copy>(direction: Direction, ltr: T, rtl: T) -> T {
    if direction.is_rtl() { rtl } else { ltr }
}

/// Resolves a logical `(start, end)` inline pair to physical `(left, right)`.
pub const fn inline_edges(direction: Direction, start: f32, end: f32) -> (f32, f32) {
    pick(direction, (start, end), (end, start))
}

/// Resolves logical insets to physical `(left, top, right, bottom)`.
pub const fn logical_insets(
    direction: Direction,
    start: f32,
    top: f32,
    end: f32,
    bottom: f32,
) -> (f32, f32, f32, f32) {
    let (left, right) = inline_edges(direction, start, end);
    (left, top, right, bottom)
}

/// Horizontal offset of an element in a container, measured from the inline
/// start edge (`offset` is the LTR distance from the left edge).
pub const fn inline_offset(
    direction: Direction,
    container_width: f32,
    element_width: f32,
    offset: f32,
) -> f32 {
    match direction {
        Direction::Ltr => offset,
        Direction::Rtl => container_width - element_width - offset,
    }
}

/// Mirror pairs for horizontally directional glyphs (left/right only).
///
/// Vertical chevrons, media transport, clocks, numbers, brand marks and
/// application icons are intentionally absent: they must not mirror.
const MIRRORED_GLYPHS: &[(&str, &str)] = &[
    ("\u{E76B}", "\u{E76C}"), // ChevronLeft -> ChevronRight
    ("\u{E76C}", "\u{E76B}"), // ChevronRight -> ChevronLeft
    ("\u{E72B}", "\u{E72A}"), // Back -> Forward
    ("\u{E72A}", "\u{E72B}"), // Forward -> Back
    ("\u{2039}", "\u{203A}"), // single guillemets
    ("\u{203A}", "\u{2039}"),
    ("\u{2190}", "\u{2192}"), // Leftwards -> Rightwards arrow
    ("\u{2192}", "\u{2190}"), // Rightwards -> Leftwards arrow
];

/// Mirrors a horizontal span `[x0, x1]` inside container bounds `[left_edge, right_edge]`.
///
/// In LTR the span is returned unchanged; in RTL it reflects across the
/// container center so paint and hit-testing always share one coordinate source.
pub const fn mirror_span(
    direction: Direction,
    left_edge: f32,
    right_edge: f32,
    x0: f32,
    x1: f32,
) -> (f32, f32) {
    if direction.is_rtl() {
        (left_edge + right_edge - x1, left_edge + right_edge - x0)
    } else {
        (x0, x1)
    }
}

/// Integer twin of [`mirror_span`] for Win32 `RECT` calculations.
pub const fn mirror_span_i32(
    direction: Direction,
    left_edge: i32,
    right_edge: i32,
    x0: i32,
    x1: i32,
) -> (i32, i32) {
    if direction.is_rtl() {
        (left_edge + right_edge - x1, left_edge + right_edge - x0)
    } else {
        (x0, x1)
    }
}

/// Mirrors a column index inside a grid of `cols` columns.
pub const fn grid_col(direction: Direction, col: usize, cols: usize) -> usize {
    if direction.is_rtl() && cols > 0 {
        cols - 1 - col
    } else {
        col
    }
}

/// Maps a physical left/right arrow press to a logical delta (`-1` = previous, `+1` = next).
pub const fn horizontal_step(direction: Direction, is_left_key: bool) -> i32 {
    match (direction, is_left_key) {
        (Direction::Ltr, true) | (Direction::Rtl, false) => -1,
        (Direction::Ltr, false) | (Direction::Rtl, true) => 1,
    }
}

/// Mirrors a directional glyph, returning it unchanged when it is not
/// direction-sensitive. Pure: callers decide whether the layout is RTL.
pub fn mirrored(glyph: &str) -> &str {
    MIRRORED_GLYPHS
        .iter()
        .find(|(ltr, _)| *ltr == glyph)
        .map_or(glyph, |(_, rtl)| *rtl)
}

/// Mirrors a directional glyph for the active direction.
pub fn glyph(glyph: &str) -> &str {
    if direction().is_rtl() {
        mirrored(glyph)
    } else {
        glyph
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_edges_flip_only_in_rtl() {
        assert_eq!(inline_edges(Direction::Ltr, 4.0, 12.0), (4.0, 12.0));
        assert_eq!(inline_edges(Direction::Rtl, 4.0, 12.0), (12.0, 4.0));
        assert_eq!(
            logical_insets(Direction::Rtl, 3.0, 5.0, 7.0, 9.0),
            (7.0, 5.0, 3.0, 9.0)
        );
        assert_eq!(inline_offset(Direction::Ltr, 100.0, 20.0, 8.0), 8.0);
        assert_eq!(inline_offset(Direction::Rtl, 100.0, 20.0, 8.0), 72.0);
        assert_eq!(
            mirror_span(Direction::Ltr, 10.0, 110.0, 14.0, 34.0),
            (14.0, 34.0)
        );
        assert_eq!(
            mirror_span(Direction::Rtl, 10.0, 110.0, 14.0, 34.0),
            (86.0, 106.0)
        );
        assert_eq!(mirror_span_i32(Direction::Rtl, 0, 100, 10, 30), (70, 90));
        assert_eq!(grid_col(Direction::Ltr, 0, 7), 0);
        assert_eq!(grid_col(Direction::Rtl, 0, 7), 6);
        assert_eq!(grid_col(Direction::Rtl, 6, 7), 0);
        assert_eq!(horizontal_step(Direction::Ltr, true), -1);
        assert_eq!(horizontal_step(Direction::Rtl, true), 1);
        assert_eq!(pick(Direction::Ltr, "a", "b"), "a");
        assert_eq!(pick(Direction::Rtl, "a", "b"), "b");
    }

    #[test]
    fn only_horizontal_semantic_glyphs_mirror() {
        assert_eq!(mirrored("\u{E76B}"), "\u{E76C}");
        assert_eq!(mirrored("\u{E76C}"), "\u{E76B}");
        assert_eq!(mirrored("\u{E72B}"), "\u{E72A}");
        assert_eq!(mirrored("\u{2192}"), "\u{2190}");
        assert_eq!(mirrored("\u{2190}"), "\u{2192}");
        // Vertical chevrons, media transport and app icons stay unchanged.
        assert_eq!(mirrored("\u{E70D}"), "\u{E70D}");
        assert_eq!(mirrored("\u{E768}"), "\u{E768}");
        assert_eq!(mirrored("\u{E721}"), "\u{E721}");
    }

    #[test]
    fn slider_direction_policy_separates_scalar_and_media_timeline() {
        assert!(!SliderDirectionPolicy::LocaleInline.should_mirror_for(Direction::Ltr));
        assert!(SliderDirectionPolicy::LocaleInline.should_mirror_for(Direction::Rtl));
        assert!(!SliderDirectionPolicy::AlwaysLtr.should_mirror_for(Direction::Ltr));
        assert!(!SliderDirectionPolicy::AlwaysLtr.should_mirror_for(Direction::Rtl));
    }
}
