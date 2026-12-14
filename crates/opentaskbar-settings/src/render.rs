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

fn settings_title_label(color: u32) -> impl IntoElement {
    div()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgba(color))
        .child(loc::t("SettingsTitle"))
}

fn settings_caption_buttons(
    t: &UiTheme,
    maximized: bool,
    corner_radius: f32,
    cx: &mut Context<SettingsView>,
) -> gpui::AnyElement {
    let hover_cap = t.surface_hover;
    let close_hover = t.destructive;
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .h_full()
        .child(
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
        )
        .child(
            div()
                .id("cap-close")
                .w(px(TITLEBAR_CAPTION_BUTTON_WIDTH))
                .h_full()
                .when(!maximized, |button| button.rounded_tr(px(corner_radius)))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(rgba(close_hover)))
                .on_click(cx.listener(|this, _, window, cx| {
                    // Same guarded close as Alt+F4: unsaved edits
                    // are confirmed before being discarded; a
                    // clean window closes without prompting.
                    let handle = gpui::Window::window_handle(window);
                    let hwnd = SettingsView::window_hwnd(window) as isize;
                    if this.request_window_close(handle, hwnd, cx) {
                        window.remove_window();
                    }
                }))
                .child(caption_close_icon(t.text_primary)),
        )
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

    fn thumb_top(self, offset: f32) -> f32 {
        Self::INSET + (offset / self.max_offset).clamp(0.0, 1.0) * (self.track_h - self.thumb_h)
    }

    fn drag_offset(self, start_offset: f32, delta_y: f32) -> f32 {
        let travel = self.track_h - self.thumb_h;
        if travel <= 0.0 {
            return start_offset.clamp(0.0, self.max_offset);
        }
        (start_offset + delta_y / travel * self.max_offset).clamp(0.0, self.max_offset)
    }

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
        if start != range.start || end != range.end {
            *adjusted_range = Some(start..end);
        }
        if field == ActiveTextField::StockMarketSecret {
            return Some("•".repeat(end.saturating_sub(start)));
        }
        let from = Self::byte_index_for_utf16(buf, start);
        let to = Self::byte_index_for_utf16(buf, end);
        Some(buf[from..to].to_owned())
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
        // replace_text_field_range clears the marked range (commit/cancel).
        self.replace_text_field_range(field, range, text);
        cx.notify();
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
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _element_bounds: Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn page_motion(generation: u64, reduced: bool) -> Option<u32> {
    let ms = settings_transition_ms(reduced);
    (generation > 0 && ms > 0).then_some(ms)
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
        assert!(page_motion(1, false).is_some());
        assert!(page_motion(1, true).is_none());
        from = to;
    }
    assert!(page_motion(0, false).is_none());
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_dark = self.resolve_is_dark();
        // Every navigation path (sidebar, search result, deep link) reaches the same render
        // pass; detecting the change here keeps one transition source of truth.
        if self.page != self.last_rendered_page {
            self.page_slide_direction =
                settings_page_slide_direction(self.last_rendered_page, self.page);
            self.sidebar_scroll_handle
                .set_offset(gpui::point(px(0.0), px(0.0)));
            self.last_rendered_page = self.page;
            self.page_transition_generation = self.page_transition_generation.wrapping_add(1);
        }
        let gallery = self.page == SettingsPage::Widgets;
        let theme_gallery = self.page == SettingsPage::Themes;
        let dedicated_gallery = gallery || theme_gallery;
        if !gallery && self.widget_panel.is_some() {
            self.finish_widget_editor(true, window, cx);
            self.clear_search();
        }
        if !theme_gallery && self.theme_studio_open {
            self.theme_studio_open = false;
        }
        if theme_gallery {
            self.ensure_theme_packs_cache(is_dark);
        }
        self.sync_widget_previews(gallery, is_dark, window);
        let page_transition_generation = self.page_transition_generation;
        let page_slide_direction = self.page_slide_direction;
        let maximized = window.is_maximized();
        let needs_transparent_surface = self.sync_settings_glass(window);
        self.sync_ai_identity_cache_for_page();
        let mut t = UiTheme::for_settings_background(
            is_dark,
            self.settings.settings_background,
            self.settings.settings_opacity,
        )
        .with_focus_visible(current_focus_modality(window, cx) == InputModality::Keyboard);
        if dedicated_gallery
            && is_dark
            && !opentaskbar_design::theme::has_active_theme_customization()
            && self.settings.settings_background != SurfaceBackground::TrueBlack
        {
            // Keep the window opacity and glass mode while matching the gallery's dark surfaces.
            t.canvas_bg = 0x1213_1500 | (t.canvas_bg & 0xff);
            t.sidebar_bg = 0x1718_1b00 | (t.sidebar_bg & 0xff);
            t.surface = 0x1e20_24ff;
            t.surface_muted = 0x191b_1fff;
            t.surface_hover = 0x3437_3eff;
            t.popover_bg = t.surface;
            t.border = 0x2d30_36ff;
            t.text_secondary = 0xa3a8_b2ff;
            t.accent = 0x91b7_ffff;
            t.accent_soft = 0x242e_41ff;
            t.switch_on = t.accent;
            t.switch_off = 0x484d_55ff;
        }
        crate::plainui_theme::sync_global_theme(&t, is_dark);
        // Outer chrome: 8 DIP rounded surface on Windows 11 (matching DWMWCP_ROUND and the
        // SpatialGlassHost clip), square on Windows 10. Exactly one crisp border: the glass
        // host's optical rim when it is active, otherwise a GPUI border on the root.
        // A border thickness of 0 draws none at all (DWM's frame edge remains).
        let corner_radius = if maximized {
            0.0
        } else {
            settings_corner_radius(window_chrome::is_windows_11())
        };
        let glass_rim_active = self.spatial_glass.is_some() && {
            let cfg = SpatialGlassConfig::from_settings(
                &self.settings,
                self.settings.settings_background,
                self.settings.settings_opacity,
                is_dark,
                false,
            );
            cfg.enabled && cfg.edge_glow > 0.0
        };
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
            items.push(
                apply_focus_ring(
                    div()
                        .id("gallery-back")
                        .tab_index(0)
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .h(px(42.0))
                        .gap(px(10.0))
                        .px(px(10.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgba(t.surface_hover))),
                    &t,
                    FocusPolicy::FocusVisible,
                )
                .child(icon_glyph("\u{E72B}", 16.0, t.text_secondary))
                .when(!icon_rail, |row| {
                    row.child(
                        div()
                            .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(loc::t("Settings")),
                    )
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.clear_search();
                    this.page = SettingsPage::Dock;
                    this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                }))
                .into_any_element(),
            );
            for (index, category) in ["All", "Active"]
                .into_iter()
                .chain(widgets::WIDGET_CATEGORIES.iter().copied())
                .enumerate()
            {
                if index == 2 && !icon_rail {
                    items.push(
                        div()
                            .pt(px(20.0))
                            .pb(px(6.0))
                            .px(px(12.0))
                            .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                            .text_color(rgba(t.text_secondary))
                            .child(loc::t("WidgetCategories"))
                            .into_any_element(),
                    );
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
                            loc::t("WidgetGalleryAll")
                        } else {
                            category_label(category)
                        },
                        SidebarNavState {
                            count_badge: None,
                            active: self.widget_category == category,
                            icon_only: icon_rail,
                        },
                        cx.listener(move |this, _, _, cx| {
                            this.clear_search();
                            this.widget_category = category;
                            this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                            cx.notify();
                        }),
                    )
                    .min_h(px(42.0))
                    .flex_shrink_0()
                    .into_any_element(),
                );
            }
            let general = sidebar_nav_item(
                "gallery-general",
                &t,
                "\u{E9E9}",
                loc::t("WidgetGeneralSettings"),
                SidebarNavState {
                    count_badge: None,
                    active: false,
                    icon_only: icon_rail,
                },
                cx.listener(|this, _, _, cx| this.open_widget_editor(WidgetEditor::General, cx)),
            )
            .into_any_element();
            (items, vec![general, make_nav(SettingsPage::AiAccounts, cx)])
        } else if theme_gallery {
            let all_packs = theme_packs::discover(&Self::themes_root());
            let built_in_count = all_packs
                .iter()
                .filter(|pack| theme_packs::is_built_in(&pack.id))
                .count()
                + 1;
            let custom_count = all_packs
                .iter()
                .filter(|pack| !theme_packs::is_built_in(&pack.id))
                .count();
            let rail = UiTheme {
                surface_muted: t.accent_soft,
                text_primary: t.accent,
                ..t
            };
            let mut items = Vec::new();
            items.push(
                apply_focus_ring(
                    div()
                        .id("theme-gallery-back")
                        .tab_index(0)
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .h(px(42.0))
                        .gap(px(10.0))
                        .px(px(10.0))
                        .rounded(px(8.0))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgba(t.surface_hover))),
                    &t,
                    FocusPolicy::FocusVisible,
                )
                .child(icon_glyph("\u{E72B}", 16.0, t.text_secondary))
                .when(!icon_rail, |row| {
                    row.child(
                        div()
                            .text_size(px(fonts::scaled_role_size(TypeRole::Control)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(loc::t("Settings")),
                    )
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.clear_search();
                    this.theme_studio_open = false;
                    this.page = SettingsPage::Dock;
                    this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                }))
                .into_any_element(),
            );
            let make_theme_nav = |id: &'static str,
                                  glyph: &'static str,
                                  label: String,
                                  filter: ThemeNavFilter,
                                  count: Option<usize>,
                                  cx: &mut Context<Self>|
             -> AnyElement {
                sidebar_nav_item(
                    id,
                    &rail,
                    glyph,
                    label,
                    SidebarNavState {
                        count_badge: count.map(|n| n.to_string()),
                        active: self.theme_nav_filter == filter,
                        icon_only: icon_rail,
                    },
                    cx.listener(move |this, _, _, cx| {
                        this.open_dropdown = None;
                        this.theme_nav_filter = filter;
                        this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                        cx.notify();
                    }),
                )
                .min_h(px(40.0))
                .flex_shrink_0()
                .into_any_element()
            };
            items.push(make_theme_nav(
                "nav-theme-all",
                "\u{E80A}",
                loc::t("WidgetCategoryAll"),
                ThemeNavFilter::All,
                None,
                cx,
            ));
            if !icon_rail {
                items.push(
                    div()
                        .pt(px(16.0))
                        .pb(px(4.0))
                        .px(px(12.0))
                        .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t("ThemePack"))
                        .into_any_element(),
                );
            }
            items.push(make_theme_nav(
                "nav-theme-builtin",
                "\u{E81E}",
                loc::t("ThemeBuiltInBadge"),
                ThemeNavFilter::BuiltIn,
                Some(built_in_count),
                cx,
            ));
            items.push(make_theme_nav(
                "nav-theme-custom",
                "\u{E70F}",
                loc::t("ThemeCustomBadge"),
                ThemeNavFilter::Custom,
                Some(custom_count),
                cx,
            ));
            if !icon_rail {
                items.push(
                    div()
                        .pt(px(16.0))
                        .pb(px(4.0))
                        .px(px(12.0))
                        .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                        .text_color(rgba(t.text_secondary))
                        .child(loc::t("Settings"))
                        .into_any_element(),
                );
            }
            items.push(make_theme_nav(
                "nav-theme-glass",
                "\u{EB42}",
                loc::t("SectionTheme"),
                ThemeNavFilter::Glass,
                None,
                cx,
            ));
            items.push(make_theme_nav(
                "nav-theme-surfaces",
                "\u{E7F4}",
                loc::t("SectionSurfaces"),
                ThemeNavFilter::Surfaces,
                None,
                cx,
            ));
            items.push(make_theme_nav(
                "nav-theme-type",
                "\u{E8D3}",
                loc::t("SectionDisplayCare"),
                ThemeNavFilter::TypographyOled,
                None,
                cx,
            ));
            items.push(make_theme_nav(
                "nav-theme-animations",
                "\u{E945}",
                loc::t("Animations"),
                ThemeNavFilter::Animations,
                None,
                cx,
            ));
            let bottom = vec![
                sidebar_nav_item(
                    "theme-rail-new",
                    &t,
                    "\u{E710}",
                    loc::t("ThemePackNew"),
                    SidebarNavState {
                        count_badge: None,
                        active: self.theme_studio_open,
                        icon_only: icon_rail,
                    },
                    cx.listener(|this, _, win, cx| {
                        this.open_theme_studio(true, win, cx);
                    }),
                )
                .into_any_element(),
                sidebar_nav_item(
                    "theme-rail-import",
                    &t,
                    "\u{E896}",
                    loc::t("ThemePackImport"),
                    SidebarNavState {
                        count_badge: None,
                        active: false,
                        icon_only: icon_rail,
                    },
                    cx.listener(|this, _, _, cx| this.import_theme(cx)),
                )
                .into_any_element(),
                sidebar_nav_item(
                    "theme-rail-folder",
                    &t,
                    "\u{E8B7}",
                    loc::t("ThemePackOpenFolder"),
                    SidebarNavState {
                        count_badge: None,
                        active: false,
                        icon_only: icon_rail,
                    },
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
        let mut account_choices = None;
        let effective_content_width =
            (f32::from(content_width) - root_border_width.unwrap_or(0.0) * 2.0).max(0.0);
        let titlebar_inner_width =
            (f32::from(width) - root_border_width.unwrap_or(0.0) * 2.0).max(0.0);
        let titlebar_search = settings_titlebar_search_layout(titlebar_inner_width);
        let content_blocks = if !dedicated_gallery && !search_query.is_empty() {
            self.render_search_results(&search_query, &t, cx)
        } else {
            match self.page {
                SettingsPage::Dock => self.render_dock(&t, cx),
                SettingsPage::Widgets => {
                    if !self.custom_widget_errors.is_empty() {
                        prune_stale_custom_widget_errors(
                            &mut self.custom_widget_errors,
                            widgets::custom_widgets::manifest_hash,
                        );
                    }
                    self.render_widgets(&t, effective_content_width, cx)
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
                SettingsPage::About => self.render_about(&t),
            }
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
            .border_r_1()
            .rounded_bl(px(corner_radius))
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
                            .pr(px(if sidebar_scrollbar_el.is_some() {
                                10.0
                            } else {
                                0.0
                            }))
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
        // Fade/slide only on an actual navigation. The generation key makes rapid page
        // clicks restart from the new page's direction instead of stacking transitions.
        let page_content = if let Some(ms) =
            page_motion(page_transition_generation, self.settings_motion_reduced())
        {
            page_content
                .with_animation(
                    SharedString::from(format!(
                        "settings-page-transition-{page_transition_generation}"
                    )),
                    Animation::new(Duration::from_millis(u64::from(ms)))
                        .with_easing(gpui::ease_in_out),
                    move |element, delta| {
                        element
                            .opacity(delta)
                            .top(px(settings_transition_offset(page_slide_direction, delta)))
                    },
                )
                .into_any_element()
        } else {
            page_content.into_any_element()
        };

        let mut scroll_wrap = div().flex_1().min_h_0().w_full().relative().child(
            Self::settings_scroll_view("settings-scroll", &self.scroll_handle, cx)
                .pl(if account_choices.is_some() {
                    px(6.0)
                } else {
                    inset
                })
                .pr(inset)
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
                .ml(inset)
                .w(px((f32::from(content_width) * 0.30).clamp(158.0, 218.0)))
                .child(
                    Self::settings_scroll_view(
                        "account-provider-list",
                        &self.account_list_scroll,
                        cx,
                    )
                    .py(px(20.0))
                    .pr(px(12.0))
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
                .child(selector)
                .child(scroll_wrap);
        }

        // Header search: icon, native text input, clear button. On the settings titlebar
        // the field is centered on the full bar and stays outside both drag regions so
        // focus and IME are unchanged. Gallery headers keep their own placement.
        let search_focused = self.search_focus.is_focused(window);
        let caret_byte = Self::byte_index_for_utf16(&self.search_text, self.search_selection.start);
        let (text_before, text_after) = self.search_text.split_at(caret_byte);
        let search_value = if self.search_text.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                .text_color(rgba(t.text_secondary))
                .child(loc::t(if gallery {
                    "WidgetGallerySearch"
                } else {
                    "SettingsSearchPlaceholder"
                }))
        } else {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                        .text_color(rgba(t.text_primary))
                        .child(text_before.to_owned()),
                )
                .when(search_focused, |line| {
                    line.child(blinking_caret(
                        "settings-search-caret",
                        t.text_primary,
                        search_focused,
                    ))
                })
                .child(
                    div()
                        .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                        .text_color(rgba(t.text_primary))
                        .child(text_after.to_owned()),
                )
        };

        let clear_hover = t.surface_hover;
        let mut search_inner = apply_focus_ring(
            div()
                .id("settings-search-field")
                .track_focus(&self.search_focus)
                .tab_index(0)
                .w(px(if dedicated_gallery {
                    (f32::from(width) * 0.21).clamp(180.0, 264.0)
                } else {
                    titlebar_search.search_width
                }))
                .h(px(if dedicated_gallery { 36.0 } else { 26.0 }))
                .flex()
                .items_center()
                .gap(px(7.0))
                .px(px(9.0))
                .rounded(px(7.0))
                .bg(rgba(t.surface))
                .border_1()
                .border_color(rgba(if search_focused {
                    t.focus_indicator
                } else {
                    t.border
                }))
                .cursor_text(),
            &t,
            FocusPolicy::Always,
        )
        .on_click(cx.listener(|this: &mut Self, _, window, cx| {
            this.search_focus.focus(window, cx);
            cx.notify();
        }))
        .on_key_down(
            cx.listener(|this: &mut Self, event: &KeyDownEvent, window, cx| {
                if !this.search_focus.is_focused(window) {
                    return;
                }
                if this.handle_text_field_key_down(ActiveTextField::Search, event, cx) {
                    cx.stop_propagation();
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => {
                        this.clear_search();
                        this.highlight_row = None;
                        this.scroll_anchor = None;
                        this.focus.focus(window, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }
                    "enter" => {
                        let entries = this.search_catalog();
                        let query = this.search_text.trim();
                        let results = if this.page == SettingsPage::Widgets {
                            settings_search::search_widgets(&entries, query)
                        } else {
                            settings_search::search(&entries, query)
                        };
                        if let Some(entry) = results.into_iter().next() {
                            this.open_search_result((*entry).clone(), cx);
                        }
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }),
        )
        .child(icon_glyph("\u{E721}", 13.0, t.text_secondary))
        .child(search_value);

        if !self.search_text.is_empty() {
            search_inner = search_inner.child(
                div()
                    .id("settings-search-clear")
                    .flex_shrink_0()
                    .w(px(17.0))
                    .h(px(17.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(move |style| style.bg(rgba(clear_hover)))
                    .on_click(cx.listener(|this: &mut Self, _, window, cx| {
                        this.clear_search();
                        this.highlight_row = None;
                        this.scroll_anchor = None;
                        this.search_focus.focus(window, cx);
                        cx.notify();
                    }))
                    .child(icon_glyph("\u{E711}", 10.0, t.text_secondary)),
            );
        }

        let mut search_field = Some(
            TextInput::new(search_inner, self.search_focus.clone(), cx.entity()).into_any_element(),
        );

        let header_title = if dedicated_gallery || search_query.is_empty() {
            if self.page == SettingsPage::Widgets && self.widget_category != "All" {
                category_label(self.widget_category)
            } else {
                self.page.title()
            }
        } else {
            loc::t("SettingsSearchResults")
        };
        let header_subtitle = if search_query.is_empty() {
            self.page.description()
        } else {
            search_query.clone()
        };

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
                    apply_focus_ring(
                        div()
                            .id(key)
                            .tab_index(0)
                            .cursor_pointer()
                            .rounded(px(6.0))
                            .px(px(12.0))
                            .h(px(32.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(fonts::scaled_role_size(TypeRole::Compact)))
                            .text_color(rgba(fg))
                            .when(selected, |item| item.bg(rgba(t.surface_hover)))
                            .hover(move |s| s.bg(rgba(t.surface_hover))),
                        &t,
                        FocusPolicy::FocusVisible,
                    )
                    .child(icon_glyph(glyph, 15.0, fg))
                    .child(loc::t(key))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.widget_list_view = list;
                        this.scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
                        cx.notify();
                    }))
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
                                .children(search_field.take())
                                .child(segmented_track(&t, views)),
                        ),
                )
            })
            .when(theme_gallery, |main| {
                let mode_items = [
                    (AppTheme::System, "theme-mode-system", loc::t("ThemeSystem")),
                    (AppTheme::Light, "theme-mode-light", loc::t("Light")),
                    (AppTheme::Dark, "theme-mode-dark", loc::t("Dark")),
                ]
                .into_iter()
                .map(|(mode, id, label)| {
                    segmented_item(
                        id,
                        &t,
                        label,
                        self.settings.theme == mode,
                        cx.listener(move |this, _, win, cx| {
                            if this.settings.theme != mode {
                                this.settings.theme = mode;
                                this.theme_preview_bg = match mode {
                                    AppTheme::Light => ThemePreviewBg::Light,
                                    AppTheme::Dark => ThemePreviewBg::Dark,
                                    AppTheme::System | AppTheme::Unknown => {
                                        if opentaskbar_design::windows_palette::system_is_dark() {
                                            ThemePreviewBg::Dark
                                        } else {
                                            ThemePreviewBg::Light
                                        }
                                    }
                                };
                                this.apply_theme_change(Some(win), cx);
                            }
                        }),
                    )
                })
                .collect();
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
                                .child(segmented_track(&t, mode_items))
                                .children(search_field.take())
                                .child(button(
                                    "btn-theme-header-new",
                                    &t,
                                    loc::t("ThemePackNew"),
                                    ButtonVariant::Primary,
                                    cx.listener(|this, _, win, cx| {
                                        this.open_theme_studio(true, win, cx);
                                    }),
                                )),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex_shrink_0()
                        .px(inset)
                        .py(px(14.0))
                        .border_b_1()
                        .border_color(rgba(t.border))
                        .child(self.render_theme_live_preview(&t, is_dark, cx)),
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
                        loc::t("SettingsStartClean"),
                        ButtonVariant::Secondary,
                        cx.listener(|_this, _, _, cx| {
                            // Starting clean backs up and replaces the
                            // rejected file in one click, so confirm
                            // first (No is the default button).
                            let title = loc::t("SettingsStartCleanConfirmTitle");
                            let message = loc::t("SettingsStartCleanConfirmMessage");
                            run_modal_then(
                                cx,
                                move || prompt::confirm_replace(&title, &message),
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
                panel.child(div().w_full().px(inset).py(px(8.0)).child(status_banner(
                    &t,
                    StatusBannerKind::Error,
                    loc::t_fmt(
                        "SettingsSaveErrorWithReason",
                        &[&loc::t("SettingsSaveError"), &reason],
                    ),
                    action,
                )))
            })
            .child(scroll_wrap)
            .relative()
            .when_some(
                {
                    let has_theme_undo = theme_gallery && self.theme_prev_snapshot.is_some();
                    let want_bar = settings_dirty || self.saved_confirmation || has_theme_undo;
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
                    render_bar.then_some((
                        want_bar,
                        has_theme_undo,
                        reduced,
                        self.save_bar_anim_gen,
                    ))
                },
                |panel, (want_bar, has_theme_undo, reduced, anim_gen)| {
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
                        .when(has_theme_undo, |bar| {
                            bar.child(button(
                                "btn-theme-undo",
                                &t,
                                loc::t("Restore"),
                                ButtonVariant::Secondary,
                                cx.listener(|this, _, win, cx| {
                                    if let Some(prev) = this.theme_prev_snapshot.take() {
                                        this.settings = prev;
                                        this.apply_theme_change(Some(win), cx);
                                    }
                                }),
                            ))
                        })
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
                                            .child(loc::t("SettingsUnsavedChanges")),
                                    ),
                            )
                        })
                        .when(!settings_dirty && self.saved_confirmation, |bar| {
                            bar.child(
                                div()
                                    .text_size(px(fonts::scaled_role_size(TypeRole::Caption)))
                                    .text_color(rgba(t.text_secondary))
                                    .child(loc::t("SettingsSaved")),
                            )
                        })
                        .when(settings_dirty || !want_bar, |bar| {
                            bar.child(button_with_state(
                                "btn-settings-cancel",
                                &t,
                                loc::t("Cancel"),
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
                                loc::t("Save"),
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
        let titlebar = if let Some(field) = search_field {
            let side = titlebar_search.side_width;
            let search_w = titlebar_search.search_width;
            let right_drag = titlebar_search.right_drag_width();
            div()
                .w_full()
                .h(px(36.0))
                .flex_shrink_0()
                .relative()
                .rounded_t(px(corner_radius))
                .bg(rgba(t.sidebar_bg))
                .border_b_1()
                .border_color(rgba(t.border))
                .child(
                    div()
                        .id("settings-titlebar-drag")
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .w(px(side))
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
                .when(right_drag > 0.0, |bar| {
                    bar.child(
                        div()
                            .id("settings-titlebar-drag-right")
                            .absolute()
                            .top_0()
                            .h_full()
                            .left(px(side + search_w))
                            .w(px(right_drag))
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                opentaskbar_ui::drag::start_native_window_drag(window);
                            }),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .h_full()
                        .left(px(side))
                        .w(px(search_w))
                        .flex()
                        .items_center()
                        .child(field),
                )
                .when_some(caption_buttons.take(), |bar, buttons| {
                    bar.child(
                        div()
                            .absolute()
                            .top_0()
                            .right_0()
                            .h_full()
                            .w(px(TITLEBAR_CAPTION_CLUSTER_WIDTH))
                            .child(buttons),
                    )
                })
        } else {
            div()
                .w_full()
                .h(px(36.0))
                .flex_shrink_0()
                .flex()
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
                        .on_mouse_down(MouseButton::Left, |_, window, _| {
                            opentaskbar_ui::drag::start_native_window_drag(window);
                        })
                        .child(settings_title_label(title_color)),
                )
                .when_some(caption_buttons.take(), |bar, buttons| bar.child(buttons))
        };

        let theme_studio_overlay = self.render_theme_studio_overlay(&t, is_dark, window, cx);
        let brush_overlay = self.render_brush_picker_overlay(&t, cx);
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
                    this.theme_studio_open = false;
                    if let Some(prev) = this.overlay_return_focus.take() {
                        prev.focus(window, cx);
                    }
                    cx.notify();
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
                this.finish_widget_editor(false, window, cx);
                cx.notify();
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
            .font_family(SharedString::from(
                if self.settings.ui_font_family.trim().is_empty() {
                    fonts::native_ui_face().to_owned()
                } else {
                    self.settings.ui_font_family.clone()
                },
            ))
            .text_size(px(fonts::scaled_role_size(TypeRole::Body)))
            .text_color(rgba(t.text_primary))
            .child(titlebar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .overflow_hidden()
                    .child(sidebar)
                    .child(main),
            )
            .when(panel_overlay.is_some(), |root| {
                root.child(panel_overlay.unwrap())
            })
            .when(theme_studio_overlay.is_some(), |root| {
                root.child(theme_studio_overlay.unwrap())
            })
            .when(brush_overlay.is_some(), |root| {
                root.child(brush_overlay.unwrap())
            })
            .when(email_consent_overlay.is_some(), |root| {
                root.child(email_consent_overlay.unwrap())
            })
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
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        ScrollbarGeometry::from_handle(handle).map(|_| {
            let active_alpha = ((t.scrollbar_thumb & 0xff) + 0x40).min(0xff);
            let active_fill = rgba(t.scrollbar_thumb & 0xffff_ff00 | active_alpha);
            let idle_fill = rgba(t.scrollbar_thumb);
            let active = self
                .scrollbar_drag
                .as_ref()
                .is_some_and(|drag| drag.id == id);
            let track = handle.clone();
            let paint_handle = handle.clone();
            let thin = id != "settings-scrollbar";
            let thumb_w = if active {
                if thin { 6.0 } else { 8.0 }
            } else if thin {
                4.0
            } else {
                6.0
            };
            let thumb_fill = if active { active_fill } else { idle_fill };

            div()
                .id(id)
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(if thin { 10.0 } else { 14.0 }))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        if let Some(geometry) = ScrollbarGeometry::from_handle(&track) {
                            let mouse_y = f32::from(ev.position.y);
                            let viewport_y = f32::from(ev.position.y - track.bounds().origin.y);
                            let cur_off: f32 = (-track.offset().y).into();
                            let thumb_top = geometry.thumb_top(cur_off);
                            let offset = if viewport_y >= thumb_top
                                && viewport_y <= thumb_top + geometry.thumb_h
                            {
                                cur_off
                            } else {
                                let next = geometry.click_offset(viewport_y);
                                track.set_offset(gpui::point(px(0.0), px(-next)));
                                next
                            };
                            this.scrollbar_drag = Some(SettingsScrollDrag {
                                id,
                                handle: track.clone(),
                                start_y: mouse_y,
                                start_offset: offset,
                            });
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }),
                )
                .child(
                    // Paint the thumb from the live `ScrollHandle` offset so wheel scrolling
                    // never needs `cx.notify()` / full SettingsView tree rebuilds.
                    gpui::canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            if let Some(geometry) = ScrollbarGeometry::from_handle(&paint_handle) {
                                let cur_off: f32 = (-paint_handle.offset().y).into();
                                let top = geometry.thumb_top(cur_off);
                                let track_w: f32 = bounds.size.width.into();
                                let left = ((track_w - thumb_w) * 0.5).max(0.0);
                                let thumb_bounds = gpui::Bounds::new(
                                    gpui::point(
                                        bounds.origin.x + px(left),
                                        bounds.origin.y + px(top),
                                    ),
                                    gpui::size(px(thumb_w), px(geometry.thumb_h)),
                                );
                                window.paint_quad(
                                    gpui::fill(thumb_bounds, thumb_fill)
                                        .corner_radii(gpui::Corners::all(px(4.0))),
                                );
                            }
                        },
                    )
                    .size_full(),
                )
                .into_any_element()
        })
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
