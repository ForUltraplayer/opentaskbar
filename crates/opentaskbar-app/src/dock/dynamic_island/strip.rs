#![allow(clippy::uninlined_format_args)]
use crate::dock::dynamic_island::*;
pub use opentaskbar_platform::monitors::{is_focus_mode_widget, island_widget_matches};

/// What an island button / chip click must do. Pure so the flyout dispatch can be
/// unit tested without a HWND (: no island click may end in a dead end).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandClickAction {
    PrevPage,
    NextPage,
    /// Toggles the in-place expanded detail card.
    ToggleDetails,
    ToggleMaximized,
    /// Page indicator dot: jump straight to that page.
    GoToPage(usize),
    /// Pin toggle: a pinned island never auto-collapses.
    TogglePin,
}

/// How clicking a widget chip in the Dynamic Island header transitions the
/// inline expanded detail card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandChipExpandAction {
    /// Expand the island inline on the clicked slot.
    ExpandSlot(usize),
    /// Switch the already-expanded detail card to a different slot on the same page.
    SwitchSlot(usize),
    /// Collapse the island (clicked the chip that is already expanded).
    Collapse,
}

/// Decides how clicking a widget chip in the Dynamic Island header transitions the
/// inline expanded state: compact -> expand that slot, expanded on another slot ->
/// switch inline to that slot, expanded on the same slot -> collapse.
pub fn island_chip_expand_action(
    expanded: bool,
    current_slot: usize,
    clicked_slot: usize,
) -> IslandChipExpandAction {
    if !expanded {
        IslandChipExpandAction::ExpandSlot(clicked_slot)
    } else if current_slot == clicked_slot {
        IslandChipExpandAction::Collapse
    } else {
        IslandChipExpandAction::SwitchSlot(clicked_slot)
    }
}

/// True when the widget opens a real flyout (`WidgetRuntime::open_widget_flyout_on_edge`).
/// Delegates to the registry, so every flyout-capable catalog widget, legacy alias
/// (`SystemStats`, `KeyboardLayout`, `AiUsageClaude`, ...) and `custom:*` widget opens
/// its flyout from the island.
pub fn has_real_widget_flyout(widget_id: &str) -> bool {
    let id = widget_id.trim();
    if id.is_empty() {
        return false;
    }
    // `custom:<name>` (a bare `custom:` prefix names no widget).
    let is_custom = id.len() > 7
        && id
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("custom:"));
    is_custom || registry::widget_has_flyout(registry::canonical_widget_id(id))
}

/// Whether an in-place (`Handled`) island chip click should expand the inline
/// detail card. Flyout-capable widgets expand unless the click launches an app
/// instead (Claude); Media is flyout-free by design but has a full detail card,
/// so its body click expands too (transport zones are dispatched earlier and
/// never reach this gate).
pub(crate) fn island_handled_click_expands(
    widget_id: &str,
    on_control: bool,
    click_opens_app: bool,
) -> bool {
    !on_control
        && (registry::canonical_widget_id(widget_id) == "media"
            || (has_real_widget_flyout(widget_id) && !click_opens_app))
}

/// Every widget has an expanded live detail card (`WidgetRuntime::island_detail_spec`);
/// only an empty island has nothing to expand.
pub fn has_expandable_content(widget_id: Option<&str>) -> bool {
    widget_id.is_some_and(|id| !id.trim().is_empty())
}

/// `Previous_Click` / `Next_Click` / `Expand_Click` / page dot click.
pub fn island_button_click_action(button: IslandButton) -> IslandClickAction {
    match button {
        IslandButton::Prev => IslandClickAction::PrevPage,
        IslandButton::Next => IslandClickAction::NextPage,
        IslandButton::Expand => IslandClickAction::ToggleDetails,
        IslandButton::Maximize => IslandClickAction::ToggleMaximized,
        IslandButton::Pin => IslandClickAction::TogglePin,
        IslandButton::Dot(page) => IslandClickAction::GoToPage(usize::from(page)),
    }
}

impl DynamicIslandWindow {
    /// Dispatches one header control activation, shared by pointer clicks and the
    /// accessible child buttons so both always run the same action table.
    pub(crate) fn activate_island_button(&mut self, button: IslandButton) {
        match island_button_click_action(button) {
            IslandClickAction::PrevPage => self.move_page(-1),
            IslandClickAction::NextPage => self.move_page(1),
            IslandClickAction::GoToPage(page) => {
                if page != self.current_page {
                    self.set_current_page(page, true);
                }
            }
            IslandClickAction::ToggleDetails => {
                let expanded = self.island.expanded;
                self.set_expanded(!expanded);
            }
            IslandClickAction::ToggleMaximized => {
                if self.island.expanded && has_expandable_content(self.current_widget_id()) {
                    self.set_maximized(!self.maximized);
                }
            }
            IslandClickAction::TogglePin => self.toggle_pin(),
        }
    }
}

