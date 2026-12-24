// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::unwrap_used)]
#![allow(
    clippy::cloned_instead_of_copied,
    clippy::redundant_closure_for_method_calls
)]
use crate::components::SidebarNavState;
use crate::*;
use opentaskbar_design::tokens::TypeRole;

/// Font-independent vector caption glyphs so Windows 10 / LTSC installs without
/// `Segoe Fluent Icons` or `Segoe MDL2 Assets` never render tofu (`▯`) boxes.
fn caption_minimize_icon(color: u32) -> impl IntoElement {
    div().w(px(10.0)).h(px(1.0)).bg(rgba(color))
}

pub(crate) fn caption_close_icon(color: u32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let left = bounds.origin.x;
            let top = bounds.origin.y;
            let right = left + bounds.size.width;
            let bottom = top + bounds.size.height;

            let mut slash = gpui::PathBuilder::stroke(px(1.2));
            slash.move_to(gpui::point(left, top));
            slash.line_to(gpui::point(right, bottom));
            if let Ok(path) = slash.build() {
                window.paint_path(path, rgba(color));
            }

            let mut backslash = gpui::PathBuilder::stroke(px(1.2));
            backslash.move_to(gpui::point(right, top));
            backslash.line_to(gpui::point(left, bottom));
            if let Ok(path) = backslash.build() {
                window.paint_path(path, rgba(color));
            }
        },
    )
    .w(px(9.0))
    .h(px(9.0))
}

/// Hit target of one caption button. Minimize and close share it.
const TITLEBAR_CAPTION_BUTTON_WIDTH: f32 = 46.0;
const TITLEBAR_CAPTION_CLUSTER_WIDTH: f32 = TITLEBAR_CAPTION_BUTTON_WIDTH * 2.0;
/// Left inset of the title, matching the left drag region's padding.
const TITLEBAR_TITLE_PAD: f32 = 14.0;
/// Clearance kept between the search field and the title or the caption cluster.
const TITLEBAR_SEARCH_GAP: f32 = 12.0;
/// Run reserved for the longest `SettingsTitle` at [`TypeRole::Compact`] semibold
/// (31 glyphs at 12 DIP).
const TITLEBAR_TITLE_TEXT_RESERVE: f32 = 212.0;
const TITLEBAR_TITLE_RESERVE: f32 =
    TITLEBAR_TITLE_PAD + TITLEBAR_TITLE_TEXT_RESERVE + TITLEBAR_SEARCH_GAP;
const TITLEBAR_SEARCH_RATIO: f32 = 0.38;
const TITLEBAR_SEARCH_CAP: f32 = 560.0;
/// At and above this bar width the title reserve stays intact.
const TITLEBAR_TITLE_CLEARANCE_MIN_WIDTH: f32 = 800.0;

/// Horizontal bands of the settings titlebar search: equal side gutters around a
/// centered field. The right gutter holds the caption cluster plus a drag remainder.
#[derive(Clone, Copy, Debug, PartialEq)]
struct TitlebarSearchLayout {
    search_width: f32,
    side_width: f32,
}

impl TitlebarSearchLayout {
    fn side_floor() -> f32 {
        TITLEBAR_TITLE_RESERVE.max(TITLEBAR_CAPTION_CLUSTER_WIDTH + TITLEBAR_SEARCH_GAP)
    }

    /// Empty drag width between the field and the caption buttons.
    #[cfg(test)]
    fn right_drag_width(self) -> f32 {
        (self.side_width - TITLEBAR_CAPTION_CLUSTER_WIDTH).max(0.0)
    }
}

/// Centers the search on the full titlebar. From 800 DIP up the field is 38% of the
/// bar, capped at 560, and both gutters stay wide enough for the title and the
/// caption buttons. Narrower bars keep the buttons clear and let the title ellipsize.
fn settings_titlebar_search_layout(titlebar_width: f32) -> TitlebarSearchLayout {
    if !titlebar_width.is_finite() || titlebar_width <= 0.0 {
        return TitlebarSearchLayout {
            search_width: 0.0,
            side_width: 0.0,
        };
    }
    let preferred = (titlebar_width * TITLEBAR_SEARCH_RATIO).min(TITLEBAR_SEARCH_CAP);
    let title_clear = (titlebar_width - TitlebarSearchLayout::side_floor() * 2.0).max(0.0);
    let caption_clear = (titlebar_width - TITLEBAR_CAPTION_CLUSTER_WIDTH * 2.0).max(0.0);
    let search_width = if titlebar_width >= TITLEBAR_TITLE_CLEARANCE_MIN_WIDTH {
        preferred.min(title_clear)
    } else {
        preferred.min(caption_clear)
    };
    TitlebarSearchLayout {
        search_width,
        side_width: (titlebar_width - search_width) * 0.5,
    }
}

/// Height of the custom Settings titlebar.
const TITLEBAR_HEIGHT: f32 = 36.0;
/// Compact rest-pill dimensions in the titlebar before the search field expands to center.
const SEARCH_REST_MAX_WIDTH: f32 = 220.0;
const SEARCH_REST_HEIGHT: f32 = 24.0;
/// Centered search overlay dimensions inside the content pane.
const SEARCH_CENTER_MAX_WIDTH: f32 = 560.0;
const SEARCH_CENTER_MIN_WIDTH: f32 = 280.0;
const SEARCH_CENTER_HEIGHT: f32 = 44.0;
const SEARCH_RESULTS_GAP: f32 = 10.0;
const SEARCH_RESULTS_SLIDE_PX: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct SearchFieldRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl SearchFieldRect {
    fn lerp(self, to: Self, progress: f32) -> Self {
        let t = progress.clamp(0.0, 1.0);
        Self {
            x: self.x + (to.x - self.x) * t,
            y: self.y + (to.y - self.y) * t,
            w: self.w + (to.w - self.w) * t,
            h: self.h + (to.h - self.h) * t,
        }
    }
}

/// Computes `(rest_rect, centered_rect)` for the Settings search field in root coordinates.
fn settings_search_rects(
    window_width: f32,
    window_height: f32,
    sidebar_width: f32,
    titlebar_search: TitlebarSearchLayout,
    dedicated_gallery: bool,
    rtl: bool,
) -> (SearchFieldRect, SearchFieldRect) {
    let content_left = if rtl { 0.0 } else { sidebar_width.max(0.0) };
    let content_w = (window_width - sidebar_width.max(0.0)).max(0.0);
    let content_h = (window_height - TITLEBAR_HEIGHT).max(0.0);

    let target_w = if content_w <= 64.0 {
        content_w
    } else {
        (content_w - 64.0).clamp(
            SEARCH_CENTER_MIN_WIDTH.min((content_w - 32.0).max(0.0)),
            SEARCH_CENTER_MAX_WIDTH,
        )
    };
    let target_x = content_left + (content_w - target_w) * 0.5;
    let target_y = TITLEBAR_HEIGHT + (content_h * 0.20).clamp(44.0, 148.0);
    let target = SearchFieldRect {
        x: target_x,
        y: target_y,
        w: target_w,
        h: SEARCH_CENTER_HEIGHT,
    };

    let rest = if dedicated_gallery {
        let rest_w = (window_width * 0.21).clamp(180.0, 264.0).min(content_w);
        SearchFieldRect {
            x: content_left + (content_w - rest_w) * 0.5,
            y: TITLEBAR_HEIGHT + 18.0,
            w: rest_w,
            h: 36.0,
        }
    } else {
        let rest_w = titlebar_search.search_width.min(SEARCH_REST_MAX_WIDTH);
        let rest_x = if rest_w > 0.0 {
            titlebar_search.side_width + (titlebar_search.search_width - rest_w) * 0.5
        } else {
            content_left + content_w * 0.5
        };
        SearchFieldRect {
            x: rest_x,
            y: (TITLEBAR_HEIGHT - SEARCH_REST_HEIGHT) * 0.5,
            w: rest_w,
            h: SEARCH_REST_HEIGHT,
        }
    };
    (rest, target)
}

fn scale_rgba_alpha(color: u32, factor: f32) -> u32 {
    let alpha = ((color & 0xff) as f32 * factor.clamp(0.0, 1.0)).round() as u32;
    (color & 0xffff_ff00) | alpha.min(0xff)
}

fn settings_title_label(color: u32) -> impl IntoElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgba(color))
        .child(loc::t(loc::Key::SettingsTitle))
}

/// Same guarded close as Alt+F4: unsaved edits are confirmed before being
/// discarded; a clean window closes without prompting.
fn close_from_caption(
    this: &mut SettingsView,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) {
    let handle = gpui::Window::window_handle(window);
    let hwnd = SettingsView::window_hwnd(window) as isize;
    if this.request_window_close(handle, hwnd, cx) {
        window.remove_window();
    }
}

fn settings_caption_buttons(
    t: &UiTheme,
    maximized: bool,
    corner_radius: f32,
    cx: &mut Context<SettingsView>,
) -> gpui::AnyElement {
    let hover_cap = t.surface_hover;
    let close_hover = t.destructive;
    let entity = cx.entity().downgrade();
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .h_full()
        .child(crate::a11y::invoke_button(
            "settings-caption-minimize-a11y",
            div()
                .id("cap-min")
                .w(px(TITLEBAR_CAPTION_BUTTON_WIDTH))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(rgba(hover_cap)))
                .on_click(|_, window, _| window.minimize_window())
                .child(caption_minimize_icon(t.text_primary)),
            loc::t(loc::Key::Minimize),
            |window, _| window.minimize_window(),
        ))
        .child(crate::a11y::invoke_button(
            "settings-caption-close-a11y",
            div()
                .id("cap-close")
                .w(px(TITLEBAR_CAPTION_BUTTON_WIDTH))
                .h_full()
                .when(!maximized, |button| {
                    if loc::direction().is_rtl() {
                        button.rounded_tl(px(corner_radius))
                    } else {
                        button.rounded_tr(px(corner_radius))
                    }
                })
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(rgba(close_hover)))
                .on_click(cx.listener(|this, _, window, cx| close_from_caption(this, window, cx)))
                .child(caption_close_icon(t.text_primary)),
            loc::t(loc::Key::Close),
            move |window, app| {
                let _ = entity.update(app, |this, cx| close_from_caption(this, window, cx));
            },
        ))
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
struct ScrollbarGeometry {
    track_h: f32,
    thumb_h: f32,
    max_offset: f32,
}

