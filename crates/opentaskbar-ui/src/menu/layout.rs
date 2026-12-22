use crate::menu::*;

/// Computes the popup menu top-left screen coordinates in physical pixels.
///
/// When `anchor` carries an explicit [`MenuEdge`], the popup is placed outside
/// `anchor.visible_rect` by `DOCK_POPUP_GAP_DIPS * dpi` (never using raw HWND
/// headroom) and aligned to the cursor along the perpendicular axis with smart
/// edge flipping. When `anchor` is `None` (or `edge` is `None`), the popup opens
/// directly at `cursor`, flipping left/up if needed and clamping safely within
/// the monitor work area.
pub fn compute_popup_origin(
    cursor: POINT,
    menu_w: i32,
    menu_h: i32,
    work: ScreenRect,
    dpi: f32,
    anchor: Option<MenuAnchor>,
) -> (i32, i32) {
    compute_popup_origin_for(
        cursor,
        menu_w,
        menu_h,
        work,
        dpi,
        anchor,
        crate::direction::direction(),
    )
}

/// Direction-explicit variant of [`compute_popup_origin`] for deterministic LTR/RTL testing.
pub fn compute_popup_origin_for(
    cursor: POINT,
    menu_w: i32,
    menu_h: i32,
    work: ScreenRect,
    dpi: f32,
    anchor: Option<MenuAnchor>,
    dir: crate::direction::Direction,
) -> (i32, i32) {
    let dpi = dpi.max(0.5);
    let margin = (8.0 * dpi).round() as i32;
    let gap = (DOCK_POPUP_GAP_DIPS * dpi).round() as i32;
    let rtl = dir.is_rtl();
    let (anchor_rect, preferred_side, alignment, flip_when_needed) = if let Some(MenuAnchor {
        visible_rect,
        edge: Some(edge),
    }) = anchor
    {
        let side = match edge {
            MenuEdge::Bottom => PopupSide::Above,
            MenuEdge::Top => PopupSide::Below,
            MenuEdge::Left => PopupSide::Right,
            MenuEdge::Right => PopupSide::Left,
        };
        let alignment = match edge {
            MenuEdge::Bottom | MenuEdge::Top if rtl => {
                if cursor.x.saturating_sub(menu_w) >= work.left + margin {
                    PopupAlignment::Before(cursor.x)
                } else {
                    PopupAlignment::At(cursor.x)
                }
            }
            MenuEdge::Bottom | MenuEdge::Top
                if cursor.x.saturating_add(menu_w) > work.right - margin =>
            {
                PopupAlignment::Before(cursor.x)
            }
            MenuEdge::Bottom | MenuEdge::Top => PopupAlignment::At(cursor.x),
            MenuEdge::Left | MenuEdge::Right
                if cursor.y.saturating_add(menu_h) > work.bottom - margin =>
            {
                PopupAlignment::Before(cursor.y)
            }
            MenuEdge::Left | MenuEdge::Right => PopupAlignment::At(cursor.y),
        };
        (
            ScreenRect {
                left: visible_rect.left,
                top: visible_rect.top,
                right: visible_rect.right,
                bottom: visible_rect.bottom,
            },
            side,
            alignment,
            true,
        )
    } else {
        let side = if cursor.y.saturating_add(menu_h) <= work.bottom - margin {
            PopupSide::Below
        } else {
            PopupSide::Above
        };
        let alignment = if rtl {
            if cursor.x.saturating_sub(menu_w) >= work.left + margin {
                PopupAlignment::End
            } else {
                PopupAlignment::Start
            }
        } else if cursor.x.saturating_add(menu_w) <= work.right - margin {
            PopupAlignment::Start
        } else {
            PopupAlignment::End
        };
        (
            ScreenRect {
                left: cursor.x,
                top: cursor.y,
                right: cursor.x,
                bottom: cursor.y,
            },
            side,
            alignment,
            false,
        )
    };
    let result = place_popup(PlacementRequest {
        anchor: anchor_rect,
        work_area: work,
        popup_width: menu_w,
        popup_height: menu_h,
        preferred_side,
        alignment,
        gap: if flip_when_needed { gap } else { 0 },
        margin,
        flip_when_needed,
    });
    (result.rect.left, result.rect.top)
}

/// Shared pixel-snapped menu metrics used by both `measure_entries` (hit-testing)
/// and `draw_menu_entries_rt` (rendering) so rows align 1:1 at 125%/150%/200% DPI.
pub fn snapped_metrics_px(dpi: f32) -> (i32, i32, i32, i32) {
    let dpi = dpi.max(0.5);
    let pad_x = (PAD_X_DIPS * dpi).round() as i32;
    let pad_y = (PAD_Y_DIPS * dpi).round() as i32;
    let row_h = (fonts::scaled_size(ROW_H_DIPS) * dpi).round() as i32;
    let sep_h = (SEP_H_DIPS * dpi).round() as i32;
    (pad_x, pad_y, row_h, sep_h)
}

