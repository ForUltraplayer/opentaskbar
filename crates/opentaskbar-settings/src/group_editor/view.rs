//! The app-group editor window (`--app-group-editor`).
//!
//! A borderless, topmost, transparent window covers the dock monitor's work
//! area: it paints the dimming scrim and centres the dialog above the dock.
//! Installed apps are enumerated and matched on a worker thread while the
//! dialog already accepts a name; icons stream in afterwards. Saving re-reads
//! the settings under the write lock, applies one core edit, broadcasts the
//! dock reload and exits.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, AppContext, Context, Div, Entity, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyBinding, KeyDownEvent, MouseButton,
    ParentElement, Render, RenderImage, ScrollHandle, SharedString, StatefulInteractiveElement,
    Styled, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, actions, div, img, point, prelude::FluentBuilder, px, rgba,
};
use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{self, AppGroupEditorArgs, AppTheme, DockSettings};
use opentaskbar_design::fonts;
use opentaskbar_design::icons::{AppIcon, glyph_for_icon};
use opentaskbar_design::tokens::{ElevationTokens, TypeRole};
use plainui::components::text_input::TextInputState;
use plainui::components::{Button, ButtonVariant};
use plainui::style::Style;

use super::catalog::{self, Catalog, EditTarget};
use super::layout::{self, Palette};
use super::model::{EditorModel, Entry, NavMove, SelectionSummary};
use super::persist::{self, EditorCommit};

/// Give PlainUI's accessible tile a stable identity when member rows are inserted.
struct AccessibleEditorTile {
    id: SharedString,
    element: plainui::accessibility::AccessibleElement,
}

impl gpui::Element for AccessibleEditorTile {
    type RequestLayoutState = gpui::LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        Some(self.id.clone().into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, gpui::LayoutId) {
        self.element.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        layout: &mut gpui::LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .prepaint(id, inspector, bounds, layout, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&gpui::GlobalElementId>,
        inspector: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        layout: &mut gpui::LayoutId,
        prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }
}

actions!(
    app_group_editor,
    [FocusNextControl, FocusPreviousControl, DismissEditor]
);

/// Window title; also how a second launch finds the open editor.
const WINDOW_TITLE: &str = "OpenTaskbar app group editor";
/// Named mutex that keeps the editor single-instance per session.
const INSTANCE_MUTEX: &str = "Local\\OpenTaskbarAppGroupEditor";

/// Opens the editor and runs until it closes. Returns immediately when an
/// editor is already open (that one is focused) or the edited group is gone.
/// Opens the editor with the settings snapshot the process already loaded.
pub fn run_app_group_editor(args: AppGroupEditorArgs, snapshot: DockSettings) {
    let Some(_instance) = acquire_instance() else {
        opentaskbar_core::log::info("App group editor: focused the open editor");
        return;
    };
    let Ok(target) = catalog::edit_target(&snapshot, &args) else {
        opentaskbar_core::log::warn(format!(
            "App group editor: group '{}' no longer exists",
            args.group_id.as_deref().unwrap_or_default()
        ));
        return;
    };
    let is_dark = match snapshot.theme {
        AppTheme::Dark => true,
        AppTheme::Light => false,
        AppTheme::System | AppTheme::Unknown => {
            opentaskbar_design::windows_palette::system_is_dark()
        }
    };
    let palette = Palette::for_dark(is_dark);
    let family = SharedString::from(if snapshot.ui_font_family.trim().is_empty() {
        fonts::native_ui_face().to_owned()
    } else {
        snapshot.ui_font_family.clone()
    });
    let work_area = args
        .monitor_work_area
        .or_else(win32::cursor_work_area)
        .or_else(win32::primary_work_area);
    let dock_reserve_px = args.dock_reserve_px.unwrap_or(0).max(0) as f32;
    let reduced_motion = !opentaskbar_platform::win32_helpers::client_area_animations_enabled();
    let platform = match gpui_platform_windows::WindowsPlatform::new(false) {
        Ok(platform) => platform,
        Err(error) => {
            opentaskbar_core::log::error(format!(
                "App group editor: failed to initialize the platform: {error:#}"
            ));
            return;
        }
    };
    gpui::Application::with_platform(std::rc::Rc::new(platform))
        .with_assets(fonts::EmbeddedAssets)
        .run(move |cx: &mut App| {
            let _ = fonts::load_bundled_fonts(cx);
            plainui::components::text_input::bind_keys(cx);
            cx.bind_keys([
                KeyBinding::new("tab", FocusNextControl, None),
                KeyBinding::new("shift-tab", FocusPreviousControl, None),
                KeyBinding::new("escape", DismissEditor, None),
            ]);
            plainui::theme::set_global_theme(input_theme(&palette, is_dark));
            let placement = work_area.and_then(|area| win32::locate_display(cx, area));
            let bounds = placement
                .as_ref()
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| {
                    gpui::Bounds::centered(None, gpui::size(px(900.0), px(700.0)), cx)
                });
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(WINDOW_TITLE.into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                focus: true,
                show: true,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                display_id: placement.as_ref().map(|(id, _)| *id),
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let snapshot = snapshot.clone();
            let target = target.clone();
            let seeds = args.seed_specs.clone();
            let family = family.clone();
            let opened = cx.open_window(options, move |window, cx| {
                if let Some(area) = work_area {
                    win32::cover_work_area(window, area);
                }
                let config = EditorConfig {
                    settings_path: settings::settings_path(),
                    palette,
                    family,
                    tile_height: layout::tile_height(fonts::scaled_size(1.0)),
                    text_scale: fonts::scaled_size(1.0),
                    reduced_motion,
                    dock_reserve_px,
                    target,
                };
                let view = cx.new(|cx| EditorView::new(config, window, cx));
                view.update(cx, |view, cx| {
                    view.start_worker(snapshot, seeds, window, cx);
                });
                view
            });
            cx.spawn(async move |cx| {
                let result = opened.await;
                cx.update(|cx| match result {
                    Ok(handle) => {
                        cx.activate(true);
                        let _ = handle.update(cx, |view, window, cx| {
                            window.activate_window();
                            view.focus_initial(window, cx);
                        });
                    }
                    Err(error) => {
                        opentaskbar_core::log::error(format!(
                            "App group editor: window creation failed: {error}"
                        ));
                        cx.quit();
                    }
                });
            })
            .detach();
        });
}

/// PlainUI theme for the two text inputs, built from the dialog palette.
fn input_theme(palette: &Palette, is_dark: bool) -> plainui::theme::Theme {
    let mut theme = if is_dark {
        plainui::theme::Theme::dark()
    } else {
        plainui::theme::Theme::light()
    };
    let colors = &mut theme.colors;
    colors.input = hsla(palette.field);
    colors.input_foreground = hsla(palette.text);
    colors.input_border = hsla(palette.line);
    colors.focus_ring = hsla(palette.accent);
    colors.muted_foreground = hsla(palette.placeholder);
    colors.selection = hsla((palette.accent & 0xffff_ff00) | 0x55);
    colors.primary = hsla(palette.accent);
    colors.primary_foreground = hsla(palette.on_accent);
    theme
}

pub(crate) fn hsla(color: u32) -> gpui::Hsla {
    rgba(color).into()
}

/// Converts the icon cache's premultiplied BGRA to the straight-alpha BGRA
/// GPUI expects, in place.
pub(crate) fn unpremultiply_bgra(pixels: &mut [u8]) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha > 0 && alpha < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

fn render_image(width: u32, height: u32, mut bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    unpremultiply_bgra(&mut bgra);
    let image = image::RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(image)])))
}

/// Worker output shared with the UI thread.
#[derive(Default)]
struct WorkerShared {
    catalog: Mutex<Option<Catalog>>,
    icons: Mutex<Vec<(String, Arc<RenderImage>)>>,
    done: AtomicBool,
}

/// Fixed inputs of the view.
struct EditorConfig {
    /// Settings file the editor commits to.
    settings_path: std::path::PathBuf,
    palette: Palette,
    family: SharedString,
    tile_height: f32,
    text_scale: f32,
    reduced_motion: bool,
    dock_reserve_px: f32,
    target: Option<EditTarget>,
}

/// Keyboard-reachable controls, in Tab order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Close,
    Name,
    Search,
    Sort,
    Grid,
    Delete,
    Cancel,
    Primary,
    ConfirmKeep,
    ConfirmDelete,
}

impl Control {
    /// Direct child of the dialog scroll area containing this control.
    fn dialog_section(self) -> Option<usize> {
        match self {
            Self::Close => Some(0),
            Self::Name => Some(1),
            Self::Search | Self::Sort => Some(2),
            Self::Grid => Some(3),
            Self::Delete | Self::Cancel | Self::Primary => Some(4),
            Self::ConfirmKeep | Self::ConfirmDelete => None,
        }
    }
}

