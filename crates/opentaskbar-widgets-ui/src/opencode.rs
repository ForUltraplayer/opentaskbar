//! OpenCode usage widget chip model, focus ordering, threshold coloring, and width rules.

use opentaskbar_core::settings::{
    AiUsageRing, DEFAULT_OPENCODE_WARNING_THRESHOLD, DockSettings, OPENCODE_WARNING_THRESHOLDS,
    OpenCodeAppearance, OpenCodeFocusPeriod,
};
use opentaskbar_design::{Palette, Rgb};
use opentaskbar_ui::chip_spec::WidgetChipSpec;

use crate::{format_percent, resolved_ai_usage_ring, telemetry};

/// Quota period column tuple carried inside [`WidgetChipSpec::AiOpenCode`].
pub type OpenCodeColumn = (String, String, Option<f32>, Rgb, String);

/// Resolves the semantic color for an OpenCode quota usage ratio (`0.0..=1.0`)
/// against the user's warning threshold (`70`, `75`, `80`, or `90`).
#[must_use]
pub fn opencode_quota_color(pal: &Palette, used: f32, threshold: u8) -> Rgb {
    let pct = (used.clamp(0.0, 1.0) * 100.0).round() as u8;
    let warn_at = threshold.clamp(50, 91);
    if pct >= 92 {
        pal.danger
    } else if pct >= warn_at {
        pal.warning
    } else if pct >= 50 {
        pal.success
    } else {
        pal.widget_blue
    }
}

/// Percentage text and tone of one usage window. The original `Bars` card reports the
/// quota that is left, in the level colors shared with the other provider cards; the
/// opt-in appearances report the quota that is used against the warning threshold.
fn opencode_readout(
    appearance: OpenCodeAppearance,
    used: f32,
    threshold: u8,
    pal: &Palette,
) -> (String, Rgb) {
    let (ratio, color) = match appearance.resolved() {
        OpenCodeAppearance::Bars | OpenCodeAppearance::Unknown => {
            let left = opentaskbar_design::remaining_quota_ratio(used);
            (left, opentaskbar_design::level_color(pal, left))
        }
        _ => (used, opencode_quota_color(pal, used, threshold)),
    };
    (format_percent((ratio * 100.0).round() as u32), color)
}

/// Resolves the sanitized OpenCode warning threshold, defaulting to `75`.
#[must_use]
pub fn opencode_warning_threshold(settings: &DockSettings) -> u8 {
    if OPENCODE_WARNING_THRESHOLDS.contains(&settings.opencode_warning_threshold) {
        settings.opencode_warning_threshold
    } else {
        DEFAULT_OPENCODE_WARNING_THRESHOLD
    }
}

/// Resolves the active OpenCode priority period.
///
/// Honors explicit `opencode_focus_period` selections (`Session`, `Weekly`, `Monthly`),
/// and falls back to any existing `AiUsageRingOverrides` / global `ai_usage_ring`
/// when `opencode_focus_period` is at its default (`Highest`) so legacy profiles keep
/// their prior ordering.
#[must_use]
pub fn opencode_effective_focus_period(settings: &DockSettings) -> OpenCodeFocusPeriod {
    match settings.opencode_focus_period.resolved() {
        OpenCodeFocusPeriod::Highest | OpenCodeFocusPeriod::Unknown => {
            match resolved_ai_usage_ring(settings, "aiusage_opencode") {
                AiUsageRing::Session => OpenCodeFocusPeriod::Session,
                AiUsageRing::Weekly => OpenCodeFocusPeriod::Weekly,
                AiUsageRing::Highest | AiUsageRing::Unknown => OpenCodeFocusPeriod::Highest,
            }
        }
        other => other,
    }
}

/// Stores the user's OpenCode priority period from the widget drawer.
///
/// Legacy per-provider ring overrides for OpenCode are dropped so the typed field is the
/// single source of truth. Picking `Highest` while the global `ai_usage_ring` pins
/// Session/Weekly writes an explicit `Highest` override; otherwise the legacy fallback
/// in [`opencode_effective_focus_period`] would silently keep the global pin and the
/// "closest to limit" option could never be selected.
pub fn apply_opencode_focus_period(settings: &mut DockSettings, period: OpenCodeFocusPeriod) {
    let period = period.resolved();
    settings.opencode_focus_period = period;
    let global_pinned = matches!(
        settings.ai_usage_ring,
        AiUsageRing::Session | AiUsageRing::Weekly
    );
    let ring =
        (period == OpenCodeFocusPeriod::Highest && global_pinned).then_some(AiUsageRing::Highest);
    crate::catalog_ops::set_ai_usage_ring_override(settings, "aiusage_opencode", ring);
}

