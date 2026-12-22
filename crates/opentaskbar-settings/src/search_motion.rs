use gpui::{AnyElement, App, Bounds, Element, IntoElement, Pixels, Point, Window, point, px};
use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

fn progress(now: Instant, start: Instant, ms: f32) -> f32 {
    let t = (now.saturating_duration_since(start).as_secs_f32() * 1000.0 / ms).min(1.0);
    1.0 - (1.0 - t).powi(3)
}

fn stagger(index: usize) -> Duration {
    Duration::from_millis(24 * index.min(5) as u64)
}

#[derive(Default)]
pub(crate) struct Typing {
    text: String,
    caret: usize,
    started: Option<Instant>,
    offset: f32,
    inserted: usize,
}

impl Typing {
    // Return the offset relative to the new caret, and the newly inserted byte range's start.
    pub fn sample(
        &mut self,
        text: &str,
        caret: usize,
        now: Instant,
        animate: bool,
        width: impl Fn(&str) -> f32,
    ) -> Option<(f32, usize, f32)> {
        if !animate || (self.text == text && self.caret != caret) {
            self.started = None;
        } else if self.text != text {
            let remaining = self.started.map_or(0.0, |s| 1.0 - progress(now, s, 100.0));
            self.offset =
                self.offset * remaining + width(&self.text[..self.caret]) - width(&text[..caret]);
            self.inserted = self.text[..self.caret]
                .chars()
                .zip(text[..caret].chars())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum();
            self.started = Some(now);
        }
        if self.text != text {
            text.clone_into(&mut self.text);
        }
        self.caret = caret;
        let p = progress(now, self.started?, 100.0);
        if p >= 1.0 {
            self.started = None;
            return None;
        }
        Some((self.offset * (1.0 - p), self.inserted, p))
    }
}

#[derive(Default)]
pub(crate) struct Rows {
    query: String,
    started: Option<Instant>,
}

impl Rows {
    pub fn update(&mut self, query: &str, count: usize, now: Instant, reduced: bool) -> bool {
        if self.query != query {
            query.clone_into(&mut self.query);
            self.started = Some(now);
        }
        if reduced || count == 0 || self.opacity(count - 1, now) >= 1.0 {
            self.started = None;
        }
        self.started.is_some()
    }

    pub fn opacity(&self, index: usize, now: Instant) -> f32 {
        self.started
            .map_or(1.0, |s| progress(now, s + stagger(index), 145.0))
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Card(String),
    Heading(String),
    General,
}

struct Item {
    position: Rc<Cell<Point<Pixels>>>,
    from: Option<Point<Pixels>>,
    alpha: f32,
    started: Option<Instant>,
    leaving: bool,
    seen: bool,
}

impl Item {
    fn sample(&self, now: Instant) -> (f32, f32) {
        let p = self.started.map_or(1.0, |s| {
            progress(now, s, if self.leaving { 125.0 } else { 175.0 })
        });
        let target = if self.leaving { 0.0 } else { 1.0 };
        (self.alpha + (target - self.alpha) * p, p)
    }

    fn retarget(&mut self, now: Instant, leaving: bool) {
        self.alpha = self.sample(now).0;
        self.from = Some(self.position.get());
        self.leaving = leaving;
        self.started = Some(now);
    }
}

#[derive(Default)]
pub(crate) struct Grid {
    query: Option<String>,
    items: HashMap<Key, Item>,
    changed: bool,
    rank: usize,
}

impl Grid {
    pub fn begin(&mut self, query: &str, reduced: bool) {
        self.changed = !reduced && self.query.as_deref().is_some_and(|old| old != query);
        if self.query.as_deref() != Some(query) {
            self.query = Some(query.to_owned());
        }
        self.rank = 0;
        for item in self.items.values_mut() {
            item.seen = false;
            if reduced {
                item.started = None;
            }
        }
    }

