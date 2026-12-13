use super::*;

fn hit_ids<'a>(entries: &[&'a SettingsSearchEntry]) -> Vec<&'a str> {
    entries.iter().map(|entry| entry.row_id.as_str()).collect()
}

/// Settings under which every conditionally rendered row is on screen:
/// side dock with explicit sizes, in-widgets start button, general density
/// scope with an active widget, and non-empty animation effects.
fn all_visible_settings() -> DockSettings {
    let mut settings = DockSettings::default();
    settings.edge = DockEdge::Left;
    settings.dock_width_mode = opentaskbar_core::settings::DockWidthMode::Pixels;
    settings.dock_height_mode = DockHeightMode::Pixels;
    settings.start_placement = StartButtonPlacement::InWidgets;
    settings.set_widget_enabled("clock", true);
    settings.icon_animations.mouseover.effect = IconEffect::Hop;
    settings.icon_animations.launch.effect = IconEffect::Bounce;
    settings.icon_animations.restore.effect = IconEffect::Pulse;
    settings.icon_animations.attention.effect = IconEffect::Shake;
    settings.icon_animations.appear.effect = AppearEffect::GrowRise;
    settings.icon_animations.vanish.effect = VanishEffect::ShrinkFade;
    settings.icon_animations.mouseover_loops = false;
    settings
}

fn full_catalog() -> Vec<SettingsSearchEntry> {
    catalog(&all_visible_settings(), true)
}

fn fixture() -> Vec<SettingsSearchEntry> {
    vec![
        SettingsSearchEntry::new(
            SettingsPage::Dock,
            "DockAlignment",
            "Layout",
            "position edge bottom left right",
        ),
        SettingsSearchEntry::new(
            SettingsPage::Themes,
            "Animations",
            "Effects",
            "motion transitions",
        ),
    ]
}

#[test]
fn empty_query_returns_nothing() {
    assert_eq!(search(&fixture(), "  ").len(), 0);
}

#[test]
fn all_terms_must_match() {
    let entries = fixture();
    let hits = search(&entries, "dock bottom");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, loc::t("DockAlignment"));
    assert_eq!(search(&entries, "bottom effects").len(), 0);
}

#[test]
fn every_entry_has_a_stable_row_id() {
    let catalog = full_catalog();
    assert!(catalog.iter().all(|entry| !entry.row_id.is_empty()));
    // The two opacity controls live in different sections, so they need distinct ids.
    let opacity: Vec<&str> = catalog
        .iter()
        .filter(|entry| entry.row_id.starts_with("SurfaceOpacityLabel"))
        .map(|entry| entry.row_id.as_str())
        .collect();
    assert!(opacity.contains(&"SurfaceOpacityLabel:Dock"));
    assert!(opacity.contains(&"SurfaceOpacityLabel:Surfaces"));
    // Widget results point at their card, not at a locale key.
    assert!(
        catalog
            .iter()
            .any(|entry| entry.widget_filter.is_some() && entry.row_id.starts_with("widget-"))
    );
}

#[test]
fn explicit_row_id_overrides_locale_key() {
    let entry = SettingsSearchEntry::with_row_id(
        SettingsPage::Themes,
        "SurfaceOpacityLabel",
        "SectionTheme",
        "opacity",
        "SurfaceOpacityLabel:Dock",
    );
    assert_eq!(entry.row_id, "SurfaceOpacityLabel:Dock");
    assert_eq!(
        SettingsSearchEntry::new(SettingsPage::Dock, "DockAlignment", "Layout", "alignment").row_id,
        "DockAlignment"
    );
}

#[test]
fn moved_rows_route_to_their_new_page_and_section() {
    let catalog = full_catalog();
    // (row_id, expected page, expected section locale key)
    let expected: &[(&str, SettingsPage, &str)] = &[
        (
            "LauncherHotkey",
            SettingsPage::Preferences,
            "SectionHotkeys",
        ),
        (
            "DynamicIslandSurface",
            SettingsPage::DynamicIsland,
            "Appearance",
        ),
        (
            "DynamicIslandOpacity",
            SettingsPage::DynamicIsland,
            "Appearance",
        ),
        (
            "DynamicIslandUseTheme",
            SettingsPage::DynamicIsland,
            "Appearance",
        ),
        (
            "DynamicIslandBackground",
            SettingsPage::DynamicIsland,
            "Appearance",
        ),
        ("DockAlignment", SettingsPage::Dock, "SectionDockPosition"),
        ("DockSize", SettingsPage::Dock, "SectionDockSizeScale"),
        ("DockBottomGap", SettingsPage::Dock, "SectionDockSpacing"),
        ("StartPlacement", SettingsPage::Dock, "SectionInteractions"),
        (
            "StartWidgetIndex",
            SettingsPage::Dock,
            "SectionInteractions",
        ),
        ("ShowStartButton", SettingsPage::Dock, "SectionInteractions"),
        ("Language", SettingsPage::Preferences, "SectionSystem"),
        (
            "ReplaceWindowsTaskbar",
            SettingsPage::Preferences,
            "SectionSystem",
        ),
        (
            "DynamicIslandFollowMouse",
            SettingsPage::Displays,
            "DisplaySelectedHeading",
        ),
        (
            "CurrentDesktopOnly",
            SettingsPage::Displays,
            "DisplayDockBehaviorHeading",
        ),
    ];
    for &(row_id, page, section_key) in expected {
        let entry = catalog
            .iter()
            .find(|entry| entry.row_id == row_id)
            .unwrap_or_else(|| panic!("missing search entry {row_id}"));
        assert_eq!(entry.page, page, "{row_id} must route to {page:?}");
        assert_eq!(
            entry.section,
            loc::t(section_key),
            "{row_id} section must be the real card title {section_key}"
        );
    }
}