pub fn measure_entries(
    entries: &[MenuEntry],
    width_dips: f32,
    dpi: f32,
) -> (i32, i32, Vec<Option<RECT>>) {
    let dpi = dpi.max(0.5);
    let (pad_x, pad_y, row_h, sep_h) = snapped_metrics_px(dpi);
    let menu_w = (width_dips * dpi).round() as i32;

    let mut y_cursor = pad_y;
    let mut row_rects = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            MenuEntry::Item { .. } | MenuEntry::Submenu { .. } => {
                row_rects.push(Some(RECT {
                    left: pad_x,
                    top: y_cursor,
                    right: menu_w - pad_x,
                    bottom: y_cursor + row_h,
                }));
                y_cursor += row_h;
            }
            MenuEntry::Separator => {
                row_rects.push(None);
                y_cursor += sep_h;
            }
        }
    }
    let menu_h = y_cursor + pad_y;
    (menu_w, menu_h, row_rects)
}

/// Caps the *viewport* height (in physical pixels) of a menu whose full content
/// is `content_h` pixels tall. The cap honours both `MENU_MAX_H_DIPS` and the
/// monitor work area (minus one margin on each side), so the window is never
/// taller than the screen. Full content and all row rects are preserved; the
/// unseen rows are reached by scrolling.
#[must_use]
pub fn capped_viewport_height_px(content_h: i32, work_h: i32, margin: i32, dpi: f32) -> i32 {
    let dpi = dpi.max(0.5);
    let dip_cap = (MENU_MAX_H_DIPS * dpi).round() as i32;
    let work_cap = work_h.saturating_sub(margin.saturating_mul(2));
    let cap = dip_cap.min(work_cap).max(1);
    content_h.max(1).min(cap)
}

/// Clamps a scroll offset so the viewport `[scroll_y, scroll_y + viewport_h)`
/// stays inside the full content.
#[must_use]
pub fn clamp_scroll_y(scroll_y: i32, content_h: i32, viewport_h: i32) -> i32 {
    scroll_y.clamp(0, (content_h - viewport_h.max(1)).max(0))
}

/// Converts a `WM_MOUSEWHEEL` delta into a pixel scroll step. One notch moves
/// one snapped row; fractional/notched deltas accumulate via integer division
/// exactly as in the flyout scroll path.
#[must_use]
pub fn wheel_scroll_delta_px(delta: i16, row_h_px: i32) -> i32 {
    -(i32::from(delta) * row_h_px.max(1)) / 120
}

/// Returns a new scroll offset that keeps `row` fully inside the viewport.
/// `pad_y` preserves the menu's top/bottom padding when a row is scrolled to an
/// edge. The result is always clamped to the content bounds.
#[must_use]
pub fn scroll_y_for_row(row: &RECT, scroll_y: i32, viewport_h: i32, pad_y: i32) -> i32 {
    let viewport_h = viewport_h.max(1);
    let top_limit = row.top.saturating_sub(pad_y);
    let bottom_limit = row.bottom.saturating_sub(viewport_h).saturating_add(pad_y);
    scroll_y.max(top_limit).min(bottom_limit).max(0)
}

/// Pure layout snapshot for a menu pane, supporting an optional non-scrolling
/// bottom footer separated from the scrollable top section by a single divider.
#[derive(Clone)]
pub struct MenuLayout {
    pub menu_w: i32,
    /// Full unscrolled content height of the top section in physical pixels.
    pub top_content_h: i32,
    /// Visible viewport height of the top section in physical pixels (`0..top_viewport_h`).
    pub top_viewport_h: i32,
    /// Pane-local Y coordinate of the fixed divider between top and footer sections, if both exist.
    pub divider_y: Option<i32>,
    /// Pane-local Y coordinate where the first footer entry starts (below the
    /// divider), when a fixed footer exists. Separator rects in the footer are
    /// reconstructed from it.
    pub footer_start: Option<i32>,
    /// Total height of the fixed footer region (divider + footer rows + bottom padding), 0 if none.
    pub footer_h: i32,
    /// Total pane window height (`top_viewport_h + footer_h`).
    pub viewport_h: i32,
    /// Number of entries in the top (scrollable) section. Entries `0..top_count`
    /// use top content-space coordinates; entries `top_count..` use fixed
    /// viewport-space coordinates that never shift on scroll.
    pub top_count: usize,
    /// Per-entry row rects for all entries (`top_entries` followed by `footer_entries`).
    pub row_rects: Vec<Option<RECT>>,
}

