//! Headless equivalent of the CPU geometry work in update_visuals. No HWND,
//! DComp writes, icon I/O or telemetry. Keep the old call pattern here so a
//! timing run compares the same settings, cells and machine in one process.
use super::*;
use layout::{ContentItem, DockAxis, PlacedCell};
use std::hint::black_box;

const APPS: usize = 10;
const STACKS: usize = 2;
const ICONS: usize = APPS + STACKS;

struct Case {
    settings: DockSettings,
    animations: IconAnimationSettings,
    metrics: EffectiveMetrics,
    uncached: EffectiveMetrics,
    dpi: f32,
    mon_w: f32,
    scroll: f32,
    cards: Vec<f32>,
    tokens: Vec<String>,
    scales: [f32; ICONS],
    fractions: [f32; APPS],
}

impl Case {
    fn new(count: usize, expand: bool, dpi: f32) -> Self {
        let mut settings = DockSettings {
            animations_enabled: true,
            magnification_enabled: true,
            magnification_expands_dock: expand,
            stack_folders: vec!["one".into(), "two".into()],
            dock_height_mode: DockHeightMode::Auto,
            dock_width_mode: DockWidthMode::Auto,
            ..DockSettings::default()
        };
        for wd in widgets::catalog_widgets().take(count) {
            settings.set_widget_enabled(wd.id.as_ref(), true);
        }
        let tokens: Vec<_> = (0..ICONS + count).map(|i| format!("item-{i}")).collect();
        settings.dock_item_order = tokens.iter().rev().cloned().collect();
        let animations = settings.icon_animations.sanitized();
        let mon_w = 5120.0 / dpi;
        let metrics = EffectiveMetrics::for_monitor(&settings, mon_w, dpi);
        let active = metrics.active_widgets.as_deref().unwrap();
        assert_eq!(active.len(), count);
        let cards = active.iter().map(|wd| wd.width_dips).collect();
        let mut uncached = metrics.clone();
        uncached.active_widgets = None;
        Self {
            settings,
            animations,
            metrics,
            uncached,
            dpi,
            mon_w,
            scroll: 0.0,
            cards,
            tokens,
            scales: [1.0; ICONS],
            fractions: [1.0; APPS],
        }
    }

    fn old_window(&self) -> (f32, f32) {
        compute_window_dips_with_animations(
            &self.settings,
            &self.animations,
            APPS,
            self.mon_w,
            &self.uncached,
        )
    }