    pub fn show(&mut self, key: Key, now: Instant) -> Slot {
        let is_card = matches!(&key, Key::Card(_));
        let item = self
            .items
            .entry(key)
            .and_modify(|item| {
                if self.changed && (!item.leaving || item.started.is_some()) {
                    item.retarget(now, false);
                } else if item.leaving {
                    item.started = None;
                    item.leaving = false;
                }
            })
            .or_insert_with(|| {
                let delay = stagger(self.rank);
                if is_card {
                    self.rank += 1;
                }
                Item {
                    position: Rc::default(),
                    from: None,
                    alpha: 0.0,
                    started: self.changed.then_some(now + delay),
                    leaving: false,
                    seen: true,
                }
            });
        item.seen = true;
        let (opacity, p) = item.sample(now);
        if p >= 1.0 {
            item.started = None;
        }
        Slot {
            position: item.position.clone(),
            opacity,
            from: item.from,
            remaining: 1.0 - p,
        }
    }

    pub fn finish(&mut self, now: Instant, mut exit: impl FnMut(&str, Point<Pixels>, f32)) -> bool {
        let mut active = false;
        self.items.retain(|key, item| {
            if !item.seen {
                let Key::Card(id) = key else { return false };
                if !item.leaving {
                    if !self.changed {
                        return false;
                    }
                    item.retarget(now, true);
                }
                let (alpha, p) = item.sample(now);
                if p >= 1.0 || alpha <= 0.0 {
                    return false;
                }
                exit(id.as_str(), item.position.get(), alpha);
            }
            active |= item.started.is_some();
            true
        });
        active
    }
}

pub(crate) struct Slot {
    position: Rc<Cell<Point<Pixels>>>,
    pub opacity: f32,
    from: Option<Point<Pixels>>,
    remaining: f32,
}

impl Slot {
    pub fn exiting(position: Point<Pixels>) -> Self {
        Self {
            position: Rc::default(),
            opacity: 1.0,
            from: Some(position),
            remaining: 1.0,
        }
    }

    pub fn wrap(self, child: impl IntoElement, scroll: Point<Pixels>) -> AnyElement {
        MovingItem {
            slot: self,
            child: child.into_any_element(),
            scroll,
        }
        .into_any_element()
    }
}

// Let GPUI lay out the final grid, then interpolate actual measured positions in
// scroll-content coordinates. Text wrapping and list mode need no height estimates.
struct MovingItem {
    slot: Slot,
    child: AnyElement,
    scroll: Point<Pixels>,
}

impl Element for MovingItem {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let target = bounds.origin - self.scroll;
        let from = self
            .slot
            .from
            .unwrap_or_else(|| target + point(px(0.0), px(7.0)));
        let offset = (from - target) * self.slot.remaining;
        self.slot.position.set(target + offset);
        window.with_element_offset(offset, |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn inline_search_filters_and_restores_measured_cards(cx: &mut gpui::TestAppContext) {
        use crate::{DockSettings, SettingsPage, SettingsView, WIN_H, WIN_W};
        let _guard = crate::window_chrome::settings_view_test_guard();
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut state = SettingsView::new_with_recovery(
                DockSettings::default(),
                None,
                gpui::size(px(WIN_W), px(WIN_H)),
                window,
                cx,
            );
            state.page = SettingsPage::Widgets;
            state
        });
        cx.run_until_parked();
        let clock = Key::Card("clock".to_owned());
        cx.update(|window, app| {
            let state = view.read(app);
            assert!(state.widget_grid.items[&clock].seen);
            let focus = state.search_focus.clone();
            focus.focus(window, app);
        });
        cx.simulate_keystrokes("z z z z z");
        cx.run_until_parked();
        cx.update(|_, app| {
            let state = view.read(app);
            assert_eq!(state.search_text, "zzzzz");
            assert!(!state.search_transition.active);
            assert!(
                !state
                    .widget_grid
                    .items
                    .get(&clock)
                    .is_some_and(|item| item.seen)
            );
        });
        cx.simulate_keystrokes("backspace backspace backspace backspace backspace");
        cx.run_until_parked();
        cx.update(|_, app| {
            let state = view.read(app);
            assert_eq!(state.search_text, "");
            assert!(state.widget_grid.items[&clock].seen);
        });
    }

