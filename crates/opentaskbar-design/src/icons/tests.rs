use super::{
    AppIcon, MDL2_FALLBACKS, fluent_glyph, glyph_for_icon, lucide, lucide_names, mdl2_glyph,
    mdl2_named,
};

#[test]
fn group_editor_icons_keep_their_fluent_and_mdl2_glyphs() {
    for (icon, glyph) in [
        (AppIcon::Group, "\u{ECA5}"),
        (AppIcon::Close, "\u{E711}"),
        (AppIcon::Search, "\u{E721}"),
        (AppIcon::Sort, "\u{E8CB}"),
        (AppIcon::Check, "\u{E73E}"),
        (AppIcon::Trash2, "\u{E74D}"),
    ] {
        assert_eq!(fluent_glyph(icon), glyph);
        assert_eq!(mdl2_glyph(icon), glyph);
    }
}

#[test]
fn all_fluent_icons_map_to_private_use_codepoints() {
    let all = [
        AppIcon::Search,
        AppIcon::TaskView,
        AppIcon::TrayChevron,
        AppIcon::RecycleBinEmpty,
        AppIcon::RecycleBinFull,
        AppIcon::Folder,
        AppIcon::LayoutGrid,
        AppIcon::Settings,
        AppIcon::Activity,
        AppIcon::Terminal,
        AppIcon::Shield,
        AppIcon::Play,
        AppIcon::Monitor,
        AppIcon::RefreshCw,
        AppIcon::Power,
        AppIcon::Plus,
        AppIcon::Pin,
        AppIcon::Close,
        AppIcon::Trash2,
        AppIcon::ChevronLeft,
        AppIcon::ChevronRight,
        AppIcon::Layers,
        AppIcon::Bell,
        AppIcon::Moon,
        AppIcon::Scan,
    ];
    for icon in all {
        let g = fluent_glyph(icon);
        assert_eq!(g.chars().count(), 1, "expected single glyph for {icon:?}");
        let cp = g.chars().next().unwrap() as u32;
        assert!(
            (0xE000..=0xF8FF).contains(&cp),
            "expected PUA Fluent glyph for {icon:?}, got U+{cp:04X}"
        );
    }
}

#[test]
fn recycle_bin_and_delete_use_trash_glyph_never_window_chrome() {
    for icon in [
        AppIcon::RecycleBinEmpty,
        AppIcon::RecycleBinFull,
        AppIcon::Trash2,
    ] {
        assert_eq!(fluent_glyph(icon), "\u{E74D}");
        assert_eq!(mdl2_glyph(icon), "\u{E74D}");
    }
    for chrome_glyph in ["\u{E921}", "\u{E922}", "\u{E923}"] {
        assert!(
            !MDL2_FALLBACKS.iter().any(|(_, g)| *g == chrome_glyph),
            "window chrome glyph {chrome_glyph:?} must not be used in MDL2_FALLBACKS"
        );
    }
}

#[test]
fn mdl2_fallback_list_is_the_nine_win10_codepoints() {
    assert_eq!(MDL2_FALLBACKS.len(), 9);
    let expected = [
        "\u{E70D}", "\u{E70E}", "\u{E710}", "\u{E711}", "\u{E73E}", "\u{E8BB}", "\u{E74D}",
    ];
    for glyph in expected {
        assert!(
            MDL2_FALLBACKS.iter().any(|(_, g)| *g == glyph),
            "missing MDL2 fallback U+{:04X}",
            glyph.chars().next().unwrap() as u32
        );
        assert_eq!(glyph.chars().count(), 1);
    }
    assert_eq!(mdl2_named("chevronup"), Some("\u{E70D}"));
    assert_eq!(mdl2_named("RecycleBinEmpty"), Some("\u{E74D}"));
    assert_eq!(mdl2_named("RecycleBinFull"), Some("\u{E74D}"));
    assert_eq!(mdl2_named("Delete"), Some("\u{E74D}"));
    assert_eq!(mdl2_named("Unknown"), None);
    // Every icon still resolves to a single private-use glyph on either font.
    for icon in [
        AppIcon::Search,
        AppIcon::RecycleBinEmpty,
        AppIcon::RecycleBinFull,
        AppIcon::Plus,
        AppIcon::Close,
    ] {
        assert_eq!(mdl2_glyph(icon).chars().count(), 1);
        assert_eq!(glyph_for_icon(icon).chars().count(), 1);
    }
}

#[test]
fn fluent_font_probe_agrees_with_the_installed_family_list() {
    let listed = crate::fonts::installed_fonts()
        .iter()
        .any(|name| name.eq_ignore_ascii_case("Segoe Fluent Icons"));
    assert_eq!(super::fluent_font_installed(), listed);
    let expected = if listed {
        "Segoe Fluent Icons"
    } else {
        "Segoe MDL2 Assets"
    };
    assert_eq!(super::icon_font_family(), expected);
    // Repeated calls must stay stable (cached boolean, not a rescanned list).
    assert_eq!(super::fluent_font_installed(), listed);
}

#[test]
fn all_ninety_four_lucide_paths_parse_cleanly() {
    let names: Vec<_> = lucide_names().collect();
    assert_eq!(names.len(), 94, "expected 94 ported Lucide paths");
    assert_eq!(
        names.iter().filter(|name| name.starts_with("Icon")).count(),
        92
    );
    for name in names {
        let path = lucide(name).unwrap_or_else(|| panic!("missing Lucide path {name}"));
        assert!(path.len() > 8, "empty Lucide path {name}");
        let (_, ops, consumed) = crate::brand_paths::parse_stream_geometry(path);
        assert_eq!(consumed, path.len(), "parser stopped early for {name}");
        assert!(!ops.is_empty(), "no draw operations for {name}");
    }
    assert!(lucide("IconWifi").unwrap().contains("14.08"));
    assert!(lucide("IconPlayFill").unwrap().starts_with('M'));
    assert!(lucide("IconNavDock").unwrap().contains("M5 3H19"));
    assert_eq!(
        lucide("IconStockCandles"),
        Some(
            "M3 2V6M3 12V16M10 0V3M10 9V13M17 4V8M17 14V18M1 6H5V12H1V6ZM8 3H12V9H8V3ZM15 8H19V14H15V8Z"
        )
    );
    assert_eq!(lucide("IconTerminal"), Some("M4 17l6-5-6-5 M12 19h8"));
    assert_eq!(lucide("NoSuchIcon"), None);
}