    fn layout(&self, window: (f32, f32)) -> FrameLayout<'_> {
        let settings = &self.settings;
        let gap = widget_gap(settings);
        let cards = self.cards.iter().map(|w| w + gap).sum::<f32>();
        FrameLayout {
            settings,
            effective: &self.metrics,
            mon_w: self.mon_w,
            window,
            reserve: 0.0,
            known_growth: None,
            scroll_offset: self.scroll,
            shell_w: shell_lead_width(settings),
            widgets_w: 8.0 + cards + base_trail_width(settings),
            edge_pad: layout::content_edge_pad(settings),
        }
    }

    fn old_strip(&self, widths: &[f32]) -> (f32, f32) {
        let gap = slot_gap(&self.settings);
        let apps = widths
            .iter()
            .zip(self.fractions)
            .map(|(w, f)| (w + gap) * f)
            .sum::<f32>()
            - gap * self.fractions.into_iter().fold(0.0, f32::max);
        let gap = widget_gap(&self.settings);
        let folders = widths[APPS..].iter().sum::<f32>() + gap * (STACKS - 1) as f32;
        (apps, apps + gap + folders)
    }

    fn old_widths(&self) -> Vec<f32> {
        let base = self.metrics.size_profile(&self.settings).cell;
        if !magnification_expands_dock(&self.settings) {
            return vec![base; ICONS];
        }
        let window = self.old_window();
        let rest = self
            .layout(window)
            .content(self.old_strip(&[base; ICONS]).1);
        let extent = (window.0 - 24.0)
            .max(rest)
            .min((self.mon_w - 16.0).max(200.0))
            .min(window.0);
        let budget = layout::fisheye_growth_budget(true, true, extent, rest);
        if budget <= 0.0 {
            return vec![base; ICONS];
        }
        let scales = self.scales.to_vec();
        layout::compute_uniform_slot_extras(&scales, base, budget)
            .into_iter()
            .map(|extra| base + extra)
            .collect()
    }

    fn old_pill(&self) -> (f32, f32, f32, f32) {
        let window = self.old_window();
        let apps = self.old_strip(&self.old_widths()).1;
        let w = self
            .layout(window)
            .content(apps)
            .min(window.0)
            .min((self.mon_w - 16.0).max(200.0));
        let h = pill_height_dips(&self.settings);
        (
            (window.0 - w) * 0.5,
            window.1 - self.metrics.bottom_inset_dips() - h,
            w,
            h,
        )
    }

    fn before(&self, scratch: &mut FrameScratch) -> FrameGeometry {
        let window = self.old_window();
        let pill = self.old_pill();
        let (left, top, w, h) = pill;
        let layout = self.layout(window);
        let scroll = compute_scroll_metrics_with_edge_pad(
            pill_viewport(left, (left + w) - left),
            self.old_strip(&self.old_widths()).1,
            layout.widgets_w,
            layout.shell_w,
            self.scroll,
            self.settings.content_alignment,
            layout.edge_pad,
        );
        let apps_w = self.old_strip(&self.old_widths()).1;
        // Placement previously asked for the pill, individual widths and strip again.
        black_box(self.old_pill());
        scratch.widths = self.old_widths();
        let (apps_only, _) = self.old_strip(&scratch.widths);
        black_box(self.old_strip(&self.old_widths()));
        let cells = &mut scratch.placed_cells;
        cells.clear();
        let mut x = scroll.apps_start_x;
        for (i, f) in self.fractions.iter().enumerate() {
            let width = scratch.widths[i];
            cells.push(PlacedCell {
                item: ContentItem::App(i),
                rect: (x, top, x + width * f, top + h),
                axis: DockAxis::Horizontal,
            });
            x += (width + slot_gap(&self.settings)) * f;
        }
        let gap = widget_gap(&self.settings);
        x = scroll.apps_start_x + apps_only + gap;
        let inset = layout::cell_inset_dips((top + h) - top);
        for (i, &width) in scratch.widths[APPS..].iter().enumerate() {
            cells.push(PlacedCell {
                item: ContentItem::Stack(i),
                rect: (x, top + inset, x + width, top + h - inset),
                axis: DockAxis::Horizontal,
            });
            x += width + gap;
        }
        FrameGeometry {
            now: Instant::now(),
            growth: None,
            window,
            pill,
            scroll,
            apps_only,
            apps_w,
        }
    }

    fn after(&self, scratch: &mut FrameScratch) -> FrameGeometry {
        let window =
            self.metrics
                .window_dips(&self.settings, &self.animations, APPS, self.mon_w, self.dpi);
        let frame = self.layout(window).measure(
            Instant::now(),
            self.fractions.into_iter(),
            self.scales.into_iter(),
            STACKS,
            &mut scratch.widths,
            std::convert::identity,
        );
        scratch.placed_cells.clear();
        frame.place_icons(
            &mut scratch.placed_cells,
            &scratch.widths,
            self.fractions.into_iter(),
            STACKS,
            &self.settings,
            self.metrics.size_profile(&self.settings).cell,
        );
        frame
    }

    fn draw(
        &self,
        old: bool,
        scratch: &mut FrameScratch,
        order: &mut layout::ContentOrderCache,
    ) -> (FrameGeometry, [f32; ICONS]) {
        let frame = if old {
            self.before(scratch)
        } else {
            self.after(scratch)
        };
        let profile = self.metrics.size_profile(&self.settings);
        let cells = &mut scratch.placed_cells;
        let start = frame.scroll.apps_start_x + frame.apps_w + 8.0 + frame.scroll.widgets_shift;
        let rects = layout::widget_chip_rects_for_axis(
            DockAxis::Horizontal,
            (start, frame.pill.1, frame.pill.3),
            profile.cell,
            widget_gap(&self.settings),
            None,
            self.dpi,
            self.cards.iter().copied(),
        );
        cells.extend(rects.enumerate().map(|(i, rect)| PlacedCell {
            item: ContentItem::Widget(i),
            rect,
            axis: DockAxis::Horizontal,
        }));
        order.place_by_token(cells, &self.settings.dock_item_order, |i, _| {
            &self.tokens[i]
        });
        scratch.merge_spans.resize(APPS, (0.0, 0.0));
        for cell in cells {
            if let ContentItem::App(i) = cell.item {
                scratch.merge_spans[i] = (cell.rect.0, cell.rect.2 - cell.rect.0);
            }
        }
        black_box(drag_merge_zone_target(
            &scratch.merge_spans,
            0,
            frame.scroll.apps_start_x + 96.0,
        ));
        let max = profile_max_scale_with_animations(&self.settings, &self.animations);
        let lifts = self.scales.map(|scale| {
            if !old && scale <= 1.001 {
                return 0.0;
            }
            let (_, top, _, h) = if old {
                black_box(self.old_pill())
            } else {
                frame.pill
            };
            icon_lift(
                &self.settings,
                &self.animations,
                profile.icon,
                scale,
                max,
                (top, h),
            )
        });
        (frame, lifts)
    }
}

