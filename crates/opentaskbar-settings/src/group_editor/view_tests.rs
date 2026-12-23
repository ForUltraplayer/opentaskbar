//! Headless window tests of the editor: layout of the rendered frame,
//! keyboard flow, and the create / edit / delete / cancel round trips
//! against a temporary settings file.

use std::path::PathBuf;

use gpui::{Entity, Focusable, KeyBinding, TestAppContext, VisualTestContext, px, size};
use opentaskbar_core::settings::{self, AppGroupEditorArgs, DockAppGroup, DockSettings};
use opentaskbar_platform::installed_apps::{AppIdentityKeys, InstalledApp};

use super::super::catalog::{self, EditTarget};
use super::super::layout;
use super::super::layout::Palette;
use super::{DismissEditor, EditorConfig, EditorView, FocusNextControl, FocusPreviousControl};

fn app(name: &str, exe: &str) -> InstalledApp {
    InstalledApp {
        name: name.to_owned(),
        launch_spec: exe.to_owned(),
        icon_source: exe.to_owned(),
        identity: AppIdentityKeys {
            exe_path: Some(exe.to_lowercase()),
            ..AppIdentityKeys::default()
        },
    }
}

fn apps() -> Vec<InstalledApp> {
    vec![
        app("Browser", r"C:\Apps\browser.exe"),
        app("Editor", r"C:\Apps\editor.exe"),
        app("Player", r"C:\Apps\player.exe"),
        app("Terminal", r"C:\Apps\terminal.exe"),
    ]
}

fn by_exe(identity: &AppIdentityKeys, spec: &str) -> bool {
    identity
        .exe_path
        .as_deref()
        .is_some_and(|exe| exe.eq_ignore_ascii_case(spec))
}

fn no_pin(_: &str) -> Option<(String, String)> {
    None
}

fn settings_with_media() -> DockSettings {
    let mut settings = DockSettings::default();
    settings.app_groups.push(DockAppGroup {
        id: "media".to_owned(),
        name: "Media".to_owned(),
        executable_paths: vec![r"C:\Apps\player.exe".to_owned()],
    });
    settings
}

fn temp_settings(tag: &str, settings: &DockSettings) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "otb-group-editor-view-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or_default()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("settings.json");
    settings::save_to(&path, settings).unwrap();
    path
}

fn config(path: PathBuf, target: Option<EditTarget>, reduced_motion: bool) -> EditorConfig {
    EditorConfig {
        settings_path: path,
        palette: Palette::for_dark(true),
        family: "Segoe UI".into(),
        tile_height: layout::tile_height(1.0),
        text_scale: 1.0,
        reduced_motion,
        dock_reserve_px: 90.0,
        target,
    }
}

/// Opens the editor window; `load` installs the catalog right away.
fn open<'a>(
    cx: &'a mut TestAppContext,
    config: EditorConfig,
    settings: &DockSettings,
    load: bool,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    cx.update(|app| {
        plainui::components::text_input::bind_keys(app);
        app.bind_keys([
            KeyBinding::new("tab", FocusNextControl, None),
            KeyBinding::new("shift-tab", FocusPreviousControl, None),
            KeyBinding::new("escape", DismissEditor, None),
        ]);
    });
    let target = config.target.clone();
    let (view, cx) = cx.add_window_view(|window, cx| EditorView::new(config, window, cx));
    cx.simulate_resize(size(px(1600.0), px(1000.0)));
    let catalog = load
        .then(|| catalog::build_catalog(&apps(), settings, target.as_ref(), &[], by_exe, no_pin));
    cx.update(|window, app| {
        view.update(app, |view, cx| {
            if let Some(catalog) = catalog {
                view.install_catalog(catalog, cx);
            }
            view.focus_initial(window, cx);
        });
    });
    cx.run_until_parked();
    (view, cx)
}

fn read<R>(
    cx: &mut VisualTestContext,
    view: &Entity<EditorView>,
    f: impl FnOnce(&EditorView) -> R,
) -> R {
    cx.update(|_, app| f(view.read(app)))
}

fn focused_visible(cx: &mut VisualTestContext, view: &Entity<EditorView>) -> Option<String> {
    read(cx, view, |view| {
        view.model
            .as_ref()
            .and_then(|model| model.focus_index().and_then(|i| model.visible_entry(i)))
            .map(|entry| entry.display_name.clone())
    })
}