struct Handles {
    close: FocusHandle,
    sort: FocusHandle,
    grid: FocusHandle,
    delete: FocusHandle,
    cancel: FocusHandle,
    primary: FocusHandle,
    confirm_keep: FocusHandle,
    confirm_delete: FocusHandle,
}

pub(crate) struct EditorView {
    config: EditorConfig,
    model: Option<EditorModel>,
    icons: HashMap<String, Arc<RenderImage>>,
    shared: Arc<WorkerShared>,
    name_input: Entity<TextInputState>,
    search_input: Entity<TextInputState>,
    input_direction: plainui::text::text_engine::ParagraphDirection,
    handles: Handles,
    grid_scroll: ScrollHandle,
    dialog_scroll: ScrollHandle,
    columns: usize,
    grid_height: f32,
    error: Option<SharedString>,
    confirming_delete: bool,
    saving: bool,
    /// Set once the editor has asked the app to quit.
    closed: bool,
}

impl EditorView {
    fn new(config: EditorConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let palette = config.palette;
        let view = cx.entity().downgrade();
        let name_value = config
            .target
            .as_ref()
            .map(|target| target.name.clone())
            .unwrap_or_default();
        let name_input = {
            let on_change = view.clone();
            let on_submit = view.clone();
            let paragraph_dir =
                plainui::text::text_engine::ParagraphDirection::from_style_direction(
                    crate::render::style_direction(),
                );
            cx.new(|cx| {
                let mut input = TextInputState::new(cx)
                    .placeholder(loc::t(loc::Key::AppGroupEditorNamePlaceholder))
                    .character_limit(opentaskbar_core::settings::GROUP_NAME_MAX_CHARS)
                    .accessible_label(loc::t(loc::Key::AppGroupEditorNameLabel))
                    .paragraph_direction(paragraph_dir)
                    .style(input_style(&palette, 48.0, 13.0))
                    .on_change(move |value, _, app| {
                        let _ = on_change.update(app, |this, cx| {
                            if let Some(model) = this.model.as_mut() {
                                model.set_name(value);
                            }
                            this.error = None;
                            cx.notify();
                        });
                    })
                    .on_submit(move |_, window, app| {
                        let _ = on_submit.update(app, |this, cx| this.submit(window, cx));
                    });
                let _ = input.set_value(name_value);
                input
            })
        };
        let style_dir = crate::render::style_direction();
        let paragraph_dir =
            plainui::text::text_engine::ParagraphDirection::from_style_direction(style_dir);
        let search_input = Self::build_search_input(
            &palette,
            style_dir,
            loc::t(loc::Key::AppGroupEditorSearchLabel).to_owned(),
            String::new(),
            cx,
        );
        let _ = window;
        Self {
            config,
            model: None,
            icons: HashMap::new(),
            shared: Arc::new(WorkerShared::default()),
            name_input,
            search_input,
            input_direction: paragraph_dir,
            handles: Handles {
                close: cx.focus_handle(),
                sort: cx.focus_handle(),
                grid: cx.focus_handle(),
                delete: cx.focus_handle(),
                cancel: cx.focus_handle(),
                primary: cx.focus_handle(),
                confirm_keep: cx.focus_handle(),
                confirm_delete: cx.focus_handle(),
            },
            grid_scroll: ScrollHandle::new(),
            dialog_scroll: ScrollHandle::new(),
            columns: 5,
            grid_height: 0.0,
            error: None,
            confirming_delete: false,
            saving: false,
            closed: false,
        }
    }

    /// Enumerates and matches apps, then rasterizes icons, off the UI
    /// thread; a short UI-side poll installs whatever has arrived.
    fn start_worker(
        &mut self,
        snapshot: opentaskbar_core::settings::DockSettings,
        seeds: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let icon_px = (layout::TILE_ICON * window.scale_factor())
            .round()
            .max(16.0) as u32;
        let shared = Arc::clone(&self.shared);
        let target = self.config.target.clone();
        let spawned = std::thread::Builder::new()
            .name("app-group-editor-catalog".into())
            .spawn(move || {
                let _com = opentaskbar_platform::com::ComApartment::sta();
                let started = std::time::Instant::now();
                let apps = opentaskbar_platform::installed_apps::enumerate_installed_apps();
                let catalog = catalog::build_catalog(
                    &apps,
                    &snapshot,
                    target.as_ref(),
                    &seeds,
                    opentaskbar_platform::installed_apps::AppIdentityKeys::matches_spec,
                    catalog::resolve_pin,
                );
                opentaskbar_core::log::info(format!(
                    "App group editor: {} apps ready in {} ms",
                    apps.len(),
                    started.elapsed().as_millis()
                ));
                // Selected apps first: they also feed the dock-icon preview.
                let mut sources = catalog.icon_sources.clone();
                let selected: std::collections::HashSet<String> = catalog
                    .model
                    .entries()
                    .iter()
                    .filter(|entry| entry.selected)
                    .map(|entry| entry.key.clone())
                    .collect();
                sources.sort_by_key(|(key, _)| !selected.contains(key));
                if let Ok(mut slot) = shared.catalog.lock() {
                    *slot = Some(catalog);
                }
                for (key, source) in sources {
                    let image =
                        opentaskbar_platform::installed_apps::rasterize_app_icon(&source, icon_px)
                            .and_then(|(width, height, bgra)| render_image(width, height, bgra));
                    if let Some(image) = image
                        && let Ok(mut icons) = shared.icons.lock()
                    {
                        icons.push((key, image));
                    }
                }
                shared.done.store(true, Ordering::Release);
            });
        if let Err(error) = spawned {
            opentaskbar_core::log::error(format!(
                "App group editor: worker thread failed to start: {error}"
            ));
            self.shared.done.store(true, Ordering::Release);
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let keep_polling = this.update(cx, Self::drain_worker).unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    /// Installs worker output; returns whether more is expected.
    fn drain_worker(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        if self.model.is_none() {
            let catalog = self
                .shared
                .catalog
                .lock()
                .ok()
                .and_then(|mut slot| slot.take());
            if let Some(catalog) = catalog {
                self.install_catalog(catalog, cx);
                changed = true;
            }
        }
        let done = self.shared.done.load(Ordering::Acquire);
        if let Ok(mut icons) = self.shared.icons.lock()
            && !icons.is_empty()
        {
            self.icons.extend(icons.drain(..));
            changed = true;
        }
        if changed {
            cx.notify();
        }
        !(done && self.model.is_some() && self.shared_icons_empty())
    }

    /// Takes over the worker's model, keeping what the user typed while the
    /// list was loading.
    fn install_catalog(&mut self, catalog: Catalog, cx: &mut Context<Self>) {
        let mut model = catalog.model;
        model.set_name(self.name_input.read(cx).value());
        let query = self.search_input.read(cx).value().to_owned();
        if !query.is_empty() {
            model.set_query(&query);
        }
        let count = model.search_placeholder_count().to_string();
        self.search_input.update(cx, |input, cx| {
            if input.set_placeholder(loc::t(
                loc::Key::AppGroupEditorSearchPlaceholder.arg(&count),
            )) {
                cx.notify();
            }
        });
        self.model = Some(model);
        cx.notify();
    }

    /// Asks the app to quit once (tests only record the request).
    fn close(&mut self, cx: &mut Context<Self>) {
        self.closed = true;
        #[cfg(not(test))]
        cx.quit();
        #[cfg(test)]
        cx.notify();
    }

    fn shared_icons_empty(&self) -> bool {
        self.shared
            .icons
            .lock()
            .map(|icons| icons.is_empty())
            .unwrap_or(true)
    }

    fn focus_initial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.name_input.focus_handle(cx);
        self.dialog_scroll.scroll_to_item(1);
        handle.focus(window, cx);
    }

    // ------------------------------------------------------------------
    // Actions
    // ------------------------------------------------------------------

    fn is_edit(&self) -> bool {
        self.config.target.is_some()
    }

    fn can_submit(&self) -> bool {
        !self.saving && self.model.as_ref().is_some_and(EditorModel::can_submit)
    }

    fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_submit() || self.confirming_delete {
            return;
        }
        let Some(model) = self.model.as_ref() else {
            return;
        };
        self.run_commit(EditorCommit::Upsert(model.submit()), cx);
    }

