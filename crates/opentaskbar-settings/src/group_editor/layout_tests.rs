use super::layout::{self, Palette};

#[test]
fn dialog_width_follows_the_prototype() {
    assert_eq!(layout::dialog_width(1920.0), 674.0);
    assert_eq!(layout::dialog_width(500.0), 480.0);
}

#[test]
fn grid_columns_match_the_breakpoints() {
    assert_eq!(layout::grid_columns(674.0), 5);
    assert_eq!(layout::grid_columns(620.0), 5);
    assert_eq!(layout::grid_columns(619.0), 4);
    assert_eq!(layout::grid_columns(450.0), 4);
    assert_eq!(layout::grid_columns(449.0), 3);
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
    assert_eq!(layout::rows_per_page(320.0), 3);
    assert_eq!(layout::rows_per_page(128.0), 1);
    assert_eq!(layout::rows_per_page(10.0), 1);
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
fn dark_palette_is_the_prototype() {
    let dark = Palette::for_dark(true);
    assert_eq!(dark.surface, 0x2022_26ff);
    assert_eq!(dark.accent, 0x98c5_ffff);
    assert_eq!(dark.field, 0x1517_1bff);
    assert_eq!(dark.selected_bg, 0x2b3c_52ff);
    assert_eq!(dark.scrim, 0x1014_1b26);
    assert_ne!(Palette::for_dark(false), dark);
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
    for palette in [Palette::DARK, Palette::LIGHT] {
        assert!(contrast(palette.text, palette.surface) >= 4.5);
        assert!(contrast(palette.muted, palette.surface) >= 4.5);
        assert!(contrast(palette.text, palette.field) >= 4.5);
        assert!(contrast(palette.on_accent, palette.accent) >= 4.5);
        assert!(contrast(palette.disabled_fg, palette.disabled_bg) >= 4.5);
        assert!(contrast(palette.text, palette.selected_bg) >= 4.5);
        assert!(contrast(palette.danger, palette.footer) >= 4.5);
    }
}
