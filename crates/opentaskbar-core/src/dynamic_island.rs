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
    crate::settings::widget_comparison_id(a)
        .eq_ignore_ascii_case(crate::settings::widget_comparison_id(b))
}

fn canonical_widget_key(id: &str) -> String {
    crate::settings::canonical_widget_setting_id(id).to_ascii_lowercase()
}

/// One surface's monitor scope for a widget placement.
///
/// `Disabled` is distinct from `All`: an island-only placement must not be
/// mistaken for the historical all-docks default. The serialized form keeps
/// the old values where they are unambiguous and uses `surfaces:` only for
/// combinations that the legacy single target could not express.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WidgetPlacementTarget {
    Disabled,
    All,
    Display(String),
    /// An explicit set of displays. The serialized form is `any:<id>,...`.
    Displays(Vec<String>),
    /// Every display except the listed exclusions. The serialized form is
    /// `except:<id>,...`.
    AllExcept(Vec<String>),
}

/// Independent Dock and Dynamic Island targets for one widget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WidgetPlacementTargets {
    pub dock: WidgetPlacementTarget,
    pub island: WidgetPlacementTarget,
}

/// Prefix for the backward-compatible representation of independent targets.
pub const INDEPENDENT_PLACEMENT_PREFIX: &str = "surfaces";

#[derive(Clone, Debug, PartialEq, Eq)]
enum WidgetPlacementTargetRef<'a> {
    Disabled,
    All,
    Display(&'a str),
    Displays(Vec<&'a str>),
    AllExcept(Vec<&'a str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WidgetPlacementTargetRefs<'a> {
    dock: WidgetPlacementTargetRef<'a>,
    island: WidgetPlacementTargetRef<'a>,
}

impl WidgetPlacementTargetRef<'_> {
    fn into_owned(self) -> WidgetPlacementTarget {
        match self {
            Self::Disabled => WidgetPlacementTarget::Disabled,
            Self::All => WidgetPlacementTarget::All,
            Self::Display(display) => WidgetPlacementTarget::Display(display.to_owned()),
            Self::Displays(displays) => {
                WidgetPlacementTarget::Displays(displays.into_iter().map(str::to_owned).collect())
            }
            Self::AllExcept(displays) => {
                WidgetPlacementTarget::AllExcept(displays.into_iter().map(str::to_owned).collect())
            }
        }
    }
}

fn parse_display_list_ref(value: &str) -> Option<Vec<&str>> {
    let mut displays = Vec::new();
    for display in value.split(',') {
        let display = display.trim();
        if display.is_empty() || display.contains(['|', '=', ':']) {
            return None;
        }
        displays.push(display);
    }
    (!displays.is_empty()).then_some(displays)
}

fn parse_surface_target_ref(value: &str) -> WidgetPlacementTargetRef<'_> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("none") {
        WidgetPlacementTargetRef::Disabled
    } else if value.eq_ignore_ascii_case("all")
        || value.eq_ignore_ascii_case(DYNAMIC_ISLAND_ALL_DISPLAYS)
    {
        WidgetPlacementTargetRef::All
    } else if let Some((prefix, displays)) = value.split_once(':')
        && let Some(displays) = parse_display_list_ref(displays)
    {
        if prefix.eq_ignore_ascii_case("any") {
            return WidgetPlacementTargetRef::Displays(displays);
        }
        if prefix.eq_ignore_ascii_case("except") {
            return WidgetPlacementTargetRef::AllExcept(displays);
        }
        WidgetPlacementTargetRef::Display(value)
    } else {
        WidgetPlacementTargetRef::Display(value)
    }
}

fn parse_independent_targets_ref(value: &str) -> Option<WidgetPlacementTargetRefs<'_>> {
    let mut dock = None;
    let mut island = None;
    for part in value.split('|') {
        let (surface, target) = part.split_once('=')?;
        if target.trim().is_empty() || target.contains('=') {
            return None;
        }
        match surface.trim() {
            surface if surface.eq_ignore_ascii_case("dock") && dock.is_none() => {
                dock = Some(parse_surface_target_ref(target));
            }
            surface if surface.eq_ignore_ascii_case("island") && island.is_none() => {
                island = Some(parse_surface_target_ref(target));
            }
            _ => return None,
        }
    }
    Some(WidgetPlacementTargetRefs {
        dock: dock?,
        island: island?,
    })
}

