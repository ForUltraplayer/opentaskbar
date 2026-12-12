//! Pure policy logic for Dynamic Island widget placement, ordering, visibility, and sizing.
//!
//! Mirrors `Services/App/DynamicIslandPolicy.cs`.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use crate::settings::{DYNAMIC_ISLAND_ALL_DISPLAYS, DynamicIslandVisibilityMode};

/// Geometry vectors copied 1:1 from `DynamicIslandWindow.xaml.cs` and
/// `Views/Windows/DynamicIslandWindow.xaml`. The Rust native host must use these
/// instead of locally invented sizes (the old port expanded *width* by 246 DIP,
/// while reference expands the window *height* to 246 DIP).
pub mod geometry {
    pub const COMPACT_HEIGHT_DIPS: f32 = 50.0;
    pub const EXPANDED_HEIGHT_DIPS: f32 = 246.0;
    pub const COMPACT_MIN_WIDTH_DIPS: f32 = 360.0;
    pub const EXPANDED_MIN_WIDTH_DIPS: f32 = 430.0;
    pub const MAX_WIDTH_DIPS: f32 = 960.0;
    pub const EDGE_INSET_DIPS: f32 = 16.0;
    /// `CornerRadius="0,0,20,20"` on `IslandSurface` (`DockRadius` token).
    pub const BOTTOM_RADIUS_DIPS: f32 = 20.0;
    /// `DockInnerRadius` token — used by the inner chrome highlight.
    pub const INNER_RADIUS_DIPS: f32 = 19.0;
    /// `WidgetRadius` / `DockWidgetActionRadius` / `WidgetFieldRadius` tokens.
    pub const CHIP_RADIUS_DIPS: f32 = 12.0;
    pub const BUTTON_RADIUS_DIPS: f32 = 5.0;
    pub const FIELD_RADIUS_DIPS: f32 = 7.0;
    /// `DetailsPanel Padding="14,2,14,12"`.
    pub const DETAILS_PADDING_X_DIPS: f32 = 14.0;
    pub const DETAILS_PADDING_TOP_DIPS: f32 = 2.0;
    pub const DETAILS_PADDING_BOTTOM_DIPS: f32 = 12.0;
    /// `WidthForCurrentPage()` adds 176 DIP of chrome to the widget estimate.
    pub const CHROME_ALLOWANCE_DIPS: f32 = 176.0;
    pub const EXPANDED_PREFERRED_MIN_DIPS: f32 = 540.0;
    pub const FALLBACK_WIDGET_WIDTH_DIPS: f32 = 280.0;
    pub const DETAILS_WIDTH_ALLOWANCE_DIPS: f32 = 32.0;
}

/// `CompactHeight` / `ExpandedHeight`: the island grows vertically, not horizontally.
pub fn island_height_dips(expanded: bool) -> f32 {
    if expanded {
        geometry::EXPANDED_HEIGHT_DIPS
    } else {
        geometry::COMPACT_HEIGHT_DIPS
    }
}

/// Mirrors `DynamicIslandWindow.WidthForCurrentPage()`.
///
/// `widget_width` is `widget.FullWidthEstimate` (280 DIP when unknown), and
/// `details_width` is the measured desired width of the expanded details panel.
pub fn preferred_window_width(
    widget_width: Option<f32>,
    details_width: f32,
    expanded: bool,
) -> f32 {
    let widget = widget_width
        .filter(|w| w.is_finite() && *w > 0.0)
        .unwrap_or(geometry::FALLBACK_WIDGET_WIDTH_DIPS);
    let base = widget + geometry::CHROME_ALLOWANCE_DIPS;
    if expanded {
        base.max(geometry::EXPANDED_PREFERRED_MIN_DIPS)
            .max(details_width.max(0.0) + geometry::DETAILS_WIDTH_ALLOWANCE_DIPS)
    } else {
        base
    }
}