impl ScrollbarGeometry {
    const INSET: f32 = 8.0;

    fn new(viewport_h: f32, max_offset: f32) -> Option<Self> {
        if max_offset <= 2.0 || viewport_h <= 40.0 {
            return None;
        }
        let track_h = viewport_h - 2.0 * Self::INSET;
        let thumb_h = (viewport_h / (viewport_h + max_offset) * track_h)
            .clamp(28.0_f32.min(track_h), track_h);
        (track_h > thumb_h).then_some(Self {
            track_h,
            thumb_h,
            max_offset,
        })
    }

    fn from_handle(handle: &ScrollHandle) -> Option<Self> {
        Self::new(
            handle.bounds().size.height.into(),
            handle.max_offset().y.into(),
        )
    }

    fn drag_offset(self, start_offset: f32, delta_y: f32) -> f32 {
        let travel = self.track_h - self.thumb_h;
        if travel <= 0.0 {
            return start_offset.clamp(0.0, self.max_offset);
        }
        (start_offset + delta_y / travel * self.max_offset).clamp(0.0, self.max_offset)
    }

    #[cfg(test)]
    fn click_offset(self, viewport_y: f32) -> f32 {
        self.drag_offset(0.0, viewport_y - Self::INSET - self.thumb_h / 2.0)
    }
}