/// Widest Strip pill for a monitor of `monitor_dips` width.
pub fn strip_max_width_dips(monitor_dips: f32) -> f32 {
    let monitor = if monitor_dips.is_finite() && monitor_dips > 0.0 {
        monitor_dips
    } else {
        1280.0
    };
    (monitor * STRIP_MONITOR_FRACTION).clamp(MIN_COMPACT_WIDTH_DIPS, STRIP_MAX_WIDTH_DIPS)
}

pub fn sanitize_width(width: f32) -> f32 {
    if width.is_finite() && width > 1.0 {
        width
    } else {
        island_geo::FALLBACK_WIDGET_WIDTH_DIPS * 0.5
    }
}

/// `Paged` layout: one widget per page.
pub fn paged_groups(count: usize) -> Vec<Vec<usize>> {
    (0..count).map(|idx| vec![idx]).collect()
}

pub fn group_position(groups: &[Vec<usize>], widget_index: usize) -> Option<(usize, usize)> {
    groups.iter().enumerate().find_map(|(page, group)| {
        group
            .iter()
            .position(|&index| index == widget_index)
            .map(|slot| (page, slot))
    })
}

/// Finds the packed page and slot for a widget id retained while details are expanded.
pub fn widget_focus_position(
    page_ids: &[String],
    groups: &[Vec<usize>],
    widget_id: &str,
) -> Option<(usize, usize)> {
    let index = page_ids.iter().position(|id| id == widget_id)?;
    group_position(groups, index)
}

/// `Strip` layout: greedily packs widgets side by side into pages whose content
/// (chip widths plus `gap` between neighbours) fits `max_content_dips`. A widget
/// wider than the budget gets a page of its own. Never returns an empty page.
pub fn pack_strip_pages(widths: &[f32], max_content_dips: f32, gap: f32) -> Vec<Vec<usize>> {
    let budget = if max_content_dips.is_finite() && max_content_dips > 1.0 {
        max_content_dips
    } else {
        STRIP_MAX_WIDTH_DIPS
    };
    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut used = 0.0_f32;
    for (idx, raw) in widths.iter().enumerate() {
        let w = sanitize_width(*raw).min(budget);
        let needed = if current.is_empty() {
            w
        } else {
            used + gap + w
        };
        if !current.is_empty() && needed > budget + 0.01 {
            pages.push(std::mem::take(&mut current));
            used = w;
        } else {
            used = needed;
        }
        current.push(idx);
    }
    if !current.is_empty() {
        pages.push(current);
    }
    pages
}

/// Content width of one page: its chip widths plus the gaps between them.
pub fn group_content_width(widths: &[f32], group: &[usize], gap: f32) -> f32 {
    let chips: f32 = group
        .iter()
        .filter_map(|idx| widths.get(*idx))
        .map(|w| sanitize_width(*w))
        .sum();
    chips + gap * group.len().saturating_sub(1) as f32
}

/// Writes the resting chip rects (island DIPs, no slide offset) of one page into
/// `rects`, clearing it first so its capacity is reused across pages and renders.
pub fn page_chip_rects_into(
    groups: &[Vec<usize>],
    chip_widths: &[f32],
    page_ids: &[String],
    page: usize,
    header: &IslandHeaderLayout,
    gap: f32,
    rects: &mut Vec<(usize, DipRect)>,
) {
    rects.clear();
    let Some(group) = groups.get(page) else {
        return;
    };
    let vp_w = header.content_width();
    // A lone Media/Weather chip owns the whole content box instead of its measured width.
    if group.len() == 1
        && let Some(&idx) = group.first()
        && page_ids
            .get(idx)
            .is_some_and(|id| matches!(registry::canonical_widget_id(id), "media" | "weather"))
    {
        rects.push((
            idx,
            (
                header.content_left,
                header.chip_top,
                header.content_right,
                header.chip_top + header.chip_h,
            ),
        ));
        return;
    }
    let content_w = group_content_width(chip_widths, group, gap);
    let mut x = header.content_left + ((vp_w - content_w) * 0.5).max(0.0);
    let top = header.chip_top;
    for &idx in group {
        let w = chip_widths
            .get(idx)
            .copied()
            .map_or(96.0, sanitize_width)
            .min(vp_w);
        rects.push((idx, (x, top, x + w, top + header.chip_h)));
        x += w + gap;
    }
}