#[test]
fn new_start_placement_and_brush_picker_rows_are_searchable() {
    let catalog = full_catalog();
    for row_id in ["StartPlacement", "StartWidgetIndex", "ThemeBrushPicker"] {
        assert!(
            catalog.iter().any(|entry| entry.row_id == row_id),
            "missing search entry {row_id}"
        );
    }
    let hits = search(&catalog, "start placement");
    assert!(hits.iter().any(|entry| entry.row_id == "StartPlacement"));
    let hits = search(&catalog, "gradient stops alpha");
    assert!(hits.iter().any(|entry| entry.row_id == "ThemeBrushPicker"));
}

#[test]
fn match_is_case_and_locale_insensitive() {
    let entries = vec![SettingsSearchEntry::new(
        SettingsPage::Preferences,
        "Ölçekleme",
        "Görünüm",
        "İstanbul saati",
    )];
    assert_eq!(search(&entries, "ÖLÇEKLEME").len(), 1);
    assert_eq!(search(&entries, "istanbul").len(), 1);
}

#[test]
fn new_runtime_rows_are_searchable() {
    let catalog = full_catalog();
    for row_id in [
        "ContentAlignment",
        "DockWidthMode",
        "DockHeightMode",
        "DockTopGap",
        "PreviewsEnabled",
        "WheelVolume",
        "AnimMasterSwitch",
        "MagnificationExpandsDock",
        "FocusMinutes",
        "FocusBreakMinutes",
        "FocusSessions",
        "AwakeKeepDisplay",
        "AwakeDefaultMinutes",
        "AiUsageRingLabel",
        "CommandPaletteCompat",
        "ShowSearchButton",
        "ShowTaskViewButton",
        "LauncherHotkey",
        "DockHotkey",
        "HotkeyIslandToggle",
    ] {
        assert!(
            catalog.iter().any(|entry| entry.row_id == row_id),
            "missing search entry {row_id}"
        );
    }
    let wheel = catalog
        .iter()
        .find(|entry| entry.row_id == "WheelVolume")
        .expect("WheelVolume entry");
    assert_eq!(wheel.title, loc::t("WheelVolume"));
    assert!(matches!(wheel.page, SettingsPage::Widgets));
    assert_eq!(wheel.expand_widget, Some("audio"));
    let hits = search(&catalog, "ara");
    assert!(
        hits.iter().any(|entry| entry.row_id == "ShowSearchButton"),
        "'ara' must find the search-button hide setting: {:?}",
        hit_ids(&hits)
    );
    let hits = search(&catalog, "gizle");
    assert!(
        hits.iter().any(|entry| entry.row_id == "ShowSearchButton")
            && hits
                .iter()
                .any(|entry| entry.row_id == "ShowTaskViewButton"),
        "'gizle' must find both hide settings: {:?}",
        hit_ids(&hits)
    );
    let hits = search(&catalog, "task view");
    assert!(
        hits.iter()
            .any(|entry| entry.row_id == "ShowTaskViewButton"),
        "'task view' must find the task-view-button hide setting: {:?}",
        hit_ids(&hits)
    );
    let needle = concat!("antig", "ravity");
    assert!(
        search(&catalog, needle).is_empty(),
        "the {needle} alias must not surface in search results"
    );
    for row_id in [
        "TargetDisplay",
        "AllMonitors",
        "MirrorMainDock",
        "SecondaryApps",
        "SecondaryWidgets",
        "DynamicIslandHorizontalPosition",
        "DynamicIslandFollowMouse",
    ] {
        let entry = catalog
            .iter()
            .find(|entry| entry.row_id == row_id)
            .unwrap_or_else(|| panic!("missing display search entry {row_id}"));
        assert!(
            matches!(entry.page, SettingsPage::Displays),
            "display search entry {row_id} must route to SettingsPage::Displays"
        );
    }
    for query in ["ekran", "monitor", "2", "display"] {
        let hits = search(&catalog, query);
        assert!(
            hits.iter().any(|entry| entry.row_id == "TargetDisplay"),
            "query {query:?} must find TargetDisplay: {:?}",
            hit_ids(&hits)
        );
    }
    let pos_hits = search(&catalog, "konum");
    assert!(
        pos_hits
            .iter()
            .any(|entry| entry.row_id == "DynamicIslandHorizontalPosition"),
        "'konum' must find DynamicIslandHorizontalPosition: {:?}",
        hit_ids(&pos_hits)
    );
}

