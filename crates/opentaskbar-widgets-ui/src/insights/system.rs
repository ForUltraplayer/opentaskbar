//! Mini graphs and temperature of the system flyout.

use std::borrow::Cow;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::{FlyoutBlock, SparkCard};
use opentaskbar_widgets::insights::system::retained_series;

use crate::WidgetRuntime;
use crate::flyout_detail::gallery_tones;
use crate::insights::heading;
use crate::{format_percent, gpu_metrics_visible, telemetry};

/// Names the source: only the graphics temperature can be read.
fn gpu_temperature_label() -> String {
    format!(
        "{} · {}",
        loc::t(loc::Key::StatsGpuShort),
        loc::t(loc::Key::StatsTemperatureCard)
    )
}

pub(super) fn blocks(
    rt: &WidgetRuntime,
    settings: &DockSettings,
    is_dark: bool,
) -> Vec<FlyoutBlock> {
    let show_graphs = settings.insight_enabled(WidgetInsight::StatsMiniGraphs);
    let show_temp = settings.insight_enabled(WidgetInsight::StatsTemperature);
    if !show_graphs && !show_temp {
        return Vec::new();
    }

    let tones = gallery_tones(is_dark);
    let mut out = Vec::new();

    if show_graphs {
        out.push(heading(loc::Key::StatsMiniGraphs));
        let mut cards = vec![SparkCard {
            title: loc::t(loc::Key::StatsCpuShort).to_owned(),
            value: format_percent(rt.cpu_pct),
            subtitle: None,
            badge: None,
            series: retained_series(&rt.stats.cpu_history),
            accent: tones.blue,
        }];
        if gpu_metrics_visible(rt.gpu_samples, rt.gpu_misses) {
            cards.push(SparkCard {
                title: loc::t(loc::Key::StatsGpuShort).to_owned(),
                value: format_percent(rt.gpu_pct),
                subtitle: (!rt.gpu_engine_name.is_empty()).then(|| rt.gpu_engine_name.clone()),
                badge: None,
                series: retained_series(&rt.stats.gpu_history),
                accent: tones.mint,
            });
        }
        cards.push(SparkCard {
            title: loc::t(loc::Key::StatsRamShort).to_owned(),
            value: format_percent(rt.ram_pct),
            subtitle: None,
            badge: None,
            series: retained_series(&rt.stats.ram_history),
            accent: tones.amber,
        });
        out.push(FlyoutBlock::SparkCardGrid(cards));
    }

    if show_temp {
        let unit = settings.effective_stats_temperature_unit();
        if let Some(temp_c) = rt.gpu_temp_c {
            out.push(FlyoutBlock::StatRow {
                label: Cow::Owned(gpu_temperature_label()),
                value: telemetry::format_temperature(f64::from(temp_c), unit),
            });
        } else {
            out.push(heading(loc::Key::StatsTemperatureCard));
            out.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
                loc::Key::StatsTemperatureUnavailable,
            ))));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::settings::TemperatureUnit;

    #[test]
    fn disabled_system_insights_emit_no_blocks() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(blocks(&rt, &settings, true), Vec::<FlyoutBlock>::new());
    }

    #[test]
    fn mini_graphs_omit_gpu_card_when_counter_absent() {
        let mut rt = WidgetRuntime {
            cpu_pct: 25,
            ram_pct: 60,
            ..WidgetRuntime::default()
        };
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::StatsMiniGraphs, true);

        let out = blocks(&rt, &settings, true);
        assert_eq!(out.len(), 2);
        let FlyoutBlock::SparkCardGrid(cards) = &out[1] else {
            panic!("expected SparkCardGrid");
        };
        assert_eq!(cards.len(), 2);

        rt.gpu_samples = 2;
        rt.gpu_misses = 0;
        rt.gpu_pct = 40;
        let out_with_gpu = blocks(&rt, &settings, true);
        let FlyoutBlock::SparkCardGrid(cards) = &out_with_gpu[1] else {
            panic!("expected SparkCardGrid");
        };
        assert_eq!(cards.len(), 3);
    }

    #[test]
    fn temperature_row_formats_value_or_reports_unavailable() {
        let mut rt = WidgetRuntime::default();
        let mut settings = DockSettings::default();
        settings.set_insight_enabled(WidgetInsight::StatsTemperature, true);

        let missing = blocks(&rt, &settings, true);
        assert_eq!(missing.len(), 2);
        assert_eq!(
            missing[1],
            FlyoutBlock::Note(Cow::Borrowed(loc::t(loc::Key::StatsTemperatureUnavailable)))
        );

        rt.gpu_temp_c = Some(60);
        settings.stats_temperature_unit = Some(TemperatureUnit::Fahrenheit);
        let present = blocks(&rt, &settings, true);
        assert_eq!(present.len(), 1);
        assert_eq!(
            present[0],
            FlyoutBlock::StatRow {
                label: Cow::Owned(gpu_temperature_label()),
                value: "140°F".to_owned(),
            }
        );
    }
}