/// Base width of each detail control cluster. The trailing cluster also
/// reserves space for maximize when the header is wide enough.
pub fn island_side_cluster_dips(_has_paging: bool, detail_controls: bool) -> f32 {
    if detail_controls {
        EXPAND_BUTTON_DIPS
    } else {
        0.0
    }
}

/// Island width for `content_dips` of chips, with optional expanded detail controls.
pub fn island_width_for_content(content_dips: f32, has_paging: bool, detail_controls: bool) -> f32 {
    let side = island_side_cluster_dips(has_paging, detail_controls);
    let gaps = if side > 0.0 {
        CONTROL_GAP_DIPS * 2.0
    } else {
        0.0
    };
    let maximize = if detail_controls {
        EXPAND_BUTTON_DIPS + CONTROL_GAP_DIPS
    } else {
        0.0
    };
    HEADER_PAD_X_DIPS * 2.0 + side * 2.0 + gaps + maximize + sanitize_width(content_dips)
}

fn page_dots_width(page_count: usize) -> f32 {
    let visible = page_count.min(MAX_VISIBLE_DOTS);
    if visible <= 1 {
        return 0.0;
    }
    ACTIVE_DOT_W_DIPS + (DOT_DIPS + DOT_GAP_DIPS) * (visible - 1) as f32
}

/// Fit the largest packed page with padding and enough room for page dots
/// between the rounded ends, so hovering does not resize the capsule.
pub(crate) fn compact_capsule_width(
    widths: &[f32],
    groups: &[Vec<usize>],
    gap: f32,
    limit: f32,
) -> f32 {
    let content = groups
        .iter()
        .map(|group| group_content_width(widths, group, gap))
        .fold(0.0_f32, f32::max);
    let minimum = page_dots_width(groups.len()) + COMPACT_HEIGHT_DIPS;
    island_width_for_content(content, groups.len() > 1, false).clamp(minimum.min(limit), limit)
}

/// Header geometry shared by the renderer and the hit tester.
#[derive(Clone, Debug, PartialEq)]
pub struct IslandHeaderLayout {
    pub content_left: f32,
    pub content_right: f32,
    pub prev: Option<DipRect>,
    pub next: Option<DipRect>,
    pub expand: Option<DipRect>,
    /// Maximization control beside the collapse control in expanded details.
    pub maximize: Option<DipRect>,
    /// Pin toggle slot mirrored opposite the collapse chevron in expanded details.
    pub pin: Option<DipRect>,
    /// `(absolute page index, visual rect)`; the active page is a 14×6 DIP pill.
    pub dots: Vec<(usize, DipRect)>,
    pub chip_top: f32,
    pub chip_h: f32,
}

impl IslandHeaderLayout {
    pub fn content_width(&self) -> f32 {
        (self.content_right - self.content_left).max(1.0)
    }
}

/// Symmetric header with optional detail controls and centered page dots.
pub fn island_header_layout(
    width_dips: f32,
    header_h: f32,
    page_count: usize,
    current_page: usize,
    detail_controls: bool,
) -> IslandHeaderLayout {
    island_header_layout_with_controls(
        width_dips,
        header_h,
        page_count,
        current_page,
        detail_controls,
        true,
    )
}

/// Page dots follow control visibility, independently of the detail control slots.
/// Renderer and hit tester use the same layout to keep invisible controls unreachable.
pub fn island_header_layout_with_controls(
    width_dips: f32,
    header_h: f32,
    page_count: usize,
    current_page: usize,
    detail_controls: bool,
    controls_visible: bool,
) -> IslandHeaderLayout {
    island_header_layout_for_height(
        width_dips,
        header_h,
        header_h,
        page_count,
        current_page,
        detail_controls,
        controls_visible,
    )
}

/// Computes header controls and page dots for a capsule of `total_h` DIPs.
/// In compact mode (`total_h <= header_h`) page dots sit below the chips inside
/// the header; when expanded (`total_h > header_h`) the dots move to the bottom
/// edge of the capsule so the header chip stays vertically centered.
pub fn island_header_layout_for_height(
    width_dips: f32,
    header_h: f32,
    total_h: f32,
    page_count: usize,
    current_page: usize,
    detail_controls: bool,
    controls_visible: bool,
) -> IslandHeaderLayout {
    island_header_layout_for_direction(
        (width_dips, header_h, total_h),
        page_count,
        current_page,
        detail_controls,
        controls_visible,
        opentaskbar_ui::direction::direction(),
    )
}