    fn run_commit(&mut self, commit: EditorCommit, cx: &mut Context<Self>) {
        self.saving = true;
        self.error = None;
        cx.notify();
        let path = self.config.settings_path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { persist::commit(&path, &commit) })
                .await;
            let _ = this.update(cx, |view, cx| match result {
                Ok(id) => {
                    opentaskbar_core::log::info(format!("App group editor: saved group '{id}'"));
                    #[cfg(not(test))]
                    crate::notify_docks_reload();
                    view.close(cx);
                }
                Err(error) => {
                    opentaskbar_core::log::error(format!(
                        "App group editor: saving failed: {error}"
                    ));
                    view.saving = false;
                    view.confirming_delete = false;
                    view.error = Some(loc::t(loc::Key::AppGroupEditorSaveError).into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.saving {
            self.close(cx);
        }
    }

    fn toggle_sort(&mut self, cx: &mut Context<Self>) {
        if let Some(model) = self.model.as_mut() {
            model.toggle_sort();
            self.scroll_grid_to_top();
            cx.notify();
        }
    }

    fn toggle_visible(&mut self, visible_index: usize, cx: &mut Context<Self>) {
        let Some(key) = self
            .model
            .as_ref()
            .and_then(|model| model.visible_entry(visible_index))
            .map(|entry| entry.key.clone())
        else {
            return;
        };
        self.toggle_tile(&key, Some(visible_index), cx);
    }

    fn toggle_tile(
        &mut self,
        key: &str,
        visible_index: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(model) = self.model.as_mut() else {
            return false;
        };
        let was_filtered = model.selected_only();
        let focused = model
            .focus_index()
            .and_then(|index| model.visible_entry(index))
            .is_some_and(|entry| entry.key == key);
        let toggled = match visible_index {
            Some(index)
                if model
                    .visible_entry(index)
                    .is_some_and(|entry| entry.key == key) =>
            {
                model.toggle_visible(index)
            }
            None if model.selected_keys().iter().any(|selected| selected == key) => {
                model.toggle_key(key)
            }
            _ => None,
        };
        if toggled.is_some() {
            if was_filtered && !model.selected_only() {
                self.search_input.update(cx, |input, cx| {
                    if input.set_value("") {
                        cx.notify();
                    }
                });
            }
            self.error = None;
            if focused {
                self.scroll_focused_grid_item();
            }
            cx.notify();
            return true;
        }
        false
    }

    fn request_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_edit() || self.saving {
            return;
        }
        self.confirming_delete = true;
        // The safe choice takes focus.
        self.handles.confirm_keep.focus(window, cx);
        cx.notify();
    }

    fn close_delete_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirming_delete = false;
        self.handles.delete.focus(window, cx);
        cx.notify();
    }

    fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.config.target.as_ref() else {
            return;
        };
        let id = target.id.clone();
        self.run_commit(EditorCommit::Ungroup(id), cx);
    }

    fn scroll_grid_to_top(&self) {
        self.grid_scroll.set_offset(point(px(0.0), px(0.0)));
    }

    fn scroll_focused_grid_item(&self) {
        let Some(model) = self.model.as_ref() else {
            return;
        };
        if let Some(index) = model.focus_index() {
            let columns = self.columns.max(1);
            // The scroll container has a heading, member rows, another heading,
            // and then catalog rows as its direct children.
            let member_rows = model.selected_keys().len().div_ceil(columns);
            self.grid_scroll
                .scroll_to_item(2 + member_rows + index / columns);
        }
    }

    fn move_grid_focus(&mut self, direction: NavMove, cx: &mut Context<Self>) {
        let Some(model) = self.model.as_mut() else {
            return;
        };
        if model.move_focus(direction) {
            self.scroll_focused_grid_item();
        }
        cx.notify();
    }