fn selected_names(cx: &mut VisualTestContext, view: &Entity<EditorView>) -> Vec<String> {
    read(cx, view, |view| {
        let model = view.model.as_ref().unwrap();
        model
            .selected_keys()
            .iter()
            .filter_map(|key| model.entries().iter().find(|entry| &entry.key == key))
            .map(|entry| entry.display_name.clone())
            .collect()
    })
}

// Debug selectors (`debug_bounds`) are compiled out of release test builds.
#[cfg(debug_assertions)]
#[gpui::test]
fn renders_the_prototype_layout_and_adapts_to_short_areas(cx: &mut TestAppContext) {
    let settings = settings_with_media();
    let path = temp_settings("layout", &settings);
    let (_view, cx) = open(cx, config(path.clone(), None, true), &settings, true);
    let scale = cx.update(|window, _| window.scale_factor());
    let reserve = 90.0 / scale;

    let dialog = cx.debug_bounds("app-group-dialog").unwrap();
    assert_eq!(f32::from(dialog.size.width), layout::DIALOG_MAX_WIDTH);
    // Centred horizontally in the work area.
    let centre = f32::from(dialog.origin.x) + f32::from(dialog.size.width) / 2.0;
    assert!((centre - 800.0).abs() < 1.0, "dialog centre {centre}");
    // Centred above the dock reserve (90 physical px).
    let bottom_gap = 1000.0 - f32::from(dialog.origin.y + dialog.size.height);
    let top_gap = f32::from(dialog.origin.y);
    assert!(
        (bottom_gap - top_gap - reserve).abs() < 2.0,
        "gaps {top_gap} / {bottom_gap}"
    );
    let grid = cx.debug_bounds("app-group-grid").unwrap();
    assert_eq!(f32::from(grid.size.height), layout::GRID_MAX_HEIGHT);
    let preview = cx.debug_bounds("app-group-preview").unwrap();
    assert_eq!(f32::from(preview.size.width), layout::PREVIEW_TILE);

    // A short work area: the grid shrinks and the dialog still fits.
    cx.simulate_resize(size(px(440.0), px(520.0)));
    cx.run_until_parked();
    let dialog = cx.debug_bounds("app-group-dialog").unwrap();
    assert!(f32::from(dialog.size.width) <= 440.0 * 0.96 + 0.5);
    assert!(f32::from(dialog.size.height) <= 520.0 - layout::DIALOG_EDGE_GAP + 0.5);
    let grid = cx.debug_bounds("app-group-grid").unwrap();
    assert!(f32::from(grid.size.height) < layout::GRID_MAX_HEIGHT);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn narrow_grid_keyboard_navigation_follows_the_rendered_columns(cx: &mut TestAppContext) {
    let settings = settings_with_media();
    let path = temp_settings("narrow-grid", &settings);
    let (view, cx) = open(cx, config(path.clone(), None, true), &settings, true);
    cx.simulate_resize(size(px(350.0), px(700.0)));
    cx.run_until_parked();
    assert_eq!(read(cx, &view, |view| view.columns), 2);
    cx.simulate_keystrokes("tab tab tab");
    assert_eq!(focused_visible(cx, &view).as_deref(), Some("Browser"));
    cx.simulate_keystrokes("down");
    assert_eq!(focused_visible(cx, &view).as_deref(), Some("Player"));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

// Debug selectors expose the rendered tile bounds in headless window tests.
#[cfg(debug_assertions)]
#[gpui::test]
fn keyboard_navigation_scrolls_catalog_rows_past_group_members(cx: &mut TestAppContext) {
    let settings = DockSettings::default();
    let path = temp_settings("grid-scroll", &settings);
    let (view, cx) = open(cx, config(path.clone(), None, true), &settings, false);
    let many_apps: Vec<_> = (0..32)
        .map(|index| {
            app(
                &format!("App {index:02}"),
                &format!(r"C:\Apps\app{index:02}.exe"),
            )
        })
        .collect();
    let catalog = catalog::build_catalog(&many_apps, &settings, None, &[], by_exe, no_pin);
    cx.update(|_, app| {
        view.update(app, |view, cx| view.install_catalog(catalog, cx));
    });
    cx.simulate_resize(size(px(350.0), px(700.0)));
    cx.run_until_parked();
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let model = view.model.as_mut().unwrap();
            for index in 0..5 {
                assert_eq!(model.toggle_visible(index), Some(true));
            }
            cx.notify();
        });
    });
    cx.simulate_keystrokes("tab tab tab");
    cx.run_until_parked();
    let viewport = read(cx, &view, |view| view.grid_scroll.bounds());
    let first = cx.debug_bounds("app-group-catalog-tile-0").unwrap();
    assert!(first.top() >= viewport.top() && first.bottom() <= viewport.bottom());

    cx.simulate_keystrokes("end");
    cx.run_until_parked();
    assert_eq!(focused_visible(cx, &view).as_deref(), Some("App 31"));
    let last = cx.debug_bounds("app-group-catalog-tile-31").unwrap();
    assert!(
        last.top() >= viewport.top() && last.bottom() <= viewport.bottom(),
        "focused last tile {last:?} must be inside grid viewport {viewport:?}"
    );

    // Selecting two more apps creates another member row above the catalog.
    cx.simulate_keystrokes("space left space");
    cx.run_until_parked();
    let selected = cx.debug_bounds("app-group-catalog-tile-30").unwrap();
    assert!(selected.top() >= viewport.top() && selected.bottom() <= viewport.bottom());

    cx.simulate_keystrokes("home");
    cx.run_until_parked();
    assert_eq!(focused_visible(cx, &view).as_deref(), Some("App 00"));
    let first = cx.debug_bounds("app-group-catalog-tile-0").unwrap();
    assert!(
        first.top() >= viewport.top() && first.bottom() <= viewport.bottom(),
        "focused first tile {first:?} must be inside grid viewport {viewport:?}"
    );

    cx.simulate_keystrokes("pagedown pagedown pagedown");
    cx.run_until_parked();
    let index = read(cx, &view, |view| {
        view.model.as_ref().unwrap().focus_index().unwrap()
    });
    assert_eq!(index, 12);
    cx.simulate_resize(size(px(650.0), px(700.0)));
    cx.run_until_parked();
    let viewport = read(cx, &view, |view| view.grid_scroll.bounds());
    let resized = cx.debug_bounds("app-group-catalog-tile-12").unwrap();
    assert!(
        resized.top() >= viewport.top() && resized.bottom() <= viewport.bottom(),
        "focused tile after resizing {resized:?} must be inside grid viewport {viewport:?}"
    );
    cx.simulate_resize(size(px(650.0), px(450.0)));
    cx.run_until_parked();
    let viewport = read(cx, &view, |view| view.grid_scroll.bounds());
    let resized = cx.debug_bounds("app-group-catalog-tile-12").unwrap();
    assert!(
        resized.top() >= viewport.top() && resized.bottom() <= viewport.bottom(),
        "focused tile in a shorter grid {resized:?} must be inside {viewport:?}"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn catalog_tiles_expose_selection_and_reject_disabled_actions(cx: &mut TestAppContext) {
    use plainui::accessibility::{SemanticRole, accessibility_tree};
    use plainui::semantic_actions::{ActionError, SemanticAction, dispatch_to_path};

    let settings = settings_with_media();
    let path = temp_settings("tile-accessibility", &settings);
    let (view, cx) = open(cx, config(path.clone(), None, true), &settings, true);
    cx.simulate_keystrokes("tab tab tab right");
    cx.run_until_parked();
    let nodes = cx.update(|window, _| accessibility_tree(window.window_handle().window_id()));
    let tile = |name: &str| {
        nodes
            .iter()
            .find(|node| {
                node.info.role == SemanticRole::Checkbox && node.info.name.as_deref() == Some(name)
            })
            .unwrap_or_else(|| panic!("missing checkbox for {name}"))
    };
    let browser = tile("Browser");
    assert!(
        tile("Editor").focused,
        "the keyboard-focused tile is announced"
    );
    assert!(!browser.focused);
    assert_eq!(browser.info.checked, Some(false));
    assert!(!browser.info.disabled);
    let player = tile("Player");
    assert!(player.info.disabled);
    let result = cx
        .update(|window, app| dispatch_to_path(window, app, &player.path, SemanticAction::Toggle));
    assert_eq!(result, Err(ActionError::Disabled));
    assert_eq!(selected_names(cx, &view), Vec::<String>::new());

    cx.update(|window, app| dispatch_to_path(window, app, &browser.path, SemanticAction::Toggle))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(selected_names(cx, &view), vec!["Browser"]);
    let nodes = cx.update(|window, _| accessibility_tree(window.window_handle().window_id()));
    assert!(
        nodes.iter().any(|node| {
            node.info.role == SemanticRole::Checkbox
                && node.info.name.as_deref() == Some("Browser")
                && node.info.checked == Some(true)
                && node.path == browser.path
        }),
        "original {:?}, current {:?}",
        browser.path,
        nodes
            .iter()
            .filter(|node| node.info.name.as_deref() == Some("Browser"))
            .map(|node| &node.path)
            .collect::<Vec<_>>()
    );
    cx.update(|window, app| dispatch_to_path(window, app, &browser.path, SemanticAction::Toggle))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(selected_names(cx, &view), Vec::<String>::new());

    cx.update(|_, app| {
        view.update(app, |view, cx| {
            view.model.as_mut().unwrap().set_query("Terminal");
            cx.notify();
        });
    });
    cx.run_until_parked();
    let stale = cx
        .update(|window, app| dispatch_to_path(window, app, &browser.path, SemanticAction::Toggle));
    assert_eq!(stale, Err(ActionError::NotRegistered));
    assert_eq!(selected_names(cx, &view), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn short_dialog_scrolls_focused_sections_into_view(cx: &mut TestAppContext) {
    let settings = settings_with_media();
    let path = temp_settings("short-dialog", &settings);
    let (view, cx) = open(cx, config(path.clone(), None, true), &settings, true);
    cx.simulate_resize(size(px(400.0), px(340.0)));
    cx.run_until_parked();
    cx.simulate_keystrokes("tab tab tab tab");
    cx.run_until_parked();
    let (cancel_focused, footer_offset) = cx.update(|window, app| {
        let view = view.read(app);
        (
            view.handles.cancel.is_focused(window),
            f32::from(view.dialog_scroll.offset().y),
        )
    });
    assert!(cancel_focused);
    assert!(footer_offset < 0.0, "footer must scroll into view");

    cx.simulate_keystrokes("shift-tab shift-tab shift-tab shift-tab");
    cx.run_until_parked();
    let (name_focused, name_offset) = cx.update(|window, app| {
        let view = view.read(app);
        (
            view.name_input.focus_handle(app).is_focused(window),
            f32::from(view.dialog_scroll.offset().y),
        )
    });
    assert!(name_focused);
    assert!(
        name_offset > footer_offset,
        "name must scroll back into view"
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn sort_button_supports_keyboard_and_empty_form_skips_submit(cx: &mut TestAppContext) {
    let settings = settings_with_media();
    let path = temp_settings("sort-keyboard", &settings);
    let (view, cx) = open(cx, config(path.clone(), None, true), &settings, true);

    cx.simulate_keystrokes("tab tab space");
    assert!(read(cx, &view, |view| view
        .model
        .as_ref()
        .unwrap()
        .sort_descending()));
    cx.simulate_keystrokes("enter");
    assert!(!read(cx, &view, |view| view
        .model
        .as_ref()
        .unwrap()
        .sort_descending()));

    cx.simulate_keystrokes("tab tab");
    let primary_focused =
        cx.update(|window, app| view.read(app).handles.primary.is_focused(window));
    assert!(!primary_focused);
    assert!(!read(cx, &view, |view| view.closed));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn create_flow_names_selects_with_the_keyboard_and_saves(cx: &mut TestAppContext) {
    let settings = settings_with_media();
    let path = temp_settings("create", &settings);
    let (view, cx) = open(cx, config(path.clone(), None, true), &settings, true);

    // The name field has focus on open.
    cx.simulate_input("Work");
    assert_eq!(
        read(cx, &view, |view| view
            .model
            .as_ref()
            .unwrap()
            .name()
            .to_owned()),
        "Work"
    );
    // Enter does nothing until an app is selected.
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!read(cx, &view, |view| view.closed));

    // Name -> search -> sort -> grid.
    cx.simulate_keystrokes("tab tab tab");
    assert_eq!(focused_visible(cx, &view).as_deref(), Some("Browser"));
    cx.simulate_keystrokes("space right space");
    assert_eq!(selected_names(cx, &view), vec!["Browser", "Editor"]);
    // Player belongs to Media: focusable but not selectable.
    cx.simulate_keystrokes("right space");
    assert_eq!(focused_visible(cx, &view).as_deref(), Some("Player"));
    assert_eq!(selected_names(cx, &view), vec!["Browser", "Editor"]);
    // Enter toggles in the grid too.
    cx.simulate_keystrokes("right enter enter");
    assert_eq!(selected_names(cx, &view), vec!["Browser", "Editor"]);

    // Back to the name field and submit with Enter.
    cx.simulate_keystrokes("shift-tab shift-tab shift-tab enter");
    cx.run_until_parked();
    assert!(read(cx, &view, |view| view.closed));
    let saved = settings::try_load_from(&path).unwrap();
    let work = saved
        .app_groups
        .iter()
        .find(|group| group.name == "Work")
        .expect("the new group is saved");
    assert_eq!(
        work.executable_paths,
        vec![
            r"C:\Apps\browser.exe".to_owned(),
            r"C:\Apps\editor.exe".to_owned()
        ]
    );
    // The other group is untouched.
    assert!(saved.app_groups.iter().any(|group| group.id == "media"));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn escape_clears_the_search_first_and_then_cancels_without_saving(cx: &mut TestAppContext) {
    let settings = settings_with_media();
    let path = temp_settings("escape", &settings);
    let before = std::fs::read_to_string(&path).unwrap();
    let (view, cx) = open(cx, config(path.clone(), None, true), &settings, true);

    cx.simulate_keystrokes("tab");
    cx.simulate_input("term");
    let visible = read(cx, &view, |view| {
        view.model.as_ref().unwrap().visible().len()
    });
    assert_eq!(visible, 1);
    cx.simulate_input("zzz");
    let visible = read(cx, &view, |view| {
        view.model.as_ref().unwrap().visible().len()
    });
    assert_eq!(visible, 0);

    cx.simulate_keystrokes("escape");
    assert_eq!(
        read(cx, &view, |view| view
            .model
            .as_ref()
            .unwrap()
            .query()
            .to_owned()),
        ""
    );
    let search = cx.update(|_, app| view.read(app).search_input.read(app).value().to_owned());
    assert_eq!(search, "");
    assert!(!read(cx, &view, |view| view.closed));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(read(cx, &view, |view| view.closed));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn edit_mode_prefills_and_delete_asks_before_ungrouping(cx: &mut TestAppContext) {
    let mut settings = settings_with_media();
    settings.app_groups[0]
        .executable_paths
        .push(r"D:\Portable\viewer.exe".to_owned());
    let path = temp_settings("delete", &settings);
    let args = AppGroupEditorArgs {
        group_id: Some("media".to_owned()),
        ..AppGroupEditorArgs::default()
    };
    let target = catalog::edit_target(&settings, &args).unwrap();
    let (view, cx) = open(cx, config(path.clone(), target, true), &settings, true);

    assert_eq!(
        read(cx, &view, |view| view
            .model
            .as_ref()
            .unwrap()
            .name()
            .to_owned()),
        "Media"
    );
    assert_eq!(selected_names(cx, &view), vec!["Player", "viewer"]);
    assert!(read(cx, &view, EditorView::can_submit));

    // Name <- close <- (wrap) primary <- cancel <- delete.
    cx.simulate_keystrokes("shift-tab shift-tab shift-tab shift-tab");
    let delete_focused = cx.update(|window, app| view.read(app).handles.delete.is_focused(window));
    assert!(delete_focused);
    cx.simulate_keystrokes("enter");
    assert!(read(cx, &view, |view| view.confirming_delete));
    // The safe choice has focus; Escape backs out without deleting.
    let keep_focused =
        cx.update(|window, app| view.read(app).handles.confirm_keep.is_focused(window));
    assert!(keep_focused);
    cx.simulate_keystrokes("escape");
    assert!(!read(cx, &view, |view| view.confirming_delete));
    assert!(!read(cx, &view, |view| view.closed));

    cx.simulate_keystrokes("enter tab enter");
    cx.run_until_parked();
    assert!(read(cx, &view, |view| view.closed));
    let saved = settings::try_load_from(&path).unwrap();
    assert_eq!(saved.app_groups.len(), 0);
    for member in [r"C:\Apps\player.exe", r"D:\Portable\viewer.exe"] {
        assert!(saved.user_pinned_apps.iter().any(|pin| pin == member));
    }
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn edit_mode_removes_a_member_and_saves(cx: &mut TestAppContext) {
    let mut settings = settings_with_media();
    settings.app_groups[0]
        .executable_paths
        .push(r"C:\Apps\terminal.exe".to_owned());
    let path = temp_settings("remove", &settings);
    let args = AppGroupEditorArgs {
        group_id: Some("media".to_owned()),
        ..AppGroupEditorArgs::default()
    };
    let target = catalog::edit_target(&settings, &args).unwrap();
    let (view, cx) = open(cx, config(path.clone(), target, true), &settings, true);

    // Grid: Browser, Editor, Player, Terminal. Deselect Player.
    cx.simulate_keystrokes("tab tab tab right right space");
    assert_eq!(selected_names(cx, &view), vec!["Terminal"]);
    cx.update(|window, app| view.update(app, |view, cx| view.submit(window, cx)));
    cx.run_until_parked();
    assert!(read(cx, &view, |view| view.closed));
    let saved = settings::try_load_from(&path).unwrap();
    assert_eq!(saved.app_groups.len(), 1);
    assert_eq!(saved.app_groups[0].name, "Media");
    assert_eq!(
        saved.app_groups[0].executable_paths,
        vec![r"C:\Apps\terminal.exe".to_owned()]
    );
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

// Debug selectors (`debug_bounds`) are compiled out of release test builds.
#[cfg(debug_assertions)]
#[gpui::test]
fn group_members_stay_visible_above_the_installed_app_catalog(cx: &mut TestAppContext) {
    let settings = settings_with_media();
    let path = temp_settings("filter", &settings);
    let (view, cx) = open(cx, config(path.clone(), None, true), &settings, true);

    cx.simulate_keystrokes("tab tab tab space right space");
    cx.run_until_parked();
    assert!(cx.debug_bounds("app-group-members").is_some());
    assert!(cx.debug_bounds("app-group-installed-apps").is_some());
    assert_eq!(
        read(cx, &view, |view| view
            .model
            .as_ref()
            .unwrap()
            .visible()
            .len()),
        4
    );

    let browser_key = read(cx, &view, |view| {
        view.model.as_ref().unwrap().selected_keys()[0].clone()
    });
    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let model = view.model.as_mut().unwrap();
            model.set_query("terminal");
            model.toggle_key(&browser_key);
            cx.notify();
        });
    });
    assert_eq!(
        read(cx, &view, |view| view
            .model
            .as_ref()
            .unwrap()
            .visible()
            .len()),
        1
    );
    assert_eq!(selected_names(cx, &view), vec!["Editor"]);
    assert!(cx.debug_bounds("app-group-members").is_some());

    cx.update(|_, app| {
        view.update(app, |view, cx| {
            let model = view.model.as_mut().unwrap();
            model.set_query("");
            cx.notify();
        });
    });
    cx.update(|_, app| view.update(app, EditorView::toggle_sort));
    let first = read(cx, &view, |view| {
        view.model
            .as_ref()
            .unwrap()
            .visible_entry(0)
            .map(|entry| entry.display_name.clone())
    });
    assert_eq!(first.as_deref(), Some("Terminal"));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[gpui::test]
fn a_name_typed_while_loading_survives_the_catalog(cx: &mut TestAppContext) {
    let settings = settings_with_media();
    let path = temp_settings("loading", &settings);
    let (view, cx) = open(cx, config(path.clone(), None, false), &settings, false);

    assert!(read(cx, &view, |view| view.model.is_none()));
    cx.simulate_input("Games");
    assert!(!read(cx, &view, EditorView::can_submit));
    let catalog = catalog::build_catalog(&apps(), &settings, None, &[], by_exe, no_pin);
    cx.update(|_, app| view.update(app, |view, cx| view.install_catalog(catalog, cx)));
    cx.run_until_parked();
    assert_eq!(
        read(cx, &view, |view| view
            .model
            .as_ref()
            .unwrap()
            .name()
            .to_owned()),
        "Games"
    );
    let placeholder_count = read(cx, &view, |view| {
        view.model.as_ref().unwrap().search_placeholder_count()
    });
    assert_eq!(placeholder_count, 4);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