fn widget_placement_target_refs(target: Option<&str>) -> WidgetPlacementTargetRefs<'_> {
    let Some(value) = target.map(str::trim) else {
        return WidgetPlacementTargetRefs {
            dock: WidgetPlacementTargetRef::All,
            island: WidgetPlacementTargetRef::Disabled,
        };
    };
    if value.is_empty() {
        return WidgetPlacementTargetRefs {
            dock: WidgetPlacementTargetRef::Disabled,
            island: WidgetPlacementTargetRef::Disabled,
        };
    }

    if let Some((prefix, payload)) = value.split_once(':') {
        if prefix.eq_ignore_ascii_case(INDEPENDENT_PLACEMENT_PREFIX)
            && let Some(targets) = parse_independent_targets_ref(payload)
        {
            return targets;
        }
        if prefix.eq_ignore_ascii_case(DOCK_DISPLAY_PLACEMENT_PREFIX) {
            return WidgetPlacementTargetRefs {
                dock: WidgetPlacementTargetRef::Display(payload.trim()),
                island: WidgetPlacementTargetRef::Disabled,
            };
        }
        if prefix.eq_ignore_ascii_case("both") {
            return WidgetPlacementTargetRefs {
                dock: WidgetPlacementTargetRef::All,
                // Keep `both:` malformed/empty values from silently becoming
                // an all-island placement; valid `both` remains all surfaces.
                island: if payload.trim().is_empty() {
                    WidgetPlacementTargetRef::Disabled
                } else {
                    WidgetPlacementTargetRef::Display(payload.trim())
                },
            };
        }
    }

    if value.eq_ignore_ascii_case("both") {
        WidgetPlacementTargetRefs {
            dock: WidgetPlacementTargetRef::All,
            island: WidgetPlacementTargetRef::All,
        }
    } else if value.eq_ignore_ascii_case("all")
        || value.eq_ignore_ascii_case(DYNAMIC_ISLAND_ALL_DISPLAYS)
    {
        WidgetPlacementTargetRefs {
            dock: WidgetPlacementTargetRef::Disabled,
            island: WidgetPlacementTargetRef::All,
        }
    } else {
        WidgetPlacementTargetRefs {
            dock: WidgetPlacementTargetRef::Disabled,
            island: WidgetPlacementTargetRef::Display(value),
        }
    }
}

/// Decodes both the historical placement values and the independent
/// `surfaces:dock=<target>|island=<target>` representation. A target can also
/// be `any:<display>,...` or `except:<display>,...` inside that representation.
pub fn widget_placement_targets(target: Option<&str>) -> WidgetPlacementTargets {
    let targets = widget_placement_target_refs(target);
    WidgetPlacementTargets {
        dock: targets.dock.into_owned(),
        island: targets.island.into_owned(),
    }
}

fn encode_surface_target(target: &WidgetPlacementTarget) -> String {
    match target {
        WidgetPlacementTarget::Disabled => "none".to_owned(),
        WidgetPlacementTarget::All => "all".to_owned(),
        WidgetPlacementTarget::Display(display) => display.clone(),
        WidgetPlacementTarget::Displays(displays) if displays.is_empty() => "none".to_owned(),
        WidgetPlacementTarget::Displays(displays) => format!("any:{}", displays.join(",")),
        WidgetPlacementTarget::AllExcept(displays) if displays.is_empty() => "all".to_owned(),
        WidgetPlacementTarget::AllExcept(displays) => format!("except:{}", displays.join(",")),
    }
}

/// Encodes independent targets while retaining legacy spellings where they do
/// not turn an explicit Dock + All UI choice into a no-op, including the
/// historical `both:<display>` meaning.
pub fn encode_widget_placement_targets(targets: &WidgetPlacementTargets) -> Option<String> {
    let dock = match &targets.dock {
        WidgetPlacementTarget::Displays(displays) if displays.is_empty() => {
            WidgetPlacementTarget::Disabled
        }
        WidgetPlacementTarget::AllExcept(displays) if displays.is_empty() => {
            WidgetPlacementTarget::All
        }
        target => target.clone(),
    };
    let island = match &targets.island {
        WidgetPlacementTarget::Displays(displays) if displays.is_empty() => {
            WidgetPlacementTarget::Disabled
        }
        WidgetPlacementTarget::AllExcept(displays) if displays.is_empty() => {
            WidgetPlacementTarget::All
        }
        target => target.clone(),
    };
    match (&dock, &island) {
        // A settings UI selection of Dock + All must remain an explicit
        // placement so applying it still enables the widget and runs the AI
        // local-consent gate. Missing map entries continue to decode as the
        // historical all-Dock default.
        (WidgetPlacementTarget::All, WidgetPlacementTarget::Disabled) => Some(format!(
            "{INDEPENDENT_PLACEMENT_PREFIX}:dock=all|island=none"
        )),
        (WidgetPlacementTarget::Display(display), WidgetPlacementTarget::Disabled) => {
            Some(format!("{DOCK_DISPLAY_PLACEMENT_PREFIX}:{display}"))
        }
        (WidgetPlacementTarget::Disabled, WidgetPlacementTarget::All) => {
            Some(DYNAMIC_ISLAND_ALL_DISPLAYS.to_owned())
        }
        (WidgetPlacementTarget::Disabled, WidgetPlacementTarget::Display(display)) => {
            Some(display.clone())
        }
        (WidgetPlacementTarget::All, WidgetPlacementTarget::All) => Some("both".to_owned()),
        (WidgetPlacementTarget::All, WidgetPlacementTarget::Display(display)) => {
            Some(format!("both:{display}"))
        }
        _ => Some(format!(
            "{INDEPENDENT_PLACEMENT_PREFIX}:dock={}|island={}",
            encode_surface_target(&dock),
            encode_surface_target(&island)
        )),
    }
}