fn island_header_layout_for_direction(
    (width_dips, header_h, total_h): (f32, f32, f32),
    page_count: usize,
    current_page: usize,
    detail_controls: bool,
    controls_visible: bool,
    dir: opentaskbar_ui::direction::Direction,
) -> IslandHeaderLayout {
    let width = if width_dips.is_finite() {
        width_dips.max(1.0)
    } else {
        FIXED_WIDTH_DIPS
    };
    let header_h = if header_h.is_finite() && header_h > 8.0 {
        header_h
    } else {
        COMPACT_HEIGHT_DIPS
    };
    let total_h = if total_h.is_finite() && total_h > header_h {
        total_h
    } else {
        header_h
    };
    let has_paging = page_count > 1;
    let show_controls = controls_visible;
    let show_detail_controls = detail_controls && show_controls;
    let side = island_side_cluster_dips(has_paging, show_detail_controls);
    let gap = if side > 0.0 { CONTROL_GAP_DIPS } else { 0.0 };
    let maximize_space = EXPAND_BUTTON_DIPS + CONTROL_GAP_DIPS;
    let show_maximize =
        show_detail_controls && width >= HEADER_PAD_X_DIPS * 2.0 + side * 3.0 + gap * 3.0 + 80.0;
    let btn_h = 32.0_f32.min(header_h - 8.0);
    let btn_top = (header_h - btn_h) * 0.5;
    let prev = None;
    let flip = |r: (f32, f32, f32, f32)| -> (f32, f32, f32, f32) {
        let (l, right) = opentaskbar_ui::direction::mirror_span(dir, 0.0, width, r.0, r.2);
        (l, r.1, right, r.3)
    };
    let content_start = (HEADER_PAD_X_DIPS + side + gap).min(width * 0.5);
    let content_end =
        (width - HEADER_PAD_X_DIPS - side - gap - if show_maximize { maximize_space } else { 0.0 })
            .max(content_start + 1.0);
    let (content_left, content_right) =
        opentaskbar_ui::direction::mirror_span(dir, 0.0, width, content_start, content_end);
    let pin = show_detail_controls.then_some(flip((
        HEADER_PAD_X_DIPS,
        btn_top,
        HEADER_PAD_X_DIPS + EXPAND_BUTTON_DIPS,
        btn_top + btn_h,
    )));
    let right_x = width - HEADER_PAD_X_DIPS;
    let expand = show_detail_controls.then_some(flip((
        right_x - EXPAND_BUTTON_DIPS,
        btn_top,
        right_x,
        btn_top + btn_h,
    )));
    let maximize = show_maximize.then_some(flip((
        right_x - EXPAND_BUTTON_DIPS * 2.0 - CONTROL_GAP_DIPS,
        btn_top,
        right_x - EXPAND_BUTTON_DIPS - CONTROL_GAP_DIPS,
        btn_top + btn_h,
    )));
    let next = None;

    let dots_at_bottom = total_h > header_h + 1.0;
    // Dots sit under the chips in compact mode; when expanded they move to the
    // bottom edge of the capsule so the header chip can stay vertically centered.
    let (chip_top, chip_h) = if has_paging && !dots_at_bottom {
        let h = PAGED_CHIP_H_DIPS.min(header_h - 12.0);
        if show_controls {
            (4.0, h)
        } else {
            ((header_h - h) * 0.5, h)
        }
    } else {
        let h = CHIP_H_DIPS.min(header_h - 4.0);
        ((header_h - h) * 0.5, h)
    };

    let mut dots = Vec::new();
    if has_paging && show_controls {
        let visible = page_count.min(MAX_VISIBLE_DOTS);
        let current = current_page.min(page_count - 1);
        let first = current
            .saturating_sub(visible / 2)
            .min(page_count - visible);
        let total_w = page_dots_width(page_count);
        let mut x = if dots_at_bottom {
            (width - total_w) * 0.5
        } else {
            (content_left + content_right - total_w) * 0.5
        };
        let cy = if dots_at_bottom {
            total_h - 9.0
        } else {
            header_h - 7.0
        };
        let dot_bounds = if dots_at_bottom {
            (0.0, width)
        } else {
            (content_left, content_right)
        };
        let dir = opentaskbar_ui::direction::direction();
        for page in first..first + visible {
            let w = if page == current {
                ACTIVE_DOT_W_DIPS
            } else {
                DOT_DIPS
            };
            let (dl, dr) =
                opentaskbar_ui::direction::mirror_span(dir, dot_bounds.0, dot_bounds.1, x, x + w);
            dots.push((page, (dl, cy - DOT_DIPS * 0.5, dr, cy + DOT_DIPS * 0.5)));
            x += w + DOT_GAP_DIPS;
        }
    }

    IslandHeaderLayout {
        content_left,
        content_right,
        prev,
        next,
        expand,
        maximize,
        pin,
        dots,
        chip_top,
        chip_h,
    }
}