    #[test]
    fn grid_reverses_an_exit_without_restarting_on_hover() {
        let now = Instant::now();
        let mut grid = Grid::default();
        let key = Key::Card("clock".to_owned());
        grid.begin("", false);
        let initial = grid.show(key.clone(), now);
        initial.position.set(point(px(70.0), px(80.0)));
        assert!(!grid.finish(now, |_, _, _| unreachable!()));

        grid.begin("weather", false);
        assert!(grid.finish(now, |id, _, _| assert_eq!(id, "clock")));
        let next = now + Duration::from_millis(45);
        grid.begin("weather", false);
        let mut faded = 0.0;
        assert!(grid.finish(next, |_, _, alpha| faded = alpha));
        assert!(faded > 0.0 && faded < 1.0);

        grid.begin("", false);
        let returning = grid.show(key.clone(), next);
        assert!((returning.opacity - faded).abs() < f32::EPSILON);
        assert_eq!(returning.from, Some(initial.position.get()));
        assert!(grid.finish(next, |_, _, _| unreachable!()));
        let end = next + Duration::from_millis(180);
        grid.begin("", false);
        let settled = grid.show(key, end);
        assert!(settled.opacity >= 1.0);
        assert!(!grid.finish(end, |_, _, _| unreachable!()));
    }

    #[test]
    fn grid_staggers_entries_and_reduced_motion_clears_exits() {
        let now = Instant::now();
        let mut grid = Grid::default();
        grid.begin("xyz", false);
        grid.begin("", false);
        let first = grid.show(Key::Card("clock".to_owned()), now);
        let second = grid.show(Key::Card("weather".to_owned()), now);
        assert!(first.opacity <= 0.0 && second.opacity <= 0.0);
        assert!(grid.finish(now, |_, _, _| unreachable!()));
        let next = now + Duration::from_millis(20);
        grid.begin("", false);
        assert!(grid.show(Key::Card("clock".to_owned()), next).opacity > 0.0);
        assert!(grid.show(Key::Card("weather".to_owned()), next).opacity <= 0.0);
        grid.begin("xyz", false);
        assert!(grid.finish(next, |_, _, _| {}));
        grid.begin("xyz", true);
        assert!(!grid.finish(next, |_, _, _| unreachable!()));
        assert_eq!(grid.items.len(), 0);
        grid.begin("", true);
        assert!(grid.show(Key::Card("clock".to_owned()), next).opacity >= 1.0);
        assert!(!grid.finish(next, |_, _, _| unreachable!()));
    }

    #[test]
    fn row_clock_tracks_query_and_last_visible_row() {
        let now = Instant::now();
        let mut rows = Rows::default();
        assert!(rows.update("t", 20, now, false));
        let next = now + Duration::from_millis(20);
        assert!(rows.update("t", 20, next, false));
        assert!(rows.opacity(0, next) > rows.opacity(1, next));
        assert_eq!(stagger(5), stagger(20));
        assert!(rows.update("ta", 1, next, false));
        assert!(rows.opacity(0, next) <= 0.0);
        assert!(!rows.update("ta", 1, next + Duration::from_millis(150), false));
        assert!(!rows.update("tar", 4, next, true));
        assert!(!rows.update("x", 0, next, false));
    }

    #[test]
    fn typing_preserves_utf8_and_retargets_in_flight() {
        let mut typing = Typing::default();
        let now = Instant::now();
        let width = |s: &str| s.chars().count() as f32 * 8.0;
        let first = typing.sample("ş", 2, now, true, width);
        assert!(matches!(first, Some((x, 0, _)) if (x + 8.0).abs() < 0.01));
        let next = now + Duration::from_millis(50);
        let second = typing.sample("şa", 3, next, true, width);
        assert!(matches!(second, Some((x, 2, _)) if (x + 9.0).abs() < 0.01));
        assert!(
            typing
                .sample("şa", 3, next + Duration::from_millis(101), true, width)
                .is_none()
        );
        assert!(typing.sample("", 0, next, false, width).is_none());
    }
}
