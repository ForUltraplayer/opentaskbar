//! One layout measurement shared by the frame's hit testing and drawing.
//! The backing widths and placed cells live in FrameScratch across frames.
use super::geometry::side_pill_height_dips;
use crate::dock::*;

#[derive(Clone, Copy)]
pub(crate) struct FrameGeometry {
    pub(crate) now: Instant,
    // None while at rest. Filled lazily by the first expansion or hover target.
    pub(super) growth: Option<f32>,
    pub(crate) window: (f32, f32),
    pub(crate) pill: (f32, f32, f32, f32),
    pub(crate) scroll: ScrollMetrics,
    pub(crate) apps_only: f32,
    pub(crate) apps_w: f32,
}

impl FrameGeometry {
    #[cfg(test)]
    pub(super) fn place_icons(
        &self,
        out: &mut Vec<layout::PlacedCell>,
        widths: &[f32],
        fractions: impl ExactSizeIterator<Item = f32>,
        stacks: usize,
        settings: &DockSettings,
        base: f32,
    ) {
        self.place_icons_with_profile(
            out,
            widths,
            fractions,
            stacks,
            settings,
            layout::size_profile(settings),
            base,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_icons_with_profile(
        &self,
        out: &mut Vec<layout::PlacedCell>,
        widths: &[f32],
        fractions: impl ExactSizeIterator<Item = f32>,
        stacks: usize,
        settings: &DockSettings,
        profile: layout::SizeProfile,
        base: f32,
    ) {
        use layout::{ContentItem, PlacedCell};
        let slots = fractions.len();
        let axis = layout::axis_for_edge(effective_edge(settings));
        let (cross_start, cross_end) = axis.cross_span(self.rect());
        let gap = layout::slot_gap_with(settings, profile);
        let widget_gap = layout::widget_gap_with(settings, profile);
        let mut cursor = self.scroll.apps_start_x;
        for (index, fraction) in fractions.enumerate() {
            let width = widths.get(index).copied().unwrap_or(base);
            out.push(PlacedCell {
                item: ContentItem::App(index),
                rect: axis.rect(cursor, cross_start, cursor + width * fraction, cross_end),
                axis,
            });
            cursor += (width + gap) * fraction;
        }
        cursor = self.scroll.apps_start_x + self.apps_only;
        if slots != 0 {
            cursor += widget_gap;
        }
        let inset = layout::cell_inset_dips(cross_end - cross_start);
        for index in 0..stacks {
            let width = widths.get(slots + index).copied().unwrap_or(base);
            out.push(PlacedCell {
                item: ContentItem::Stack(index),
                rect: axis.rect(
                    cursor,
                    cross_start + inset,
                    cursor + width,
                    cross_end - inset,
                ),
                axis,
            });
            cursor += width + widget_gap;
        }
    }

    pub(crate) fn rect(&self) -> DipRect {
        let (x, y, w, h) = self.pill;
        (x, y, x + w, y + h)
    }
}

pub(super) struct FrameLayout<'a> {
    pub(super) settings: &'a DockSettings,
    pub(super) effective: &'a EffectiveMetrics,
    pub(super) window: (f32, f32),
    pub(super) mon_w: f32,
    pub(super) reserve: f32,
    pub(super) known_growth: Option<f32>,
    pub(super) scroll_offset: f32,
    pub(super) shell_w: f32,
    pub(super) widgets_w: f32,
    pub(super) edge_pad: f32,
}

impl FrameLayout<'_> {
    pub(super) fn content(&self, apps_w: f32) -> f32 {
        pill_width_for_content(layout::content_strip_width_with_edge_pad(
            self.shell_w,
            apps_w,
            self.widgets_w,
            0.0,
            self.edge_pad,
        ))
    }

    pub(super) fn pill(&self, content: f32) -> (f32, f32, f32, f32) {
        let (win_w, win_h) = self.window;
        let mon_w = self.mon_w;
        if layout::is_vertical(effective_edge(self.settings)) {
            let pill_w = self.effective.size_profile(self.settings).shelf.min(win_w);
            let natural_h = content;
            let pill_h = (side_pill_height_dips(
                layout::themed_full_width_active(self.settings),
                self.settings.dock_custom_width_dips,
                natural_h,
                win_h,
            ) + self.reserve)
                .min(win_h.max(1.0));
            return (
                (win_w - pill_w) * 0.5,
                (win_h - pill_h) * 0.5,
                pill_w,
                pill_h,
            );
        }

        let max_w = if layout::themed_full_width_active(self.settings) {
            mon_w
        } else {
            (mon_w - 16.0).max(200.0)
        };
        let pill_w = if layout::themed_full_width_active(self.settings) {
            mon_w
        } else if let Some(fixed_w) = self.effective.width_dips {
            (fixed_w + self.reserve).min(win_w).min(max_w)
        } else {
            // Match `scroll_metrics_for_pill_at` exactly through `content_strip_width`
            // (+ both viewport insets) so a dock that fits on the monitor never
            // triggers false scroll overflow chevrons.
            let live_content = content;
            let floor_w = scroll_min_pill_width_with(self.effective.size_profile(self.settings))
                .min(live_content);
            let target = self
                .settings
                .dock_custom_width_dips
                .map_or(live_content, |custom| custom.max(floor_w));
            // Done is appended to the pill, so the viewport keeps its width.
            (target + self.reserve).min(win_w).min(max_w)
        };
        let pill_h = self
            .effective
            .height_dips
            .unwrap_or_else(|| pill_height_dips(self.settings));
        let pill_left = layout::centered_pill_left(win_w, pill_w);
        let pill_top = win_h - self.effective.bottom_inset_dips() - pill_h;
        (pill_left, pill_top, pill_w, pill_h)
    }