    fn on_grid_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.control || keystroke.modifiers.alt {
            return;
        }
        let rtl = opentaskbar_core::i18n::direction().is_rtl();
        let direction = match keystroke.key.as_str() {
            "left" => Some(if rtl { NavMove::Right } else { NavMove::Left }),
            "right" => Some(if rtl { NavMove::Left } else { NavMove::Right }),
            "up" => Some(NavMove::Up),
            "down" => Some(NavMove::Down),
            "home" => Some(NavMove::Home),
            "end" => Some(NavMove::End),
            "pageup" => Some(NavMove::PageUp),
            "pagedown" => Some(NavMove::PageDown),
            _ => None,
        };
        if let Some(direction) = direction {
            self.move_grid_focus(direction, cx);
            cx.stop_propagation();
            return;
        }
        if matches!(keystroke.key.as_str(), "space" | "enter") {
            let focused = self.model.as_ref().and_then(EditorModel::focus_index);
            match focused {
                Some(index) => self.toggle_visible(index, cx),
                None => self.move_grid_focus(NavMove::Home, cx),
            }
            cx.stop_propagation();
        }
    }

    // ------------------------------------------------------------------
    // Focus order
    // ------------------------------------------------------------------

    fn focus_order(&self) -> Vec<Control> {
        if self.confirming_delete {
            return vec![Control::ConfirmKeep, Control::ConfirmDelete];
        }
        let mut order = vec![
            Control::Close,
            Control::Name,
            Control::Search,
            Control::Sort,
            Control::Grid,
        ];
        if self.is_edit() {
            order.push(Control::Delete);
        }
        order.push(Control::Cancel);
        if self.can_submit() {
            order.push(Control::Primary);
        }
        order
    }

    fn handle_for(&self, control: Control, cx: &App) -> FocusHandle {
        match control {
            Control::Close => self.handles.close.clone(),
            Control::Name => self.name_input.focus_handle(cx),
            Control::Search => self.search_input.focus_handle(cx),
            Control::Sort => self.handles.sort.clone(),
            Control::Grid => self.handles.grid.clone(),
            Control::Delete => self.handles.delete.clone(),
            Control::Cancel => self.handles.cancel.clone(),
            Control::Primary => self.handles.primary.clone(),
            Control::ConfirmKeep => self.handles.confirm_keep.clone(),
            Control::ConfirmDelete => self.handles.confirm_delete.clone(),
        }
    }

    fn cycle_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.focus_order();
        if order.is_empty() {
            return;
        }
        let current = order
            .iter()
            .position(|control| self.handle_for(*control, cx).contains_focused(window, cx));
        let next = match (current, forward) {
            (None, true) => 0,
            (None, false) => order.len() - 1,
            (Some(index), true) => (index + 1) % order.len(),
            (Some(index), false) => (index + order.len() - 1) % order.len(),
        };
        let control = order[next];
        if control == Control::Grid
            && let Some(model) = self.model.as_mut()
            && model.focus_index().is_none()
        {
            model.focus_visible(0);
        }
        if control == Control::Grid {
            self.scroll_focused_grid_item();
        }
        if let Some(section) = control.dialog_section() {
            self.dialog_scroll.scroll_to_item(section);
        }
        self.handle_for(control, cx).focus(window, cx);
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirming_delete {
            self.close_delete_confirm(window, cx);
            return;
        }
        let search_focused = self
            .search_input
            .focus_handle(cx)
            .contains_focused(window, cx);
        if search_focused && !self.search_input.read(cx).value().is_empty() {
            self.search_input.update(cx, |input, cx| {
                if input.set_value("") {
                    cx.notify();
                }
            });
            if let Some(model) = self.model.as_mut() {
                model.set_query("");
            }
            self.scroll_grid_to_top();
            cx.notify();
            return;
        }
        self.cancel(cx);
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    fn ring_visible(&self, handle: &FocusHandle, window: &Window) -> bool {
        handle.is_focused(window) && window.shows_focus_visible()
    }

    /// Keep the editor's focus order while PlainUI owns button interaction.
    #[allow(clippy::too_many_arguments)]
    fn button_shell(
        &self,
        id: &'static str,
        handle: &FocusHandle,
        enabled: bool,
        radius: f32,
        window: &Window,
        cx: &mut Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + Clone + 'static,
    ) -> Button {
        let palette = self.config.palette;
        let ring = enabled && self.ring_visible(handle, window);
        let on_key = activate.clone();
        let button = Button::with_id(id, "")
            .variant(ButtonVariant::Ghost)
            .disabled(!enabled)
            .style(Style::new().rounded(radius).px(0.0).py(0.0))
            .customize(move |shell| {
                shell.relative().flex_none().when(ring, |shell| {
                    shell.child(focus_ring(radius, palette.accent))
                })
            })
            .on_click(cx.listener(move |this, _, window, cx| activate(this, window, cx)))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if enabled && matches!(event.keystroke.key.as_str(), "space" | "enter") {
                    on_key(this, window, cx);
                    cx.stop_propagation();
                }
            }));
        if enabled {
            button.focus_handle(handle.clone())
        } else {
            button
        }
    }

    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.config.palette;
        let title = if self.is_edit() {
            loc::t(loc::Key::AppGroupEditorEditTitle)
        } else {
            loc::t(loc::Key::AppGroupEditorCreateTitle)
        };
        let close = self
            .button_shell(
                "close",
                &self.handles.close,
                true,
                layout::CONTROL_RADIUS,
                window,
                cx,
                |this, _, cx| this.cancel(cx),
            )
            .style(
                Style::new()
                    .w(36.0)
                    .h(36.0)
                    .rounded(layout::CONTROL_RADIUS)
                    .px(0.0)
                    .py(0.0),
            )
            .hover_style(Style::new().bg(hsla(palette.hover).into()))
            .accessible_label(loc::t(loc::Key::Close))
            .tooltip(loc::t(loc::Key::Close))
            .content(glyph(AppIcon::Close, 15.0, palette.text));
        div()
            .flex()
            .items_center()
            .gap(px(13.0))
            .pt(px(20.0))
            .pb(px(18.0))
            .px(px(layout::PAD))
            .child(glyph(AppIcon::Group, 23.0, palette.accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(fonts::scaled_role_size(TypeRole::SectionTitle)))
                    .line_height(px(fonts::scaled_role_line_height(TypeRole::SectionTitle)))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_ellipsis()
                    .child(title),
            )
            .child(close)
            .into_any_element()
    }

    fn render_preview(&self) -> AnyElement {
        let palette = self.config.palette;
        // The dock mosaic shows the first four apps in selection order.
        let selected: Vec<Option<Arc<RenderImage>>> = self
            .model
            .as_ref()
            .map(|model| {
                model
                    .selected_keys()
                    .iter()
                    .take(4)
                    .map(|key| self.icons.get(key).cloned())
                    .collect()
            })
            .unwrap_or_default();
        let slots = layout::mosaic_slots(selected.len());
        let inner = div().relative().size(px(38.0));
        let inner = if slots.is_empty() {
            inner.flex().items_center().justify_center().child(glyph(
                AppIcon::Group,
                24.0,
                palette.muted,
            ))
        } else {
            inner.children(slots.into_iter().zip(selected).map(|((x, y, edge), icon)| {
                let slot = div().absolute().left(px(x)).top(px(y)).size(px(edge));
                match icon {
                    Some(icon) => slot.child(img(icon).size(px(edge))).into_any_element(),
                    None => slot
                        .rounded(px(edge * 0.22))
                        .bg(rgba(palette.hover))
                        .into_any_element(),
                }
            }))
        };
        div()
            .id("preview")
            .debug_selector(|| "app-group-preview".to_owned())
            .size(px(layout::PREVIEW_TILE))
            .flex_none()
            .p(px(4.0))
            .rounded(px(13.0))
            .border_1()
            .border_color(rgba(palette.tile_border))
            .bg(gpui::linear_gradient(
                180.0,
                gpui::linear_color_stop(hsla(palette.tile_top), 0.0),
                gpui::linear_color_stop(hsla(palette.tile_bottom), 1.0),
            ))
            .shadow(vec![crate::components::shadow_layer(
                hsla(palette.shadow_near),
                ElevationTokens::PREVIEW,
            )])
            .tooltip(tooltip(
                loc::t(loc::Key::AppGroupEditorPreviewLabel),
                palette,
            ))
            .child(inner)
            .into_any_element()
    }

    fn render_input(
        &self,
        input: &Entity<TextInputState>,
        leading: Option<AppIcon>,
        window: &Window,
        cx: &App,
    ) -> Div {
        let palette = self.config.palette;
        let focused = input.focus_handle(cx).contains_focused(window, cx);
        let rtl = opentaskbar_core::i18n::direction().is_rtl();
        div()
            .relative()
            .w_full()
            .child(input.clone())
            .when_some(leading, |field, leading| {
                field.child(
                    div()
                        .absolute()
                        .when(rtl, |el| el.right(px(14.0)))
                        .when(!rtl, |el| el.left(px(14.0)))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(glyph(leading, 16.0, palette.muted)),
                )
            })
            // The prototype's focus underline: 2 px accent inside the bottom edge.
            .when(focused, |field| {
                field.child(
                    div()
                        .absolute()
                        .left(px(1.0))
                        .right(px(1.0))
                        .bottom(px(1.0))
                        .h(px(2.0))
                        .rounded_b(px(9.0))
                        .bg(rgba(palette.accent)),
                )
            })
    }

    fn render_identity(&self, window: &Window, cx: &App) -> AnyElement {
        let rtl = opentaskbar_core::i18n::direction().is_rtl();
        div()
            .mx(px(layout::PAD))
            .flex()
            .when(rtl, gpui::Styled::flex_row_reverse)
            .items_end()
            .gap(px(14.0))
            .child(self.render_preview())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(loc::t(loc::Key::AppGroupEditorNameLabel)),
                    )
                    .child(div().mt(px(7.0)).child(self.render_input(
                        &self.name_input,
                        None,
                        window,
                        cx,
                    ))),
            )
            .into_any_element()
    }

    fn render_tools(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.config.palette;
        let descending = self
            .model
            .as_ref()
            .is_some_and(EditorModel::sort_descending);
        let label = if descending {
            loc::t(loc::Key::AppGroupEditorSortDescending)
        } else {
            loc::t(loc::Key::AppGroupEditorSortAscending)
        };
        let loaded = self.model.is_some();
        let sort = self
            .button_shell(
                "sort",
                &self.handles.sort,
                loaded,
                layout::CONTROL_RADIUS,
                window,
                cx,
                |this, _, cx| this.toggle_sort(cx),
            )
            .style(
                Style::new()
                    .h(layout::input_height(42.0, 10.0, self.config.text_scale))
                    .px(13.0)
                    .py(0.0)
                    .rounded(layout::CONTROL_RADIUS)
                    .bg(hsla(palette.tool_bg).into())
                    .border_width(1.0)
                    .border_color(hsla(palette.line).into()),
            )
            .hover_style(
                Style::new().bg(hsla(if loaded {
                    palette.hover
                } else {
                    palette.tool_bg
                })
                .into()),
            )
            .tooltip(loc::t(loc::Key::AppGroupEditorSortTooltip))
            .accessible_label(label)
            .content(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgba(if loaded { palette.text } else { palette.muted }))
                    .child(glyph(AppIcon::Sort, 16.0, palette.text))
                    .child(label),
            );
        div()
            .mx(px(layout::PAD))
            .mt(px(16.0))
            .mb(px(12.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_1().min_w_0().child(self.render_input(
                &self.search_input,
                Some(AppIcon::Search),
                window,
                cx,
            )))
            .child(sort)
            .into_any_element()
    }

    fn render_tile(
        &self,
        entry: Entry,
        visible_index: Option<usize>,
        id_prefix: &str,
        focused: bool,
        ring: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.config.palette;
        let motion = !self.config.reduced_motion;
        let selectable = entry.selectable();
        let selected = entry.selected;
        let key = entry.key.clone();
        let icon = self.icons.get(&key).cloned();
        let tile_id = SharedString::from(format!("{id_prefix}-{key}"));
        let group = tile_id.clone();
        let icon_element = {
            let base = div()
                .relative()
                .size(px(layout::TILE_ICON))
                .flex_none()
                .when(!selectable, |icon| icon.opacity(0.5));
            let base = match icon {
                Some(icon) => base.child(img(icon).size(px(layout::TILE_ICON))),
                None => base
                    .rounded(px(9.0))
                    .bg(rgba(palette.hover))
                    .child(glyph(AppIcon::Group, 18.0, palette.muted).size_full()),
            };
            if motion && selectable {
                base.group_hover(group.clone(), |style| style.top(px(-2.0)))
            } else {
                base
            }
        };
        let (bg, hover_bg, border) = if selected {
            (palette.selected_bg, palette.selected_hover, palette.accent)
        } else {
            (0x0000_0000, palette.hover, 0x0000_0000)
        };
        let mut tile = div()
            .id(tile_id.clone())
            .when_some(visible_index, |tile, index| {
                tile.debug_selector(move || format!("app-group-catalog-tile-{index}"))
            })
            .group(group)
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(self.config.tile_height))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(layout::TILE_CONTENT_GAP))
            .pt(px(layout::TILE_TOP))
            .px(px(3.0))
            .pb(px(layout::TILE_BOTTOM))
            .rounded(px(layout::TILE_RADIUS))
            .border_1()
            .border_color(rgba(border))
            .bg(rgba(bg))
            .child(icon_element)
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
                    .line_height(px(fonts::scaled_role_line_height(TypeRole::Control)))
                    .line_clamp(if selectable { 2 } else { 1 })
                    .text_color(rgba(if selectable {
                        palette.text
                    } else {
                        palette.muted
                    }))
                    .child(entry.display_name.clone()),
            );
        if let Some(owner) = entry.owner_group_name.as_ref() {
            tile = tile.child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                    .line_height(px(fonts::scaled_role_line_height(TypeRole::Caption)))
                    .line_clamp(1)
                    .text_color(rgba(palette.muted))
                    .child(loc::t(loc::Key::AppGroupEditorInOtherGroup.arg(owner))),
            );
        }
        if selectable {
            let toggle_key = key.clone();
            tile = tile
                .cursor_pointer()
                .hover(move |style| style.bg(rgba(hover_bg)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_tile(&toggle_key, visible_index, cx);
                }));
            if let Some(visible_index) = visible_index {
                tile = tile.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if let Some(model) = this.model.as_mut() {
                            model.focus_visible(visible_index);
                        }
                        this.handles.grid.focus(window, cx);
                    }),
                );
            }
        }
        if selected {
            let rtl = opentaskbar_ui::direction::direction().is_rtl();
            let badge = div()
                .absolute()
                .top(px(6.0))
                .when(!rtl, |d| d.right(px(6.0)))
                .when(rtl, |d| d.left(px(6.0)))
                .size(px(18.0))
                .rounded_full()
                .bg(rgba(palette.accent))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph(
                    if visible_index.is_none() {
                        AppIcon::Close
                    } else {
                        AppIcon::Check
                    },
                    11.0,
                    palette.check_fg,
                ));
            tile = tile.child(if motion {
                badge
                    .with_animation(
                        SharedString::from(format!("check-{key}")),
                        Animation::new(Duration::from_millis(140))
                            .with_easing(|t: f32| 1.0 - (1.0 - t).powi(3)),
                        gpui::Styled::opacity,
                    )
                    .into_any_element()
            } else {
                badge.into_any_element()
            });
        }
        if focused && ring {
            tile = tile.child(focus_ring(layout::TILE_RADIUS, palette.accent));
        }
        use plainui::accessibility::{AccessibilityInfo, AccessibleElement, SemanticRole};
        use plainui::semantic_actions::{ActionError, SemanticAction};

        let mut info = AccessibilityInfo::for_role(SemanticRole::Checkbox);
        info.name = Some(entry.display_name.into());
        info.checked = Some(selected);
        info.disabled = !selectable;
        info.description = entry
            .owner_group_name
            .as_ref()
            .map(|owner| loc::t(loc::Key::AppGroupEditorInOtherGroup.arg(owner)).into());
        let entity = cx.entity().downgrade();
        AccessibleEditorTile {
            id: tile_id,
            element: AccessibleElement::new(
                tile.into_any_element(),
                info,
                focused.then(|| self.handles.grid.clone()),
            )
            .semantic_action(move |action, _, _, app| {
                if !selectable {
                    return Err(ActionError::Disabled);
                }
                if !matches!(action, SemanticAction::Toggle | SemanticAction::Invoke) {
                    return Err(ActionError::Unsupported);
                }
                let toggled = entity
                    .update(app, |this, cx| this.toggle_tile(&key, visible_index, cx))
                    .map_err(|_| ActionError::NotRegistered)?;
                if toggled {
                    Ok(())
                } else {
                    Err(ActionError::NotRegistered)
                }
            }),
        }
        .into_any_element()
    }

    fn render_grid(
        &mut self,
        grid_height: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = self.config.palette;
        let columns = self.columns.max(1);
        let grid_focused = self.handles.grid.is_focused(window);
        let ring = grid_focused && window.shows_focus_visible();
        let rows: Vec<AnyElement> = match self.model.as_ref() {
            None => vec![
                div()
                    .flex_none()
                    .child(self.render_loading(columns))
                    .into_any_element(),
            ],
            Some(model) => {
                let member_entries: Vec<_> = model
                    .selected_keys()
                    .iter()
                    .filter_map(|key| model.entries().iter().find(|entry| &entry.key == key))
                    .cloned()
                    .collect();
                let member_count = member_entries.len();
                let member_heading = if member_count == 0 {
                    loc::t(loc::Key::AppGroupEditorNoneSelected).to_owned()
                } else if member_count == 1 {
                    loc::t(loc::Key::AppGroupEditorOneSelected).to_owned()
                } else {
                    loc::t(loc::Key::AppGroupEditorSelectedCount.arg(&member_count.to_string()))
                };
                let member_tiles = self.render_tile_rows(
                    member_entries
                        .into_iter()
                        .map(|entry| (entry, None))
                        .collect(),
                    columns,
                    "member-tile",
                    None,
                    false,
                    cx,
                );
                let focus = grid_focused.then(|| model.focus_index()).flatten();
                let catalog_entries = model
                    .visible()
                    .iter()
                    .enumerate()
                    .filter_map(|(visible_index, _)| {
                        model
                            .visible_entry(visible_index)
                            .cloned()
                            .map(|entry| (entry, Some(visible_index)))
                    })
                    .collect();
                let catalog_tiles = self.render_tile_rows(
                    catalog_entries,
                    columns,
                    "catalog-tile",
                    focus,
                    ring,
                    cx,
                );
                let heading = |id: &'static str, selector: &'static str, label: String| {
                    div()
                        .id(id)
                        .debug_selector(move || selector.to_owned())
                        .flex_none()
                        .px(px(4.0))
                        .text_size(px(fonts::scaled_role_size(TypeRole::RowTitle)))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgba(palette.text))
                        .child(label)
                };
                let mut rows = vec![
                    heading("group-members-section", "app-group-members", member_heading)
                        .into_any_element(),
                ];
                rows.extend(member_tiles);
                rows.push(
                    heading(
                        "installed-apps-section",
                        "app-group-installed-apps",
                        loc::t(loc::Key::AppGroupEditorAppsLabel).to_owned(),
                    )
                    .mt(px(8.0))
                    .into_any_element(),
                );
                if catalog_tiles.is_empty() {
                    rows.push(
                        div()
                            .flex_none()
                            .w_full()
                            .pt(px(24.0))
                            .pb(px(18.0))
                            .text_center()
                            .text_color(rgba(palette.muted))
                            .child(loc::t(loc::Key::AppGroupEditorNoResults))
                            .into_any_element(),
                    );
                } else {
                    rows.extend(catalog_tiles);
                }
                rows
            }
        };
        div()
            .id("grid")
            .debug_selector(|| "app-group-grid".to_owned())
            .relative()
            .mx(px(9.0))
            .mb(px(14.0))
            .h(px(grid_height))
            .flex_none()
            .track_focus(&self.handles.grid)
            .on_key_down(cx.listener(Self::on_grid_key))
            .child(
                div()
                    .id("grid-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.grid_scroll)
                    .flex()
                    .flex_col()
                    .gap(px(layout::TILE_GAP))
                    .px(px(12.0))
                    .py(px(layout::GRID_PADDING_Y / 2.0))
                    .children(rows),
            )
            .child(
                div()
                    .absolute()
                    .top(px(4.0))
                    .bottom(px(4.0))
                    .when(!opentaskbar_ui::direction::direction().is_rtl(), |d| {
                        d.right(px(1.0))
                    })
                    .when(opentaskbar_ui::direction::direction().is_rtl(), |d| {
                        d.left(px(1.0))
                    })
                    .child(
                        plainui::components::Scrollbar::vertical(
                            SharedString::from("grid-scrollbar"),
                            self.grid_scroll.clone(),
                        )
                        .visibility(plainui::components::ScrollbarVisibility::Auto)
                        .thickness(px(6.0))
                        .thumb_color(hsla(palette.scrollbar)),
                    ),
            )
            .into_any_element()
    }

    fn render_tile_rows(
        &self,
        entries: Vec<(Entry, Option<usize>)>,
        columns: usize,
        id_prefix: &str,
        focused_index: Option<usize>,
        ring: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        entries
            .chunks(columns)
            .enumerate()
            .map(|(row_index, row)| {
                let tiles = (0..columns).map(|column| {
                    row.get(column).map_or_else(
                        || div().flex_1().min_w_0().into_any_element(),
                        |(entry, visible_index)| {
                            let focused =
                                visible_index.is_some_and(|index| Some(index) == focused_index);
                            self.render_tile(
                                entry.clone(),
                                *visible_index,
                                id_prefix,
                                focused,
                                ring && focused,
                                cx,
                            )
                        },
                    )
                });
                let rtl = opentaskbar_core::i18n::direction().is_rtl();
                div()
                    .id(SharedString::from(format!("{id_prefix}-row-{row_index}")))
                    .flex()
                    .when(rtl, gpui::Styled::flex_row_reverse)
                    .flex_none()
                    .gap(px(layout::TILE_GAP))
                    .children(tiles)
                    .into_any_element()
            })
            .collect()
    }

    fn render_loading(&self, columns: usize) -> AnyElement {
        let palette = self.config.palette;
        let motion = !self.config.reduced_motion;
        let tile_height = self.config.tile_height;
        let skeleton_row = |row: usize| {
            div()
                .flex()
                .gap(px(layout::TILE_GAP))
                .children((0..columns).map(move |column| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(tile_height))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.0))
                        .pt(px(12.0))
                        .child(
                            div()
                                .size(px(layout::TILE_ICON))
                                .rounded(px(9.0))
                                .bg(rgba(palette.hover)),
                        )
                        .child(
                            div()
                                .w(px(54.0 + ((row * 7 + column * 13) % 20) as f32))
                                .h(px(10.0))
                                .rounded(px(5.0))
                                .bg(rgba(palette.hover)),
                        )
                }))
        };
        let skeleton = div()
            .flex()
            .flex_col()
            .gap(px(layout::TILE_GAP))
            .child(
                div()
                    .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                    .text_color(rgba(palette.muted))
                    .pb(px(4.0))
                    .child(loc::t(loc::Key::AppGroupEditorLoading)),
            )
            .child(skeleton_row(0))
            .child(skeleton_row(1));
        if motion {
            skeleton
                .with_animation(
                    "loading-pulse",
                    Animation::new(Duration::from_millis(1100))
                        .repeat()
                        .with_easing(gpui::pulsating_between(0.45, 1.0)),
                    gpui::Styled::opacity,
                )
                .into_any_element()
        } else {
            skeleton.into_any_element()
        }
    }

    fn render_footer(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.config.palette;
        let selected = self.model.as_ref().map_or(0, EditorModel::selected_count);
        let summary_text = match self.model.as_ref().map(EditorModel::selection_summary) {
            Some(SelectionSummary::One) => loc::t(loc::Key::AppGroupEditorOneSelected).to_owned(),
            Some(SelectionSummary::Many(count)) => {
                loc::t(loc::Key::AppGroupEditorSelectedCount.arg(&count.to_string()))
            }
            Some(SelectionSummary::None) | None => {
                loc::t(loc::Key::AppGroupEditorNoneSelected).to_owned()
            }
        };
        let summary = div()
            .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
            .text_color(rgba(if selected > 0 {
                palette.accent
            } else {
                palette.muted
            }))
            .font_weight(if selected > 0 {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .child(summary_text);
        let can_submit = self.can_submit();
        let primary_label = if self.is_edit() {
            loc::t(loc::Key::Save)
        } else {
            loc::t(loc::Key::AppGroupEditorCreate)
        };
        let primary = self
            .button_shell(
                "primary",
                &self.handles.primary,
                can_submit,
                layout::CONTROL_RADIUS,
                window,
                cx,
                Self::submit,
            )
            .style(
                Style::new()
                    .px(18.0)
                    .py(0.0)
                    .h_auto()
                    .min_h(39.0)
                    .rounded(layout::CONTROL_RADIUS)
                    .bg(hsla(if can_submit {
                        palette.accent
                    } else {
                        palette.disabled_bg
                    })
                    .into()),
            )
            .accessible_label(primary_label)
            .hover_style(
                Style::new().bg(if can_submit {
                    brighten(palette.accent, 1.09)
                } else {
                    hsla(palette.disabled_bg)
                }
                .into()),
            )
            .content(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgba(if can_submit {
                        palette.on_accent
                    } else {
                        palette.disabled_fg
                    }))
                    .child(primary_label),
            );
        let cancel = self
            .button_shell(
                "cancel",
                &self.handles.cancel,
                true,
                layout::CONTROL_RADIUS,
                window,
                cx,
                |this, _, cx| this.cancel(cx),
            )
            .style(
                Style::new()
                    .px(18.0)
                    .py(0.0)
                    .h_auto()
                    .min_h(39.0)
                    .rounded(layout::CONTROL_RADIUS)
                    .border_width(1.0)
                    .border_color(hsla(palette.line).into())
                    .bg(hsla(palette.action_bg).into()),
            )
            .hover_style(Style::new().bg(hsla(palette.hover).into()))
            .accessible_label(loc::t(loc::Key::Cancel))
            .content(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgba(palette.text))
                    .child(loc::t(loc::Key::Cancel)),
            );
        let delete = self.is_edit().then(|| {
            self.button_shell(
                "delete",
                &self.handles.delete,
                !self.saving,
                layout::CONTROL_RADIUS,
                window,
                cx,
                Self::request_delete,
            )
            .style(
                Style::new()
                    .w(36.0)
                    .h(36.0)
                    .rounded(layout::CONTROL_RADIUS)
                    .px(0.0)
                    .py(0.0),
            )
            .hover_style(Style::new().bg(hsla(palette.hover).into()))
            .accessible_label(loc::t(loc::Key::AppGroupEditorDelete))
            .tooltip(loc::t(loc::Key::AppGroupEditorDelete))
            .content(glyph(AppIcon::Trash2, 15.0, palette.danger))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .px(px(layout::PAD))
            .py(px(16.0))
            .bg(rgba(palette.footer))
            .border_t_1()
            .border_color(rgba(palette.line))
            .child(div().mr_auto().flex().items_center().child(summary))
            .children(delete)
            .child(cancel)
            .child(primary)
            .into_any_element()
    }

    fn render_confirm(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = self.config.palette;
        let name = self
            .config
            .target
            .as_ref()
            .map(|target| target.name.clone())
            .unwrap_or_default();
        let keep = self
            .button_shell(
                "confirm-keep",
                &self.handles.confirm_keep,
                true,
                layout::CONTROL_RADIUS,
                window,
                cx,
                Self::close_delete_confirm,
            )
            .style(
                Style::new()
                    .px(18.0)
                    .py(0.0)
                    .h_auto()
                    .min_h(39.0)
                    .rounded(layout::CONTROL_RADIUS)
                    .border_width(1.0)
                    .border_color(hsla(palette.line).into())
                    .bg(hsla(palette.action_bg).into()),
            )
            .hover_style(Style::new().bg(hsla(palette.hover).into()))
            .accessible_label(loc::t(loc::Key::Cancel))
            .content(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgba(palette.text))
                    .child(loc::t(loc::Key::Cancel)),
            );
        let delete = self
            .button_shell(
                "confirm-delete",
                &self.handles.confirm_delete,
                !self.saving,
                layout::CONTROL_RADIUS,
                window,
                cx,
                |this, _, cx| this.confirm_delete(cx),
            )
            .style(
                Style::new()
                    .px(18.0)
                    .py(0.0)
                    .h_auto()
                    .min_h(39.0)
                    .rounded(layout::CONTROL_RADIUS)
                    .border_width(1.0)
                    .border_color(hsla(palette.danger).into()),
            )
            .hover_style(Style::new().bg(hsla(palette.hover).into()))
            .accessible_label(loc::t(loc::Key::AppGroupEditorDelete))
            .content(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgba(palette.danger))
                    .child(loc::t(loc::Key::AppGroupEditorDelete)),
            );
        div()
            .id("confirm")
            .absolute()
            .inset_0()
            .rounded(px(20.0))
            .bg(rgba((palette.surface & 0xffff_ff00) | 0xf0))
            .flex()
            .items_center()
            .justify_center()
            .p(px(layout::PAD))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .max_w(px(420.0))
                    .flex()
                    .flex_col()
                    .gap(px(18.0))
                    .p(px(22.0))
                    .rounded(px(crate::components::DIALOG_RADIUS))
                    .border_1()
                    .border_color(rgba(palette.dialog_border))
                    .bg(rgba(palette.surface))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(12.0))
                            .child(glyph(AppIcon::Trash2, 20.0, palette.danger))
                            .child(
                                div().flex_1().min_w_0().child(loc::t(
                                    loc::Key::AppGroupEditorDeleteConfirm.arg(&name),
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(10.0))
                            .child(keep)
                            .child(delete),
                    ),
            )
            .into_any_element()
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        plainui::style::with_direction(crate::render::style_direction(), || {
            self.render_directed(window, cx)
        })
    }
}