#[cfg(test)]
mod page_sync_tests {
    use super::*;

    #[test]
    fn maximize_control_is_separate_from_content_and_collapse_in_both_directions() {
        use opentaskbar_ui::direction::Direction;

        for width in [300.0, 440.0, 540.0] {
            let layout = |dir| {
                island_header_layout_for_direction((width, 50.0, 246.0), 4, 1, true, true, dir)
            };
            let ltr = layout(Direction::Ltr);
            let rtl = layout(Direction::Rtl);
            let maximize = ltr.maximize.expect("maximize");
            let collapse = ltr.expand.expect("collapse");
            let pin = ltr.pin.expect("pin");
            assert!(pin.2 <= ltr.content_left);
            assert!(ltr.content_right < maximize.0);
            assert!(maximize.2 < collapse.0);
            for (left, right) in [
                (maximize, rtl.maximize.expect("RTL maximize")),
                (collapse, rtl.expand.expect("RTL collapse")),
                (pin, rtl.pin.expect("RTL pin")),
            ] {
                assert!((left.0 - (width - right.2)).abs() < 0.01);
                assert!((left.2 - (width - right.0)).abs() < 0.01);
            }
            assert!((ltr.content_left - (width - rtl.content_right)).abs() < 0.01);
            assert!((ltr.content_right - (width - rtl.content_left)).abs() < 0.01);
        }
        let compact = island_header_layout_for_direction(
            (440.0, 50.0, 50.0),
            1,
            0,
            false,
            true,
            Direction::Ltr,
        );
        let narrow = island_header_layout_for_direction(
            (120.0, 50.0, 246.0),
            1,
            0,
            true,
            true,
            Direction::Ltr,
        );
        assert!(compact.maximize.is_none());
        assert!(narrow.maximize.is_none());
        let width = island_width_for_content(200.0, true, true);
        let measured = island_header_layout_for_direction(
            (width, 50.0, 246.0),
            4,
            1,
            true,
            true,
            Direction::Ltr,
        );
        assert!((measured.content_width() - 200.0).abs() < 0.01);
        assert_eq!(
            island_button_click_action(IslandButton::Maximize),
            IslandClickAction::ToggleMaximized
        );
    }

    #[test]
    fn empty_widget_list_produces_no_groups_or_focus() {
        assert_eq!(paged_groups(0), Vec::<Vec<usize>>::new());
        assert_eq!(pack_strip_pages(&[], 480.0, 6.0), Vec::<Vec<usize>>::new());
        assert_eq!(widget_focus_position(&[], &[], "clock"), None);
        assert_eq!(group_position(&[], 0), None);
    }

    #[test]
    fn page_chip_rects_center_the_group_with_the_gap() {
        let header = island_header_layout_for_height(540.0, 50.0, 50.0, 1, 0, false, false);
        let groups = vec![vec![0, 1]];
        let widths = [100.0, 60.0];
        let ids = ["first".to_owned(), "second".to_owned()];
        let mut rects = Vec::new();
        page_chip_rects_into(&groups, &widths, &ids, 0, &header, 10.0, &mut rects);

        let content_w = group_content_width(&widths, &groups[0], 10.0);
        let x0 = header.content_left + ((header.content_width() - content_w) * 0.5).max(0.0);
        assert_eq!(
            rects,
            vec![
                (
                    0,
                    (
                        x0,
                        header.chip_top,
                        x0 + 100.0,
                        header.chip_top + header.chip_h
                    )
                ),
                (
                    1,
                    (
                        x0 + 110.0,
                        header.chip_top,
                        x0 + 170.0,
                        header.chip_top + header.chip_h
                    )
                ),
            ]
        );
    }

