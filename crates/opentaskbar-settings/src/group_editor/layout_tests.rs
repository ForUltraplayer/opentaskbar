use super::layout::{self, Palette};

#[test]
fn dialog_width_follows_the_prototype() {
    assert_eq!(layout::dialog_width(1920.0), 674.0);
    assert_eq!(layout::dialog_width(500.0), 480.0);
}

#[test]
fn grid_columns_match_the_breakpoints() {
    assert_eq!(layout::grid_columns(674.0, 1.0), 5);
    assert_eq!(layout::grid_columns(626.0, 1.0), 5);
    assert_eq!(layout::grid_columns(625.0, 1.0), 4);
    assert_eq!(layout::grid_columns(510.0, 1.0), 4);
    assert_eq!(layout::grid_columns(509.0, 1.0), 3);
    assert_eq!(layout::grid_columns(450.0, 1.0), 3);
    assert_eq!(layout::grid_columns(449.0, 1.0), 3);
    assert_eq!(layout::grid_columns(394.0, 1.0), 3);
    assert_eq!(layout::grid_columns(393.0, 1.0), 2);
    assert_eq!(layout::grid_columns(278.0, 1.0), 2);
    assert_eq!(layout::grid_columns(277.0, 1.0), 1);
    assert_eq!(layout::grid_columns(674.0, 24.0 / 13.0), 3);
    assert_eq!(layout::grid_columns(f32::NAN, 1.0), 1);
    assert_eq!(layout::grid_columns(f32::INFINITY, 1.0), 1);
    assert_eq!(layout::grid_columns(674.0, f32::NAN), 1);
}

#[test]
fn grid_height_shrinks_on_short_areas_and_drops_the_dock_reserve() {
    // Roomy 1080p work area with a 90 px dock reserve: full 320 px grid.
    let roomy = layout::dialog_max_height(1032.0, 90.0);
    assert_eq!(roomy, 1032.0 - 90.0 - 24.0);
    assert_eq!(layout::grid_height(roomy), layout::GRID_MAX_HEIGHT);
    // A short area ignores the reserve (prototype `--dock: 0`) and clamps
    // the grid to its usable floor.
    let short = layout::dialog_max_height(400.0, 90.0);
    assert_eq!(short, 376.0);
    assert!(layout::is_short_area(400.0));
    assert_eq!(layout::grid_height(short), layout::GRID_MIN_HEIGHT);
    // In between, the grid takes what the chrome leaves.
    let mid = layout::DIALOG_CHROME_HEIGHT + 200.0;
    assert_eq!(layout::grid_height(mid), 200.0);
}

#[test]
fn page_size_counts_whole_rows() {
    let normal = layout::tile_height(1.0);
    assert_eq!(normal, 125.0);
    assert_eq!(layout::rows_per_page(320.0, normal), 2);
    assert_eq!(layout::rows_per_page(128.0, normal), 1);
    assert_eq!(layout::rows_per_page(10.0, normal), 1);
    let large = layout::tile_height(24.0 / 13.0);
    assert!(large > normal);
    assert_eq!(layout::rows_per_page(320.0, large), 1);
    let small = layout::tile_height(9.0 / 13.0);
    assert!(small < normal);
    assert_eq!(layout::rows_per_page(320.0, small), 2);
    assert_eq!(layout::additional_chrome(1.0), 0.0);
    assert!(layout::additional_chrome(24.0 / 13.0) > 0.0);
    assert!(layout::input_height(42.0, 10.0, 24.0 / 13.0) > 42.0);
}

#[test]
fn mosaic_matches_the_dock_group_tile() {
    assert_eq!(layout::mosaic_slots(0), Vec::new());
    assert_eq!(layout::mosaic_slots(1), vec![(3.0, 3.0, 32.0)]);
    assert_eq!(
        layout::mosaic_slots(2),
        vec![(0.0, 0.0, 24.0), (14.0, 14.0, 24.0)]
    );
    assert_eq!(layout::mosaic_slots(3)[2], (10.0, 20.0, 18.0));
    assert_eq!(layout::mosaic_slots(9).len(), 4);
    // Every slot stays inside the 38 px inner square of the 48 px tile.
    for count in 1..=4 {
        for (x, y, edge) in layout::mosaic_slots(count) {
            assert!(x >= 0.0 && y >= 0.0 && x + edge <= 38.0 && y + edge <= 38.0);
        }
    }
}