impl EditorView {
    fn build_search_input(
        palette: &Palette,
        style_dir: plainui::style::StyleDirection,
        placeholder: String,
        value: String,
        cx: &mut Context<Self>,
    ) -> Entity<TextInputState> {
        let on_change = cx.entity().downgrade();
        let on_submit = on_change.clone();
        let rtl = matches!(style_dir, plainui::style::StyleDirection::Rtl);
        let paragraph_dir =
            plainui::text::text_engine::ParagraphDirection::from_style_direction(style_dir);
        let style = input_style(palette, 42.0, 10.0);
        cx.new(|cx| {
            let mut input = TextInputState::new(cx)
                .placeholder(placeholder)
                .accessible_label(loc::t(loc::Key::AppGroupEditorSearchLabel))
                .paragraph_direction(paragraph_dir)
                // The leading search glyph is pinned to the inline start
                // edge, so the text needs its inset on that same side.
                .style(if rtl { style.pr(40.0) } else { style.pl(40.0) })
                .on_change(move |value, _, app| {
                    let _ = on_change.update(app, |this, cx| {
                        if let Some(model) = this.model.as_mut() {
                            model.set_query(value);
                        }
                        this.scroll_grid_to_top();
                        cx.notify();
                    });
                })
                .on_submit(move |_, window, app| {
                    let _ = on_submit.update(app, |this, cx| this.submit(window, cx));
                });
            if !value.is_empty() {
                let _ = input.set_value(value);
            }
            input
        })
    }