    #[test]
    fn page_chip_rects_reuse_the_buffer_and_replace_stale_pages() {
        let header = island_header_layout_for_height(540.0, 50.0, 50.0, 2, 0, false, false);
        let groups = vec![vec![0, 1], vec![2]];
        let widths = [120.0, 140.0, 220.0];
        let ids = ["clock".to_owned(), "weather".to_owned(), "media".to_owned()];
        let mut rects = Vec::with_capacity(8);
        page_chip_rects_into(&groups, &widths, &ids, 0, &header, 6.0, &mut rects);
        assert_eq!(rects.len(), 2);
        let capacity = rects.capacity();

        // A lone Media page fills the content box; the previous page's rects are gone.
        page_chip_rects_into(&groups, &widths, &ids, 1, &header, 6.0, &mut rects);
        assert_eq!(
            rects,
            vec![(
                2,
                (
                    header.content_left,
                    header.chip_top,
                    header.content_right,
                    header.chip_top + header.chip_h
                )
            )]
        );
        assert_eq!(rects.capacity(), capacity, "buffer capacity is reused");

        // A missing page clears the buffer instead of keeping the last page.
        page_chip_rects_into(&groups, &widths, &ids, 9, &header, 6.0, &mut rects);
        assert_eq!(rects.len(), 0);
        assert_eq!(rects.capacity(), capacity);
    }

    #[test]
    fn focus_tracks_widget_across_reorder_and_strip_paged_transitions() {
        let ids = vec!["clock".to_owned(), "weather".to_owned(), "media".to_owned()];
        let widths = [120.0, 140.0, 220.0];
        let paged = paged_groups(ids.len());
        let strip = pack_strip_pages(&widths, 300.0, 6.0);
        assert_eq!(paged, vec![vec![0], vec![1], vec![2]]);
        assert_eq!(strip, vec![vec![0, 1], vec![2]]);

        // Switching Paged -> Strip preserves focused widget identity.
        assert_eq!(widget_focus_position(&ids, &paged, "weather"), Some((1, 0)));
        assert_eq!(widget_focus_position(&ids, &strip, "weather"), Some((0, 1)));
        assert_eq!(widget_focus_position(&ids, &strip, "media"), Some((1, 0)));

        // Reordering keeps focus following the same widget id.
        let reordered = vec!["media".to_owned(), "clock".to_owned(), "weather".to_owned()];
        let strip_reordered = pack_strip_pages(&[220.0, 120.0, 140.0], 300.0, 6.0);
        assert_eq!(strip_reordered, vec![vec![0], vec![1, 2]]);
        assert_eq!(
            widget_focus_position(&reordered, &strip_reordered, "weather"),
            Some((1, 1))
        );
    }

    #[test]
    fn removed_widget_falls_back_cleanly_without_out_of_bounds_page() {
        let remaining = vec!["clock".to_owned(), "weather".to_owned()];
        let groups = paged_groups(remaining.len());
        assert_eq!(widget_focus_position(&remaining, &groups, "media"), None);
        // Clamp matches `relayout()` fallback when the focused widget disappears.
        let fallback_page = 2_usize.min(groups.len().saturating_sub(1));
        assert_eq!(fallback_page, 1);
    }

    #[test]
    fn chip_expand_action_transitions_compact_switch_and_collapse() {
        assert_eq!(
            island_chip_expand_action(false, 0, 1),
            IslandChipExpandAction::ExpandSlot(1)
        );
        assert_eq!(
            island_chip_expand_action(true, 1, 0),
            IslandChipExpandAction::SwitchSlot(0)
        );
        assert_eq!(
            island_chip_expand_action(true, 1, 1),
            IslandChipExpandAction::Collapse
        );
    }

    #[test]
    fn layout_and_focus_sync_micro_benchmark() {
        let ids: Vec<String> = (0..16).map(|i| format!("widget_{i}")).collect();
        let widths: [f32; 16] = [
            120.0, 148.0, 196.0, 112.0, 116.0, 120.0, 114.0, 156.0, 96.0, 136.0, 244.0, 84.0,
            104.0, 140.0, 184.0, 216.0,
        ];
        let iters = 1_000_usize;
        let start = std::time::Instant::now();
        let mut last_pages = 0_usize;
        let mut last_focus = None;
        for _ in 0..iters {
            let groups = pack_strip_pages(&widths, 540.0, 6.0);
            last_pages = groups.len();
            last_focus = widget_focus_position(&ids, &groups, "widget_10");
            let header =
                island_header_layout_for_height(540.0, 50.0, 246.0, last_pages, 1, true, true);
            assert!(header.content_width() > 1.0);
        }
        let elapsed_us = start.elapsed().as_secs_f64() * 1_000_000.0 / iters as f64;
        assert!(last_pages > 1);
        assert!(last_focus.is_some());
        eprintln!(
            "DI-03 bench: pack_strip_pages+widget_focus_position+header_layout avg={elapsed_us:.2} us/iter ({iters} iters, 16 widgets)"
        );
    }