#[test]
fn snapshot_matches_per_call_geometry() {
    let mut old = FrameScratch::default();
    let mut new = FrameScratch::default();
    let mut order = layout::ContentOrderCache::default();
    for count in [4, 16, 32] {
        for expand in [false, true] {
            for dpi in [1.0, 1.25, 1.5] {
                let mut case = Case::new(count, expand, dpi);
                for scroll in [0.0, 73.25] {
                    case.scroll = scroll;
                    if scroll > 0.0 {
                        case.mon_w = 820.0;
                    }
                    for scale in [1.0, 1.0005, 1.42, 1.0] {
                        case.scales[1] = scale;
                        case.scales[APPS] = scale;
                        case.fractions[3] = 0.625;
                        let (a, la) = case.draw(true, &mut old, &mut order);
                        let (b, lb) = case.draw(false, &mut new, &mut order);
                        assert_eq!(
                            (a.window, a.pill, a.apps_w, la),
                            (b.window, b.pill, b.apps_w, lb)
                        );
                        assert_eq!(a.scroll.offset, b.scroll.offset);
                        assert_eq!(a.scroll.max_scroll, b.scroll.max_scroll);
                        assert_eq!(old.merge_spans, new.merge_spans);
                        assert_eq!(old.placed_cells.len(), new.placed_cells.len());
                        for (before, after) in old.placed_cells.iter().zip(&new.placed_cells) {
                            assert_eq!((before.item, before.rect), (after.item, after.rect));
                        }
                        if expand && scale == 1.0 {
                            assert_eq!(b.growth, None);
                        }
                        if expand && scale > 1.0 && count == 4 && scroll == 0.0 {
                            assert!(b.growth.is_some_and(|available| available > 0.0));
                            assert_eq!(new.widths.len(), ICONS);
                        }
                        if scale == 1.0 || !expand {
                            assert_eq!(new.widths.len(), 0);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn window_cache_tracks_settings_widgets_and_live_content() {
    let mut case = Case::new(4, true, 1.0);
    let check = |case: &Case, slots| {
        let size = case.metrics.window_dips(
            &case.settings,
            &case.animations,
            slots,
            case.mon_w,
            case.dpi,
        );
        let mut reference = case.metrics.clone();
        reference.active_widgets = None;
        assert_eq!(
            size,
            compute_window_dips_with_animations(
                &case.settings,
                &case.animations,
                slots,
                case.mon_w,
                &reference
            )
        );
    };
    check(&case, APPS);
    check(&case, APPS + 2);
    case.metrics.live_rest_content_dips = Some(2480.0);
    check(&case, APPS + 2);
    case.metrics.edit_reserve_dips = 70.0;
    check(&case, APPS + 2);
    case.settings.dock_custom_width_dips = Some(700.0);
    check(&case, APPS + 2);
    case.mon_w = 650.0;
    case.dpi = 1.5;
    check(&case, APPS + 2);
    let first = case.metrics.active_widgets.as_ref().unwrap()[0]
        .id
        .to_string();
    for enabled in [false, true] {
        case.settings.set_widget_enabled(&first, enabled);
        case.settings.widget_order = vec![first.clone()];
        case.metrics.refresh_widget_list(&case.settings);
        assert!(case.metrics.window.get().is_none());
        assert_eq!(
            case.metrics
                .active_widgets
                .as_ref()
                .unwrap()
                .iter()
                .any(|w| w.id.as_ref() == first),
            enabled
        );
        check(&case, APPS + 2);
    }
}

#[test]
#[ignore = "manual CPU geometry timing, excludes native composition"]
fn bench_widget_reflow_frame() {
    for count in [4, 16, 32] {
        for expand in [false, true] {
            let mut case = Case::new(count, expand, 1.0);
            case.scales[3] = 1.38;
            case.scales[4] = 1.12;
            for old in [true, false] {
                let mut scratch = FrameScratch::default();
                let mut order = layout::ContentOrderCache::default();
                let mut run = || {
                    black_box(case.draw(old, &mut scratch, &mut order));
                    black_box(&scratch.placed_cells);
                };
                run();
                let mut samples = [0.0; 5];
                for sample in &mut samples {
                    let start = Instant::now();
                    let n = if old { 10 } else { 1000 };
                    for _ in 0..n {
                        run();
                    }
                    *sample = start.elapsed().as_secs_f64() * 1e6 / f64::from(n);
                }
                samples.sort_by(f64::total_cmp);
                eprintln!(
                    "widgets={count} expand={expand} old={old} {:.2} us/frame",
                    samples[2]
                );
            }
        }
    }
}
