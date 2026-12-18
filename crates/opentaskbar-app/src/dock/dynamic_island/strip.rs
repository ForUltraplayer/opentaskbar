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

/// Width of each symmetric detail control cluster (pin on the left, collapse on the right).
/// Paging uses drag/scroll/dots rather than arrow buttons. Both sides reserve the
/// same width so the content is always centered.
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
    HEADER_PAD_X_DIPS * 2.0 + side * 2.0 + gaps + sanitize_width(content_dips)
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
    let content_left = (HEADER_PAD_X_DIPS + side + gap).min(width * 0.5);
    let content_right = (width - HEADER_PAD_X_DIPS - side - gap).max(content_left + 1.0);
    let btn_h = 32.0_f32.min(header_h - 8.0);
    let btn_top = (header_h - btn_h) * 0.5;
    let prev = None;
    let pin = show_detail_controls.then_some((
        HEADER_PAD_X_DIPS,
        btn_top,
        HEADER_PAD_X_DIPS + EXPAND_BUTTON_DIPS,
        btn_top + btn_h,
    ));
    let right_x = width - HEADER_PAD_X_DIPS;
    let expand = show_detail_controls.then_some((
        right_x - EXPAND_BUTTON_DIPS,
        btn_top,
        right_x,
        btn_top + btn_h,
    ));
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
        for page in first..first + visible {
            let w = if page == current {
                ACTIVE_DOT_W_DIPS
            } else {
                DOT_DIPS
            };
            dots.push((page, (x, cy - DOT_DIPS * 0.5, x + w, cy + DOT_DIPS * 0.5)));
            x += w + DOT_GAP_DIPS;
        }
    }

    IslandHeaderLayout {
        content_left,
        content_right,
        prev,
        next,
        expand,
        pin,
        dots,
        chip_top,
        chip_h,
    }
}
