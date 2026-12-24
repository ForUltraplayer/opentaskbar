//! Goal ring and most used app of the screen time flyout.

use std::borrow::Cow;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::{FlyoutBlock, FlyoutSpec};

use crate::WidgetRuntime;
use crate::insights::{duration_text, heading};

pub(super) fn blocks(
    _rt: &WidgetRuntime,
    settings: &DockSettings,
    is_dark: bool,
    spec: &FlyoutSpec,
) -> Vec<FlyoutBlock> {
    let show_goal_ring = settings.insight_enabled(WidgetInsight::ScreenTimeGoalRing);
    let show_top_app = settings.insight_enabled(WidgetInsight::ScreenTimeTopApp);
    if !show_goal_ring && !show_top_app {
        return Vec::new();
    }

    let Some(panel) = spec.blocks.iter().find_map(|block| match block {
        FlyoutBlock::ScreenTimePanel(panel) => Some(panel.as_ref()),
        _ => None,
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();

    if show_goal_ring {
        let used_secs = panel.selected_day_total_secs;
        let goal_secs = u64::from(settings.screen_time_daily_goal_secs());
        let ratio = if goal_secs == 0 {
            0.0
        } else {
            (used_secs as f32 / goal_secs as f32).clamp(0.0, 1.0)
        };
        let used_text = duration_text(used_secs / 60);
        let goal_text = duration_text(goal_secs / 60);
        let time_text = if panel.selected_day_total_text.is_empty() {
            used_text.clone()
        } else {
            panel.selected_day_total_text.clone()
        };
        let status = loc::t(loc::Key::ScreenTimeGoalUsed.args(&[&used_text, &goal_text]));
        let accent = opentaskbar_design::active_palette(is_dark).accent;

        out.push(heading(loc::Key::ScreenTimeGoalRingDetails));
        out.push(FlyoutBlock::RadialCountdown {
            ratio,
            time_text,
            status: Some(status),
            accent,
        });
    }

    if show_top_app {
        let top_app = panel
            .apps
            .iter()
            .filter(|app| app.seconds > 0)
            .reduce(|best, app| {
                if app.seconds > best.seconds {
                    app
                } else {
                    best
                }
            });
        let value = match top_app {
            Some(app) => format!("{} · {}", app.name, app.duration_text),
            None => loc::t(loc::Key::ScreenTimeNoUsage).to_owned(),
        };
        out.push(FlyoutBlock::StatRow {
            label: Cow::Borrowed(loc::t(loc::Key::ScreenTimeMostUsedApp)),
            value,
        });
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_ui::flyout::{ScreenTimeAppRow, ScreenTimeDayBar, ScreenTimePanelSpec};

    fn dummy_day() -> ScreenTimeDayBar {
        ScreenTimeDayBar {
            accessible_name: String::new(),
            weekday_short: "Thu".to_owned(),
            full_date: "2026-12-24".to_owned(),
            total_secs: 0,
            duration_text: "0m".to_owned(),
            ratio: 0.0,
            is_today: false,
        }
    }

    fn panel_spec(total_secs: u64, total_text: &str, apps: Vec<ScreenTimeAppRow>) -> FlyoutSpec {
        FlyoutSpec {
            atmosphere: None,
            title: Cow::Borrowed("Screen Time"),
            subtitle: None,
            width_dips: 340.0,
            blocks: vec![FlyoutBlock::ScreenTimePanel(Box::new(
                ScreenTimePanelSpec {
                    header_title: "Screen Time".to_owned(),
                    header_badge: String::new(),
                    today_total_secs: 0,
                    today_total_text: "0m".to_owned(),
                    today_subtitle: String::new(),
                    selected_day: 3,
                    selected_day_date: "2026-12-21".to_owned(),
                    selected_day_total_secs: total_secs,
                    selected_day_total_text: total_text.to_owned(),
                    today_tag: "Today".to_owned(),
                    apps,
                    days: std::array::from_fn(|_| dummy_day()),
                    average_ratio: 0.0,
                    footer: String::new(),
                    empty_message: String::new(),
                    tracking_paused: false,
                },
            ))],
        }
    }

    #[test]
    fn disabled_insights_return_no_blocks() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        let spec = panel_spec(3600, "1h", Vec::new());
        assert_eq!(
            blocks(&rt, &settings, true, &spec),
            Vec::<FlyoutBlock>::new()
        );
    }

    #[test]
    fn goal_ring_clamps_ratio_but_keeps_unclamped_text() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::ScreenTimeGoalRing, true);
        settings.set_screen_time_daily_goal_secs(2 * 3600);

        let spec = panel_spec(3 * 3600, "3h 0m", Vec::new());
        let extra = blocks(&rt, &settings, true, &spec);
        assert_eq!(extra.len(), 2);
        assert!(matches!(extra[0], FlyoutBlock::SectionHeading(_)));
        let FlyoutBlock::RadialCountdown {
            ratio,
            ref time_text,
            ref status,
            ..
        } = extra[1]
        else {
            panic!("expected RadialCountdown");
        };
        assert!((ratio - 1.0).abs() < 1e-6);
        assert_eq!(time_text, "3h 0m");
        let status = status.as_deref().unwrap_or("");
        assert!(
            status.contains('3'),
            "status should show unclamped used time: {status}"
        );
        assert!(
            status.contains('2'),
            "status should show goal time: {status}"
        );
    }

    #[test]
    fn top_app_shows_most_used_or_no_usage() {
        let rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::ScreenTimeTopApp, true);

        let empty_spec = panel_spec(0, "0m", Vec::new());
        let empty_extra = blocks(&rt, &settings, false, &empty_spec);
        assert_eq!(empty_extra.len(), 1);
        let FlyoutBlock::StatRow { ref value, .. } = empty_extra[0] else {
            panic!("expected StatRow");
        };
        assert_eq!(value, loc::t(loc::Key::ScreenTimeNoUsage));

        let with_apps = panel_spec(
            5400,
            "1h 30m",
            vec![
                ScreenTimeAppRow {
                    accessible_name: String::new(),
                    exe_key: "editor.exe".to_owned(),
                    name: "Editor".to_owned(),
                    duration_text: "1h 10m".to_owned(),
                    seconds: 4200,
                    ratio: 1.0,
                    icon: None,
                },
                ScreenTimeAppRow {
                    accessible_name: String::new(),
                    exe_key: "browser.exe".to_owned(),
                    name: "Browser".to_owned(),
                    duration_text: "20m".to_owned(),
                    seconds: 1200,
                    ratio: 0.28,
                    icon: None,
                },
            ],
        );
        let app_extra = blocks(&rt, &settings, false, &with_apps);
        let FlyoutBlock::StatRow { ref value, .. } = app_extra[0] else {
            panic!("expected StatRow");
        };
        assert!(value.contains("Editor"));
        assert!(value.contains("1h 10m"));
    }
}