/// Returns whether a Dynamic Island placement also keeps the widget on the dock.
pub fn placement_includes_dock(target: &str) -> bool {
    !matches!(
        widget_placement_target_refs(Some(target)).dock,
        WidgetPlacementTargetRef::Disabled
    )
}

/// Returns whether a placement includes a Dynamic Island target. This uses
/// the borrowed parser so the visibility hot path does not allocate, and it
/// deliberately returns false for an explicit `none/none` pair.
pub fn placement_includes_island(target: &str) -> bool {
    !matches!(
        widget_placement_target_refs(Some(target)).island,
        WidgetPlacementTargetRef::Disabled
    )
}

/// Placement prefix that keeps a widget on the taskbar of a single display (`dock:<device>`).
pub const DOCK_DISPLAY_PLACEMENT_PREFIX: &str = "dock";

/// Returns the display requested by a singleton taskbar-only placement.
/// Multi-display scopes are reported through [`dock_target_is_restricted`] and
/// [`dock_display_allows_widget`].
pub fn dock_display_target<'a, S: BuildHasher>(
    placements: &'a HashMap<String, String, S>,
    widget_id: &str,
) -> Option<&'a str> {
    placements.iter().find_map(|(id, target)| {
        if !same_widget_id(id, widget_id) {
            return None;
        }
        match widget_placement_target_refs(Some(target)).dock {
            WidgetPlacementTargetRef::Display(display) => Some(display),
            WidgetPlacementTargetRef::Disabled
            | WidgetPlacementTargetRef::All
            | WidgetPlacementTargetRef::Displays(_)
            | WidgetPlacementTargetRef::AllExcept(_) => None,
        }
    })
}

/// Returns whether a Dock target restricts the widget to a display subset.
/// `All` and `Disabled` are intentionally unrestricted for the Dock surface.
pub fn dock_target_is_restricted<S: BuildHasher>(
    placements: &HashMap<String, String, S>,
    widget_id: &str,
) -> bool {
    placements
        .iter()
        .find(|(id, _)| same_widget_id(id, widget_id))
        .is_some_and(|(_, target)| {
            matches!(
                widget_placement_target_refs(Some(target)).dock,
                WidgetPlacementTargetRef::Display(_)
                    | WidgetPlacementTargetRef::Displays(_)
                    | WidgetPlacementTargetRef::AllExcept(_)
            )
        })
}