/// Clamps `preferred_window_width` with the reference compact/expanded minimums.
pub fn window_width_for_page(
    widget_width: Option<f32>,
    details_width: f32,
    monitor_width: f32,
    expanded: bool,
) -> f32 {
    clamp_window_width(
        preferred_window_width(widget_width, details_width, expanded),
        monitor_width,
        if expanded {
            geometry::EXPANDED_MIN_WIDTH_DIPS
        } else {
            geometry::COMPACT_MIN_WIDTH_DIPS
        },
        geometry::MAX_WIDTH_DIPS,
        geometry::EDGE_INSET_DIPS,
    )
}

/// Returns whether `a` and `b` refer to the same widget after canonicalizing legacy aliases
/// (for example `"stats"` vs `"SystemStats"`, `"keyboard"` vs `"KeyboardLayout"`, and
/// `"aiusage_claude"` vs `"AiUsageClaude"`).
pub fn same_widget_id(a: &str, b: &str) -> bool {
    crate::settings::canonical_widget_setting_id(a)
        .eq_ignore_ascii_case(&crate::settings::canonical_widget_setting_id(b))
}

fn canonical_widget_key(id: &str) -> String {
    crate::settings::canonical_widget_setting_id(id).to_ascii_lowercase()
}

/// Returns whether a Dynamic Island placement also keeps the widget on the dock.
pub fn placement_includes_dock(target: &str) -> bool {
    target
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("both"))
}

/// Placement prefix that keeps a widget on the taskbar of a single display (`dock:<device>`).
pub const DOCK_DISPLAY_PLACEMENT_PREFIX: &str = "dock";

/// Returns the display requested by a widget's taskbar-only placement.
pub fn dock_display_target<'a, S: BuildHasher>(
    placements: &'a HashMap<String, String, S>,
    widget_id: &str,
) -> Option<&'a str> {
    placements.iter().find_map(|(id, target)| {
        same_widget_id(id, widget_id)
            .then(|| target.split_once(':'))
            .flatten()
            .and_then(|(prefix, display)| {
                prefix
                    .eq_ignore_ascii_case(DOCK_DISPLAY_PLACEMENT_PREFIX)
                    .then_some(display)
            })
    })
}

/// Returns whether the dock on `device_name` may show the widget. A `dock:<device>`
/// placement keeps it on that display's taskbar only; other placements do not restrict it.
pub fn dock_display_allows_widget<S: BuildHasher>(
    placements: &HashMap<String, String, S>,
    widget_id: &str,
    device_name: &str,
) -> bool {
    dock_display_target(placements, widget_id)
        .is_none_or(|display| display.eq_ignore_ascii_case(device_name))
}

/// Returns whether the widget is assigned to the given display, including shared placements.
pub fn is_assigned_to_display<S: BuildHasher>(
    placements: &HashMap<String, String, S>,
    widget_id: &str,
    device_name: &str,
) -> bool {
    placements.iter().any(|(k, target)| {
        let island_target = match target.split_once(':') {
            Some((prefix, display)) if prefix.eq_ignore_ascii_case("both") => display,
            _ => target,
        };
        same_widget_id(k, widget_id)
            && (target.eq_ignore_ascii_case("both")
                || island_target.eq_ignore_ascii_case(DYNAMIC_ISLAND_ALL_DISPLAYS)
                || island_target.eq_ignore_ascii_case("all")
                || island_target.eq_ignore_ascii_case(device_name))
    })
}

/// Returns whether `widget_id` is assigned to at least one connected display.
pub fn is_assigned_to_any_display<S: AsRef<str>>(
    placements: &HashMap<String, String, impl BuildHasher>,
    widget_id: &str,
    connected_device_names: &[S],
) -> bool {
    connected_device_names
        .iter()
        .any(|name| is_assigned_to_display(placements, widget_id, name.as_ref()))
}

