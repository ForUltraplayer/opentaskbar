//! Opt-in extras appended to existing widget flyouts.
//!
//! Each widget module owns its state and its blocks. This file is the only
//! place that calls them, so an extra that is off costs one settings lookup.

pub mod ai;
pub mod bluetooth;
pub mod finance;
pub mod focus;
pub mod github;
pub mod network;
pub mod screen_time;
pub mod storage;
pub mod system;
pub mod weather;

use std::time::Instant;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::{FlyoutBlock, FlyoutSpec, LiveOutcome};

use crate::WidgetRuntime;

/// State of all extras, shared by every dock of the process.
#[derive(Default)]
pub struct InsightState {
    /// `false` for previews and tests: they must not read or write user files,
    /// send requests, or start workers.
    pub(crate) live: bool,
    pub(crate) ai: ai::State,
    pub(crate) finance: finance::State,
    pub(crate) focus: focus::State,
    pub(crate) github: github::State,
    pub(crate) network: network::State,
    pub(crate) storage: storage::State,
}

impl InsightState {
    pub(crate) fn live() -> Self {
        Self {
            live: true,
            ..Self::default()
        }
    }
}

/// Inputs of one poll pass.
#[derive(Clone, Copy, Debug)]
pub struct PollContext {
    pub now: Instant,
    /// Requests may be sent (online, not deferred, dock not fully hidden).
    pub remote_allowed: bool,
}

impl WidgetRuntime {
    /// Whether `insight` is on and its widget, `widget_id`, is enabled.
    pub(crate) fn insight_active(
        settings: &DockSettings,
        insight: WidgetInsight,
        widget_id: &str,
    ) -> bool {
        settings.insight_enabled(insight) && settings.is_widget_enabled(widget_id)
    }

    /// Runs with the sensor poll. Never blocks: I/O belongs on a worker.
    pub(crate) fn poll_insights(&mut self, settings: &DockSettings, context: PollContext) {
        if !self.insights.live {
            return;
        }
        ai::poll(self, settings, context);
        finance::poll(self, settings, context);
        focus::poll(self, settings, context);
        github::poll(self, settings, context);
        network::poll(self, settings, context);
    }

    /// Runs about once a second while the flyout of `widget_id` is open.
    pub(crate) fn poll_open_insights(&mut self, widget_id: &str, settings: &DockSettings) {
        if !self.insights.live {
            return;
        }
        match widget_id {
            "netspeed" => network::poll_open(self, settings, Instant::now()),
            "storage" => storage::poll_open(self, settings, Instant::now()),
            _ => {}
        }
    }

    /// Appends the enabled extras of `widget_id` to `spec`.
    pub(crate) fn decorate_flyout(
        &self,
        widget_id: &str,
        settings: &DockSettings,
        is_dark: bool,
        mut spec: FlyoutSpec,
    ) -> FlyoutSpec {
        let extra = match crate::canonical_widget_id(widget_id) {
            "weather" => weather::blocks(self, widget_id, settings, is_dark),
            "stats" => system::blocks(self, settings, is_dark),
            "netspeed" => network::blocks(self, settings, is_dark),
            "bluetoothbattery" => bluetooth::blocks(self, settings, is_dark),
            "crypto" | "stockmarket" => finance::blocks(self, widget_id, settings, is_dark),
            "githubactivity" => github::blocks(self, settings, is_dark),
            "screentime" => screen_time::blocks(self, settings, is_dark, &spec),
            "focus" => focus::blocks(self, settings, is_dark),
            "storage" => storage::blocks(self, settings, is_dark),
            _ => Vec::new(),
        };
        spec.blocks.extend(extra);
        spec
    }

    /// [`Self::decorate_flyout`] for the answer to a live flyout event.
    pub(crate) fn decorate_outcome(
        &self,
        widget_id: &str,
        settings: &DockSettings,
        is_dark: bool,
        outcome: LiveOutcome,
    ) -> LiveOutcome {
        match outcome {
            LiveOutcome::Update(spec) => {
                LiveOutcome::Update(self.decorate_flyout(widget_id, settings, is_dark, spec))
            }
            other => other,
        }
    }
}

/// Section heading above an extra.
pub(crate) fn heading(key: loc::Key) -> FlyoutBlock {
    FlyoutBlock::SectionHeading(std::borrow::Cow::Borrowed(loc::t(key)))
}

/// Localized `2 h 5 min` style duration, rounded down to whole minutes.
pub(crate) fn duration_text(minutes: u64) -> String {
    let (hours, rest) = (minutes / 60, minutes % 60);
    match (hours, rest) {
        (0, _) => loc::t(loc::Key::WidgetInsightMinutes.arg(&rest.to_string())),
        (_, 0) => loc::t(loc::Key::WidgetInsightHours.arg(&hours.to_string())),
        _ => loc::t(
            loc::Key::WidgetInsightHoursMinutes.args(&[&hours.to_string(), &rest.to_string()]),
        ),
    }
}
