//! Routes the main dock's trailing widgets to an explicitly selected dock.
//! The route is transient and belongs to the dock UI thread. Saved placements
//! remain unchanged when the available space or connected displays change.
use super::*;
use std::cell::RefCell;

#[derive(Default)]
struct Route {
    target: String,
    widgets: Vec<widgets::WidgetDescriptorHandle>,
}

thread_local! {
    static ROUTE: RefCell<Route> = RefCell::new(Route::default());
    static LIVE_TARGETS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn clear() {
    ROUTE.with_borrow_mut(|route| *route = Route::default());
    LIVE_TARGETS.with_borrow_mut(Vec::clear);
}

pub(super) fn register_target(monitor: &win32::MonitorInfo) {
    if let Some(id) = monitor.stable_id.as_ref() {
        LIVE_TARGETS.with_borrow_mut(|targets| targets.push(id.clone()));
    }
}

/// Returns the first widget that exceeds the resting dock's available span.
/// The remaining widgets retain their configured order on the destination.
fn fitting_prefix(widths: &[f32], available: f32, gap: f32) -> usize {
    if !available.is_finite() || !gap.is_finite() || gap < 0.0 {
        return widths.len();
    }
    let mut used = 0.0;
    for (index, width) in widths.iter().copied().enumerate() {
        if !width.is_finite() || width <= 0.0 {
            return widths.len();
        }
        let next = used + if index == 0 { 0.0 } else { gap } + width;
        if next > available {
            return index;
        }
        used = next;
    }
    widths.len()
}

pub(super) fn route_widgets(
    dock: &DockState,
    mut configured: Vec<widgets::WidgetDescriptorHandle>,
) -> Vec<widgets::WidgetDescriptorHandle> {
    ROUTE.with_borrow_mut(|route| {
        // The main dock is the owner of the route snapshot. Drop descriptors
        // that are no longer active there before another dock can reuse the
        // route, so a removed instance cannot be retained by this cross-dock
        // handoff after its per-dock cache has pruned it.
        if !dock.is_secondary {
            route
                .widgets
                .retain(|routed| configured.iter().any(|current| current.id == routed.id));
        }
        if route.widgets.is_empty() {
            return configured;
        }
        if !dock.is_secondary {
            configured.retain(|widget| !route.widgets.iter().any(|other| other.id == widget.id));
        } else if dock
            .monitor
            .stable_id
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case(&route.target))
        {
            for widget in &route.widgets {
                if !configured.iter().any(|existing| existing.id == widget.id) {
                    configured.push(widget.clone());
                }
            }
        }
        configured
    })
}

impl DockState {
    pub(super) fn update_widget_overflow(&mut self) {
        if self.is_secondary {
            let ids = ROUTE.with_borrow(|route| {
                if self
                    .monitor
                    .stable_id
                    .as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case(&route.target))
                {
                    route
                        .widgets
                        .iter()
                        .map(|w| w.id.to_string())
                        .collect::<Vec<String>>()
                } else {
                    Vec::new()
                }
            });
            if self
                .overflow_runtime_settings
                .as_ref()
                .is_some_and(|(old, _)| *old == ids)
            {
                return;
            }
            self.overflow_runtime_settings = if ids.is_empty() {
                None
            } else {
                let mut settings = self.settings.clone();
                for id in &ids {
                    settings.set_widget_enabled(
                        widgets::registry::canonical_widget_id(id.as_str()),
                        true,
                    );
                }
                Some((ids, settings))
            };
            return;
        }

        if self.settings.dock_widget_overflow_display.is_none()
            && ROUTE.with_borrow(|route| route.widgets.is_empty())
        {
            return;
        }

        // Widths can change with telemetry or window inventory. Re-evaluate on
        // the existing widget refresh path, at most twice per second.
        let now = Instant::now();
        if self
            .overflow_last_check
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(500))
        {
            return;
        }
        self.overflow_last_check = Some(now);
        let target = self
            .settings
            .dock_widget_overflow_display
            .as_deref()
            .filter(|id| {
                // Only successfully created secondary docks are registered.
                LIVE_TARGETS
                    .with_borrow(|targets| targets.iter().any(|live| live.eq_ignore_ascii_case(id)))
                    && self.settings.monitor_accepts_widget_overflow(id)
            });
        let mut next = Route::default();
        if let Some(target) = target {
            let configured = self.configured_dock_widgets();
            let vertical = layout::is_vertical(effective_edge(&self.settings));
            let span = if vertical {
                self.monitor.height() as f32 / self.dpi
            } else {
                self.mon_w_dips()
            };
            let max_span = if vertical {
                (span - 24.0).max(1.0)
            } else if layout::themed_full_width_active(&self.settings) {
                span
            } else {
                (span - 16.0).max(200.0)
            };
            let capacity = if layout::themed_full_width_active(&self.settings) {
                max_span
            } else {
                self.effective
                    .width_dips
                    .or(self.settings.dock_custom_width_dips)
                    .map_or(max_span, |width| width.min(max_span))
            };
            let has_apps = !self.slots.is_empty() || !self.stack_visuals.is_empty();
            let fixed = self.rest_content_width_at(now) - self.live_widgets_strip_width(has_apps);
            let before = if has_apps && self.island_separation(1.0).is_none() {
                8.0
            } else {
                0.0
            };
            let widths: Vec<_> = configured
                .iter()
                .map(|widget| {
                    if vertical {
                        60.0
                    } else {
                        self.widget_full_width_for(widget.id.as_ref())
                    }
                })
                .collect();
            let count = fitting_prefix(&widths, capacity - fixed - before, self.widget_gap());
            if count < configured.len() {
                target.clone_into(&mut next.target);
                next.widgets.extend_from_slice(&configured[count..]);
            }
        }
        let changed = ROUTE.with_borrow_mut(|route| {
            let same = route.target.eq_ignore_ascii_case(&next.target)
                && route
                    .widgets
                    .iter()
                    .map(|w| w.id.as_ref())
                    .eq(next.widgets.iter().map(|w| w.id.as_ref()));
            if !same {
                *route = next;
            }
            !same
        });
        if changed {
            // The existing widget timer also rebuilds bounds when the set changes.
            DOCK_HWNDS.with_borrow(|docks| {
                for &dock in docks.iter().filter(|&&dock| dock != self.hwnd) {
                    unsafe {
                        PostMessageW(dock as HWND, WM_TIMER, TIMER_WIDGETS, 0);
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fitting_prefix;

    #[test]
    fn preserves_order_and_handles_exact_fit_and_invalid_measurements() {
        assert_eq!(fitting_prefix(&[80.0, 90.0, 40.0], 180.0, 10.0), 2);
        assert_eq!(fitting_prefix(&[80.0, 90.0, 40.0], 179.0, 10.0), 1);
        assert_eq!(fitting_prefix(&[80.0, 20.0], 70.0, 5.0), 0);
        assert_eq!(fitting_prefix(&[80.0, f32::NAN], 100.0, 5.0), 2);
        assert_eq!(fitting_prefix(&[80.0], f32::NAN, 5.0), 1);
    }
}