    fn sync_input_direction(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let style_dir = crate::render::style_direction();
        let paragraph_dir =
            plainui::text::text_engine::ParagraphDirection::from_style_direction(style_dir);
        if self.input_direction == paragraph_dir {
            return;
        }
        self.input_direction = paragraph_dir;
        self.name_input.update(cx, |input, cx| {
            input.set_paragraph_direction(paragraph_dir);
            cx.notify();
        });
        // `TextInputState` has no in-place style setter, so rebuild the search
        // input when direction flips so its start-edge icon inset moves sides.
        let was_focused = self
            .search_input
            .focus_handle(cx)
            .contains_focused(window, cx);
        let value = self.search_input.read(cx).value().to_owned();
        let placeholder = match self.model.as_ref() {
            Some(model) => {
                let count = model.search_placeholder_count().to_string();
                loc::t(loc::Key::AppGroupEditorSearchPlaceholder.arg(&count))
            }
            None => loc::t(loc::Key::AppGroupEditorSearchLabel).to_owned(),
        };
        let palette = self.config.palette;
        self.search_input = Self::build_search_input(&palette, style_dir, placeholder, value, cx);
        if was_focused {
            self.search_input.focus_handle(cx).focus(window, cx);
        }
    }

    fn render_directed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_input_direction(window, cx);
        let palette = self.config.palette;
        let viewport = window.viewport_size();
        let area_width = f32::from(viewport.width);
        let area_height = f32::from(viewport.height);
        let short = layout::is_short_area(area_height);
        let reserve = if short {
            0.0
        } else {
            self.config.dock_reserve_px / window.scale_factor().max(0.5)
        };
        let dialog_width = layout::dialog_width(area_width);
        let max_height = layout::dialog_max_height(area_height, reserve);
        let grid_height =
            layout::grid_height(max_height - layout::additional_chrome(self.config.text_scale));
        let columns = layout::grid_columns(dialog_width, self.config.text_scale);
        let grid_resized = self.columns != columns || self.grid_height != grid_height;
        self.columns = columns;
        self.grid_height = grid_height;
        if let Some(model) = self.model.as_mut() {
            model.set_grid_geometry(
                self.columns,
                layout::rows_per_page(grid_height, self.config.tile_height),
            );
        }
        if grid_resized && self.handles.grid.is_focused(window) {
            self.scroll_focused_grid_item();
        }
        let header = self.render_header(window, cx);
        let identity = self.render_identity(window, cx);
        let tools = self.render_tools(window, cx);
        let grid = self.render_grid(grid_height, window, cx);
        let footer = self.render_footer(window, cx);
        let confirm = self
            .confirming_delete
            .then(|| self.render_confirm(window, cx));
        let error = self.error.clone().map(|error| {
            div()
                .mx(px(layout::PAD))
                .mb(px(8.0))
                .text_color(rgba(palette.error))
                .child(error)
        });
        // On short work areas or at large text scales, the minimum grid and
        // dialog chrome can exceed the viewport. Keep every section reachable.
        let dialog_content = div()
            .id("dialog-scroll")
            .flex()
            .flex_col()
            .max_h(px(max_height))
            .overflow_y_scroll()
            .track_scroll(&self.dialog_scroll)
            .child(div().flex_none().child(header))
            .child(div().flex_none().child(identity))
            .child(div().flex_none().child(tools))
            .child(div().id("dialog-grid-section").flex_none().child(grid))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .children(error)
                    .child(footer),
            );
        let dialog = div()
            .id("dialog")
            .debug_selector(|| "app-group-dialog".to_owned())
            .relative()
            .w(px(dialog_width))
            .max_h(px(max_height))
            .flex()
            .flex_col()
            .rounded(px(20.0))
            .border_1()
            .border_color(rgba(palette.dialog_border))
            .bg(rgba(palette.surface))
            .shadow(vec![
                crate::components::shadow_layer(
                    hsla(palette.shadow_far),
                    ElevationTokens::DIALOG_LIFT,
                ),
                crate::components::shadow_layer(
                    hsla(palette.shadow_near),
                    ElevationTokens::DIALOG_CONTACT,
                ),
            ])
            .overflow_hidden()
            // Clicks inside the dialog never reach the cancelling scrim.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(dialog_content)
            .child(
                div()
                    .absolute()
                    .top(px(4.0))
                    .bottom(px(4.0))
                    .when(!opentaskbar_ui::direction::direction().is_rtl(), |d| {
                        d.right(px(1.0))
                    })
                    .when(opentaskbar_ui::direction::direction().is_rtl(), |d| {
                        d.left(px(1.0))
                    })
                    .child(
                        plainui::components::Scrollbar::vertical(
                            SharedString::from("dialog-scrollbar"),
                            self.dialog_scroll.clone(),
                        )
                        .visibility(plainui::components::ScrollbarVisibility::Auto)
                        .thickness(px(6.0))
                        .thumb_color(hsla(palette.scrollbar)),
                    ),
            )
            .children(confirm);
        let dialog: AnyElement = if self.config.reduced_motion {
            dialog.into_any_element()
        } else {
            dialog
                .with_animation(
                    "dialog-reveal",
                    Animation::new(Duration::from_millis(150))
                        .with_easing(|t: f32| 1.0 - (1.0 - t).powi(3)),
                    |dialog, delta| dialog.opacity(delta).top(px(7.0 * (1.0 - delta))),
                )
                .into_any_element()
        };
        div()
            .id("scrim")
            .key_context("AppGroupEditor")
            .size_full()
            .relative()
            .font_family(self.config.family.clone())
            .text_size(px(fonts::scaled_role_size(TypeRole::Body)))
            .line_height(px(fonts::scaled_role_line_height(TypeRole::Body)))
            .text_color(rgba(palette.text))
            .on_action(cx.listener(|this, _: &FocusNextControl, window, cx| {
                this.cycle_focus(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &FocusPreviousControl, window, cx| {
                this.cycle_focus(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &DismissEditor, window, cx| {
                this.dismiss(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if !this.confirming_delete {
                        this.cancel(cx);
                    }
                }),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom(px(reserve))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(dialog),
            )
    }
}

fn input_style(palette: &Palette, height: f32, padding_y: f32) -> plainui::style::Style {
    plainui::style::Style::new()
        .h(layout::input_height(
            height,
            padding_y,
            fonts::scaled_size(1.0),
        ))
        .px(13.0)
        .py(padding_y)
        .rounded(layout::CONTROL_RADIUS)
        .font_size(fonts::scaled_role_size(TypeRole::Body))
        .bg(hsla(palette.field).into())
        .border_width(1.0)
        .border_color(hsla(palette.line).into())
        .text_color(hsla(palette.text).into())
}

fn glyph(icon: AppIcon, size: f32, color: u32) -> Div {
    // The editor uses a compact line box for glyphs inside its fixed-size tiles.
    crate::components::icon_glyph(glyph_for_icon(icon), size, color)
        .line_height(px(size))
        .flex_none()
}

/// The prototype's `:focus-visible` outline: 2 px accent, 2 px offset.
fn focus_ring(radius: f32, accent: u32) -> Div {
    div()
        .absolute()
        .top(px(-4.0))
        .left(px(-4.0))
        .right(px(-4.0))
        .bottom(px(-4.0))
        .rounded(px(radius + 4.0))
        .border_2()
        .border_color(rgba(accent))
}

fn brighten(color: u32, factor: f32) -> gpui::Hsla {
    let mut hsla = hsla(color);
    hsla.l = (hsla.l * factor).min(1.0);
    hsla
}

/// Plain text tooltip bubble.
struct TooltipView {
    text: SharedString,
    palette: Palette,
}

impl Render for TooltipView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        div()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(rgba(palette.dialog_border))
            .bg(rgba(palette.footer))
            .text_color(rgba(palette.text))
            .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
            .child(self.text.clone())
    }
}

fn tooltip(
    text: impl Into<SharedString>,
    palette: Palette,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| {
        cx.new(|_| TooltipView {
            text: text.clone(),
            palette,
        })
        .into()
    }
}

/// Process single-instance guard: holds the named mutex until exit.
struct InstanceGuard {
    _handle: usize,
}

fn acquire_instance() -> Option<InstanceGuard> {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name: Vec<u16> = INSTANCE_MUTEX.encode_utf16().chain(Some(0)).collect();
    // SAFETY: NUL-terminated name; the handle stays open for the process
    // lifetime and the OS releases it on exit.
    let (handle, exists) = unsafe {
        let handle = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        (handle, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    if !exists {
        return Some(InstanceGuard {
            _handle: handle as usize,
        });
    }
    win32::focus_window_titled(WINDOW_TITLE);
    None
}

mod win32 {
    use gpui::{App, Bounds, DisplayId, Pixels, Window, point, px, size};
    use opentaskbar_platform::win32_helpers::set_window_long_ptr;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
        DwmSetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
        MonitorFromPoint, MonitorFromRect,
    };
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GWL_STYLE, GetCursorPos, GetWindowLongPtrW, HWND_TOPMOST, SW_RESTORE,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SetForegroundWindow, SetWindowPos, ShowWindow,
        WM_NCCALCSIZE, WM_NCDESTROY, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_POPUP, WS_THICKFRAME,
    };

    const OVERLAY_NC_SUBCLASS_ID: usize = 0x4F54_474F;

    unsafe extern "system" fn overlay_nc_proc(
        hwnd: HWND,
        msg: u32,
        wparam: usize,
        lparam: isize,
        id: usize,
        _ref_data: usize,
    ) -> isize {
        match msg {
            WM_NCCALCSIZE if wparam != 0 => 0,
            WM_NCDESTROY => {
                // SAFETY: the subclass is attached to this live window and the
                // default procedure receives the original message unchanged.
                unsafe {
                    RemoveWindowSubclass(hwnd, Some(overlay_nc_proc), id);
                    DefSubclassProc(hwnd, msg, wparam, lparam)
                }
            }
            // SAFETY: all unrelated window messages pass to the existing chain.
            _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
        }
    }

    fn apply_borderless_overlay(hwnd: HWND) {
        // This work-area surface has no native frame, rounding, or DWM shadow.
        // SAFETY: style and DWM calls target our own live GPUI window.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let updated =
                (style & !(WS_CAPTION | WS_THICKFRAME | WS_BORDER | WS_DLGFRAME)) | WS_POPUP;
            if updated != style {
                set_window_long_ptr(hwnd, GWL_STYLE, updated as isize);
            }
            if SetWindowSubclass(hwnd, Some(overlay_nc_proc), OVERLAY_NC_SUBCLASS_ID, 0) == 0 {
                opentaskbar_core::log::warn(
                    "App group editor: could not install the borderless-window subclass",
                );
            }
            let border = DWMWA_COLOR_NONE;
            let ncrendering = DWMNCRP_DISABLED;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR as u32,
                (&raw const border).cast(),
                size_of::<u32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_NCRENDERING_POLICY as u32,
                (&raw const ncrendering).cast(),
                size_of::<i32>() as u32,
            );
        }
    }

    fn monitor_info(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> Option<MONITORINFO> {
        if monitor.is_null() {
            return None;
        }
        // SAFETY: MONITORINFO is plain old data; all-zero is a valid value.
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<MONITORINFO>() as u32;
        // SAFETY: valid monitor handle and an initialized, sized buffer.
        (unsafe { GetMonitorInfoW(monitor, &raw mut info) } != 0).then_some(info)
    }

    /// Work area of the monitor under the cursor, in physical px.
    pub(super) fn cursor_work_area() -> Option<(i32, i32, i32, i32)> {
        let mut cursor = POINT { x: 0, y: 0 };
        // SAFETY: read-only cursor and monitor queries into owned buffers.
        let monitor = unsafe {
            if GetCursorPos(&raw mut cursor) == 0 {
                return None;
            }
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
        };
        let work = monitor_info(monitor)?.rcWork;
        Some((work.left, work.top, work.right, work.bottom))
    }

    /// Work area of the primary monitor, in physical px; the last resort
    /// when neither the dock nor the cursor names a monitor.
    pub(super) fn primary_work_area() -> Option<(i32, i32, i32, i32)> {
        // SAFETY: read-only monitor lookup by value.
        let monitor = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        let work = monitor_info(monitor)?.rcWork;
        Some((work.left, work.top, work.right, work.bottom))
    }

    /// The GPUI display showing the physical work `area`, and that area in
    /// the display's logical coordinates.
    pub(super) fn locate_display(
        cx: &App,
        area: (i32, i32, i32, i32),
    ) -> Option<(DisplayId, Bounds<Pixels>)> {
        let rect = RECT {
            left: area.0,
            top: area.1,
            right: area.2,
            bottom: area.3,
        };
        // SAFETY: read-only monitor lookup by value.
        let monitor = unsafe { MonitorFromRect(&raw const rect, MONITOR_DEFAULTTONEAREST) };
        let screen = monitor_info(monitor)?.rcMonitor;
        let screen = (screen.left, screen.top, screen.right, screen.bottom);
        cx.displays().into_iter().find_map(|display| {
            let bounds = display.bounds();
            let logical = logical_work_bounds(
                screen,
                area,
                (
                    f32::from(bounds.origin.x),
                    f32::from(bounds.origin.y),
                    f32::from(bounds.size.width),
                    f32::from(bounds.size.height),
                ),
            )?;
            Some((display.id(), logical))
        })
    }

    /// The physical work `area` in the logical coordinates of the display
    /// whose logical rectangle `(x, y, width, height)` shows the physical
    /// `screen` rectangle `(left, top, right, bottom)`; `None` for any other
    /// monitor. The scale follows from the width ratio, so fractional DPI
    /// scales round-trip.
    pub(super) fn logical_work_bounds(
        screen: (i32, i32, i32, i32),
        area: (i32, i32, i32, i32),
        display: (f32, f32, f32, f32),
    ) -> Option<Bounds<Pixels>> {
        let screen_width = (screen.2 - screen.0) as f32;
        let screen_height = (screen.3 - screen.1) as f32;
        if screen_width <= 0.0 || screen_height <= 0.0 || display.2 < 1.0 {
            return None;
        }
        let scale = screen_width / display.2;
        let matches = (display.0 * scale - screen.0 as f32).abs() < 2.0
            && (display.1 * scale - screen.1 as f32).abs() < 2.0
            && (display.3 * scale - screen_height).abs() < 2.0;
        matches.then(|| Bounds {
            origin: point(px(area.0 as f32 / scale), px(area.1 as f32 / scale)),
            size: size(
                px((area.2 - area.0) as f32 / scale),
                px((area.3 - area.1) as f32 / scale),
            ),
        })
    }

    fn hwnd_of(window: &Window) -> Option<HWND> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        }
    }

    /// Snaps the window to the exact physical work area (logical bounds
    /// round on fractional scales) and keeps it above the dock.
    pub(super) fn cover_work_area(window: &Window, area: (i32, i32, i32, i32)) {
        let Some(hwnd) = hwnd_of(window) else {
            return;
        };
        apply_borderless_overlay(hwnd);
        // SAFETY: `hwnd` belongs to this live GPUI window.
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                area.0,
                area.1,
                area.2 - area.0,
                area.3 - area.1,
                SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    /// Brings an already-open editor to the front.
    pub(super) fn focus_window_titled(title: &str) {
        let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        // SAFETY: NUL-terminated title; the handle is only used for
        // foreground requests.
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), wide.as_ptr());
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
        }
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod view_tests;

