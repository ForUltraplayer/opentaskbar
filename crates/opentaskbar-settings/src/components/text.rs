use crate::components::*;

/// Crisp native Windows 11 Segoe Fluent Icons glyph.
pub fn icon_glyph(glyph: &'static str, size_px: f32, color: u32) -> Div {
    icon_glyph_owned(glyph, size_px, color)
}

/// Same as [`icon_glyph`] for dynamically built glyph strings (e.g. a glyph
/// code point read from a custom widget manifest).
pub fn icon_glyph_owned(glyph: impl Into<SharedString>, size_px: f32, color: u32) -> Div {
    div()
        .font_family(opentaskbar_design::icons::icon_font_family())
        .font_weight(gpui::FontWeight::NORMAL)
        .text_size(px(size_px))
        .text_color(rgba(color))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(glyph.into())
}