    pub(super) fn growth(&self, rest_content: f32) -> f32 {
        let mon_w = self.mon_w;
        let win_w = self.window.0;
        let max_w = (mon_w - 16.0).max(200.0);

        let content_driven = !layout::themed_full_width_active(self.settings)
            && self.effective.width_dips.is_none()
            && self.settings.dock_custom_width_dips.is_none();
        let max_extent = if content_driven {
            // The window keeps 12 DIP on each side for the pill's soft shadow.
            (win_w - 24.0).max(rest_content).min(max_w).min(win_w)
        } else {
            // A fixed pill never grows: only its internal slack can absorb the arch.
            self.pill(rest_content).2
        };
        layout::fisheye_growth_budget(true, true, max_extent, rest_content)
    }

    pub(super) fn scroll(&self, pill: DipRect, apps_w: f32) -> ScrollMetrics {
        let axis = layout::axis_for_edge(effective_edge(self.settings));
        let (main_start, main_end) = axis.main_span(pill);
        // Flush with the outer rounded edges of the dock pill (matching `MainWindow.xaml`).

        compute_scroll_metrics_with_edge_pad(
            pill_viewport(main_start, (main_end - main_start - self.reserve).max(1.0)),
            apps_w,
            self.widgets_w,
            self.shell_w,
            self.scroll_offset,
            self.settings.content_alignment,
            self.edge_pad,
        )
    }

    pub(super) fn measure(
        &self,
        now: Instant,
        fractions: impl ExactSizeIterator<Item = f32> + Clone,
        scales: impl Iterator<Item = f32> + Clone,
        stacks: usize,
        widths: &mut Vec<f32>,
        reflow: impl FnOnce((f32, f32, f32, f32)) -> (f32, f32, f32, f32),
    ) -> FrameGeometry {
        let profile = self.effective.size_profile(self.settings);
        let base = profile.cell;
        let slots = fractions.len();
        let gap = layout::slot_gap_with(self.settings, profile);
        let stack_gap = layout::widget_gap_with(self.settings, profile);
        let rest = || strip_widths(fractions.clone(), stacks, &[], base, gap, stack_gap).1;
        let mut growth = self.known_growth;
        if self.can_expand() {
            layout::expanded_widths(widths, scales, base, || {
                *growth.get_or_insert_with(|| self.growth(self.content(rest())))
            });
        } else {
            growth = Some(0.0);
            widths.clear();
        }
        debug_assert!(widths.is_empty() || widths.len() == slots + stacks);
        let (apps_only, apps_w) = strip_widths(fractions, stacks, widths, base, gap, stack_gap);
        let pill = reflow(self.pill(self.content(apps_w)));
        let (x, y, w, h) = pill;
        let scroll = self.scroll((x, y, x + w, y + h), apps_w);
        FrameGeometry {
            now,
            growth,
            window: self.window,
            pill,
            scroll,
            apps_only,
            apps_w,
        }
    }

    pub(super) fn can_expand(&self) -> bool {
        !layout::is_vertical(effective_edge(self.settings))
            && fisheye_enabled(self.settings)
            && magnification_expands_dock(self.settings)
    }
}

pub(super) fn strip_widths(
    fractions: impl ExactSizeIterator<Item = f32>,
    stacks: usize,
    widths: &[f32],
    base: f32,
    gap: f32,
    stack_gap: f32,
) -> (f32, f32) {
    let slots = fractions.len();
    let mut w = 0.0;
    let mut largest = 0.0_f32;
    for (i, fraction) in fractions.enumerate() {
        w += (widths.get(i).copied().unwrap_or(base) + gap) * fraction;
        largest = largest.max(fraction);
    }
    let apps = (w - gap * largest).max(0.0);
    if stacks == 0 {
        return (apps, apps);
    }
    let stack_width = if widths.is_empty() {
        base * stacks as f32
    } else {
        widths[slots..].iter().sum::<f32>()
    } + stack_gap * stacks.saturating_sub(1) as f32;
    (
        apps,
        if apps == 0.0 {
            stack_width
        } else {
            apps + stack_gap + stack_width
        },
    )
}

pub(super) fn icon_lift(
    settings: &DockSettings,
    animations: &IconAnimationSettings,
    icon: f32,
    scale: f32,
    max_scale: f32,
    (pill_top, pill_h): (f32, f32),
) -> f32 {
    let (icon_top, _, _) = app_icon_vertical_metrics(pill_top, pill_h, icon);
    let headroom = if magnification_expands_dock(settings) {
        (pill_h - icon - 4.0).max(0.0)
    } else {
        (icon_top - 4.0).max(0.0)
    };
    let max_lift = animations.magnify_lift as f32 * layout::small_dock_factor(pill_h);
    layout::compute_safe_lift_with(max_lift, scale, max_scale, icon, headroom)
}

#[cfg(test)]
mod tests;