/// Elevation shadow colour from a packed `0xRRGGBBAA` value.
pub(crate) fn shadow_hsla(color: u32) -> gpui::Hsla {
    hsla(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_area_converts_to_logical_bounds_per_dpi() {
        // 150 % display: 2880x1620 physical shown as 1920x1080 logical, work
        // area minus a 120 px physical bottom strip.
        let screen = (0, 0, 2880, 1620);
        let area = (0, 0, 2880, 1500);
        let bounds = win32::logical_work_bounds(screen, area, (0.0, 0.0, 1920.0, 1080.0))
            .expect("same monitor matches");
        assert_eq!(f32::from(bounds.origin.x), 0.0);
        assert_eq!(f32::from(bounds.size.width), 1920.0);
        assert_eq!(f32::from(bounds.size.height), 1000.0);
    }

    #[test]
    fn work_area_keeps_secondary_monitor_offset_in_logical_space() {
        // 200 % monitor left of the primary: physical x -3840..0, logical
        // origin -1920, work area starts 40 px below the top.
        let screen = (-3840, 0, 0, 2160);
        let area = (-3840, 40, 0, 2160);
        let bounds = win32::logical_work_bounds(screen, area, (-1920.0, 0.0, 1920.0, 1080.0))
            .expect("secondary monitor matches");
        assert_eq!(f32::from(bounds.origin.x), -1920.0);
        assert_eq!(f32::from(bounds.origin.y), 20.0);
        assert_eq!(f32::from(bounds.size.height), 1060.0);
    }

    #[test]
    fn work_area_rejects_other_monitors() {
        let area = (1920, 0, 3840, 1040);
        // The primary display (origin 0,0) is not the dock's monitor.
        let other =
            win32::logical_work_bounds((1920, 0, 3840, 1080), area, (0.0, 0.0, 1920.0, 1080.0));
        assert_eq!(other.map(|_| ()), None);
        let empty = win32::logical_work_bounds((0, 0, 0, 0), area, (0.0, 0.0, 1920.0, 1080.0));
        assert_eq!(empty.map(|_| ()), None);
    }

    #[test]
    fn unpremultiply_restores_straight_alpha() {
        let mut pixels = vec![
            0, 0, 0, 0, // transparent stays
            255, 128, 0, 255, // opaque stays
            64, 32, 0, 128, // half alpha doubles
        ];
        unpremultiply_bgra(&mut pixels);
        assert_eq!(pixels, vec![0, 0, 0, 0, 255, 128, 0, 255, 128, 64, 0, 128]);
    }

    #[test]
    fn render_image_rejects_short_buffers() {
        assert_eq!(render_image(2, 2, vec![0; 8]).map(|_| ()), None);
        assert_eq!(render_image(1, 1, vec![0; 4]).map(|_| ()), Some(()));
    }
}