    #[test]
    fn maximized_height_respects_mixed_dpi_and_monitor_bounds() {
        // 1080p at 100% DPI: 246 * 1.45 = 356.7 DIP fits comfortably.
        let h_100 = maximized_height_dips(246.0, 1080, 1.0);
        assert!((h_100 - 356.7).abs() < 0.1, "got {h_100}");
        // 1080p at 200% DPI: logical height = 540 DIP, minus 48 = 492 DIP -> fits.
        let h_200 = maximized_height_dips(246.0, 1080, 2.0);
        assert!((h_200 - 356.7).abs() < 0.1, "got {h_200}");
        // 1080p at 300% DPI: logical height = 360 DIP, minus 48 = 312 DIP -> clamped.
        let h_300 = maximized_height_dips(246.0, 1080, 3.0);
        assert!((h_300 - 312.0).abs() < 0.1, "got {h_300}");
        // Non-finite inputs stay safe and bounded.
        assert!(maximized_height_dips(f32::NAN, 1080, f32::NAN).is_finite());
        // Spring tuning comes from the active core motion engine.
        let mut ch = opentaskbar_ui::motion::MotionChannel::new(0.0, maximize_spring_params());
        ch.aim(1.0, true);
        assert!(ch.active);
        let _ = ch.step(1.0 / 60.0);
        assert!(ch.value > 0.0 && ch.value <= 1.05);
    }

    #[test]
    fn derive_view_mode_enforces_single_consistent_state() {
        assert_eq!(
            derive_view_mode(Presentation::Minimal, false, false),
            IslandViewMode::Minimized
        );
        // Stale expanded/maximized flags cannot leak into Minimized.
        assert_eq!(
            derive_view_mode(Presentation::Minimal, true, true),
            IslandViewMode::Minimized
        );
        // Stale maximized flag cannot leak into Compact.
        assert_eq!(
            derive_view_mode(Presentation::Full, false, true),
            IslandViewMode::Compact
        );
        assert_eq!(
            derive_view_mode(Presentation::Full, true, false),
            IslandViewMode::Expanded
        );
        assert_eq!(
            derive_view_mode(Presentation::Full, true, true),
            IslandViewMode::Maximized
        );
        assert_eq!(
            derive_view_mode(Presentation::Overlay, true, true),
            IslandViewMode::Expanded
        );
    }