/// Computes the combined layout for a menu with optional scrollable `top_entries`
/// and fixed non-scrolling `footer_entries`.
///
/// - When `top_entries` is empty, `footer_entries` are laid out directly with no
///   empty top region and no divider.
/// - When `footer_entries` is empty, `top_entries` are laid out as a normal
///   single-section scrollable menu.
/// - When both are non-empty, `footer_entries` stay pinned to the bottom of the
///   pane below a single divider and never scroll, while `top_entries` scroll
///   within the remaining viewport height inside the monitor work area.
#[must_use]
pub fn compute_menu_layout(
    top_entries: &[MenuEntry],
    footer_entries: &[MenuEntry],
    width_dips: f32,
    work_h: i32,
    margin: i32,
    dpi: f32,
) -> MenuLayout {
    let dpi = dpi.max(0.5);
    let (pad_x, pad_y, row_h, sep_h) = snapped_metrics_px(dpi);
    let menu_w = (width_dips * dpi).round() as i32;

    if top_entries.is_empty() || footer_entries.is_empty() {
        let entries = if top_entries.is_empty() {
            footer_entries
        } else {
            top_entries
        };
        let (w, content_h, row_rects) = measure_entries(entries, width_dips, dpi);
        let viewport_h = capped_viewport_height_px(content_h, work_h, margin, dpi);
        return MenuLayout {
            menu_w: w,
            top_content_h: content_h,
            top_viewport_h: viewport_h,
            divider_y: None,
            footer_start: None,
            footer_h: 0,
            viewport_h,
            top_count: entries.len(),
            row_rects,
        };
    }

    let mut y_cursor = pad_y;
    let mut row_rects = Vec::with_capacity(top_entries.len() + footer_entries.len());
    for entry in top_entries {
        match entry {
            MenuEntry::Item { .. } | MenuEntry::Submenu { .. } => {
                row_rects.push(Some(RECT {
                    left: pad_x,
                    top: y_cursor,
                    right: menu_w - pad_x,
                    bottom: y_cursor + row_h,
                }));
                y_cursor += row_h;
            }
            MenuEntry::Separator => {
                row_rects.push(None);
                y_cursor += sep_h;
            }
        }
    }
    let top_content_h = y_cursor;

    let footer_rows_h: i32 = footer_entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Separator => sep_h,
            MenuEntry::Item { .. } | MenuEntry::Submenu { .. } => row_h,
        })
        .sum();
    let footer_h = sep_h + footer_rows_h + pad_y;
    let total_content_h = top_content_h.saturating_add(footer_h);
    let max_pane_h = capped_viewport_height_px(total_content_h, work_h, margin, dpi);

    // If the monitor is too short to hold the fixed footer plus at least one top
    // row, fall back to scrolling the entire menu so no footer row is clipped off-screen.
    if max_pane_h < footer_h.saturating_add(row_h) {
        let mut all_y = top_content_h + sep_h;
        for entry in footer_entries {
            match entry {
                MenuEntry::Item { .. } | MenuEntry::Submenu { .. } => {
                    row_rects.push(Some(RECT {
                        left: pad_x,
                        top: all_y,
                        right: menu_w - pad_x,
                        bottom: all_y + row_h,
                    }));
                    all_y += row_h;
                }
                MenuEntry::Separator => {
                    row_rects.push(None);
                    all_y += sep_h;
                }
            }
        }
        let full_h = all_y + pad_y;
        let viewport_h = capped_viewport_height_px(full_h, work_h, margin, dpi);
        return MenuLayout {
            menu_w,
            top_content_h: full_h,
            top_viewport_h: viewport_h,
            divider_y: None,
            footer_start: None,
            footer_h: 0,
            viewport_h,
            top_count: top_entries.len() + footer_entries.len(),
            row_rects,
        };
    }

    let top_viewport_h = max_pane_h.saturating_sub(footer_h).max(1);
    let divider_y = top_viewport_h;
    let mut footer_y = divider_y + sep_h;
    for entry in footer_entries {
        match entry {
            MenuEntry::Item { .. } | MenuEntry::Submenu { .. } => {
                row_rects.push(Some(RECT {
                    left: pad_x,
                    top: footer_y,
                    right: menu_w - pad_x,
                    bottom: footer_y + row_h,
                }));
                footer_y += row_h;
            }
            MenuEntry::Separator => {
                row_rects.push(None);
                footer_y += sep_h;
            }
        }
    }

    MenuLayout {
        menu_w,
        top_content_h,
        top_viewport_h,
        divider_y: Some(divider_y),
        footer_start: Some(divider_y + sep_h),
        footer_h,
        viewport_h: top_viewport_h + footer_h,
        top_count: top_entries.len(),
        row_rects,
    }
}