#[test]
fn dialog_palette_follows_the_active_palette() {
    let _guard = opentaskbar_design::theme::theme_test_guard();
    opentaskbar_design::theme::apply_pack_tokens_to_palette(
        opentaskbar_design::tokens::TokenMap::new(),
    );
    let dark = Palette::for_dark(true);
    let light = Palette::for_dark(false);
    let pack = |name: &str, rgb: (u8, u8, u8)| {
        let mut map = opentaskbar_design::tokens::TokenMap::new();
        map.insert(
            name.to_owned(),
            opentaskbar_design::tokens::TokenValue::Solid(
                opentaskbar_design::tokens::Rgba::from_rgb(rgb.0, rgb.1, rgb.2),
            ),
        );
        map
    };
    let mut themed = opentaskbar_design::tokens::TokenMap::new();
    themed.extend(pack("AccentBrush", (0x12, 0x34, 0x56)));
    themed.extend(pack("SettingsBackground", (0x20, 0x30, 0x40)));
    themed.extend(pack("SurfacePopup", (0x10, 0x20, 0x30)));
    themed.extend(pack("SettingsControl", (0x10, 0x20, 0x30)));
    themed.extend(pack("TextPrimary", (0xee, 0xdd, 0xcc)));
    opentaskbar_design::theme::apply_pack_tokens_to_palette(&themed);
    let themed_dark = Palette::for_dark(true);
    assert_eq!(themed_dark.accent, 0x1234_56ff);
    assert_ne!(themed_dark.accent, dark.accent);
    assert_eq!(themed_dark.surface, 0x1020_30ff);
    assert_eq!(themed_dark.text, 0xeedd_ccff);
    assert_eq!(themed_dark.field, 0x1020_30ff);
    assert_eq!(themed_dark.footer, 0x1020_30ff);
    assert_ne!(themed_dark.text, 0);
    opentaskbar_design::theme::apply_pack_tokens_to_palette(
        opentaskbar_design::tokens::TokenMap::new(),
    );
    assert_ne!(light, dark);
}

#[test]
fn accent_foreground_matches_settings_and_rejects_low_contrast_overrides() {
    use opentaskbar_design::tokens::{Rgba, TokenMap, TokenValue};

    let _guard = opentaskbar_design::theme::theme_test_guard();
    let mut tokens = TokenMap::new();
    tokens.insert(
        "AccentBrush".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0x76, 0x76, 0x76)),
    );
    tokens.insert(
        "AccentText".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(255, 255, 255)),
    );
    opentaskbar_design::theme::apply_pack_tokens_to_palette(&tokens);
    let preferred = Palette::for_dark(true).on_accent;
    let settings = crate::components::UiTheme::new(true);
    assert_eq!(preferred, 0xffff_ffff);
    assert_eq!(preferred, settings.accent_fg);

    tokens.insert(
        "AccentText".to_owned(),
        TokenValue::Solid(Rgba::from_rgb(0x76, 0x76, 0x76)),
    );
    opentaskbar_design::theme::apply_pack_tokens_to_palette(&tokens);
    let readable = Palette::for_dark(true).on_accent;
    assert_eq!(readable, crate::components::UiTheme::new(true).accent_fg);
    assert!(contrast(readable, 0x7676_76ff) >= 4.5);
    assert_ne!(readable, 0x7676_76ff);
    opentaskbar_design::theme::apply_pack_tokens_to_palette(TokenMap::new());
}

fn luminance(color: u32) -> f64 {
    let channel = |shift: u32| {
        let value = f64::from((color >> shift) & 0xff) / 255.0;
        if value <= 0.039_28 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(24) + 0.7152 * channel(16) + 0.0722 * channel(8)
}

fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn text_pairs_stay_readable_in_both_palettes() {
    let _guard = opentaskbar_design::theme::theme_test_guard();
    for palette in [Palette::for_dark(true), Palette::for_dark(false)] {
        assert!(contrast(palette.text, palette.surface) >= 4.5);
        assert!(contrast(palette.muted, palette.surface) >= 4.5);
        assert!(contrast(palette.text, palette.field) >= 4.5);
        assert!(contrast(palette.on_accent, palette.accent) >= 4.5);
        assert!(contrast(palette.disabled_fg, palette.disabled_bg) >= 4.5);
        assert!(contrast(palette.text, palette.selected_bg) >= 4.5);
        assert!(contrast(palette.danger, palette.footer) >= 4.5);
    }
}

#[test]
fn forced_colors_preserve_text_and_selection_contrast() {
    let _guard = opentaskbar_design::theme::theme_test_guard();
    let palette = Palette::for_dark(true);
    for (foreground, background) in [((255, 255, 255), (0, 0, 0)), ((0, 0, 0), (255, 255, 255))] {
        let forced = palette.with_forced_colors(foreground, background);
        assert!(contrast(forced.text, forced.surface) >= 4.5);
        assert!(contrast(forced.muted, forced.field) >= 4.5);
        assert!(contrast(forced.text, forced.selected_bg) >= 4.5);
        assert!(contrast(forced.check_fg, forced.accent) >= 4.5);
        assert_eq!(forced.tile_top, 0);
        assert_eq!(forced.shadow_far, 0);
        assert_eq!(forced.dialog_border, forced.text);
    }
}