/// Computes the dock chip width in DIPs for the OpenCode appearance and mode.
///
/// The default `Bars` + non-compact configuration returns `216.0` DIPs, matching the
/// pre-redesign catalog width.
#[must_use]
pub const fn opencode_width_dips(
    appearance: OpenCodeAppearance,
    compact: bool,
    show_reset: bool,
) -> f32 {
    match appearance.resolved() {
        OpenCodeAppearance::Bars | OpenCodeAppearance::Unknown => {
            if compact {
                112.0
            } else {
                216.0
            }
        }
        OpenCodeAppearance::Focus => {
            if compact {
                146.0
            } else {
                182.0
            }
        }
        OpenCodeAppearance::Rings => {
            if compact {
                128.0
            } else if show_reset {
                282.0
            } else {
                240.0
            }
        }
        OpenCodeAppearance::Columns => {
            if compact {
                if show_reset { 134.0 } else { 112.0 }
            } else if show_reset {
                162.0
            } else {
                136.0
            }
        }
        OpenCodeAppearance::Capsules => {
            if compact {
                if show_reset { 144.0 } else { 114.0 }
            } else {
                234.0
            }
        }
        OpenCodeAppearance::Reset => {
            if compact {
                172.0
            } else {
                252.0
            }
        }
    }
}

fn order_labels_for_focus(focus: OpenCodeFocusPeriod) -> [&'static str; 3] {
    match focus.resolved() {
        OpenCodeFocusPeriod::Weekly => ["7d", "30d", "5h"],
        OpenCodeFocusPeriod::Monthly => ["30d", "5h", "7d"],
        OpenCodeFocusPeriod::Session
        | OpenCodeFocusPeriod::Highest
        | OpenCodeFocusPeriod::Unknown => ["5h", "7d", "30d"],
    }
}