    #[test]
    fn di04_release_latency_percentiles() {
        use std::hint::black_box;

        fn percentiles(mut samples: Vec<f64>) -> (f64, f64, f64) {
            samples.sort_by(f64::total_cmp);
            let n = samples.len();
            let p = |q: f64| samples[((n - 1) as f64 * q).round() as usize];
            (p(0.50), p(0.95), p(0.99))
        }

        let ids: Vec<String> = (0..16).map(|i| format!("widget_{i}")).collect();
        let widths: [f32; 16] = [
            120.0, 148.0, 196.0, 112.0, 116.0, 120.0, 114.0, 156.0, 96.0, 136.0, 244.0, 84.0,
            104.0, 140.0, 184.0, 216.0,
        ];
        // Batch 100 ops per sample so measurements stay well above OS timer resolution,
        // and feed every input/output through `black_box` to prevent dead-code elimination.
        let rounds = 100_usize;
        let batch = 100_usize;

        let mut layout_us = Vec::with_capacity(rounds);
        let mut hittest_us = Vec::with_capacity(rounds);
        let mut event_us = Vec::with_capacity(rounds);
        let mut spring_us = Vec::with_capacity(rounds);
        let mut easing_us = Vec::with_capacity(rounds);
        let mut sizing_us = Vec::with_capacity(rounds);

        let header = island_header_layout_for_height(540.0, 50.0, 246.0, 4, 1, true, true);
        let mut spring = opentaskbar_ui::motion::MotionChannel::new(0.0, maximize_spring_params());
        spring.aim(1.0, true);
        let groups_fixture = pack_strip_pages(&widths, 540.0, 6.0);

        for r in 0..rounds {
            let t = std::time::Instant::now();
            for _ in 0..batch {
                let groups = pack_strip_pages(black_box(&widths), black_box(540.0), black_box(6.0));
                let h = island_header_layout_for_height(
                    black_box(540.0),
                    50.0,
                    246.0,
                    groups.len(),
                    1,
                    true,
                    true,
                );
                black_box(h.content_width());
            }
            layout_us.push(t.elapsed().as_secs_f64() * 1_000_000.0 / batch as f64);

            let t = std::time::Instant::now();
            for b in 0..batch {
                let px = black_box(((r * batch + b) % 540) as f32);
                let py = black_box(((r * batch + b) % 246) as f32);
                let hit = header
                    .expand
                    .is_some_and(|rc| px >= rc.0 && px <= rc.2 && py >= rc.1 && py <= rc.3)
                    || header
                        .pin
                        .is_some_and(|rc| px >= rc.0 && rc.2 >= px && py >= rc.1 && py <= rc.3);
                black_box(hit);
            }
            hittest_us.push(t.elapsed().as_secs_f64() * 1_000_000.0 / batch as f64);

            let t = std::time::Instant::now();
            for b in 0..batch {
                let i = r * batch + b;
                let act =
                    island_chip_expand_action(black_box(i.is_multiple_of(2)), 0, black_box(i % 3));
                let pos = widget_focus_position(&ids, &groups_fixture, black_box("widget_10"));
                let mode =
                    derive_view_mode(Presentation::Full, true, black_box(i.is_multiple_of(2)));
                black_box((act, pos, mode));
            }
            event_us.push(t.elapsed().as_secs_f64() * 1_000_000.0 / batch as f64);

            let t = std::time::Instant::now();
            for _ in 0..batch {
                if !spring.active {
                    let target = if spring.value > 0.5 { 0.0 } else { 1.0 };
                    spring.aim(target, true);
                }
                let moving = spring.step(black_box(1.0 / 60.0));
                black_box((moving, spring.value));
            }
            spring_us.push(t.elapsed().as_secs_f64() * 1_000_000.0 / batch as f64);

            let t = std::time::Instant::now();
            for b in 0..batch {
                let u = black_box(((r * batch + b) % 100) as f32 / 100.0);
                black_box(cubic_ease_out(u));
                black_box(opentaskbar_design::tokens::ease_in_out_f32(u));
            }
            easing_us.push(t.elapsed().as_secs_f64() * 1_000_000.0 / batch as f64);

            let t = std::time::Instant::now();
            for b in 0..batch {
                let dpi = black_box([1.0_f32, 1.25, 1.5, 2.0, 3.0][b % 5]);
                black_box(maximized_height_dips(
                    black_box(246.0),
                    black_box(1080),
                    dpi,
                ));
            }
            sizing_us.push(t.elapsed().as_secs_f64() * 1_000_000.0 / batch as f64);
        }

        let (lp50, lp95, lp99) = percentiles(layout_us);
        let (hp50, hp95, hp99) = percentiles(hittest_us);
        let (ep50, ep95, ep99) = percentiles(event_us);
        let (sp50, sp95, sp99) = percentiles(spring_us);
        let (kp50, kp95, kp99) = percentiles(easing_us);
        let (zp50, zp95, zp99) = percentiles(sizing_us);
        eprintln!(
            "Foundation batched latency us/op (rounds={rounds}, batch={batch}): layout p50={lp50:.3} p95={lp95:.3} p99={lp99:.3} | hittest p50={hp50:.3} p95={hp95:.3} p99={hp99:.3} | event p50={ep50:.3} p95={ep95:.3} p99={ep99:.3} | spring p50={sp50:.3} p95={sp95:.3} p99={sp99:.3} | easing p50={kp50:.3} p95={kp95:.3} p99={kp99:.3} | sizing p50={zp50:.3} p95={zp95:.3} p99={zp99:.3}"
        );
    }

    #[test]
    fn shared_target_fps_for_hz_covers_common_monitor_rates() {
        let mut settings = DockSettings {
            animations_enabled: true,
            focus_mode: false,
            animation_fps: None,
            animation_fps_cap: 0,
            ..DockSettings::default()
        };
        for hz in [60_u32, 120, 144, 165, 240] {
            assert_eq!(crate::dock::target_fps_for_hz(&settings, hz), 0);
        }
        settings.animation_fps_cap = 60;
        for hz in [120_u32, 144, 165, 240] {
            assert_eq!(crate::dock::target_fps_for_hz(&settings, hz), 60);
        }
        settings.focus_mode = true;
        assert_eq!(crate::dock::target_fps_for_hz(&settings, 144), 0);
    }
}