fn display_matches(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// Adds one display to a placement scope without discarding other targets.
/// `All` already includes the display; an excluded display is removed from an
/// `AllExcept` scope so the destination becomes visible again.
pub fn add_display_to_target(
    target: &WidgetPlacementTarget,
    display: &str,
) -> WidgetPlacementTarget {
    if display.trim().is_empty() {
        return target.clone();
    }
    match target {
        WidgetPlacementTarget::Disabled => WidgetPlacementTarget::Display(display.to_owned()),
        WidgetPlacementTarget::All => WidgetPlacementTarget::All,
        WidgetPlacementTarget::Display(current) => {
            if display_matches(current, display) {
                target.clone()
            } else {
                WidgetPlacementTarget::Displays(vec![current.clone(), display.to_owned()])
            }
        }
        WidgetPlacementTarget::Displays(displays) => {
            if displays
                .iter()
                .any(|current| display_matches(current, display))
            {
                target.clone()
            } else {
                let mut next = displays.clone();
                next.push(display.to_owned());
                WidgetPlacementTarget::Displays(next)
            }
        }
        WidgetPlacementTarget::AllExcept(excluded) => {
            let next: Vec<_> = excluded
                .iter()
                .filter(|current| !display_matches(current, display))
                .cloned()
                .collect();
            if next.is_empty() {
                WidgetPlacementTarget::All
            } else if next.len() == excluded.len() {
                target.clone()
            } else {
                WidgetPlacementTarget::AllExcept(next)
            }
        }
    }
}

/// Removes one display from a placement scope while preserving every other
/// target. Removing from `All` creates the representable `AllExcept` scope.
pub fn remove_display_from_target(
    target: &WidgetPlacementTarget,
    display: &str,
) -> WidgetPlacementTarget {
    if display.trim().is_empty() {
        return target.clone();
    }
    match target {
        WidgetPlacementTarget::Disabled => WidgetPlacementTarget::Disabled,
        WidgetPlacementTarget::All => WidgetPlacementTarget::AllExcept(vec![display.to_owned()]),
        WidgetPlacementTarget::Display(current) => {
            if display_matches(current, display) {
                WidgetPlacementTarget::Disabled
            } else {
                target.clone()
            }
        }
        WidgetPlacementTarget::Displays(displays) => {
            let next: Vec<_> = displays
                .iter()
                .filter(|current| !display_matches(current, display))
                .cloned()
                .collect();
            match next.as_slice() {
                [] => WidgetPlacementTarget::Disabled,
                [only] => WidgetPlacementTarget::Display(only.clone()),
                _ if next.len() == displays.len() => target.clone(),
                _ => WidgetPlacementTarget::Displays(next),
            }
        }
        WidgetPlacementTarget::AllExcept(excluded) => {
            if excluded
                .iter()
                .any(|current| display_matches(current, display))
            {
                target.clone()
            } else {
                let mut next = excluded.clone();
                next.push(display.to_owned());
                WidgetPlacementTarget::AllExcept(next)
            }
        }
    }
}

/// Moves one display membership while retaining all other displays in the
/// scope. This is the primitive used by Dock/Island surface transfers.
pub fn move_display_target(
    target: &WidgetPlacementTarget,
    source: &str,
    destination: &str,
) -> WidgetPlacementTarget {
    add_display_to_target(&remove_display_from_target(target, source), destination)
}

/// Returns the Dock part of a widget's placement. An absent map entry keeps
/// the historical all-Dock behavior.
pub fn dock_placement_target<S: BuildHasher>(
    placements: &HashMap<String, String, S>,
    widget_id: &str,
) -> WidgetPlacementTarget {
    placements
        .iter()
        .find(|(id, _)| same_widget_id(id, widget_id))
        .map(|(_, target)| widget_placement_target_refs(Some(target)).dock.into_owned())
        .unwrap_or(WidgetPlacementTarget::All)
}

/// Returns whether the dock on `device_name` may show the widget. A
/// `dock:<device>` placement keeps it on that display's taskbar; `any:` and
/// `except:` scopes apply their corresponding display set. Other placements do
/// not restrict the Dock copy.
pub fn dock_display_allows_widget<S: BuildHasher>(
    placements: &HashMap<String, String, S>,
    widget_id: &str,
    device_name: &str,
) -> bool {
    let target = placements
        .iter()
        .find(|(id, _)| same_widget_id(id, widget_id))
        .map(|(_, target)| widget_placement_target_refs(Some(target)).dock);
    match target {
        None | Some(WidgetPlacementTargetRef::Disabled | WidgetPlacementTargetRef::All) => true,
        Some(WidgetPlacementTargetRef::Display(display)) => {
            display.eq_ignore_ascii_case(device_name)
        }
        Some(WidgetPlacementTargetRef::Displays(displays)) => displays
            .iter()
            .any(|display| display.eq_ignore_ascii_case(device_name)),
        Some(WidgetPlacementTargetRef::AllExcept(displays)) => !displays
            .iter()
            .any(|display| display.eq_ignore_ascii_case(device_name)),
    }
}

/// Returns whether the widget is assigned to the given display, including shared placements.
pub fn is_assigned_to_display<S: BuildHasher>(
    placements: &HashMap<String, String, S>,
    widget_id: &str,
    device_name: &str,
) -> bool {
    placements
        .iter()
        .find(|(k, _)| same_widget_id(k, widget_id))
        .is_some_and(
            |(_, target)| match widget_placement_target_refs(Some(target)).island {
                WidgetPlacementTargetRef::All => true,
                WidgetPlacementTargetRef::Display(display) => {
                    display.eq_ignore_ascii_case(device_name)
                }
                WidgetPlacementTargetRef::Displays(displays) => displays
                    .iter()
                    .any(|display| display.eq_ignore_ascii_case(device_name)),
                WidgetPlacementTargetRef::AllExcept(displays) => !displays
                    .iter()
                    .any(|display| display.eq_ignore_ascii_case(device_name)),
                WidgetPlacementTargetRef::Disabled => false,
            },
        )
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