/// Collects every row id the settings UI can render: literal
/// `setting_row(Some(..))` / `highlight_target` first arguments across the
/// settings tree (plus the AI drawer's conditional `then_some` first-provider
/// row ids), the surface helpers' delegated ids, the Animations
/// event-card table and slider tuples, plus the dynamic developer/finance
/// field keys and per-widget card anchors.
fn rendered_row_ids() -> std::collections::HashSet<String> {
    fn collect(dir: &std::path::Path, src: &mut String) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect(&path, src);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && path.file_name().is_some_and(|name| name != "tests.rs")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                src.push_str(&text);
                src.push('\n');
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui/settings");
    let mut src = String::new();
    collect(&root, &mut src);
    assert!(
        !src.is_empty(),
        "settings sources must be found for the scan"
    );

    let mut ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let first_quoted = |rest: &str| -> Option<String> {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('"')?;
        let id = rest.split('"').next()?;
        Some(id.to_owned())
    };
    for (offset, _) in src.match_indices("highlight_target(") {
        if let Some(id) = first_quoted(&src[offset + "highlight_target(".len()..]) {
            ids.insert(id);
        }
    }
    // Searchable rows pass `Some("RowId")` (or a conditional `then_some("RowId")`
    // for the AI drawer's first-provider-only rows) as the first argument; the
    // `Some(` may sit on the next line after `setting_row(` once formatted.
    for (offset, _) in src.match_indices("setting_row(") {
        let after = src[offset + "setting_row(".len()..].trim_start();
        let Some(after) = after.strip_prefix("Some(") else {
            continue;
        };
        if let Some(id) = first_quoted(after) {
            ids.insert(id);
        }
    }
    for (offset, _) in src.match_indices(".then_some(") {
        if let Some(id) = first_quoted(&src[offset + ".then_some(".len()..]) {
            ids.insert(id);
        }
    }
    for (marker, arg_index) in [("surface_row(", 3usize), ("surface_opacity_row(", 2usize)] {
        for (offset, _) in src.match_indices(marker) {
            let after = &src[offset + marker.len()..];
            if let Some(arg) = after.split(',').nth(arg_index)
                && let Some(id) = first_quoted(arg)
            {
                ids.insert(id);
            }
        }
    }
    for marker in [
        "effect_row: \"",
        "strength_row: \"",
        "duration_row: \"",
        "repeat_row: \"",
    ] {
        for (offset, _) in src.match_indices(marker) {
            let after = &src[offset + marker.len()..];
            if let Some(id) = after.split('"').next()
                && !id.is_empty()
            {
                ids.insert(id.to_owned());
            }
        }
    }
    // Social follower handle rows bind their per-widget ids through a
    // `match wid` row_id variable instead of a literal Some(...) argument.
    for (offset, _) in src.match_indices("=> \"SocialHandleLabel") {
        let after = &src[offset + 4..];
        if let Some(id) = after.split('"').next()
            && !id.is_empty()
        {
            ids.insert(id.to_owned());
        }
    }
    // Border rows bind through the `border_target` match on the loop index.
    for (offset, _) in src.match_indices("\"SurfaceBorder") {
        let after = &src[offset + 1..];
        if let Some(id) = after.split('"').next()
            && !id.is_empty()
        {
            ids.insert(id.to_owned());
        }
    }
    for (offset, _) in src.match_indices("self.animation_slider(") {
        let after = &src[offset + "self.animation_slider(".len()..];
        if let Some(id) = after
            .trim_start()
            .strip_prefix('(')
            .map(str::trim_start)
            .and_then(|s| s.strip_prefix('"'))
            .and_then(|s| s.split('"').next())
            && !id.is_empty()
        {
            ids.insert(id.to_owned());
        }
    }
    for widget in crate::widgets::telemetry::DeveloperWidget::ALL {
        if let Some(key) = widget.secret_key() {
            ids.insert(key.to_owned());
        }
    }
    for id in crate::ui::settings::DEVELOPER_ACCOUNT_FIELDS {
        ids.insert(id.to_owned());
    }
    for widget in crate::widgets::catalog_widgets() {
        ids.insert(format!("widget-{}", widget.id));
    }
    ids
}