/// Hit-tests client coordinates against a two-section menu layout. Footer rows
/// are tested in fixed viewport coordinates; top rows are tested in scrolled
/// content coordinates and clipped to `0..top_viewport_h`.
#[must_use]
pub fn hit_row_index_with_sections(
    row_rects: &[Option<RECT>],
    top_count: usize,
    scroll_y: i32,
    top_viewport_h: i32,
    viewport_h: i32,
    x: i32,
    y: i32,
) -> Option<usize> {
    if y < 0 || y >= viewport_h {
        return None;
    }
    let split = top_count.min(row_rects.len());
    if split < row_rects.len() && y >= top_viewport_h {
        return row_rects[split..]
            .iter()
            .position(|rect| rect.as_ref().is_some_and(|rc| pt_in_rect(rc, x, y)))
            .map(|offset| split + offset);
    }
    if y >= top_viewport_h {
        return None;
    }
    row_rects[..split].iter().position(|rect| {
        rect.as_ref()
            .is_some_and(|rc| pt_in_rect(rc, x, y.saturating_add(scroll_y)))
    })
}

/// Hit-tests client coordinates against unshifted row rects, applying `scroll_y`
/// first. Rows outside the viewport are not hit.
#[must_use]
pub fn hit_row_index(
    row_rects: &[Option<RECT>],
    scroll_y: i32,
    viewport_h: i32,
    x: i32,
    y: i32,
) -> Option<usize> {
    hit_row_index_with_sections(
        row_rects,
        row_rects.len(),
        scroll_y,
        viewport_h,
        viewport_h,
        x,
        y,
    )
}

/// Converts a pane-local row rect into its visible pane-local rect after
/// applying `scroll_y` (for scrollable top rows). Returns `None` if a
/// scrollable row has scrolled completely outside `0..top_viewport_h`.
#[must_use]
pub fn visible_row_local_rect(
    row_rect: RECT,
    is_footer: bool,
    scroll_y: i32,
    top_viewport_h: i32,
) -> Option<RECT> {
    if is_footer {
        return Some(row_rect);
    }
    let top = row_rect.top.saturating_sub(scroll_y);
    let bottom = row_rect.bottom.saturating_sub(scroll_y);
    if bottom <= 0 || top >= top_viewport_h {
        return None;
    }
    Some(RECT {
        left: row_rect.left,
        top,
        right: row_rect.right,
        bottom,
    })
}

/// Placement result for a cascading submenu pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubmenuPlacement {
    pub rect: ScreenRect,
    pub side: PopupSide,
}

/// Computes the physical-pixel screen rect for a cascading submenu anchored to
/// `anchor_row_screen` inside `parent_rect`.
///
/// - Aligns the submenu's first row top with `anchor_row_screen.top` (`top - pad_y`)
///   when vertical room permits, applying only the minimum shift needed to stay
///   inside `work_area` (minus `margin`).
/// - Opens on `preferred_side` (default `PopupSide::Right`), flipping to the
///   opposite side when `preferred_side` lacks space for `sub_w` (and choosing
///   whichever side has more room if neither fits completely).
/// - Supports negative monitor coordinates, fractional DPI scales, and nested
///   submenus regardless of which screen edge the dock occupies.
#[must_use]
pub fn compute_submenu_placement(
    parent_rect: ScreenRect,
    anchor_row_screen: ScreenRect,
    sub_w: i32,
    sub_h: i32,
    work_area: ScreenRect,
    dpi: f32,
    preferred_side: PopupSide,
) -> SubmenuPlacement {
    let dpi = dpi.max(0.5);
    let margin = (8.0 * dpi).round() as i32;
    let pad_y = (PAD_Y_DIPS * dpi).round() as i32;
    let ideal_y = anchor_row_screen.top.saturating_sub(pad_y);

    // Pick horizontal side: prefer `preferred_side`, flip when it cannot fit
    // `sub_w` and the opposite side either fits or has strictly more room.
    let right_room = work_area
        .right
        .saturating_sub(parent_rect.right)
        .saturating_sub(margin)
        .max(0);
    let left_room = parent_rect
        .left
        .saturating_sub(work_area.left)
        .saturating_sub(margin)
        .max(0);
    let chosen_preferred = match preferred_side {
        PopupSide::Left => {
            if left_room >= sub_w || left_room >= right_room {
                PopupSide::Left
            } else {
                PopupSide::Right
            }
        }
        _ => {
            if right_room >= sub_w || right_room >= left_room {
                PopupSide::Right
            } else {
                PopupSide::Left
            }
        }
    };

    let result = place_popup(PlacementRequest {
        anchor: parent_rect,
        work_area,
        popup_width: sub_w,
        popup_height: sub_h,
        preferred_side: chosen_preferred,
        alignment: PopupAlignment::At(ideal_y),
        gap: 0,
        margin,
        flip_when_needed: false,
    });
    SubmenuPlacement {
        rect: result.rect,
        side: result.side,
    }
}