/// Filters `selected_widgets` down to those assigned to `device_name` (or `*`).
pub fn widgets_for_display<S: AsRef<str>>(
    selected_widgets: &[S],
    placements: &HashMap<String, String, impl BuildHasher>,
    device_name: &str,
) -> Vec<String> {
    selected_widgets
        .iter()
        .filter(|id| is_assigned_to_display(placements, id.as_ref(), device_name))
        .map(|id| id.as_ref().to_owned())
        .collect()
}

/// Orders `available_widgets` using `display_order`, then `widget_order`, then `default_order`.
/// Any available widgets missing from those lists are appended in their `available_widgets` order.
pub fn order_widgets(
    available_widgets: &[String],
    display_order: Option<&[String]>,
    widget_order: Option<&[String]>,
    default_order: &[&str],
) -> Vec<String> {
    let available: HashSet<String> = available_widgets
        .iter()
        .map(|w| canonical_widget_key(w))
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(available_widgets.len());

    let mut push_if_available = |candidate: &str| {
        let key = canonical_widget_key(candidate);
        if available.contains(&key) && seen.insert(key) {
            // Preserve the caller's representation from `available_widgets` when present.
            if let Some(existing) = available_widgets
                .iter()
                .find(|w| same_widget_id(w, candidate))
            {
                out.push(existing.clone());
            } else {
                out.push(candidate.to_owned());
            }
        }
    };

    if let Some(order) = display_order {
        for item in order {
            push_if_available(item);
        }
    }
    if let Some(order) = widget_order {
        for item in order {
            push_if_available(item);
        }
    }
    for item in default_order {
        push_if_available(item);
    }
    for item in available_widgets {
        push_if_available(item);
    }
    out
}

/// Moves `widget_id` one step earlier (`offset == -1`) or later (`offset == 1`) in `order`.
/// Matches `widget_id` canonically and returns canonical setting IDs when a swap occurs.
pub fn move_widget(order: &[String], widget_id: &str, offset: i32) -> Vec<String> {
    if offset != -1 && offset != 1 {
        return order.to_vec();
    }
    let Some(index) = order.iter().position(|id| same_widget_id(id, widget_id)) else {
        return order.to_vec();
    };
    let target = index as isize + offset as isize;
    if target < 0 || target >= order.len() as isize {
        return order.to_vec();
    }
    let mut moved: Vec<String> = order
        .iter()
        .map(|id| crate::settings::canonical_widget_setting_id(id))
        .collect();
    moved.swap(index, target as usize);
    moved
}

/// Evaluates whether the Dynamic Island should be visible on its monitor.
pub fn should_show(
    visibility: DynamicIslandVisibilityMode,
    desktop_visible: bool,
    hide_in_fullscreen: bool,
    fullscreen: bool,
) -> bool {
    if hide_in_fullscreen && fullscreen {
        return false;
    }
    match visibility {
        DynamicIslandVisibilityMode::Always | DynamicIslandVisibilityMode::Unknown => true,
        DynamicIslandVisibilityMode::DesktopOnly => desktop_visible,
    }
}

/// Clamps preferred island width to `[requested_min, requested_max]` and monitor width minus insets.
///
/// Never forces the island wider than the actual available monitor width minus insets
/// (even on narrow / 300% DPI screens where available width is below 240 DIP).
pub fn clamp_window_width(
    preferred: f32,
    monitor_width: f32,
    requested_min: f32,
    requested_max: f32,
    edge_inset: f32,
) -> f32 {
    if !monitor_width.is_finite() || monitor_width <= 0.0 {
        return preferred.clamp(240.0, 960.0);
    }
    let available = (monitor_width - edge_inset.max(0.0) * 2.0).max(1.0);
    let maximum = requested_max.max(1.0).min(available);
    let minimum = requested_min.max(1.0).min(maximum);
    let value = if preferred.is_finite() {
        preferred
    } else {
        minimum
    };
    value.clamp(minimum, maximum)
}

#[cfg(test)]
#[path = "../tests/unit/dynamic_island_tests.rs"]
mod tests;