#[test]
fn catalog_matches_rendered_rows() {
    // Rendered anchors that are intentionally not catalogued: duplicate
    // wrappers around a row the catalog already jumps to, and the
    // DisplayCare heading strip (a label, not a setting).
    const RENDER_ONLY: &[&str] = &[
        "DockOpacity",
        "SurfaceOpacityLabel:Menu",
        "SurfaceTrueBlack",
    ];
    // Packaging-gated update/URI rows are catalogued under the same gate the
    // renderer uses, so exactly one side of each pair is allowlisted here.
    let packaged = opentaskbar_platform::app_identity::is_packaged();
    let mut render_only: Vec<&str> = RENDER_ONLY.to_vec();
    if packaged {
        render_only.extend(["CheckUpdatesSetting", "AutoUpdateSetting"]);
    } else {
        render_only.push("StoreUpdates");
    }
    if !(crate::platform::uri_protocol::is_supported() || packaged) {
        render_only.push("UriProtocolRegistration");
    }
    let entries = full_catalog();
    let mut catalog_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for entry in &entries {
        assert!(
            catalog_ids.insert(entry.row_id.as_str()),
            "duplicate search catalog row_id '{}'",
            entry.row_id
        );
    }
    let rendered = rendered_row_ids();
    for entry in &entries {
        assert!(
            rendered.contains(&entry.row_id),
            "catalog row_id '{}' is never rendered",
            entry.row_id
        );
    }
    for id in &rendered {
        assert!(
            catalog_ids.contains(id.as_str()) || render_only.contains(&id.as_str()),
            "rendered row_id '{id}' has no search catalog entry"
        );
    }
    // The retired Themes-side animation duplicates must not resurface.
    for retired in ["Animations", "Magnification", "AnimationFpsCap"] {
        assert!(
            !catalog_ids.contains(retired),
            "retired duplicate catalog row_id '{retired}' is back"
        );
    }
    let fps: Vec<_> = entries
        .iter()
        .filter(|entry| entry.row_id == "AnimationFps")
        .collect();
    assert_eq!(fps.len(), 1, "exactly one FPS catalog entry may exist");
    assert!(matches!(fps[0].page, SettingsPage::Animations));
}

#[test]
fn conditional_rows_follow_the_current_settings() {
    let has = |list: &[SettingsSearchEntry], row_id: &str| {
        list.iter().any(|entry| entry.row_id == row_id)
    };
    let hidden = catalog(&DockSettings::default(), false);
    for row_id in [
        "DockTopGap",
        "DockTopGapValue",
        "StartWidgetIndex",
        "TargetDisplay",
        "DynamicIslandHorizontalPosition",
        "DisplayDockScale",
        "DisplayIslandEnabled",
    ] {
        assert!(
            !has(&hidden, row_id),
            "conditionally hidden row {row_id} must not be catalogued"
        );
    }

    let visible = full_catalog();
    for row_id in [
        "DockTopGap",
        "DockTopGapValue",
        "StartWidgetIndex",
        "DockWidthValue",
        "DockHeightValue",
        "TargetDisplay",
        "DynamicIslandHorizontalPosition",
        "DisplayDockScale",
        "DisplayIslandEnabled",
        "WidgetDensityCompact",
        "AnimMouseoverEffect",
        "AnimMouseoverStrength",
        "AnimMouseoverDuration",
        "AnimMouseoverLoop",
        "AnimMouseoverRepeat",
        "AnimAppearStrength",
        "AnimVanishStrength",
    ] {
        assert!(
            has(&visible, row_id),
            "visible row {row_id} must be catalogued"
        );
    }

    let mut per_widget = all_visible_settings();
    per_widget.set_widget_density_per_widget(true);
    let per_widget_catalog = catalog(&per_widget, true);
    assert!(
        !has(&per_widget_catalog, "WidgetDensityCompact"),
        "global density row must disappear in per-widget scope"
    );

    let mut no_mouseover = all_visible_settings();
    no_mouseover.icon_animations.mouseover.effect = IconEffect::None;
    let no_mouseover_catalog = catalog(&no_mouseover, true);
    for row_id in [
        "AnimMouseoverStrength",
        "AnimMouseoverDuration",
        "AnimMouseoverLoop",
        "AnimMouseoverRepeat",
    ] {
        assert!(
            !has(&no_mouseover_catalog, row_id),
            "effect-gated row {row_id} must not be catalogued"
        );
    }
    assert!(has(&no_mouseover_catalog, "AnimMouseoverEffect"));
}