impl EntityInputHandler for SettingsView {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.focused_text_field(window);
        let (buf, _) = self.text_field_ref(field);
        let len = buf.encode_utf16().count();
        let start = range.start.min(len);
        let end = range.end.clamp(start, len);
        // The platform range can split a surrogate pair; report the range that
        // was actually read back so it never assumes it got more than it did.
        let bytes = opentaskbar_ui::text_input::byte_range_for_utf16(buf, start..end);
        let actual = opentaskbar_ui::text_input::utf16_index_for_byte(buf, bytes.start)
            ..opentaskbar_ui::text_input::utf16_index_for_byte(buf, bytes.end);
        if actual != range {
            *adjusted_range = Some(actual.clone());
        }
        if field.is_secret() {
            return Some(opentaskbar_core::text::mask_secret_graphemes(
                &buf[bytes],
                '\u{2022}',
            ));
        }
        Some(buf[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let field = self.focused_text_field(window);
        let (_, range) = self.text_field_ref(field);
        Some(UTF16Selection {
            range,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let field = self.focused_text_field(window);
        self.ime_marked
            .as_ref()
            .filter(|(marked_field, _)| *marked_field == field)
            .map(|(_, range)| range.clone())
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.ime_marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.focused_text_field(window);
        let marked = self
            .ime_marked
            .as_ref()
            .filter(|(marked_field, _)| *marked_field == field)
            .map(|(_, marked)| marked.clone());
        let range = Self::ime_replacement_range(range, marked, self.text_field_ref(field).1);
        self.apply_text_edit(field, range, text, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = self.focused_text_field(window);
        let marked = self
            .ime_marked
            .as_ref()
            .filter(|(marked_field, _)| *marked_field == field)
            .map(|(_, marked)| marked.clone());
        let target = Self::ime_replacement_range(range, marked, self.text_field_ref(field).1);
        let (before_text, _) = self.text_field_ref(field);
        let before_len = before_text.encode_utf16().count();
        let clean_len = new_text
            .chars()
            .filter(|ch| !matches!(ch, '\r' | '\n'))
            .map(|ch| ch.len_utf16())
            .sum::<usize>();
        self.replace_text_field_range(field, target.clone(), new_text);
        // The marked range now covers exactly the inserted composition text,
        // so the next composition update replaces it in place instead of
        // appending. (If a stepper buffer rejected the edit, the length
        // check leaves no marked range rather than a stale one.)
        let (after_text, _) = self.text_field_ref(field);
        let after_len = after_text.encode_utf16().count();
        self.ime_marked = Self::ime_marked_after(before_len, &target, clean_len, after_len)
            .map(|marked| (field, marked));
        if let Some(selected) = new_selected_range {
            self.set_text_field_selection(
                field,
                (target.start + selected.start)..(target.start + selected.end),
            );
        }
        if field == ActiveTextField::Search
            && !self.search_text.is_empty()
            && !self.search_transition.active
            && !matches!(self.page, SettingsPage::Widgets | SettingsPage::Themes)
        {
            self.activate_search(window, cx);
            return;
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<gpui::Pixels>,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        // Anchor the IME composition/candidate window at the caret. The text
        // origin inside the field is approximated from its padding (plus the
        // search icon); the font matches the rendered field so long prefixes
        // stay close to the real caret.
        let field = self.focused_text_field(window);
        let (text, _) = self.text_field_ref(field);
        let byte = Self::byte_index_for_utf16(text, range_utf16.start);
        let prefix = &text[..byte];
        let mut style = window.text_style();
        style.font_family = SharedString::from(if self.settings.ui_font_family.trim().is_empty() {
            fonts::native_ui_face().to_owned()
        } else {
            self.settings.ui_font_family.clone()
        });
        let font_size = match field {
            ActiveTextField::Search => fonts::scaled_role_size(TypeRole::Compact),
            _ => fonts::scaled_role_size(TypeRole::Caption),
        };
        let run = style.to_run(prefix.len());
        let width = window
            .text_system()
            .shape_line(
                SharedString::from(prefix.to_owned()),
                px(font_size),
                &[run],
                None,
            )
            .width;
        let inset = match field {
            ActiveTextField::Search => 29.0,
            ActiveTextField::CustomThemeName => 10.0,
            _ => 9.0,
        };
        Some(Bounds {
            origin: gpui::point(
                element_bounds.origin.x + px(inset) + width,
                element_bounds.origin.y,
            ),
            size: gpui::size(px(1.0), element_bounds.size.height),
        })
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        // No consumer exists in the pinned GPUI on Windows: the Windows
        // platform positions the IME candidate window through
        // `bounds_for_range` and never calls
        // `Window::character_index_for_point` (only the macOS text input
        // client does). Returning `None` is the documented "no mapping"
        // answer, so click-to-caret is not invented here.
        None
    }
}

fn sidebar_back_item(
    id: &'static str,
    t: &UiTheme,
    icon_rail: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let theme = *t;
    let on_click = std::rc::Rc::new(on_click);
    crate::components::SidebarItem::new(id.into(), move || {
        let t = &theme;
        let on_click = on_click.clone();
        let content = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(icon_glyph(
                opentaskbar_ui::direction::glyph("\u{E72B}"),
                16.0,
                t.text_secondary,
            ))
            .when(!icon_rail, |row| {
                row.child(
                    div()
                        .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
                        .line_height(px(fonts::scaled_role_line_height(TypeRole::Control)))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgba(t.text_primary))
                        .child(loc::t(loc::Key::Settings)),
                )
            });
        crate::components::action_button(
            id,
            loc::t(loc::Key::Settings).into(),
            t,
            0,
            t.surface_hover,
            t.text_primary,
            0,
        )
        .full_width(true)
        .content_alignment(plainui::components::ContentAlignment::Start)
        .content(content)
        .customize(|row| {
            row.flex_shrink_0()
                .h(px(42.0))
                .px(px(10.0))
                .rounded(px(8.0))
        })
        .on_click(move |event, window, cx| on_click(event, window, cx))
        .into_any_element()
    })
    .into_any_element()
}

fn sidebar_section_heading(
    t: &UiTheme,
    label: impl Into<SharedString>,
    top_pad: f32,
    bottom_pad: f32,
) -> AnyElement {
    div()
        .pt(px(top_pad))
        .pb(px(bottom_pad))
        .px(px(12.0))
        .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
        .line_height(px(fonts::scaled_role_line_height(TypeRole::Compact)))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(rgba(t.text_secondary))
        .child(label.into())
        .into_any_element()
}

fn theme_pack_sidebar_counts(specs: &[crate::pages::themes::ThemeCardSpec]) -> (usize, usize) {
    let built_in = specs.iter().filter(|spec| spec.is_built_in).count();
    (built_in, specs.len() - built_in)
}

fn page_motion(elapsed: Duration, reduced: bool) -> Option<f32> {
    let duration = Duration::from_millis(u64::from(settings_transition_ms(reduced)));
    (elapsed < duration).then(|| gpui::ease_in_out(elapsed.div_duration_f32(duration)))
}

#[test]
fn gallery_navigation_uses_the_standard_page_motion() {
    let mut from = SettingsPage::Dock;
    for to in [
        SettingsPage::Widgets,
        SettingsPage::Themes,
        SettingsPage::Dock,
    ] {
        let direction = settings_page_slide_direction(from, to);
        assert_eq!(settings_transition_offset(direction, 0.0).abs(), 6.0);
        assert!(page_motion(Duration::ZERO, false).is_some());
        assert!(page_motion(Duration::ZERO, true).is_none());
        from = to;
    }
    assert!(page_motion(Duration::from_secs(1), false).is_none());
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        plainui::style::with_direction(style_direction(), || self.render_directed(window, cx))
    }
}

/// Direction plainui components resolve logical edges against.
pub(crate) fn style_direction() -> plainui::style::StyleDirection {
    if opentaskbar_core::i18n::direction().is_rtl() {
        plainui::style::StyleDirection::Rtl
    } else {
        plainui::style::StyleDirection::Ltr
    }
}

impl SettingsView {
    fn render_directed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let is_dark = self.resolve_is_dark();
        // Every navigation path (sidebar, search result, deep link) reaches the same render
        // pass; detecting the change here keeps one transition source of truth.
        if self.page != self.last_rendered_page {
            self.page_slide_direction =
                settings_page_slide_direction(self.last_rendered_page, self.page);
            self.sidebar_scroll_handle
                .set_offset(gpui::point(px(0.0), px(0.0)));
            if self.page == SettingsPage::Themes {
                self.theme_packs_cache = None;
            } else {
                // Icon previews live only while their page is open.
                *self.icon_previews.get_mut() = None;
            }
            self.last_rendered_page = self.page;
            self.page_transition_started = Some(std::time::Instant::now());
        }
        let gallery = self.page == SettingsPage::Widgets;
        let theme_gallery = self.page == SettingsPage::Themes;
        let dedicated_gallery = gallery || theme_gallery;
        if !gallery && self.widget_panel.is_some() {
            self.finish_widget_editor(true, window, cx);
            self.clear_search();
        }
        if !theme_gallery && self.theme_studio_open {
            // Leaving the gallery ends the session; keep the record from
            // lingering as a Restore target.
            self.end_theme_studio_session(true);
            self.theme_studio_open = false;
        }
        if theme_gallery {
            self.ensure_theme_packs_cache(is_dark);
        }
        self.sync_widget_previews(dedicated_gallery, is_dark, window);
        let page_slide_direction = self.page_slide_direction;
        let maximized = window.is_maximized();
        let needs_transparent_surface = self.sync_settings_glass(window);
        self.sync_ai_identity_cache_for_page(cx);
        let frosted = self
            .last_glass_sync
            .is_some_and(|(config, ..)| config.frosted.is_some());
        // Without its glass host the frosted window has no body: paint it opaque instead
        // of leaving the text on the bare desktop.
        let glass_missing = self.settings.uses_clear_glass()
            && self
                .last_glass_hwnd_state
                .is_some_and(|(_, enabled, _)| enabled)
            && self.spatial_glass.is_none();
        let (background, opacity) = if glass_missing {
            (opentaskbar_core::settings::SurfaceBackground::Solid, 1.0)
        } else {
            (
                self.settings.settings_background,
                self.settings.settings_opacity,
            )
        };
        let mut t = UiTheme::for_settings_background(is_dark, background, opacity)
            .with_focus_visible(current_focus_modality(window, cx) == InputModality::Keyboard);
        if frosted {
            t = t.with_frosted_levels(is_dark);
        }
        let theme_animating = crate::plainui_theme::sync_global_theme_animated(
            &t,
            is_dark,
            !self.settings_motion_reduced(),
        );
        if theme_animating {
            window.request_animation_frame();
        }
        // Outer chrome: 8 DIP rounded surface on Windows 11 (matching DWMWCP_ROUND and the
        // SpatialGlassHost clip), square on Windows 10. Exactly one crisp border: the glass
        // host's optical rim when it is active, otherwise a GPUI border on the root.
        // A border thickness of 0 draws none at all (DWM's frame edge remains).
        let corner_radius = if maximized {
            0.0
        } else {
            settings_corner_radius(window_chrome::is_windows_11())
        };
        let glass_rim_active = self.spatial_glass.is_some()
            && self
                .last_glass_sync
                .is_some_and(|(config, ..)| config.edge_glow > 0.0);
        let root_border_width = if settings_root_draws_border(glass_rim_active)
            && self.settings.settings_border_thickness > 0.0
        {
            Some(self.settings.settings_border_thickness.clamp(0.1, 8.0) as f32)
        } else {
            None
        };
        // The window border preference applies to the frame, not every control and divider.
        let root_border_color = self
            .settings
            .settings_border_color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(t.border);
        let width = window.viewport_size().width;
        let layout_mode = settings_layout_mode(f32::from(width));
        let icon_rail = layout_mode != SettingsLayoutMode::FullSidebar;
        let inset = px(match layout_mode {
            SettingsLayoutMode::FullSidebar => 32.0,
            SettingsLayoutMode::IconRail => 24.0,
            SettingsLayoutMode::CompactIconRail => 14.0,
        });
        let sidebar_width = if icon_rail {
            SIDEBAR_ICON_RAIL_WIDTH
        } else if dedicated_gallery {
            (f32::from(width) * 0.2).clamp(SIDEBAR_WIDTH, 270.0)
        } else {
            SIDEBAR_WIDTH
        };
        let content_width = width - inset * 2.0 - px(sidebar_width);
        let make_nav = |p: SettingsPage, cx: &mut Context<Self>| -> AnyElement {
            sidebar_nav_item(
                SharedString::from(format!("nav-{}", p.title())),
                &t,
                p.glyph(),
                p.title(),
                SidebarNavState {
                    count_badge: None,
                    active: self.page == p,
                    icon_only: icon_rail,
                },
                38.0,
                cx.listener(move |this, _, window, cx| {
                    this.open_dropdown = None;
                    this.cancel_hotkey_recording(Self::window_hwnd(window) as isize, cx);
                    if this.page != p {
                        this.finish_stepper_edit(cx);
                        this.clear_search();
                        this.page = p;
                        if p == SettingsPage::Displays {
                            this.refresh_display_monitors(cx);
                        }
                        if p == SettingsPage::Themes {
                            this.theme_packs_cache = None;
                        }
                        this.highlight_row = None;
                        this.scroll_anchor = None;
                        this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                        cx.notify();
                    }
                }),
            )
            .into_any_element()
        };
        let (top_nav, bottom_nav) = if gallery {
            let mut items = Vec::new();
            let rail = UiTheme {
                surface_muted: t.accent_soft,
                text_primary: t.accent,
                ..t
            };
            items.push(sidebar_back_item(
                "gallery-back",
                &t,
                icon_rail,
                cx.listener(|this, _, _, cx| {
                    this.clear_search();
                    this.page = SettingsPage::Dock;
                    this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                }),
            ));
            for (index, category) in ["All", "Active"]
                .into_iter()
                .chain(widgets::WIDGET_CATEGORIES.iter().copied())
                .enumerate()
            {
                if index == 2 && !icon_rail {
                    items.push(sidebar_section_heading(
                        &t,
                        loc::t(loc::Key::WidgetCategories),
                        20.0,
                        6.0,
                    ));
                }
                let glyph = match category {
                    "All" => "\u{E80A}",
                    "Active" => "\u{E73E}",
                    "Time & Weather" => "\u{E823}",
                    "System & Hardware" => "\u{E9D9}",
                    "AI Quotas" => "\u{E99A}",
                    "Developer" => "\u{E943}",
                    "Finance" => "\u{E8C7}",
                    "Media & Controls" => "\u{E995}",
                    "Productivity" => "\u{E7C8}",
                    _ => "\u{F246}",
                };

                items.push(
                    sidebar_nav_item(
                        SharedString::from(format!("nav-widget-category-{index}")),
                        &rail,
                        glyph,
                        if category == "All" {
                            SharedString::new_static(loc::t(loc::Key::WidgetGalleryAll))
                        } else {
                            SharedString::from(category_label(category))
                        },
                        SidebarNavState {
                            count_badge: None,
                            active: self.widget_category == category,
                            icon_only: icon_rail,
                        },
                        42.0,
                        cx.listener(move |this, _, _, cx| {
                            this.clear_search();
                            this.widget_category = category;
                            this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
                );
            }
            let general = sidebar_nav_item(
                "gallery-general",
                &t,
                "\u{E9E9}",
                SharedString::new_static(loc::t(loc::Key::WidgetGeneralSettings)),
                SidebarNavState {
                    count_badge: None,
                    active: false,
                    icon_only: icon_rail,
                },
                38.0,
                cx.listener(|this, _, _, cx| this.open_widget_editor(WidgetEditor::General, cx)),
            )
            .into_any_element();
            (items, vec![general, make_nav(SettingsPage::AiAccounts, cx)])
        } else if theme_gallery {
            let (built_in_count, custom_count) = self
                .theme_packs_cache
                .as_ref()
                .map(|(_, _, _, specs)| theme_pack_sidebar_counts(specs))
                .unwrap_or((0, 0));
            let rail = UiTheme {
                surface_muted: t.accent_soft,
                text_primary: t.accent,
                ..t
            };
            let mut items = Vec::new();
            items.push(sidebar_back_item(
                "theme-gallery-back",
                &t,
                icon_rail,
                cx.listener(|this, _, _, cx| {
                    this.clear_search();
                    if this.theme_studio_open {
                        // Navigation ends the session instead of only hiding the
                        // modal; the session record must not linger as a
                        // Restore target that could be written to settings.
                        this.end_theme_studio_session(true);
                        this.theme_studio_open = false;
                    }
                    this.page = SettingsPage::Dock;
                    this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                }),
            ));
            let make_theme_nav = |id: &'static str,
                                  glyph: &'static str,
                                  label: &'static str,
                                  filter: ThemeNavFilter,
                                  count: Option<usize>,
                                  cx: &mut Context<Self>|
             -> AnyElement {
                sidebar_nav_item(
                    id,
                    &rail,
                    glyph,
                    SharedString::new_static(label),
                    SidebarNavState {
                        count_badge: count.map(|n| n.to_string()),
                        active: self.theme_nav_filter == filter,
                        icon_only: icon_rail,
                    },
                    40.0,
                    cx.listener(move |this, _, _, cx| {
                        this.open_dropdown = None;
                        this.theme_nav_filter = filter;
                        this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                        cx.notify();
                    }),
                )
                .into_any_element()
            };
            items.push(make_theme_nav(
                "nav-theme-all",
                "\u{E80A}",
                loc::t(loc::Key::WidgetCategoryAll),
                ThemeNavFilter::All,
                None,
                cx,
            ));
            if !icon_rail {
                items.push(sidebar_section_heading(
                    &t,
                    loc::t(loc::Key::ThemePack),
                    16.0,
                    4.0,
                ));
            }
            items.push(make_theme_nav(
                "nav-theme-builtin",
                "\u{E81E}",
                loc::t(loc::Key::ThemeBuiltInBadge),
                ThemeNavFilter::BuiltIn,
                Some(built_in_count),
                cx,
            ));
            items.push(make_theme_nav(
                "nav-theme-custom",
                "\u{E70F}",
                loc::t(loc::Key::ThemeCustomBadge),
                ThemeNavFilter::Custom,
                Some(custom_count),
                cx,
            ));
            if !icon_rail {
                items.push(sidebar_section_heading(
                    &t,
                    loc::t(loc::Key::Settings),
                    16.0,
                    4.0,
                ));
            }
            items.push(make_theme_nav(
                "nav-theme-glass",
                "\u{EB42}",
                loc::t(loc::Key::SectionTheme),
                ThemeNavFilter::Glass,
                None,
                cx,
            ));
            items.push(make_theme_nav(
                "nav-theme-surfaces",
                "\u{E7F4}",
                loc::t(loc::Key::SectionSurfaces),
                ThemeNavFilter::Surfaces,
                None,
                cx,
            ));
            items.push(make_theme_nav(
                "nav-theme-type",
                "\u{E8D3}",
                loc::t(loc::Key::SectionDisplayCare),
                ThemeNavFilter::TypographyOled,
                None,
                cx,
            ));
            items.push(make_theme_nav(
                "nav-theme-animations",
                "\u{E945}",
                loc::t(loc::Key::Animations),
                ThemeNavFilter::Animations,
                None,
                cx,
            ));
            let bottom = vec![
                sidebar_nav_item(
                    "theme-rail-new",
                    &t,
                    "\u{E710}",
                    SharedString::new_static(loc::t(loc::Key::ThemePackNew)),
                    SidebarNavState {
                        count_badge: None,
                        active: self.theme_studio_open,
                        icon_only: icon_rail,
                    },
                    38.0,
                    cx.listener(|this, _, win, cx| {
                        this.open_theme_studio(true, win, cx);
                    }),
                )
                .into_any_element(),
                sidebar_nav_item(
                    "theme-rail-import",
                    &t,
                    "\u{E896}",
                    SharedString::new_static(loc::t(loc::Key::ThemePackImport)),
                    SidebarNavState {
                        count_badge: None,
                        active: false,
                        icon_only: icon_rail,
                    },
                    38.0,
                    cx.listener(|this, _, _, cx| this.import_theme(cx)),
                )
                .into_any_element(),
                sidebar_nav_item(
                    "theme-rail-folder",
                    &t,
                    "\u{E8B7}",
                    SharedString::new_static(loc::t(loc::Key::ThemePackOpenFolder)),
                    SidebarNavState {
                        count_badge: None,
                        active: false,
                        icon_only: icon_rail,
                    },
                    38.0,
                    cx.listener(|_, _, _, _| {
                        pins::launch(Self::themes_root().to_string_lossy().into_owned());
                    }),
                )
                .into_any_element(),
            ];
            (items, bottom)
        } else {
            (
                SettingsPage::TOP
                    .into_iter()
                    .map(|p| make_nav(p, cx))
                    .collect::<Vec<_>>(),
                SettingsPage::BOTTOM
                    .into_iter()
                    .map(|p| make_nav(p, cx))
                    .collect::<Vec<_>>(),
            )
        };
        let search_query = self.search_text.trim().to_owned();
        let search_reduced = self.settings_motion_reduced();
        let (search_progress, search_animating) = self
            .search_transition
            .progress_at(std::time::Instant::now(), search_reduced);
        if search_animating {
            window.request_animation_frame();
        } else {
            self.search_transition.settle();
        }
        let search_overlay_visible = self.search_transition.active || search_progress > 0.001;
        let render_search_in_animated_layer = !dedicated_gallery || search_overlay_visible;
        if !gallery {
            self.widget_grid = search_motion::Grid::default();
        }
        if !search_overlay_visible || search_query.is_empty() {
            self.result_rows = search_motion::Rows::default();
        }
        let mut account_choices = None;
        let effective_content_width =
            (f32::from(content_width) - root_border_width.unwrap_or(0.0) * 2.0).max(0.0);
        let border_inset = root_border_width.unwrap_or(0.0) * 2.0;
        let titlebar_inner_width = (f32::from(width) - border_inset).max(0.0);
        let viewport_inner_height =
            (f32::from(window.viewport_size().height) - border_inset).max(0.0);
        let titlebar_search = settings_titlebar_search_layout(titlebar_inner_width);
        let rtl = loc::direction().is_rtl();
        let (search_rest_rect, search_target_rect) = settings_search_rects(
            titlebar_inner_width,
            viewport_inner_height,
            sidebar_width,
            titlebar_search,
            dedicated_gallery,
            rtl,
        );
        let search_current_rect = search_rest_rect.lerp(search_target_rect, search_progress);
        let content_blocks = match self.page {
            SettingsPage::Dock => self.render_dock(&t, cx),
            SettingsPage::Widgets => {
                if !self.custom_widget_errors.is_empty() {
                    prune_stale_custom_widget_errors(
                        &mut self.custom_widget_errors,
                        widgets::custom_widgets::manifest_hash,
                    );
                }
                self.render_widgets(&t, effective_content_width, window, cx)
            }
            SettingsPage::DynamicIsland => self.render_dynamic_island(&t, cx),
            SettingsPage::Displays => self.render_displays(&t, effective_content_width, cx),
            SettingsPage::Themes => {
                self.render_themes(&t, is_dark, effective_content_width, window, cx)
            }
            SettingsPage::AiAccounts => {
                let (choices, detail) = self.render_ai_accounts(&t, window, cx);
                account_choices = Some(choices);
                detail
            }
            SettingsPage::Preferences => self.render_preferences(&t, cx),
            SettingsPage::Troubleshooting => self.render_troubleshooting(&t, cx),
            SettingsPage::About => self.render_about(&t),
        };

        let panel_overlay = self.render_widget_panel_overlay(&t, is_dark, window, cx);
        // The target row (if any) now carries a clone of this anchor. Schedule its deferred
        // scroll and consume the anchor so subsequent renders don't keep jumping back.
        // `open_search_result` forces the frame in which the callback runs.
        if let Some(anchor) = self.scroll_anchor.take() {
            let entity = cx.entity().downgrade();
            anchor.scroll_to(window, cx);
            window.on_next_frame(move |_, cx| {
                // Repaint with the offset the anchor just applied.
                let _ = entity.update(cx, |_, cx| cx.notify());
            });
        }

        let scrollbar_el =
            self.settings_scrollbar("settings-scrollbar", &self.scroll_handle, &t, cx);
        let sidebar_scrollbar_el = self.settings_scrollbar(
            "settings-sidebar-scrollbar",
            &self.sidebar_scroll_handle,
            &t,
            cx,
        );

        let sidebar = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(12.0))
            .w(px(sidebar_width))
            .h_full()
            .p(px(if icon_rail { 8.0 } else { 14.0 }))
            .bg(rgba(t.sidebar_bg))
            .border_color(rgba(t.border))
            .min_h_0()
            .when(rtl, |el| el.border_l_1().rounded_br(px(corner_radius)))
            .when(!rtl, |el| el.border_r_1().rounded_bl(px(corner_radius)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .id("settings-sidebar-scroll")
                            .size_full()
                            .when(sidebar_scrollbar_el.is_some(), |el| {
                                if rtl {
                                    el.pl(px(10.0))
                                } else {
                                    el.pr(px(10.0))
                                }
                            })
                            .flex()
                            .gap(px(4.0))
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(&self.sidebar_scroll_handle)
                            .children(top_nav),
                    )
                    .children(sidebar_scrollbar_el),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w_full()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(rgba(t.separator))
                    .flex()
                    .gap(px(4.0))
                    .flex_col()
                    .children(bottom_nav),
            );

        let mut page_content = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(if gallery {
                if self.widget_list_view {
                    8.0
                } else {
                    widget_card::COLUMN_GAP
                }
            } else {
                20.0
            }));
        page_content = page_content.children(content_blocks);
        // Hover can rebuild the element tree. Only navigation starts the page clock,
        // so remounting the content cannot replay a completed fade.
        if let Some(started) = self.page_transition_started {
            if let Some(delta) = page_motion(started.elapsed(), self.settings_motion_reduced()) {
                page_content = page_content
                    .opacity(delta)
                    .top(px(settings_transition_offset(page_slide_direction, delta)));
                window.request_animation_frame();
            } else {
                self.page_transition_started = None;
            }
        }

        let mut scroll_wrap = div().flex_1().min_h_0().w_full().relative().child(
            Self::settings_scroll_view("settings-scroll", &self.scroll_handle, cx)
                .when(!rtl, |el| {
                    el.pl(if account_choices.is_some() {
                        px(6.0)
                    } else {
                        inset
                    })
                    .pr(inset)
                })
                .when(rtl, |el| {
                    el.pr(if account_choices.is_some() {
                        px(6.0)
                    } else {
                        inset
                    })
                    .pl(inset)
                })
                .pt(px(20.0))
                .pb(px(40.0))
                .child(page_content),
        );

        if let Some(sb) = scrollbar_el {
            scroll_wrap = scroll_wrap.child(sb);
        }

        let account_choices_hidden = account_choices.is_none();
        if let Some(choices) = account_choices {
            let selector = div()
                .relative()
                .h_full()
                .flex_shrink_0()
                .when(rtl, |el| el.mr(inset))
                .when(!rtl, |el| el.ml(inset))
                .w(px((f32::from(content_width) * 0.30).clamp(158.0, 218.0)))
                .child(
                    Self::settings_scroll_view(
                        "account-provider-list",
                        &self.account_list_scroll,
                        cx,
                    )
                    .py(px(20.0))
                    .when(rtl, |el| el.pl(px(12.0)))
                    .when(!rtl, |el| el.pr(px(12.0)))
                    .child(choices),
                )
                .children(self.settings_scrollbar(
                    "account-scrollbar",
                    &self.account_list_scroll,
                    &t,
                    cx,
                ));
            scroll_wrap = div()
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .when(rtl, gpui::Styled::flex_row_reverse)
                .child(selector)
                .child(scroll_wrap);
        }

        // Search field: icon, native text input, clear button. Standard pages keep a
        // compact rest pill in the titlebar that animates smoothly to the center of the
        // content area when typing anywhere or clicking; gallery headers keep inline
        // filtering when clicked directly while still supporting type-anywhere overlay.
        let search_focused = self.search_focus.is_focused(window);
        let field_font_size = if render_search_in_animated_layer {
            let base = fonts::scaled_role_size(TypeRole::Compact);
            let expanded = fonts::scaled_role_size(TypeRole::Body) + 1.5;
            base + (expanded - base) * search_progress
        } else {
            fonts::scaled_role_size(TypeRole::Compact)
        };
        let search_icon_size = if render_search_in_animated_layer {
            12.0 + 4.0 * search_progress
        } else {
            13.0
        };
        let search_radius = if render_search_in_animated_layer {
            7.0 + 5.0 * search_progress
        } else {
            7.0
        };
        let search_px = if render_search_in_animated_layer {
            9.0 + 5.0 * search_progress
        } else {
            9.0
        };
        let search_bg = if render_search_in_animated_layer && search_progress > 0.1 {
            t.popover_bg
        } else {
            t.surface
        };
        let (text_before, selected_text, text_after) = opentaskbar_ui::text_input::selection_slices(
            &self.search_text,
            self.search_selection.clone(),
        );
        let has_selection = !selected_text.is_empty();
        let caret_byte = text_before.len();
        let family = SharedString::from(if self.settings.ui_font_family.trim().is_empty() {
            fonts::native_ui_face().to_owned()
        } else {
            self.settings.ui_font_family.clone()
        });
        let typing = self.typing.sample(
            &self.search_text,
            caret_byte,
            std::time::Instant::now(),
            search_focused && !search_reduced && !has_selection,
            |prefix| {
                if prefix.is_empty() || prefix.contains('\n') {
                    return 0.0;
                }
                let mut style = window.text_style();
                style.font_family = family.clone();
                style.font_fallbacks = Some(fonts::gpui_font_fallbacks());
                let run = style.to_run(prefix.len());
                f32::from(
                    window
                        .text_system()
                        .shape_line(prefix.to_owned().into(), px(field_font_size), &[run], None)
                        .width,
                )
            },
        );
        if typing.is_some() {
            window.request_animation_frame();
        }
        let caret = || match typing {
            Some((offset, _, _)) => div()
                .flex_shrink_0()
                .left(px(offset))
                .w(px(1.0))
                .h(px(13.0))
                .bg(rgba(t.text_primary))
                .into_any_element(),
            None => blinking_caret("settings-search-caret", t.text_primary, search_focused),
        };
        let search_value = if self.search_text.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .when(rtl, gpui::Styled::flex_row_reverse)
                .items_center()
                .overflow_hidden()
                .when(search_focused, |line| line.child(caret()))
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .overflow_hidden()
                        .text_size(px(field_font_size))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t(if gallery && !search_overlay_visible {
                            loc::Key::WidgetGallerySearch
                        } else {
                            loc::Key::SettingsSearchPlaceholder
                        })),
                )
        } else {
            let mut line = div()
                .flex_1()
                .min_w_0()
                .flex()
                .when(rtl, gpui::Styled::flex_row_reverse)
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(field_font_size))
                        .text_color(rgba(t.text_primary))
                        .child(
                            text_before[..typing.map_or(caret_byte, |(_, start, _)| start)]
                                .to_owned(),
                        ),
                )
                .when_some(typing, |line, (_, start, p)| {
                    line.child(
                        div()
                            .text_size(px(field_font_size))
                            .text_color(rgba(t.text_primary))
                            .opacity(0.35 + 0.65 * p)
                            .top(px(2.0 * (1.0 - p)))
                            .child(text_before[start..].to_owned()),
                    )
                });
            if has_selection {
                line = line
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_size(px(field_font_size))
                            .text_color(rgba(t.text_primary))
                            .bg(rgba(t.accent_soft))
                            .child(selected_text.to_owned()),
                    )
                    .when(search_focused, |line| line.child(caret()));
            } else {
                line = line.when(search_focused, |line| line.child(caret()));
            }
            line.child(
                div()
                    .text_size(px(field_font_size))
                    .text_color(rgba(t.text_primary))
                    .child(text_after.to_owned()),
            )
        };

        let clear_hover = t.surface_hover;
        let gallery_field_width = (f32::from(width) * 0.21).clamp(180.0, 264.0);
        let mut search_inner = apply_focus_ring(
            div()
                .id("settings-search-field")
                .track_focus(&self.search_focus)
                .tab_index(0)
                .w(px(if render_search_in_animated_layer {
                    search_current_rect.w
                } else {
                    gallery_field_width
                }))
                .h(px(if render_search_in_animated_layer {
                    search_current_rect.h
                } else {
                    36.0
                }))
                .flex()
                .items_center()
                .gap(px(if render_search_in_animated_layer {
                    7.0 + 3.0 * search_progress
                } else {
                    7.0
                }))
                .px(px(search_px))
                .rounded(px(search_radius))
                .bg(rgba(search_bg))
                .border_1()
                .border_color(rgba(if search_focused {
                    t.focus_indicator
                } else {
                    t.border
                }))
                .when(
                    render_search_in_animated_layer && search_progress > 0.2,
                    |el| el.shadow_lg(),
                )
                .cursor_text(),
            &t,
            FocusPolicy::Always,
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_click(cx.listener(move |this: &mut Self, _, window, cx| {
            if !dedicated_gallery || this.search_transition.active {
                this.activate_search(window, cx);
            } else {
                this.search_focus.focus(window, cx);
                cx.notify();
            }
        }))
        .on_key_down(
            cx.listener(|this: &mut Self, event: &KeyDownEvent, window, cx| {
                if !this.search_focus.is_focused(window) {
                    return;
                }
                let was_non_empty = !this.search_text.is_empty();
                if this.handle_text_field_key_down(ActiveTextField::Search, event, cx) {
                    if was_non_empty && this.search_text.is_empty() && this.search_transition.active
                    {
                        this.dismiss_search(window, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => {
                        this.dismiss_search(window, cx);
                        cx.stop_propagation();
                    }
                    "down" => {
                        let _ = set_window_focus_modality(
                            window_id_u64(window),
                            InputModality::Keyboard,
                            cx,
                        );
                        this.move_search_selection(1, cx);
                        cx.stop_propagation();
                    }
                    "up" => {
                        let _ = set_window_focus_modality(
                            window_id_u64(window),
                            InputModality::Keyboard,
                            cx,
                        );
                        this.move_search_selection(-1, cx);
                        cx.stop_propagation();
                    }
                    "enter" => {
                        let _ = this.open_selected_search_result(window, cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }),
        )
        .child(icon_glyph(
            "\u{E721}",
            search_icon_size,
            if search_focused || self.search_transition.active {
                t.text_primary
            } else {
                t.text_secondary
            },
        ))
        .child(search_value);

        if !self.search_text.is_empty() {
            let entity = cx.entity().downgrade();
            search_inner = search_inner.child(crate::a11y::invoke_button(
                "settings-search-clear-a11y",
                div()
                    .id("settings-search-clear")
                    .flex_shrink_0()
                    .w(px(if render_search_in_animated_layer {
                        17.0 + 5.0 * search_progress
                    } else {
                        17.0
                    }))
                    .h(px(if render_search_in_animated_layer {
                        17.0 + 5.0 * search_progress
                    } else {
                        17.0
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgba(clear_hover)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(|this: &mut Self, _, window, cx| {
                        this.clear_search_from_button(window, cx);
                    }))
                    .child(icon_glyph("\u{E711}", 10.0, t.text_secondary)),
                loc::t(loc::Key::ClearSearch),
                move |window, app| {
                    let _ =
                        entity.update(app, |this, cx| this.clear_search_from_button(window, cx));
                },
            ));
        }

        let search_input_element = self.accessible_text_field(
            TextInput::new(search_inner, self.search_focus.clone(), cx.entity()),
            ActiveTextField::Search,
            loc::t(if gallery && !search_overlay_visible {
                loc::Key::WidgetGallerySearch
            } else {
                loc::Key::SettingsSearchPlaceholder
            }),
            self.search_focus.clone(),
            cx,
        );
        let (mut gallery_search_slot, animated_search_field) = if render_search_in_animated_layer {
            let slot = dedicated_gallery.then(|| {
                div()
                    .w(px(gallery_field_width))
                    .h(px(36.0))
                    .into_any_element()
            });
            (slot, Some(search_input_element))
        } else {
            (Some(search_input_element), None)
        };

        let header_title = if self.page == SettingsPage::Widgets && self.widget_category != "All" {
            category_label(self.widget_category)
        } else {
            self.page.title()
        };
        let header_subtitle = self.page.description();

        // Explicit-save model: Save stays dimmed until the in-memory settings
        // actually differ from the saved baseline.
        let settings_dirty = self.settings != self.saved_settings;
        let main = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .when(gallery, |main| {
                // These options combine glyphs and text. SegmentedControl takes text only.
                let views = [
                    (false, "WidgetViewCards", "\u{E80A}"),
                    (true, "WidgetViewList", "\u{EA37}"),
                ]
                .into_iter()
                .map(|(list, key, glyph)| {
                    let selected = self.widget_list_view == list;
                    let fg = if selected {
                        t.text_primary
                    } else {
                        t.text_secondary
                    };
                    let entity = cx.entity().downgrade();
                    let select = move |app: &mut App| {
                        let _ = entity.update(app, |this, cx| {
                            this.widget_list_view = list;
                            this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                            cx.notify();
                        });
                    };
                    let click = select.clone();
                    // Exposed as a tab whose Select/Invoke picks this view.
                    crate::a11y::focus_tracked(key.into(), move |_, focus, _, _| {
                        use plainui::accessibility::{
                            AccessibilityInfo, SemanticRole, wrap_accessible_with_actions,
                        };
                        use plainui::semantic_actions::{ActionError, SemanticAction};
                        let mut info = AccessibilityInfo::for_role(SemanticRole::Tab);
                        info.name = Some(loc::t(key).into());
                        info.selected = Some(selected);
                        let element = apply_focus_ring(
                            div()
                                .id(key)
                                .track_focus(&focus)
                                .tab_index(0)
                                .cursor_pointer()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(rgba(if selected { t.line_strong } else { 0 }))
                                .px(px(12.0))
                                .h(px(32.0))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                                .text_color(rgba(fg))
                                .when(selected, |item| item.bg(rgba(t.surface_hover)))
                                .hover(move |s| {
                                    s.bg(rgba(t.surface_hover))
                                        .border_color(rgba(t.line_strong))
                                }),
                            &t,
                            FocusPolicy::FocusVisible,
                        )
                        .child(icon_glyph(glyph, 15.0, fg))
                        .child(loc::t(key))
                        .on_click(move |_, _, app| click(app))
                        .into_any_element();
                        wrap_accessible_with_actions(
                            element,
                            info,
                            Some(focus),
                            std::rc::Rc::new(move |action, _, _, app| match action {
                                SemanticAction::Select | SemanticAction::Invoke => {
                                    select(app);
                                    Ok(())
                                }
                                _ => Err(ActionError::Unsupported),
                            }),
                        )
                    })
                    .into_any_element()
                })
                .collect();
                main.child(
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .px(inset)
                        .py(px(21.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .border_b_1()
                        .border_color(rgba(t.border))
                        .child(
                            div()
                                .text_size(px(fonts::scaled_size(
                                    (f32::from(width) * 0.021).clamp(22.0, 28.0),
                                )))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(header_title.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(12.0))
                                .children(gallery_search_slot.take())
                                .child(segmented_track(&t, views)),
                        ),
                )
            })
            .when(theme_gallery, |main| {
                let modes = [AppTheme::System, AppTheme::Light, AppTheme::Dark];
                let selected = modes
                    .iter()
                    .position(|mode| *mode == self.settings.theme)
                    .unwrap_or(0);
                let select = cx.listener(move |this, index: &usize, win, cx| {
                    let mode = modes[*index];
                    if this.settings.theme != mode {
                        this.settings.theme = mode;
                        this.apply_theme_change(Some(win), cx);
                    }
                });
                let mode_items = segmented_item(
                    &t,
                    is_dark,
                    SharedString::new_static(loc::t(loc::Key::SectionTheme)),
                    self.switch_focus_handle(&"theme-mode".into(), cx),
                    selected,
                    [
                        (
                            "theme-mode-system",
                            SharedString::new_static(loc::t(loc::Key::ThemeSystem)),
                        ),
                        (
                            "theme-mode-light",
                            SharedString::new_static(loc::t(loc::Key::Light)),
                        ),
                        (
                            "theme-mode-dark",
                            SharedString::new_static(loc::t(loc::Key::Dark)),
                        ),
                    ],
                    move |index, win, app| select(&index, win, app),
                );
                // The search catalog routes "Theme" here; keep a real anchor on
                // the surviving mode control.
                let mode_items = self.highlight_target("Theme", &t, div().child(mode_items));
                main.child(
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .px(inset)
                        .py(px(18.0))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(12.0))
                        .border_b_1()
                        .border_color(rgba(t.border))
                        .child(
                            div()
                                .text_size(px(fonts::scaled_size(
                                    (f32::from(width) * 0.021).clamp(21.0, 26.0),
                                )))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(header_title.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(10.0))
                                .child(mode_items)
                                .children(gallery_search_slot.take())
                                .child(button(
                                    "btn-theme-header-new",
                                    &t,
                                    SharedString::new_static(loc::t(loc::Key::ThemePackNew)),
                                    ButtonVariant::Primary,
                                    cx.listener(|this, _, win, cx| {
                                        this.open_theme_studio(true, win, cx);
                                    }),
                                )),
                        ),
                )
            })
            .when(!dedicated_gallery, |main| {
                main.child(
                    div()
                        .id("settings-page-header-drag")
                        .w_full()
                        .flex_shrink_0()
                        .px(inset)
                        .py(px(if icon_rail { 12.0 } else { 18.0 }))
                        .border_b_1()
                        .border_color(rgba(t.border))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                            opentaskbar_ui::drag::start_native_window_drag(window);
                        })
                        .child(
                            div()
                                .text_size(px(fonts::scaled_role_size(TypeRole::PageTitle)))
                                .line_height(px(fonts::scaled_role_line_height(
                                    TypeRole::PageTitle,
                                )))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(header_title),
                        )
                        .when(account_choices_hidden, |header| {
                            header.child(
                                div()
                                    .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                                    .text_color(rgba(t.text_secondary))
                                    .child(header_subtitle),
                            )
                        }),
                )
            })
            .when_some(self.save_error.clone(), |panel, reason| {
                // A rejected file blocks saving for the session. The only way
                // out is an explicit decision that backs the original up, so
                // the banner carries the "Start clean" action while unreadable.
                let action = self.settings_unreadable.is_some().then(|| {
                    button(
                        "btn-settings-start-clean",
                        &t,
                        SharedString::new_static(loc::t(loc::Key::SettingsStartClean)),
                        ButtonVariant::Secondary,
                        cx.listener(|_this, _, _, cx| {
                            // Starting clean backs up and replaces the
                            // rejected file in one click, so confirm
                            // first (No is the default button).
                            let title = loc::t(loc::Key::SettingsStartCleanConfirmTitle);
                            let message = loc::t(loc::Key::SettingsStartCleanConfirmMessage);
                            run_modal_then(
                                cx,
                                move || prompt::confirm_replace(title, message),
                                move |this, confirmed, cx| {
                                    if confirmed {
                                        this.overwrite_rejected_settings(cx);
                                    }
                                },
                            );
                        }),
                    )
                    .into_any_element()
                });
                panel.child(
                    div().w_full().px(inset).py(px(8.0)).child(status_banner(
                        &t,
                        StatusBannerKind::Error,
                        loc::t(
                            loc::Key::SettingsSaveErrorWithReason
                                .args(&[loc::t(loc::Key::SettingsSaveError), &reason]),
                        ),
                        action,
                    )),
                )
            })
            .child(scroll_wrap)
            .relative()
            .when_some(
                {
                    let want_bar = settings_dirty || self.saved_confirmation;
                    if want_bar != self.save_bar_visible {
                        self.save_bar_visible = want_bar;
                        self.save_bar_anim_gen = self.save_bar_anim_gen.wrapping_add(1);
                        if want_bar {
                            self.save_bar_ever_shown = true;
                        }
                    }
                    let reduced = self.settings_motion_reduced();
                    let render_bar = if reduced {
                        want_bar
                    } else {
                        want_bar || self.save_bar_ever_shown
                    };
                    render_bar.then_some((want_bar, reduced, self.save_bar_anim_gen))
                },
                |panel, (want_bar, reduced, anim_gen)| {
                    let pill = div()
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .rounded(px(14.0))
                        .bg(rgba(t.surface))
                        .border_1()
                        .border_color(rgba(t.border))
                        .shadow_lg()
                        // Block hit-testing to underlying `inert()` disabled rows (whose
                        // capture_any_mouse_down/up listeners otherwise swallow Save/Cancel
                        // clicks), but only while visible so the faded-out pill never blocks
                        // controls underneath.
                        .when(want_bar, |bar| bar.occlude())
                        .when(settings_dirty, |bar| {
                            bar.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .size(px(7.0))
                                            .rounded(px(999.0))
                                            .bg(rgba(t.warning))
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(fonts::scaled_role_size(
                                                TypeRole::Caption,
                                            )))
                                            .text_color(rgba(t.text_secondary))
                                            .child(loc::t(loc::Key::SettingsUnsavedChanges)),
                                    ),
                            )
                        })
                        .when(!settings_dirty && self.saved_confirmation, |bar| {
                            bar.child(
                                div()
                                    .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                                    .text_color(rgba(t.text_secondary))
                                    .child(loc::t(loc::Key::SettingsSaved)),
                            )
                        })
                        .when(settings_dirty || !want_bar, |bar| {
                            bar.child(button_with_state(
                                "btn-settings-cancel",
                                &t,
                                SharedString::new_static(loc::t(loc::Key::Cancel)),
                                ButtonVariant::Secondary,
                                settings_dirty && want_bar,
                                cx.listener(|this, _, window, cx| {
                                    this.cancel_hotkey_recording(
                                        Self::window_hwnd(window) as isize,
                                        cx,
                                    );
                                    this.discard_pending_changes(cx);
                                    cx.notify();
                                }),
                            ))
                            .child(button_with_state(
                                "btn-settings-save",
                                &t,
                                SharedString::new_static(loc::t(loc::Key::Save)),
                                ButtonVariant::Primary,
                                settings_dirty && want_bar,
                                cx.listener(|this, _, _window, cx| {
                                    this.save_immediately(cx);
                                    cx.notify();
                                }),
                            ))
                        });

                    let wrapper = div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(16.0))
                        .flex()
                        .justify_center()
                        .child(pill);

                    let floating = if reduced {
                        wrapper.into_any_element()
                    } else {
                        let duration = if want_bar { 220 } else { 180 };
                        wrapper
                            .with_animation(
                                SharedString::from(format!("settings-save-bar-{anim_gen}")),
                                Animation::new(Duration::from_millis(duration))
                                    .with_easing(gpui::ease_in_out),
                                move |el, delta| {
                                    let progress = if want_bar { delta } else { 1.0 - delta };
                                    el.opacity(progress)
                                        .bottom(px(16.0 - (1.0 - progress) * 20.0))
                                },
                            )
                            .into_any_element()
                    };
                    panel.child(floating)
                },
            );

        // GPUI content masks are rectangular: round the corner-touching fills themselves.
        let mut caption_buttons = Some(settings_caption_buttons(&t, maximized, corner_radius, cx));
        let title_color = t.text_primary;
        let titlebar = div()
            .w_full()
            .h(px(TITLEBAR_HEIGHT))
            .flex_shrink_0()
            .flex()
            .when(rtl, gpui::Styled::flex_row_reverse)
            .items_center()
            .justify_between()
            .rounded_t(px(corner_radius))
            .bg(rgba(t.sidebar_bg))
            .border_b_1()
            .border_color(rgba(t.border))
            .child(
                div()
                    .id("settings-titlebar-drag")
                    .flex_1()
                    .h_full()
                    .px(px(TITLEBAR_TITLE_PAD))
                    .flex()
                    .items_center()
                    .min_w_0()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        opentaskbar_ui::drag::start_native_window_drag(window);
                    })
                    .child(settings_title_label(title_color)),
            )
            .when_some(caption_buttons.take(), |bar, buttons| bar.child(buttons));

        // Centered search overlay: scrim over the content area (sidebar & caption buttons
        // stay clickable), results card sliding/fading below the field, and the animated
        // search field moving smoothly between its compact titlebar rest pill and center.
        let search_backdrop = search_overlay_visible.then(|| {
            // The frosted canvas has no colour of its own; the popover fill keeps the polarity.
            let scrim_rgb = if frosted { t.popover_bg } else { t.canvas_bg };
            let scrim = scale_rgba_alpha((scrim_rgb & 0xffff_ff00) | 0xff, 0.86 * search_progress);
            div()
                .id("settings-search-backdrop")
                .absolute()
                .when(!rtl, |el| el.left(px(sidebar_width)).right_0())
                .when(rtl, |el| el.left_0().right(px(sidebar_width)))
                .top(px(TITLEBAR_HEIGHT))
                .bottom_0()
                .bg(rgba(scrim))
                .when(self.search_transition.active, |el| el.occlude())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.dismiss_search(window, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element()
        });

        let search_results_panel = if search_overlay_visible && !search_query.is_empty() {
            let results_progress = ((search_progress - 0.12) / 0.88).clamp(0.0, 1.0);
            (results_progress > 0.01).then(|| {
                let result_blocks =
                    self.render_search_results(&search_query, window, search_focused, &t, cx);
                let results_top = search_current_rect.y
                    + search_current_rect.h
                    + SEARCH_RESULTS_GAP
                    + (1.0 - results_progress) * SEARCH_RESULTS_SLIDE_PX;
                let results_max_h = (viewport_inner_height
                    - (search_target_rect.y + search_target_rect.h + SEARCH_RESULTS_GAP)
                    - 28.0)
                    .max(160.0);
                let results_scrollbar = self.settings_scrollbar(
                    "settings-search-results-scrollbar",
                    &self.search_results_scroll,
                    &t,
                    cx,
                );
                let scroll_geometry = ScrollbarGeometry::from_handle(&self.search_results_scroll);
                let measured_scroll = self.search_results_scroll.clone();
                let scroll_view = cx.entity().downgrade();
                let results_list = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(result_blocks);
                div()
                    .id("settings-search-results-panel")
                    .absolute()
                    .left(px(search_current_rect.x))
                    .top(px(results_top))
                    .w(px(search_current_rect.w))
                    .max_h(px(results_max_h))
                    .rounded(px(12.0))
                    .bg(rgba(t.popover_bg))
                    .border_1()
                    .border_color(rgba(t.border))
                    .shadow_lg()
                    .opacity(results_progress)
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .when(self.search_transition.active, |el| el.occlude())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .max_h(px(results_max_h - 2.0))
                            .child(
                                div()
                                    .on_children_prepainted(move |_, window, _| {
                                        if ScrollbarGeometry::from_handle(&measured_scroll)
                                            != scroll_geometry
                                        {
                                            let view = scroll_view.clone();
                                            window.on_next_frame(move |_, cx| {
                                                let _ = view.update(cx, |_, cx| cx.notify());
                                            });
                                        }
                                    })
                                    .id("settings-search-results-scroll")
                                    .w_full()
                                    .max_h(px(results_max_h - 2.0))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.search_results_scroll)
                                    .p(px(12.0))
                                    .when(results_scrollbar.is_some(), |el| {
                                        if rtl {
                                            el.pl(px(20.0))
                                        } else {
                                            el.pr(px(20.0))
                                        }
                                    })
                                    .child(results_list),
                            )
                            .children(results_scrollbar),
                    )
                    .into_any_element()
            })
        } else {
            None
        };

        let floating_search_field = animated_search_field.and_then(|field| {
            (search_current_rect.w >= 24.0 || self.search_transition.active).then(|| {
                div()
                    .id("settings-search-animated-wrap")
                    .absolute()
                    .left(px(search_current_rect.x))
                    .top(px(search_current_rect.y))
                    .w(px(search_current_rect.w))
                    .h(px(search_current_rect.h))
                    .child(field)
                    .into_any_element()
            })
        });

        let theme_studio_overlay = self.render_theme_studio_overlay(&t, is_dark, window, cx);
        let brush_overlay = self.render_brush_picker_overlay(&t, window, cx);
        let email_consent_overlay = self.render_email_consent_overlay(&t, window, cx);
        if (panel_overlay.is_some() || theme_studio_overlay.is_some() || brush_overlay.is_some())
            && self.overlay_return_focus.is_none()
            && let Some(focused) = window.focused(cx)
            && !self.widget_panel_focus.contains_focused(window, cx)
            && !self.theme_studio_focus.contains_focused(window, cx)
            && !self.brush_picker_focus.contains_focused(window, cx)
        {
            self.overlay_return_focus = Some(focused);
        }
        if panel_overlay.is_some()
            && !self.theme_studio_open
            && !self.brush_picker_open
            && !self.email_consent_open
            && !self.widget_panel_focus.contains_focused(window, cx)
        {
            self.widget_panel_focus.focus(window, cx);
        }
        if theme_studio_overlay.is_some()
            && !self.brush_picker_open
            && !self.email_consent_open
            && !self.theme_studio_focus.contains_focused(window, cx)
        {
            self.theme_studio_focus.focus(window, cx);
        }
        let canvas_bg = t.canvas_bg;
        let root = div()
            .id("settings")
            .track_focus(&self.focus)
            .tab_group()
            .on_action(cx.listener(|this, _: &TabNext, window, cx| {
                let _ =
                    set_window_focus_modality(window_id_u64(window), InputModality::Keyboard, cx);
                if this.email_consent_open {
                    if this.email_consent_cancel_focus.is_focused(window) {
                        this.email_consent_continue_focus.focus(window, cx);
                    } else if this.email_consent_continue_focus.is_focused(window) {
                        this.email_consent_body_focus.focus(window, cx);
                    } else {
                        this.email_consent_cancel_focus.focus(window, cx);
                    }
                } else if this.brush_picker_open {
                    window.focus_next(cx);
                    if !this.brush_picker_focus.contains_focused(window, cx) {
                        this.brush_picker_focus.focus(window, cx);
                    }
                } else if this.theme_studio_open {
                    window.focus_next(cx);
                    if !this.theme_studio_focus.contains_focused(window, cx) {
                        this.theme_studio_focus.focus(window, cx);
                    }
                } else if this.widget_panel.is_some() {
                    window.focus_next(cx);
                    if !this.widget_panel_focus.contains_focused(window, cx) {
                        this.widget_panel_focus.focus(window, cx);
                    }
                } else {
                    window.focus_next(cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &TabPrevious, window, cx| {
                let _ =
                    set_window_focus_modality(window_id_u64(window), InputModality::Keyboard, cx);
                if this.email_consent_open {
                    if this.email_consent_cancel_focus.is_focused(window) {
                        this.email_consent_body_focus.focus(window, cx);
                    } else if this.email_consent_body_focus.is_focused(window) {
                        this.email_consent_continue_focus.focus(window, cx);
                    } else {
                        this.email_consent_cancel_focus.focus(window, cx);
                    }
                } else if this.brush_picker_open {
                    window.focus_prev(cx);
                    if !this.brush_picker_focus.contains_focused(window, cx) {
                        this.brush_picker_focus.focus(window, cx);
                    }
                } else if this.theme_studio_open {
                    window.focus_prev(cx);
                    if !this.theme_studio_focus.contains_focused(window, cx) {
                        this.theme_studio_focus.focus(window, cx);
                    }
                } else if this.widget_panel.is_some() {
                    window.focus_prev(cx);
                    if !this.widget_panel_focus.contains_focused(window, cx) {
                        this.widget_panel_focus.focus(window, cx);
                    }
                } else {
                    window.focus_prev(cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CloseWidgetPanel, window, cx| {
                // Escape dismisses only the top-most layer: dropdown, then brush picker,
                // then the e-mail consent dialog, and only then the widget panel itself.
                if this.open_dropdown.take().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if this.brush_picker_open {
                    this.close_brush_picker(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.theme_studio_open {
                    // Defense in depth: the studio's own handler normally
                    // consumes Escape, but every close must end the session.
                    this.close_theme_studio(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.email_consent_open {
                    this.email_consent_open = false;
                    this.email_connect_focus.focus(window, cx);
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if this.search_transition.active || !this.search_text.is_empty() {
                    this.dismiss_search(window, cx);
                    cx.stop_propagation();
                    return;
                }
                this.finish_widget_editor(false, window, cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.has_blocking_search_overlay() {
                    return;
                }
                let key = event.keystroke.key.as_str();
                if key == "escape"
                    && (this.search_transition.active || !this.search_text.is_empty())
                {
                    this.dismiss_search(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.search_transition.active
                    && !this.search_focus.is_focused(window)
                    && !this.has_other_text_input_focused(window, cx)
                {
                    match key {
                        "down" => {
                            let _ = set_window_focus_modality(
                                window_id_u64(window),
                                InputModality::Keyboard,
                                cx,
                            );
                            this.search_focus.focus(window, cx);
                            this.move_search_selection(1, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "up" => {
                            let _ = set_window_focus_modality(
                                window_id_u64(window),
                                InputModality::Keyboard,
                                cx,
                            );
                            this.search_focus.focus(window, cx);
                            this.move_search_selection(-1, cx);
                            cx.stop_propagation();
                            return;
                        }
                        "backspace" => {
                            this.search_focus.focus(window, cx);
                            let was_non_empty = !this.search_text.is_empty();
                            if this.handle_text_field_key_down(ActiveTextField::Search, event, cx)
                                && was_non_empty
                                && this.search_text.is_empty()
                            {
                                this.dismiss_search(window, cx);
                            }
                            cx.stop_propagation();
                            return;
                        }
                        _ => {}
                    }
                }
                if this.can_start_type_to_search(window, cx)
                    && let Some(ch) = printable_search_char(event)
                {
                    let _ = set_window_focus_modality(
                        window_id_u64(window),
                        InputModality::Keyboard,
                        cx,
                    );
                    this.start_search_with_text(&ch, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_scrollbar_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_scrollbar_drag))
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                if let Some(drag) = &this.scrollbar_drag {
                    if !ev.dragging() {
                        this.scrollbar_drag = None;
                    } else if let Some(geometry) = ScrollbarGeometry::from_handle(&drag.handle) {
                        let delta_y = f32::from(ev.position.y) - drag.start_y;
                        let offset = geometry.drag_offset(drag.start_offset, delta_y);
                        drag.handle.set_offset(gpui::point(px(0.0), px(-offset)));
                    }
                    cx.notify();
                }
                if let Some(ref mut glass) = this.spatial_glass
                    && glass.is_enabled()
                {
                    let dpi = win32::dpi_scale(Self::window_hwnd(window));
                    let x_px = f32::from(ev.position.x) * dpi;
                    let y_px = f32::from(ev.position.y) * dpi;
                    glass.set_pointer(x_px, y_px);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.open_dropdown.is_some() {
                        this.open_dropdown = None;
                        cx.notify();
                    }
                }),
            )
            .relative()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(corner_radius))
            .overflow_hidden()
            .when_some(root_border_width, |root, width| {
                root.border(px(width)).border_color(rgba(root_border_color))
            })
            .bg(rgba(t.canvas_bg))
            .font_family(family)
            .text_size(px(fonts::scaled_role_size(TypeRole::Body)))
            .text_color(rgba(t.text_primary))
            .child(titlebar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .when(loc::direction().is_rtl(), gpui::Styled::flex_row_reverse)
                    .overflow_hidden()
                    .child(sidebar)
                    .child(main),
            )
            .when_some(search_backdrop, |root, backdrop| root.child(backdrop))
            .when_some(search_results_panel, |root, panel| root.child(panel))
            .when_some(floating_search_field, |root, field| root.child(field))
            .when_some(panel_overlay, |root, overlay| root.child(overlay))
            .when_some(theme_studio_overlay, |root, overlay| root.child(overlay))
            .when_some(brush_overlay, |root, overlay| root.child(overlay))
            .when_some(email_consent_overlay, |root, overlay| root.child(overlay))
            .child(FocusModalityObserver);
        if needs_transparent_surface {
            root.into_any_element()
        } else {
            // GPUI 0.3.0 clears Opaque swapchains to white; a full-bleed backing keeps
            // that clear color out of the rounded corners (DWM clips the window edge).
            div()
                .w_full()
                .h_full()
                .bg(rgba(canvas_bg))
                .child(root)
                .into_any_element()
        }
    }
}

impl SettingsView {
    fn settings_scroll_view(
        id: &'static str,
        handle: &ScrollHandle,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let geometry = ScrollbarGeometry::from_handle(handle);
        let measured = handle.clone();
        let view = cx.entity().downgrade();
        div()
            .on_children_prepainted(move |_, window, _| {
                if ScrollbarGeometry::from_handle(&measured) != geometry {
                    let view = view.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            })
            .id(id)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(handle)
    }

    fn settings_scrollbar(
        &self,
        id: &'static str,
        handle: &ScrollHandle,
        t: &UiTheme,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thin = id != "settings-scrollbar";
        let rtl = loc::direction().is_rtl();
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .when(!rtl, gpui::Styled::right_0)
                .when(rtl, gpui::Styled::left_0)
                .child(
                    plainui::components::Scrollbar::vertical(id, handle.clone())
                        .visibility(plainui::components::ScrollbarVisibility::Auto)
                        .thickness(px(if thin { 8.0 } else { 12.0 }))
                        .thumb_color(crate::plainui_theme::rgba_u32_to_hsla(t.scrollbar_thumb)),
                )
                .into_any_element(),
        )
    }

    fn end_scrollbar_drag(
        &mut self,
        _: &gpui::MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_stepper_repeat(cx);
        if self.scrollbar_drag.take().is_some() {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod titlebar_search_layout_tests {
    use super::{
        TITLEBAR_CAPTION_CLUSTER_WIDTH, TITLEBAR_SEARCH_CAP, TITLEBAR_SEARCH_RATIO,
        TITLEBAR_TITLE_CLEARANCE_MIN_WIDTH, TITLEBAR_TITLE_PAD, TITLEBAR_TITLE_TEXT_RESERVE,
        TitlebarSearchLayout, settings_titlebar_search_layout,
    };

    fn assert_bands_cover_bar(width: f32, layout: TitlebarSearchLayout) {
        let sum = layout.side_width * 2.0 + layout.search_width;
        assert!((sum - width).abs() < 0.05, "{width}: bands {sum} != bar");
        let search_end = layout.side_width + layout.search_width;
        let captions = width - TITLEBAR_CAPTION_CLUSTER_WIDTH;
        assert!(
            search_end <= captions + 0.05,
            "{width}: field ends at {search_end}, captions start at {captions}"
        );
        assert!(
            (layout.right_drag_width() - (captions - search_end)).abs() < 0.05,
            "{width}: right drag does not fill the gap before the captions"
        );
    }

    #[test]
    fn centered_clearance_from_narrow_through_ultrawide() {
        let widths = [
            800.0, 900.0, 1040.0, 1280.0, 1366.0, 1600.0, 1920.0, 2560.0, 3440.0, 5120.0,
        ];
        for width in widths {
            let layout = settings_titlebar_search_layout(width);
            let expected = (width * TITLEBAR_SEARCH_RATIO).min(TITLEBAR_SEARCH_CAP);
            assert!(
                (layout.search_width - expected).abs() < 0.05,
                "{width}: search {} != {expected}",
                layout.search_width
            );
            assert!(layout.search_width > 230.0, "{width}: field did not widen");
            assert!(
                layout.side_width + 0.05 >= TitlebarSearchLayout::side_floor(),
                "{width}: side {} under title reserve",
                layout.side_width
            );
            let title_end = TITLEBAR_TITLE_PAD + TITLEBAR_TITLE_TEXT_RESERVE;
            assert!(
                title_end <= layout.side_width + 0.05,
                "{width}: title runs into the field"
            );
            assert!(layout.right_drag_width() > 0.0, "{width}: no right drag");
            assert_bands_cover_bar(width, layout);
        }
    }

    #[test]
    fn cap_holds_once_the_ratio_would_pass_it() {
        let layout = settings_titlebar_search_layout(1920.0);
        assert!((layout.search_width - TITLEBAR_SEARCH_CAP).abs() < 0.01);
        let wider = settings_titlebar_search_layout(5120.0);
        assert!((wider.search_width - TITLEBAR_SEARCH_CAP).abs() < 0.01);
        assert!(wider.side_width > layout.side_width);
    }

    #[test]
    fn below_design_range_stays_centered_and_clears_captions() {
        for width in [200.0, 400.0, 640.0, 720.0, 799.0] {
            assert!(width < TITLEBAR_TITLE_CLEARANCE_MIN_WIDTH);
            let layout = settings_titlebar_search_layout(width);
            assert!(
                layout.side_width + 0.05 >= TITLEBAR_CAPTION_CLUSTER_WIDTH,
                "{width}: captions leave their gutter"
            );
            assert_bands_cover_bar(width, layout);
        }
    }

    #[test]
    fn field_drops_out_before_it_covers_caption_buttons() {
        let width = 160.0;
        let layout = settings_titlebar_search_layout(width);
        assert_eq!(layout.search_width, 0.0);
        let sum = layout.side_width * 2.0 + layout.search_width;
        assert!((sum - width).abs() < 0.05);
    }

    #[test]
    fn non_finite_and_empty_widths_are_zero() {
        for width in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -20.0] {
            let layout = settings_titlebar_search_layout(width);
            assert_eq!(layout.search_width, 0.0);
            assert_eq!(layout.side_width, 0.0);
        }
    }

    #[test]
    fn search_field_geometry_moves_and_scales_from_titlebar_to_content_center() {
        use super::{
            SEARCH_CENTER_HEIGHT, SEARCH_REST_HEIGHT, SEARCH_REST_MAX_WIDTH, TITLEBAR_HEIGHT,
            settings_search_rects,
        };
        let win_w = 1040.0;
        let win_h = 740.0;
        let sidebar_w = 244.0;
        let layout = settings_titlebar_search_layout(win_w);
        let (rest, target) = settings_search_rects(win_w, win_h, sidebar_w, layout, false, false);

        assert!(rest.y + rest.h <= TITLEBAR_HEIGHT);
        assert_eq!(rest.h, SEARCH_REST_HEIGHT);
        assert!(rest.w <= SEARCH_REST_MAX_WIDTH + 0.01);

        let content_center_x = sidebar_w + (win_w - sidebar_w) * 0.5;
        let target_center_x = target.x + target.w * 0.5;
        assert!((target_center_x - content_center_x).abs() < 0.05);
        assert!(target.y > TITLEBAR_HEIGHT);
        assert_eq!(target.h, SEARCH_CENTER_HEIGHT);
        assert!(target.w > rest.w);

        let (_, rtl_target) = settings_search_rects(win_w, win_h, sidebar_w, layout, false, true);
        let rtl_content_center_x = (win_w - sidebar_w) * 0.5;
        assert!((rtl_target.x + rtl_target.w * 0.5 - rtl_content_center_x).abs() < 0.05);

        assert_eq!(rest.lerp(target, 0.0), rest);
        assert_eq!(rest.lerp(target, 1.0), target);
        let mid = rest.lerp(target, 0.5);
        assert!(mid.y > rest.y && mid.y < target.y);
        assert!(mid.w > rest.w && mid.w < target.w);
    }
}

#[cfg(test)]
mod scrollbar_tests {
    use super::ScrollbarGeometry;

    const GEOMETRY: ScrollbarGeometry = ScrollbarGeometry {
        track_h: 100.0,
        thumb_h: 40.0,
        max_offset: 300.0,
    };

    #[test]
    fn thumb_drag_maps_travel_to_scroll_offset_and_clamps() {
        assert_eq!(GEOMETRY.drag_offset(100.0, 10.0), 150.0);
        assert_eq!(GEOMETRY.drag_offset(100.0, -100.0), 0.0);
        assert_eq!(GEOMETRY.drag_offset(100.0, 100.0), 300.0);
    }

    #[test]
    fn track_click_centers_thumb_at_pointer() {
        assert_eq!(GEOMETRY.click_offset(58.0), 150.0);
        assert_eq!(GEOMETRY.click_offset(0.0), 0.0);
        assert_eq!(GEOMETRY.click_offset(108.0), 300.0);
    }

    #[test]
    fn track_without_thumb_travel_does_not_scroll() {
        let geometry = ScrollbarGeometry {
            track_h: 40.0,
            ..GEOMETRY
        };
        assert_eq!(geometry.drag_offset(100.0, 10.0), 100.0);
        assert_eq!(geometry.click_offset(58.0), 0.0);
        assert!(ScrollbarGeometry::new(43.0, 300.0).is_none());
    }
}