fn sort_columns_for_focus(cols: &mut [OpenCodeColumn], focus: OpenCodeFocusPeriod) {
    if focus.resolved() == OpenCodeFocusPeriod::Highest {
        cols.sort_by(|a, b| match (a.2, b.2) {
            (Some(a), Some(b)) => b.total_cmp(&a),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
    }
}

/// Builds the OpenCode dock chip specification from the cached telemetry snapshot
/// without triggering any additional network or disk queries.
#[must_use]
pub fn build_opencode_chip_spec(
    snap: &telemetry::AiUsageSnapshot,
    settings: &DockSettings,
    pal: &Palette,
) -> WidgetChipSpec {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    build_opencode_chip_spec_at(snap, settings, pal, now_secs)
}

/// [`build_opencode_chip_spec`] with an explicit clock: reset countdowns are re-derived
/// from `reset_unix_ms` (like the Claude/Codex chips) instead of freezing at fetch time.
#[must_use]
pub fn build_opencode_chip_spec_at(
    snap: &telemetry::AiUsageSnapshot,
    settings: &DockSettings,
    pal: &Palette,
    now_secs: u64,
) -> WidgetChipSpec {
    let focus = opencode_effective_focus_period(settings);
    let threshold = opencode_warning_threshold(settings);
    let appearance = settings.opencode_appearance.resolved();
    let order_labels = order_labels_for_focus(focus);

    let mut cols: Vec<OpenCodeColumn> = order_labels
        .into_iter()
        .map(|lbl| {
            if let Some(w) = snap.windows.iter().find(|w| w.label == lbl) {
                let used = w.used.clamp(0.0, 1.0);
                let (text, col) = opencode_readout(appearance, used, threshold, pal);
                (
                    crate::ai_period_label(lbl),
                    text,
                    Some(used),
                    col,
                    w.live_reset_text(now_secs),
                )
            } else {
                (
                    crate::ai_period_label(lbl),
                    "–".to_owned(),
                    None,
                    pal.text_secondary,
                    "–".to_owned(),
                )
            }
        })
        .collect();
    sort_columns_for_focus(&mut cols, focus);

    WidgetChipSpec::AiOpenCode {
        columns: cols,
        appearance,
        warning_threshold: threshold,
        show_reset: settings.opencode_show_reset,
        compact: settings.opencode_compact,
    }
}

/// Builds deterministic sample OpenCode columns for the Settings live preview and
/// appearance picker cards (zero network queries).
#[must_use]
pub fn sample_opencode_columns(
    focus: OpenCodeFocusPeriod,
    appearance: OpenCodeAppearance,
    threshold: u8,
    pal: &Palette,
) -> Vec<OpenCodeColumn> {
    const SAMPLES: [(&str, f32, i64); 3] = [
        ("5h", 0.82, 102 * 60),
        ("7d", 0.54, 107 * 3600),
        ("30d", 0.31, 18 * 86400),
    ];
    let order_labels = order_labels_for_focus(focus);
    let mut cols: Vec<OpenCodeColumn> = order_labels
        .into_iter()
        .map(|lbl| {
            let (_, used, reset) = SAMPLES
                .iter()
                .copied()
                .find(|(id, _, _)| *id == lbl)
                .unwrap_or(SAMPLES[0]);
            let (text, color) = opencode_readout(appearance, used, threshold, pal);
            (
                crate::ai_period_label(lbl),
                text,
                Some(used),
                color,
                telemetry::countdown_from_unix(reset, 0).unwrap_or_default(),
            )
        })
        .collect();
    sort_columns_for_focus(&mut cols, focus);
    cols
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot() -> telemetry::AiUsageSnapshot {
        telemetry::AiUsageSnapshot {
            windows: vec![
                telemetry::AiWindowData {
                    label: "5h".to_owned(),
                    used: 0.82,
                    reset_text: "1h 42m".to_owned(),
                    reset_unix_ms: None,
                },
                telemetry::AiWindowData {
                    label: "7d".to_owned(),
                    used: 0.54,
                    reset_text: "4d 11h".to_owned(),
                    reset_unix_ms: None,
                },
                telemetry::AiWindowData {
                    label: "30d".to_owned(),
                    used: 0.31,
                    reset_text: "18d".to_owned(),
                    reset_unix_ms: None,
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn default_opencode_preserves_bars_appearance_and_width() {
        let settings = DockSettings::default();
        let pal = opentaskbar_design::active_palette(true);
        let WidgetChipSpec::AiOpenCode {
            columns,
            appearance,
            warning_threshold,
            show_reset,
            compact,
        } = build_opencode_chip_spec(&sample_snapshot(), &settings, &pal)
        else {
            panic!("expected AiOpenCode");
        };
        assert_eq!(appearance, OpenCodeAppearance::Bars);
        assert_eq!(warning_threshold, 75);
        assert!(show_reset);
        assert!(!compact);
        assert_eq!(columns.len(), 3);
        assert_eq!(columns[0].0, crate::ai_period_label("5h"));
        assert_eq!(opencode_width_dips(appearance, compact, show_reset), 216.0);
    }

    #[test]
    fn bars_report_the_remaining_quota_and_other_looks_the_used_quota() {
        for dark in [false, true] {
            let pal = opentaskbar_design::active_palette(dark);
            for appearance in OpenCodeAppearance::ALL {
                let settings = DockSettings {
                    opencode_appearance: appearance,
                    ..Default::default()
                };
                let WidgetChipSpec::AiOpenCode { columns, .. } =
                    build_opencode_chip_spec(&sample_snapshot(), &settings, &pal)
                else {
                    panic!("expected AiOpenCode");
                };
                let samples = sample_opencode_columns(
                    OpenCodeFocusPeriod::Highest,
                    appearance,
                    DEFAULT_OPENCODE_WARNING_THRESHOLD,
                    &pal,
                );
                let expected = if appearance == OpenCodeAppearance::Bars {
                    [(18, pal.danger), (46, pal.warning), (69, pal.success)]
                } else {
                    [(82, pal.warning), (54, pal.success), (31, pal.widget_blue)]
                }
                .map(|(percent, color)| (format_percent(percent), color));
                for (source, columns) in [("live", &columns), ("sample", &samples)] {
                    let shown: Vec<_> = columns.iter().map(|c| (c.1.clone(), c.3)).collect();
                    assert_eq!(shown, expected, "{source} {appearance:?} dark={dark}");
                }
            }
        }
    }

    #[test]
    fn focus_period_reorders_primary_window() {
        let pal = opentaskbar_design::active_palette(true);
        let snap = sample_snapshot();
        for (focus, expected_first) in [
            (OpenCodeFocusPeriod::Highest, "5h"),
            (OpenCodeFocusPeriod::Session, "5h"),
            (OpenCodeFocusPeriod::Weekly, "7d"),
            (OpenCodeFocusPeriod::Monthly, "30d"),
        ] {
            let settings = DockSettings {
                opencode_focus_period: focus,
                ..Default::default()
            };
            let WidgetChipSpec::AiOpenCode { columns, .. } =
                build_opencode_chip_spec(&snap, &settings, &pal)
            else {
                panic!("expected AiOpenCode");
            };
            assert_eq!(
                columns[0].0,
                crate::ai_period_label(expected_first),
                "focus={focus:?}"
            );
        }
    }

    #[test]
    fn quota_color_respects_warning_threshold_boundaries() {
        let pal = opentaskbar_design::active_palette(true);
        assert_eq!(opencode_quota_color(&pal, 0.31, 75), pal.widget_blue);
        assert_eq!(opencode_quota_color(&pal, 0.54, 75), pal.success);
        assert_eq!(opencode_quota_color(&pal, 0.74, 75), pal.success);
        assert_eq!(opencode_quota_color(&pal, 0.75, 75), pal.warning);
        assert_eq!(opencode_quota_color(&pal, 0.82, 90), pal.success);
        assert_eq!(opencode_quota_color(&pal, 0.90, 90), pal.warning);
        assert_eq!(opencode_quota_color(&pal, 0.92, 90), pal.danger);
    }

    #[test]
    fn reset_countdown_follows_clock_instead_of_fetch_time_text() {
        let pal = opentaskbar_design::active_palette(true);
        let now_secs = 1_800_000_000_u64;
        let mut snap = sample_snapshot();
        snap.windows[0].reset_text = "stale".to_owned();
        snap.windows[0].reset_unix_ms = Some(((now_secs + 2 * 3600 + 5 * 60) * 1000) as i64);
        let WidgetChipSpec::AiOpenCode { columns, .. } =
            build_opencode_chip_spec_at(&snap, &DockSettings::default(), &pal, now_secs)
        else {
            panic!("expected AiOpenCode");
        };
        let session = columns
            .iter()
            .find(|c| c.0 == crate::ai_period_label("5h"))
            .expect("5h column");
        assert_eq!(session.4, snap.windows[0].live_reset_text(now_secs));
        assert_ne!(session.4, "stale");
        let weekly = columns
            .iter()
            .find(|c| c.0 == crate::ai_period_label("7d"))
            .expect("7d column");
        assert_eq!(weekly.4, "4d 11h");
    }

    fn island_for_snapshot(mut snap: telemetry::AiUsageSnapshot) -> crate::IslandDetailSpec {
        let mut runtime = crate::WidgetRuntime::default();
        let meta = telemetry::ai_provider_meta("aiusage_opencode").unwrap();
        snap.has_cred = true;
        runtime
            .ai_usage
            .lock()
            .unwrap()
            .providers
            .insert(meta.id.to_owned(), snap);
        runtime.build_ai_island_detail(meta, &DockSettings::default())
    }

    #[test]
    fn island_refreshes_expired_resets_and_preserves_text_only_windows() {
        use opentaskbar_core::i18n as loc;

        let mut snap = sample_snapshot();
        snap.windows[0].reset_unix_ms = Some(1_000);
        snap.windows[2].reset_text = "–".to_owned();
        let island = island_for_snapshot(snap);
        assert_eq!(
            island.rows[0].value,
            format!("{} · {}", format_percent(18), loc::t(loc::Key::Expired))
        );
        assert_eq!(
            island.rows[1].value,
            format!("{} · 4d 11h", format_percent(46))
        );
        assert_eq!(island.rows[2].value, format_percent(69));
    }

    #[test]
    fn island_localizes_the_leading_period_and_window_labels() {
        let mut snap = sample_snapshot();
        snap.windows[1].used = 0.89;
        snap.windows.push(telemetry::AiWindowData {
            label: "custom".to_owned(),
            used: 0.1,
            ..Default::default()
        });
        let island = island_for_snapshot(snap);
        assert_eq!(
            island.headline,
            format!("{} · {}", crate::ai_period_label("7d"), format_percent(11))
        );
        let labels: Vec<_> = island.rows.iter().map(|row| row.label.as_ref()).collect();
        assert_eq!(
            labels,
            ["7d", "5h", "30d", "custom"].map(crate::ai_period_label)
        );
    }

    #[test]
    fn missing_period_stays_unknown_and_never_leads_highest_focus() {
        let pal = opentaskbar_design::active_palette(true);
        let mut snap = sample_snapshot();
        snap.windows.retain(|w| w.label != "5h");
        let WidgetChipSpec::AiOpenCode { columns, .. } =
            build_opencode_chip_spec(&snap, &DockSettings::default(), &pal)
        else {
            panic!("expected AiOpenCode");
        };
        assert_eq!(columns.len(), 3);
        assert_eq!(columns[0].0, crate::ai_period_label("7d"));
        let missing = columns.last().expect("missing column");
        assert_eq!(missing.0, crate::ai_period_label("5h"));
        assert!(missing.2.is_none());
        assert_eq!(missing.1, "–");
        assert_eq!(missing.4, "–");

        let empty = telemetry::AiUsageSnapshot::default();
        let WidgetChipSpec::AiOpenCode { columns, .. } =
            build_opencode_chip_spec(&empty, &DockSettings::default(), &pal)
        else {
            panic!("expected AiOpenCode");
        };
        assert!(columns.iter().all(|c| c.2.is_none() && c.1 == "–"));
    }

    #[test]
    fn drawer_focus_choice_wins_over_legacy_and_global_rings() {
        let mut settings = DockSettings {
            ai_usage_ring: AiUsageRing::Session,
            ..Default::default()
        };
        settings.extra.insert(
            "AiUsageRingOverrides".into(),
            serde_json::json!({ "aiusage_claude": "Weekly", "aiusage_opencode": "Weekly" }),
        );
        assert_eq!(
            opencode_effective_focus_period(&settings),
            OpenCodeFocusPeriod::Weekly
        );

        apply_opencode_focus_period(&mut settings, OpenCodeFocusPeriod::Highest);
        assert_eq!(
            opencode_effective_focus_period(&settings),
            OpenCodeFocusPeriod::Highest
        );
        assert_eq!(
            resolved_ai_usage_ring(&settings, "aiusage_claude"),
            AiUsageRing::Weekly
        );

        apply_opencode_focus_period(&mut settings, OpenCodeFocusPeriod::Monthly);
        assert_eq!(
            opencode_effective_focus_period(&settings),
            OpenCodeFocusPeriod::Monthly
        );
        assert_eq!(
            settings.extra.get("AiUsageRingOverrides"),
            Some(&serde_json::json!({ "aiusage_claude": "Weekly" }))
        );

        let mut plain = DockSettings::default();
        apply_opencode_focus_period(&mut plain, OpenCodeFocusPeriod::Highest);
        assert!(!plain.extra.contains_key("AiUsageRingOverrides"));
        assert_eq!(
            opencode_effective_focus_period(&plain),
            OpenCodeFocusPeriod::Highest
        );
    }

    #[test]
    fn choosing_highest_updates_the_active_legacy_ring_map() {
        for global in [AiUsageRing::Session, AiUsageRing::Highest] {
            let mut settings = DockSettings {
                ai_usage_ring: global,
                ..Default::default()
            };
            settings.extra.insert(
                "ai_usage_ring_overrides".into(),
                serde_json::json!({"opencode": "Weekly", "AiUsageClaude": "Weekly"}),
            );
            assert_eq!(
                opencode_effective_focus_period(&settings),
                OpenCodeFocusPeriod::Weekly
            );
            apply_opencode_focus_period(&mut settings, OpenCodeFocusPeriod::Highest);
            assert_eq!(
                opencode_effective_focus_period(&settings),
                OpenCodeFocusPeriod::Highest
            );
            assert_eq!(
                resolved_ai_usage_ring(&settings, "aiusage_claude"),
                AiUsageRing::Weekly
            );
            assert_eq!(settings.ai_usage_ring, global);
            assert!(!settings.extra.contains_key("AiUsageRingOverrides"));
        }
    }

    #[test]
    fn compact_widths_are_strictly_narrower_than_full_widths() {
        for appearance in OpenCodeAppearance::ALL {
            for show_reset in [false, true] {
                let full = opencode_width_dips(appearance, false, show_reset);
                let compact = opencode_width_dips(appearance, true, show_reset);
                assert!(
                    compact < full,
                    "{appearance:?} (show_reset={show_reset}): compact {compact} >= full {full}"
                );
            }
        }
    }
}
