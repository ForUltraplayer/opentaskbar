//! Wireless & Bluetooth Batteries flyout adapter, shared local history lifecycle,
//! discharge-only forecast formatting, and deterministic sample fixtures.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;
use opentaskbar_ui::chip_spec::{BluetoothChipDevice, WirelessChipState};
use opentaskbar_ui::flyout::{
    FlyoutBlock, FlyoutSpec, WirelessBatteryPanelSpec, WirelessChartLabels, WirelessFlyoutDevice,
    WirelessFlyoutEarbudPart, WirelessFlyoutToast, WirelessFlyoutView,
};
use opentaskbar_widgets::telemetry::{self, BluetoothBatteryDevice, BluetoothDeviceKind};
use opentaskbar_widgets::wireless_history::{
    EarbudPartKind, ForecastOutcome, ForecastUnavailableReason, GroupedWirelessDevice,
    WirelessBatteryHistoryStore, WirelessBatteryHistoryTracker, build_12h_history_buckets,
    estimate_measured_discharge, group_wireless_devices, is_coarse_source_label,
};

use crate::setting_value;

/// [`loc::t`] for runtime keys, owned: this module builds label strings.
fn t_owned(key: &str) -> String {
    loc::t(key).to_owned()
}

/// Exact Layout B flyout width in DIPs.
pub const WIRELESS_BATTERY_FLYOUT_WIDTH_DIPS: f32 = 356.0;

/// Process-wide local wireless battery history tracker slot.
pub type SharedWirelessHistory = Arc<Mutex<Option<WirelessBatteryHistoryTracker>>>;

#[must_use]
pub fn shared_wireless_history() -> SharedWirelessHistory {
    static SLOT: OnceLock<SharedWirelessHistory> = OnceLock::new();
    Arc::clone(SLOT.get_or_init(|| Arc::new(Mutex::new(None))))
}

#[must_use]
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Ensures the local `wireless-battery-history.json` tracker is loaded once per process.
pub fn ensure_wireless_history_loaded() {
    let slot = shared_wireless_history();
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.is_none() {
        *guard = Some(WirelessBatteryHistoryTracker::open_default());
    }
}

/// Feeds a fresh poll batch of live wireless devices into the local history tracker
/// and performs a compact batched disk flush only when the flush interval has elapsed.
pub fn record_wireless_history_rows(rows: &[BluetoothBatteryDevice]) {
    if rows.is_empty() {
        return;
    }
    ensure_wireless_history_loaded();
    let slot = shared_wireless_history();
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(tracker) = guard.as_mut() {
        let now_u = now_unix_secs();
        let now_i = Instant::now();
        let _ = tracker.record_live_rows(rows, now_u, now_i);
    }
}

/// Immediately flushes any pending wireless battery history samples to disk (called on shutdown).
pub fn flush_shared_wireless_history() {
    let slot = shared_wireless_history();
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(tracker) = guard.as_mut()
        && let Err(err) = tracker.flush_now(Instant::now())
    {
        opentaskbar_core::log::warn(format!("Wireless battery history final save failed: {err}"));
    }
}

/// Session state for an open Wireless & Bluetooth Batteries live flyout.
#[derive(Clone, Debug, Default)]
pub struct WirelessFlyoutSession {
    pub selected_device_key: Option<String>,
    pub selected_earbud_part: usize,
    pub last_hidden: Option<(String, Vec<String>)>,
}

/// Formats a compact localized remaining-time string (`~3d 13h`, `~4h`, `~35m`).
#[must_use]
pub fn format_remaining_mini(mins: u32) -> String {
    let mins = mins.max(1);
    let days = mins / (24 * 60);
    let hours = (mins % (24 * 60)) / 60;
    let rem_m = mins % 60;
    if days > 0 {
        if hours > 0 {
            loc::t_fmt(
                "WirelessBatteryEtaDaysHours",
                &[&days.to_string(), &hours.to_string()],
            )
        } else {
            loc::t_fmt("WirelessBatteryEtaDays", &[&days.to_string()])
        }
    } else if hours > 0 {
        loc::t_fmt("WirelessBatteryEtaHours", &[&hours.to_string()])
    } else {
        loc::t_fmt("WirelessBatteryEtaMinutes", &[&rem_m.to_string()])
    }
}

/// Formats a full localized remaining-time string (`~3d 13h left`, `~4h 20m left`, `~35m left`).
#[must_use]
pub fn format_remaining_full(mins: u32) -> String {
    let mins = mins.max(1);
    let days = mins / (24 * 60);
    let hours = (mins % (24 * 60)) / 60;
    let rem_m = mins % 60;
    let span = if days > 0 {
        if hours > 0 {
            loc::t_fmt(
                "WirelessBatterySpanDaysHours",
                &[&days.to_string(), &hours.to_string()],
            )
        } else {
            loc::t_fmt("WirelessBatterySpanDays", &[&days.to_string()])
        }
    } else if hours > 0 && rem_m > 0 {
        loc::t_fmt(
            "AwakeHoursMinutesShort",
            &[&hours.to_string(), &rem_m.to_string()],
        )
    } else if hours > 0 {
        loc::t_fmt("AwakeHoursShort", &[&hours.to_string()])
    } else {
        loc::t_fmt("AwakeMinutesShort", &[&rem_m.to_string()])
    };
    loc::t_fmt("WirelessBatteryRemainingLeft", &[&span])
}

#[must_use]
fn classify_state(
    percent: Option<u8>,
    charging: bool,
    stale: bool,
    connected: bool,
    low_threshold: u8,
) -> WirelessChipState {
    if !connected {
        WirelessChipState::Disconnected
    } else if stale {
        WirelessChipState::Sleeping
    } else if charging {
        WirelessChipState::Charging
    } else {
        let pct = percent.unwrap_or(0);
        if pct <= 10 {
            WirelessChipState::Critical
        } else if low_threshold > 0 && pct <= low_threshold {
            WirelessChipState::Low
        } else {
            WirelessChipState::Normal
        }
    }
}

fn state_priority(state: WirelessChipState) -> u8 {
    match state {
        WirelessChipState::Critical => 0,
        WirelessChipState::Low => 1,
        WirelessChipState::Charging => 2,
        WirelessChipState::Normal => 3,
        WirelessChipState::Sleeping => 4,
        WirelessChipState::Disconnected => 5,
    }
}

fn format_pct_display(percent: Option<u8>, state: WirelessChipState, coarse: bool) -> String {
    if state == WirelessChipState::Disconnected {
        return "—".to_owned();
    }
    let Some(pct) = percent else {
        return "—".to_owned();
    };
    let formatted = crate::format_percent(u32::from(pct.min(100)));
    if coarse || state == WirelessChipState::Sleeping {
        format!("~{formatted}")
    } else {
        formatted
    }
}

fn state_badge_short(state: WirelessChipState, coarse: bool) -> Option<String> {
    match state {
        WirelessChipState::Critical => Some(t_owned("WirelessBatteryStateCritical")),
        WirelessChipState::Low => Some(t_owned("WirelessBatteryStateLow")),
        WirelessChipState::Charging => Some(t_owned("WirelessBatteryStateChargingShort")),
        WirelessChipState::Sleeping => Some(t_owned("WirelessBatteryStateSleepingShort")),
        WirelessChipState::Disconnected => Some(t_owned("WirelessBatteryStateDisconnected")),
        WirelessChipState::Normal if coarse => Some(t_owned("WirelessBatteryStateCoarseShort")),
        WirelessChipState::Normal => None,
    }
}

fn state_badge_full(state: WirelessChipState, coarse: bool) -> Option<String> {
    match state {
        WirelessChipState::Critical => Some(t_owned("WirelessBatteryStateCritical")),
        WirelessChipState::Low => Some(t_owned("WirelessBatteryStateLow")),
        WirelessChipState::Charging => Some(t_owned("WirelessBatteryStateCharging")),
        WirelessChipState::Sleeping => Some(t_owned("WirelessBatteryStateSleeping")),
        WirelessChipState::Disconnected => Some(t_owned("WirelessBatteryStateDisconnected")),
        WirelessChipState::Normal if coarse => Some(t_owned("WirelessBatteryStateCoarse")),
        WirelessChipState::Normal => None,
    }
}

fn connection_labels(source_label: &str) -> (String, String) {
    let lower = source_label.to_ascii_lowercase();
    if lower.is_empty()
        || lower.contains("bluetooth")
        || lower.contains("gatt")
        || lower.contains("pnp")
    {
        (
            t_owned("WirelessBatteryConnBtShort"),
            t_owned("WirelessBatteryConnBtFull"),
        )
    } else {
        (
            t_owned("WirelessBatteryConnReceiverShort"),
            t_owned("WirelessBatteryConnReceiverFull"),
        )
    }
}

fn forecast_outcome_strings(
    outcome: ForecastOutcome,
    state: WirelessChipState,
    coarse: bool,
) -> (String, String, Option<[Option<u8>; 25]>, String) {
    match outcome {
        ForecastOutcome::Ready {
            remaining_mins,
            forecast_25,
            ..
        } => (
            format_remaining_mini(remaining_mins),
            format_remaining_full(remaining_mins),
            Some(forecast_25),
            String::new(),
        ),
        ForecastOutcome::Unavailable(reason) => {
            let (subtitle, no_forecast) = match (state, reason) {
                (WirelessChipState::Disconnected, _)
                | (_, ForecastUnavailableReason::Disconnected) => (
                    t_owned("WirelessBatteryStateDisconnected"),
                    t_owned("WirelessBatteryNoForecastDisconnected"),
                ),
                (WirelessChipState::Sleeping, _) | (_, ForecastUnavailableReason::Sleeping) => (
                    t_owned("WirelessBatteryDetailSleeping"),
                    t_owned("WirelessBatteryNoForecastSleeping"),
                ),
                (WirelessChipState::Charging, _) | (_, ForecastUnavailableReason::Charging) => {
                    (String::new(), t_owned("WirelessBatteryNoHistoryForecast"))
                }
                (_, ForecastUnavailableReason::CoarseLevel) if coarse => (
                    t_owned("WirelessBatteryDetailCoarse"),
                    t_owned("WirelessBatteryNoHistoryForecast"),
                ),
                _ => (
                    t_owned("WirelessBatteryDetailCollecting"),
                    t_owned("WirelessBatteryNoHistoryForecast"),
                ),
            };
            (String::new(), subtitle, None, no_forecast)
        }
    }
}

#[must_use]
pub fn localized_chart_labels() -> WirelessChartLabels {
    WirelessChartLabels {
        axis_start: t_owned("WirelessBatteryAxisStart"),
        axis_now: t_owned("WirelessBatteryAxisNow"),
        axis_end: t_owned("WirelessBatteryAxisEnd"),
        legend_measured: t_owned("WirelessBatteryLegendMeasured"),
        legend_forecast: t_owned("WirelessBatteryLegendForecast"),
        default_with_forecast: t_owned("WirelessBatteryChartRangeBoth"),
        default_measured_only: t_owned("WirelessBatteryChartRangeMeasured"),
        off_label: t_owned("WirelessBatteryChartOff"),
        ago_template: t_owned("WirelessBatteryTimeAgo"),
        later_template: t_owned("WirelessBatteryTimeLater"),
        hours_short: t_owned("AwakeHoursShort"),
        mins_short: t_owned("AwakeMinutesShort"),
        hours_mins_short: t_owned("AwakeHoursMinutesShort"),
        ring_sub_battery: t_owned("WirelessBatteryRingSubBattery"),
        ring_sub_coarse: t_owned("WirelessBatteryRingSubCoarse"),
        chart_accessible_name: t_owned("WirelessBatteryChartAccessible"),
    }
}

fn earbud_part_label(part: EarbudPartKind) -> (&'static str, String) {
    match part {
        EarbudPartKind::Left => ("left", t_owned("WirelessBatteryEarbudLeft")),
        EarbudPartKind::Right => ("right", t_owned("WirelessBatteryEarbudRight")),
        EarbudPartKind::Case => ("case", t_owned("WirelessBatteryEarbudCase")),
    }
}

/// Builds the live Layout B [`FlyoutSpec`] from the current Bluetooth battery cache,
/// local history store, settings, and open flyout session.
#[must_use]
pub fn build_wireless_battery_flyout(
    raw_devices: &[BluetoothBatteryDevice],
    loading: bool,
    history_store: &WirelessBatteryHistoryStore,
    now_unix: u64,
    settings: &DockSettings,
    session: &WirelessFlyoutSession,
) -> FlyoutSpec {
    let ignored = &settings.ignored_wireless_devices;
    let kind_overrides = telemetry::parse_bluetooth_kind_overrides(
        setting_value(settings, "WirelessBatteryKindOverrides").as_ref(),
    );
    let low_threshold = settings.wireless_battery_low_threshold.clamp(0, 100) as u8;

    let visible_raw: Vec<BluetoothBatteryDevice> = raw_devices
        .iter()
        .filter(|d| !crate::bt_is_ignored(ignored, d))
        .cloned()
        .collect();
    let grouped: Vec<GroupedWirelessDevice> = group_wireless_devices(&visible_raw);

    let mut devices: Vec<WirelessFlyoutDevice> = grouped
        .into_iter()
        .map(|g| {
            let probe = BluetoothBatteryDevice {
                id: g.id.clone(),
                name: g.name.clone(),
                percent: u32::from(g.percent),
                kind: g.kind,
                charging: g.charging,
                stale: g.stale,
                connected: g.connected,
                source_label: g.source_label.clone(),
                sampled_at: g.sampled_at,
                secondary_level: g.secondary_level,
            };
            let kind = telemetry::resolve_bluetooth_device_kind(&probe, &kind_overrides);
            let coarse = g.coarse
                || is_coarse_source_label(&g.source_label)
                || history_store.is_coarse_hint(&g.id);
            let state = classify_state(
                Some(g.percent),
                g.charging,
                g.stale,
                g.connected,
                low_threshold,
            );
            let (mut conn_short, conn_full) = connection_labels(&g.source_label);
            let percent_opt = g.connected.then_some(g.percent);
            let percent_text = format_pct_display(percent_opt, state, coarse);

            let earbuds = if g.earbud_parts.is_empty() {
                None
            } else {
                let any_case_charging = g
                    .earbud_parts
                    .iter()
                    .any(|p| p.part == EarbudPartKind::Case && p.charging);
                if any_case_charging {
                    conn_short = format!(
                        "{conn_short} · {}",
                        t_owned("WirelessBatteryCaseChargingShort")
                    );
                }
                let built: Vec<WirelessFlyoutEarbudPart> = g
                    .earbud_parts
                    .into_iter()
                    .map(|p| {
                        let (key, label) = earbud_part_label(p.part);
                        let p_state = classify_state(
                            Some(p.percent),
                            p.charging,
                            p.stale,
                            p.connected,
                            low_threshold,
                        );
                        let p_pct_opt = p.connected.then_some(p.percent);
                        let p_pct_text = format_pct_display(p_pct_opt, p_state, false);
                        let p_samples = history_store.samples_for(&p.id);
                        let mut p_hist = build_12h_history_buckets(&p_samples, now_unix, false);
                        if p_hist[24].is_none() && p.connected {
                            p_hist[24] = Some(p.percent);
                        }
                        let p_outcome = estimate_measured_discharge(
                            &p_samples,
                            now_unix,
                            p.percent,
                            p_state == WirelessChipState::Charging,
                            p_state == WirelessChipState::Sleeping,
                            p_state == WirelessChipState::Disconnected,
                            false,
                        );
                        let (_, p_sub, p_forecast, p_no_fc) =
                            forecast_outcome_strings(p_outcome, p_state, false);
                        let p_badge = state_badge_full(p_state, false);
                        let acc = match p_badge.as_deref() {
                            Some(b) => format!("{label} {p_pct_text}, {b}"),
                            None => format!("{label} {p_pct_text}"),
                        };
                        WirelessFlyoutEarbudPart {
                            key,
                            label,
                            percent: p_pct_opt,
                            percent_text: p_pct_text,
                            state: p_state,
                            detail_subtitle: p_sub,
                            state_badge_full: p_badge,
                            history: p_hist,
                            forecast: p_forecast,
                            no_forecast_reason: p_no_fc,
                            accessible_name: acc,
                        }
                    })
                    .collect();
                Some(built)
            };

            let samples = history_store.samples_for(&g.id);
            let mut hist = build_12h_history_buckets(&samples, now_unix, coarse);
            if hist[24].is_none() && g.connected {
                hist[24] = Some(g.percent);
            }
            let outcome = estimate_measured_discharge(
                &samples,
                now_unix,
                g.percent,
                state == WirelessChipState::Charging,
                state == WirelessChipState::Sleeping,
                state == WirelessChipState::Disconnected,
                coarse,
            );
            let (estimate_mini, detail_subtitle, forecast, no_forecast_reason) =
                forecast_outcome_strings(outcome, state, coarse);
            let badge_short = state_badge_short(state, coarse);
            let badge_full = state_badge_full(state, coarse);
            let mut accessible_name = match badge_full.as_deref() {
                Some(b) => format!("{} {}, {}", g.name, percent_text, b),
                None if !detail_subtitle.is_empty() => {
                    format!("{} {}, {}", g.name, percent_text, detail_subtitle)
                }
                None => format!("{} {}", g.name, percent_text),
            };
            if let Some(spare) = g.secondary_level {
                accessible_name.push_str(", ");
                accessible_name.push_str(&crate::format_percent(u32::from(spare.min(100))));
            }
            let hide_accessible_name = loc::t_fmt("WirelessBatteryHideDeviceNamed", &[&g.name]);

            WirelessFlyoutDevice {
                key: g.id,
                name: g.name,
                kind,
                percent: percent_opt,
                percent_text,
                secondary_level: g.secondary_level,
                state,
                coarse,
                conn_short,
                conn_full,
                estimate_mini,
                detail_subtitle,
                state_badge_short: badge_short,
                state_badge_full: badge_full,
                history: hist,
                forecast,
                no_forecast_reason,
                earbuds,
                accessible_name,
                hide_accessible_name,
            }
        })
        .collect();

    devices.sort_by(|a, b| {
        state_priority(a.state)
            .cmp(&state_priority(b.state))
            .then_with(|| a.percent.unwrap_or(101).cmp(&b.percent.unwrap_or(101)))
    });

    let view = session
        .selected_device_key
        .as_deref()
        .and_then(|key| devices.iter().position(|d| d.key == key))
        .map_or(WirelessFlyoutView::Grid, WirelessFlyoutView::Detail);

    let alert_count = devices
        .iter()
        .filter(|d| {
            matches!(
                d.state,
                WirelessChipState::Low | WirelessChipState::Critical
            )
        })
        .count();
    let header_pill = if devices.is_empty() {
        String::new()
    } else if alert_count > 0 {
        loc::t_fmt(
            "WirelessBatteryCountWithAlerts",
            &[&devices.len().to_string(), &alert_count.to_string()],
        )
    } else {
        loc::t_fmt("WirelessBatteryCountOnly", &[&devices.len().to_string()])
    };

    let all_hidden = devices.is_empty() && !ignored.is_empty();
    let empty_title = if all_hidden {
        t_owned("WirelessBatteryAllHidden")
    } else {
        t_owned("WirelessBatteryEmptyState")
    };
    let empty_action_label = if all_hidden {
        t_owned("WirelessBatteryRestoreAction")
    } else {
        t_owned("WirelessBatteryRefresh")
    };

    let toast = session
        .last_hidden
        .as_ref()
        .map(|(name, _)| WirelessFlyoutToast {
            message: loc::t_fmt("WirelessBatteryHiddenToast", &[name]),
            undo_label: t_owned("WirelessBatteryUndo"),
        });

    let mut chart_labels = localized_chart_labels();
    if let WirelessFlyoutView::Detail(index) = view {
        let device = &devices[index];
        let (name, history, forecast, reason) = device
            .earbuds
            .as_ref()
            .and_then(|parts| parts.get(session.selected_earbud_part))
            .map_or(
                (
                    &device.accessible_name,
                    &device.history,
                    &device.forecast,
                    &device.no_forecast_reason,
                ),
                |part| {
                    (
                        &part.accessible_name,
                        &part.history,
                        &part.forecast,
                        &part.no_forecast_reason,
                    )
                },
            );
        let mut values = vec![chart_labels.chart_accessible_name.clone(), name.clone()];
        for (label, level) in [
            (&chart_labels.axis_start, history[0]),
            (&chart_labels.axis_now, history[24]),
            (
                &chart_labels.axis_end,
                forecast.as_ref().and_then(|points| points[24]),
            ),
        ] {
            if let Some(pct) = level {
                values.push(format!(
                    "{label} {}",
                    opentaskbar_ui::chip_spec::format_percent(u32::from(pct))
                ));
            }
        }
        if !reason.is_empty() {
            values.push(reason.clone());
        }
        chart_labels.chart_accessible_name = values.join(", ");
    }
    let panel = WirelessBatteryPanelSpec {
        header_title: t_owned("WirelessBatteryFlyoutTitle"),
        header_pill,
        back_label: t_owned("WirelessBatteryBackDevices"),
        refreshing_label: t_owned("WirelessBatteryRefreshing"),
        refreshing: loading,
        view,
        selected_earbud_part: session.selected_earbud_part,
        devices,
        empty_title,
        empty_action_label,
        empty_action_is_restore: all_hidden,
        empty_bt_settings_label: t_owned("QuickBluetoothSettings"),
        bt_settings_accessible_name: t_owned("QuickBluetoothSettings"),
        refresh_accessible_name: t_owned("WirelessBatteryRefresh"),
        settings_accessible_name: t_owned("DeveloperConfigure"),
        hide_accessible_name: t_owned("WirelessBatteryHideDevice"),
        toast,
        chart_labels,
        initial_hover_index: None,
    };

    FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: WIRELESS_BATTERY_FLYOUT_WIDTH_DIPS,
        blocks: vec![FlyoutBlock::WirelessBatteryPanel(Box::new(panel))],
    }
}

/// Resolves the physical device IDs to add to `IgnoredWirelessDevices` when hiding
/// the grouped device identified by `key`.
#[must_use]
pub fn member_ids_for_group_key(raw_devices: &[BluetoothBatteryDevice], key: &str) -> Vec<String> {
    let grouped = group_wireless_devices(raw_devices);
    if let Some(found) = grouped.into_iter().find(|g| g.id == key) {
        found.member_ids
    } else {
        vec![key.to_owned()]
    }
}

// ---------------------------------------------------------------------------
// Deterministic sample fixtures (zero third-party brand names) for offscreen
// visual verification and Settings previews.
// ---------------------------------------------------------------------------

/// Mixed-state devices for taskbar appearance PNG renders (Normal, Charging, Low, Critical).
#[must_use]
pub fn sample_wireless_chip_devices_mixed() -> Vec<BluetoothChipDevice> {
    vec![
        BluetoothChipDevice {
            id: "sample-mouse".to_owned(),
            name: "Wireless Mouse".to_owned(),
            kind: BluetoothDeviceKind::Mouse,
            is_earbuds: false,
            percent: 84,
            state: WirelessChipState::Normal,
            classic_low: false,
            coarse: false,
        },
        BluetoothChipDevice {
            id: "sample-keyboard".to_owned(),
            name: "Wireless Keyboard".to_owned(),
            kind: BluetoothDeviceKind::Keyboard,
            is_earbuds: false,
            percent: 68,
            state: WirelessChipState::Charging,
            classic_low: false,
            coarse: false,
        },
        BluetoothChipDevice {
            id: "sample-headset".to_owned(),
            name: "Wireless Headset".to_owned(),
            kind: BluetoothDeviceKind::Headphones,
            is_earbuds: false,
            percent: 16,
            state: WirelessChipState::Low,
            classic_low: true,
            coarse: false,
        },
        BluetoothChipDevice {
            id: "sample-gamepad".to_owned(),
            name: "Game Controller".to_owned(),
            kind: BluetoothDeviceKind::Gamepad,
            is_earbuds: false,
            percent: 8,
            state: WirelessChipState::Critical,
            classic_low: true,
            coarse: false,
        },
    ]
}

fn sample_devices_catalog() -> Vec<WirelessFlyoutDevice> {
    let mouse_hist: [Option<u8>; 25] = [
        Some(94),
        Some(93),
        Some(92),
        Some(92),
        Some(91),
        Some(90),
        Some(90),
        None,
        None,
        None,
        None,
        Some(89),
        Some(89),
        Some(88),
        Some(88),
        Some(87),
        Some(87),
        Some(86),
        Some(86),
        Some(86),
        Some(85),
        Some(85),
        Some(85),
        Some(84),
        Some(84),
    ];
    let mouse_fc: [Option<u8>; 25] = [
        Some(84),
        Some(84),
        Some(83),
        Some(83),
        Some(82),
        Some(82),
        Some(82),
        Some(81),
        Some(81),
        Some(81),
        Some(80),
        Some(80),
        Some(80),
        Some(79),
        Some(79),
        Some(79),
        Some(78),
        Some(78),
        Some(78),
        Some(77),
        Some(77),
        Some(77),
        Some(76),
        Some(76),
        Some(76),
    ];

    let bud_l_hist: [Option<u8>; 25] = [
        Some(100),
        Some(99),
        Some(98),
        Some(98),
        Some(97),
        Some(96),
        Some(95),
        Some(95),
        Some(94),
        Some(93),
        Some(93),
        Some(92),
        Some(91),
        Some(91),
        Some(90),
        Some(89),
        Some(89),
        Some(88),
        Some(87),
        Some(87),
        Some(86),
        Some(86),
        Some(85),
        Some(85),
        Some(84),
    ];
    let bud_l_fc: [Option<u8>; 25] = [
        Some(84),
        Some(82),
        Some(79),
        Some(76),
        Some(73),
        Some(70),
        Some(67),
        Some(64),
        Some(61),
        Some(58),
        Some(55),
        Some(52),
        Some(49),
        Some(46),
        Some(43),
        Some(40),
        Some(37),
        Some(34),
        Some(31),
        Some(28),
        Some(25),
        Some(22),
        Some(19),
        Some(16),
        Some(13),
    ];
    let bud_r_hist: [Option<u8>; 25] = [
        Some(96),
        Some(95),
        Some(94),
        Some(93),
        Some(92),
        Some(91),
        Some(90),
        Some(89),
        Some(88),
        Some(87),
        Some(86),
        Some(85),
        Some(84),
        Some(84),
        Some(83),
        Some(82),
        Some(81),
        Some(81),
        Some(80),
        Some(79),
        Some(79),
        Some(78),
        Some(77),
        Some(77),
        Some(76),
    ];
    let bud_r_fc: [Option<u8>; 25] = [
        Some(76),
        Some(73),
        Some(70),
        Some(67),
        Some(64),
        Some(61),
        Some(58),
        Some(55),
        Some(52),
        Some(49),
        Some(46),
        Some(43),
        Some(40),
        Some(37),
        Some(34),
        Some(31),
        Some(28),
        Some(25),
        Some(22),
        Some(19),
        Some(16),
        Some(13),
        Some(10),
        Some(7),
        Some(4),
    ];
    let case_hist: [Option<u8>; 25] = [
        Some(72),
        Some(70),
        Some(68),
        Some(66),
        Some(63),
        Some(61),
        Some(59),
        Some(57),
        Some(55),
        Some(53),
        Some(51),
        Some(48),
        Some(45),
        Some(43),
        Some(42),
        Some(42),
        Some(42),
        Some(42),
        Some(42),
        Some(42),
        Some(42),
        Some(42),
        Some(42),
        Some(46),
        Some(52),
    ];

    let headset_hist: [Option<u8>; 25] = [
        Some(64),
        Some(62),
        Some(60),
        Some(58),
        Some(56),
        Some(54),
        Some(52),
        Some(50),
        Some(48),
        Some(46),
        Some(44),
        Some(42),
        Some(40),
        Some(38),
        Some(36),
        Some(34),
        Some(32),
        Some(30),
        Some(28),
        Some(26),
        Some(24),
        Some(22),
        Some(20),
        Some(18),
        Some(16),
    ];
    let headset_fc: [Option<u8>; 25] = [
        Some(16),
        Some(14),
        Some(12),
        Some(10),
        Some(8),
        Some(6),
        Some(4),
        Some(2),
        Some(0),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    ];

    let kb_hist: [Option<u8>; 25] = [
        Some(34),
        Some(34),
        Some(33),
        Some(33),
        Some(32),
        Some(32),
        Some(32),
        Some(31),
        Some(31),
        Some(31),
        Some(30),
        Some(30),
        Some(30),
        Some(30),
        Some(30),
        Some(30),
        Some(30),
        Some(34),
        Some(39),
        Some(44),
        Some(49),
        Some(54),
        Some(59),
        Some(64),
        Some(68),
    ];

    let pad_hist: [Option<u8>; 25] = [
        Some(36),
        Some(34),
        Some(33),
        Some(32),
        Some(30),
        Some(29),
        Some(28),
        Some(27),
        Some(25),
        Some(24),
        Some(23),
        Some(22),
        Some(20),
        Some(19),
        Some(18),
        Some(17),
        Some(15),
        Some(14),
        Some(13),
        Some(12),
        Some(11),
        Some(10),
        Some(9),
        Some(8),
        Some(8),
    ];
    let pad_fc: [Option<u8>; 25] = [
        Some(8),
        Some(4),
        Some(0),
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
    ];

    let sleep_hist: [Option<u8>; 25] = [
        Some(60),
        Some(60),
        Some(59),
        Some(59),
        Some(58),
        Some(58),
        Some(58),
        Some(57),
        Some(57),
        Some(57),
        Some(56),
        Some(56),
        Some(56),
        Some(56),
        Some(55),
        Some(55),
        Some(55),
        Some(55),
        Some(54),
        Some(54),
        Some(54),
        None,
        None,
        None,
        None,
    ];

    let coarse_hist: [Option<u8>; 25] = [
        Some(100),
        Some(100),
        Some(100),
        Some(100),
        Some(100),
        Some(100),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
        Some(75),
    ];

    let mut stylus_hist = [None; 25];
    stylus_hist[24] = Some(91);

    let pct_str = |p: u8| crate::format_percent(u32::from(p));
    let no_fc_msg = t_owned("WirelessBatteryNoHistoryForecast");

    vec![
        WirelessFlyoutDevice {
            key: "sample-mouse".to_owned(),
            name: t_owned("WirelessBatterySampleMouse"),
            kind: BluetoothDeviceKind::Mouse,
            percent: Some(84),
            percent_text: pct_str(84),
            secondary_level: None,
            state: WirelessChipState::Normal,
            coarse: false,
            conn_short: t_owned("WirelessBatteryConnReceiverShort"),
            conn_full: t_owned("WirelessBatteryConnReceiverFull"),
            estimate_mini: format_remaining_mini(3 * 24 * 60 + 13 * 60),
            detail_subtitle: format_remaining_full(3 * 24 * 60 + 13 * 60),
            state_badge_short: None,
            state_badge_full: None,
            history: mouse_hist,
            forecast: Some(mouse_fc),
            no_forecast_reason: String::new(),
            earbuds: None,
            accessible_name: format!("{} {}", t_owned("WirelessBatterySampleMouse"), pct_str(84)),
            hide_accessible_name: loc::t_fmt(
                "WirelessBatteryHideDeviceNamed",
                &[&t_owned("WirelessBatterySampleMouse")],
            ),
        },
        WirelessFlyoutDevice {
            key: "sample-earbuds".to_owned(),
            name: t_owned("WirelessBatterySampleEarbuds"),
            kind: BluetoothDeviceKind::Headphones,
            percent: Some(76),
            percent_text: pct_str(76),
            secondary_level: None,
            state: WirelessChipState::Normal,
            coarse: false,
            conn_short: format!(
                "{} · {}",
                t_owned("WirelessBatteryConnBtShort"),
                t_owned("WirelessBatteryCaseChargingShort")
            ),
            conn_full: t_owned("WirelessBatteryConnBtFull"),
            estimate_mini: format_remaining_mini(11 * 60),
            detail_subtitle: format_remaining_full(11 * 60),
            state_badge_short: None,
            state_badge_full: None,
            history: bud_l_hist,
            forecast: Some(bud_l_fc),
            no_forecast_reason: String::new(),
            earbuds: Some(vec![
                WirelessFlyoutEarbudPart {
                    key: "left",
                    label: t_owned("WirelessBatteryEarbudLeft"),
                    percent: Some(84),
                    percent_text: pct_str(84),
                    state: WirelessChipState::Normal,
                    detail_subtitle: format_remaining_full(14 * 60),
                    state_badge_full: None,
                    history: bud_l_hist,
                    forecast: Some(bud_l_fc),
                    no_forecast_reason: String::new(),
                    accessible_name: format!(
                        "{} {}",
                        t_owned("WirelessBatteryEarbudLeft"),
                        pct_str(84)
                    ),
                },
                WirelessFlyoutEarbudPart {
                    key: "right",
                    label: t_owned("WirelessBatteryEarbudRight"),
                    percent: Some(76),
                    percent_text: pct_str(76),
                    state: WirelessChipState::Normal,
                    detail_subtitle: format_remaining_full(12 * 60 + 30),
                    state_badge_full: None,
                    history: bud_r_hist,
                    forecast: Some(bud_r_fc),
                    no_forecast_reason: String::new(),
                    accessible_name: format!(
                        "{} {}",
                        t_owned("WirelessBatteryEarbudRight"),
                        pct_str(76)
                    ),
                },
                WirelessFlyoutEarbudPart {
                    key: "case",
                    label: t_owned("WirelessBatteryEarbudCase"),
                    percent: Some(52),
                    percent_text: pct_str(52),
                    state: WirelessChipState::Charging,
                    // Strictly discharge-only forecast policy: no fabricated charging ETA number.
                    detail_subtitle: String::new(),
                    state_badge_full: Some(t_owned("WirelessBatteryStateCharging")),
                    history: case_hist,
                    forecast: None,
                    no_forecast_reason: no_fc_msg.clone(),
                    accessible_name: format!(
                        "{} {}, {}",
                        t_owned("WirelessBatteryEarbudCase"),
                        pct_str(52),
                        t_owned("WirelessBatteryStateCharging")
                    ),
                },
            ]),
            accessible_name: format!(
                "{} {}",
                t_owned("WirelessBatterySampleEarbuds"),
                pct_str(76)
            ),
            hide_accessible_name: loc::t_fmt(
                "WirelessBatteryHideDeviceNamed",
                &[&t_owned("WirelessBatterySampleEarbuds")],
            ),
        },
        WirelessFlyoutDevice {
            key: "sample-headset".to_owned(),
            name: t_owned("WirelessBatterySampleHeadset"),
            kind: BluetoothDeviceKind::Headphones,
            percent: Some(16),
            percent_text: pct_str(16),
            secondary_level: None,
            state: WirelessChipState::Low,
            coarse: false,
            conn_short: t_owned("WirelessBatteryConnBtShort"),
            conn_full: t_owned("WirelessBatteryConnBtFull"),
            estimate_mini: format_remaining_mini(4 * 60),
            detail_subtitle: format_remaining_full(4 * 60),
            state_badge_short: Some(t_owned("WirelessBatteryStateLow")),
            state_badge_full: Some(t_owned("WirelessBatteryStateLow")),
            history: headset_hist,
            forecast: Some(headset_fc),
            no_forecast_reason: String::new(),
            earbuds: None,
            accessible_name: format!(
                "{} {}, {}",
                t_owned("WirelessBatterySampleHeadset"),
                pct_str(16),
                t_owned("WirelessBatteryStateLow")
            ),
            hide_accessible_name: loc::t_fmt(
                "WirelessBatteryHideDeviceNamed",
                &[&t_owned("WirelessBatterySampleHeadset")],
            ),
        },
        WirelessFlyoutDevice {
            key: "sample-keyboard".to_owned(),
            name: t_owned("WirelessBatterySampleKeyboard"),
            kind: BluetoothDeviceKind::Keyboard,
            percent: Some(68),
            percent_text: pct_str(68),
            secondary_level: None,
            state: WirelessChipState::Charging,
            coarse: false,
            conn_short: t_owned("WirelessBatteryConnBtShort"),
            conn_full: t_owned("WirelessBatteryConnBtFull"),
            estimate_mini: String::new(),
            detail_subtitle: String::new(),
            state_badge_short: Some(t_owned("WirelessBatteryStateChargingShort")),
            state_badge_full: Some(t_owned("WirelessBatteryStateCharging")),
            history: kb_hist,
            forecast: None,
            no_forecast_reason: no_fc_msg.clone(),
            earbuds: None,
            accessible_name: format!(
                "{} {}, {}",
                t_owned("WirelessBatterySampleKeyboard"),
                pct_str(68),
                t_owned("WirelessBatteryStateCharging")
            ),
            hide_accessible_name: loc::t_fmt(
                "WirelessBatteryHideDeviceNamed",
                &[&t_owned("WirelessBatterySampleKeyboard")],
            ),
        },
        WirelessFlyoutDevice {
            key: "sample-gamepad".to_owned(),
            name: t_owned("WirelessBatterySampleGamepad"),
            kind: BluetoothDeviceKind::Gamepad,
            percent: Some(8),
            percent_text: pct_str(8),
            secondary_level: None,
            state: WirelessChipState::Critical,
            coarse: false,
            conn_short: t_owned("WirelessBatteryConnReceiverShort"),
            conn_full: t_owned("WirelessBatteryConnReceiverFull"),
            estimate_mini: format_remaining_mini(45),
            detail_subtitle: format_remaining_full(45),
            state_badge_short: Some(t_owned("WirelessBatteryStateCritical")),
            state_badge_full: Some(t_owned("WirelessBatteryStateCritical")),
            history: pad_hist,
            forecast: Some(pad_fc),
            no_forecast_reason: String::new(),
            earbuds: None,
            accessible_name: format!(
                "{} {}, {}",
                t_owned("WirelessBatterySampleGamepad"),
                pct_str(8),
                t_owned("WirelessBatteryStateCritical")
            ),
            hide_accessible_name: loc::t_fmt(
                "WirelessBatteryHideDeviceNamed",
                &[&t_owned("WirelessBatterySampleGamepad")],
            ),
        },
        WirelessFlyoutDevice {
            key: "sample-mouse2".to_owned(),
            name: t_owned("WirelessBatterySampleMouseSecondary"),
            kind: BluetoothDeviceKind::Mouse,
            percent: Some(54),
            percent_text: format!("~{}", pct_str(54)),
            secondary_level: None,
            state: WirelessChipState::Sleeping,
            coarse: false,
            conn_short: t_owned("WirelessBatteryConnReceiverShort"),
            conn_full: t_owned("WirelessBatteryConnReceiverFull"),
            estimate_mini: String::new(),
            detail_subtitle: t_owned("WirelessBatteryDetailSleeping"),
            state_badge_short: Some(t_owned("WirelessBatteryStateSleepingShort")),
            state_badge_full: Some(t_owned("WirelessBatteryStateSleeping")),
            history: sleep_hist,
            forecast: None,
            no_forecast_reason: t_owned("WirelessBatteryNoForecastSleeping"),
            earbuds: None,
            accessible_name: format!(
                "{} ~{}, {}",
                t_owned("WirelessBatterySampleMouseSecondary"),
                pct_str(54),
                t_owned("WirelessBatteryStateSleeping")
            ),
            hide_accessible_name: loc::t_fmt(
                "WirelessBatteryHideDeviceNamed",
                &[&t_owned("WirelessBatterySampleMouseSecondary")],
            ),
        },
        WirelessFlyoutDevice {
            key: "sample-speaker".to_owned(),
            name: t_owned("WirelessBatterySampleSpeaker"),
            kind: BluetoothDeviceKind::Speaker,
            percent: Some(75),
            percent_text: format!("~{}", pct_str(75)),
            secondary_level: None,
            state: WirelessChipState::Normal,
            coarse: true,
            conn_short: t_owned("WirelessBatteryConnBtShort"),
            conn_full: t_owned("WirelessBatteryConnBtFull"),
            estimate_mini: String::new(),
            detail_subtitle: t_owned("WirelessBatteryDetailCoarse"),
            state_badge_short: Some(t_owned("WirelessBatteryStateCoarseShort")),
            state_badge_full: Some(t_owned("WirelessBatteryStateCoarse")),
            history: coarse_hist,
            forecast: None,
            no_forecast_reason: no_fc_msg.clone(),
            earbuds: None,
            accessible_name: format!(
                "{} ~{}",
                t_owned("WirelessBatterySampleSpeaker"),
                pct_str(75)
            ),
            hide_accessible_name: loc::t_fmt(
                "WirelessBatteryHideDeviceNamed",
                &[&t_owned("WirelessBatterySampleSpeaker")],
            ),
        },
        WirelessFlyoutDevice {
            key: "sample-stylus".to_owned(),
            name: t_owned("WirelessBatterySampleStylus"),
            kind: BluetoothDeviceKind::Generic,
            percent: Some(91),
            percent_text: pct_str(91),
            secondary_level: None,
            state: WirelessChipState::Normal,
            coarse: false,
            conn_short: t_owned("WirelessBatteryConnBtShort"),
            conn_full: t_owned("WirelessBatteryConnBtFull"),
            estimate_mini: String::new(),
            detail_subtitle: t_owned("WirelessBatteryDetailCollecting"),
            state_badge_short: None,
            state_badge_full: None,
            history: stylus_hist,
            forecast: None,
            no_forecast_reason: no_fc_msg,
            earbuds: None,
            accessible_name: format!("{} {}", t_owned("WirelessBatterySampleStylus"), pct_str(91)),
            hide_accessible_name: loc::t_fmt(
                "WirelessBatteryHideDeviceNamed",
                &[&t_owned("WirelessBatterySampleStylus")],
            ),
        },
    ]
}

fn wrap_sample_panel(
    devices: Vec<WirelessFlyoutDevice>,
    view: WirelessFlyoutView,
    selected_earbud_part: usize,
    initial_hover_index: Option<u8>,
    all_hidden: bool,
) -> FlyoutSpec {
    let alerts = devices
        .iter()
        .filter(|d| {
            matches!(
                d.state,
                WirelessChipState::Low | WirelessChipState::Critical
            )
        })
        .count();
    let header_pill = if devices.is_empty() {
        String::new()
    } else if alerts > 0 {
        loc::t_fmt(
            "WirelessBatteryCountWithAlerts",
            &[&devices.len().to_string(), &alerts.to_string()],
        )
    } else {
        loc::t_fmt("WirelessBatteryCountOnly", &[&devices.len().to_string()])
    };
    let panel = WirelessBatteryPanelSpec {
        header_title: t_owned("WirelessBatteryFlyoutTitle"),
        header_pill,
        back_label: t_owned("WirelessBatteryBackDevices"),
        refreshing_label: t_owned("WirelessBatteryRefreshing"),
        refreshing: false,
        view,
        selected_earbud_part,
        devices,
        empty_title: if all_hidden {
            t_owned("WirelessBatteryAllHidden")
        } else {
            t_owned("WirelessBatteryEmptyState")
        },
        empty_action_label: if all_hidden {
            t_owned("WirelessBatteryRestoreAction")
        } else {
            t_owned("WirelessBatteryRefresh")
        },
        empty_action_is_restore: all_hidden,
        empty_bt_settings_label: t_owned("QuickBluetoothSettings"),
        bt_settings_accessible_name: t_owned("QuickBluetoothSettings"),
        refresh_accessible_name: t_owned("WirelessBatteryRefresh"),
        settings_accessible_name: t_owned("DeveloperConfigure"),
        hide_accessible_name: t_owned("WirelessBatteryHideDevice"),
        toast: None,
        chart_labels: localized_chart_labels(),
        initial_hover_index,
    };
    FlyoutSpec {
        atmosphere: None,
        title: std::borrow::Cow::Borrowed(""),
        subtitle: None,
        width_dips: WIRELESS_BATTERY_FLYOUT_WIDTH_DIPS,
        blocks: vec![FlyoutBlock::WirelessBatteryPanel(Box::new(panel))],
    }
}

/// Deterministic Layout B flyout grid fixture with `count` devices (`1`, `4`, or `8`).
#[must_use]
pub fn sample_wireless_flyout_grid(count: usize) -> FlyoutSpec {
    let mut devs = sample_devices_catalog();
    devs.truncate(count.min(devs.len()));
    wrap_sample_panel(devs, WirelessFlyoutView::Grid, 0, None, false)
}

/// Deterministic Layout B detail fixture showing a mouse with off-gap, forecast, and hover at +4 h.
#[must_use]
pub fn sample_wireless_flyout_detail_hover() -> FlyoutSpec {
    wrap_sample_panel(
        sample_devices_catalog(),
        WirelessFlyoutView::Detail(0),
        0,
        Some(32),
        false,
    )
}

/// Deterministic Layout B detail fixture for a newly connected device with insufficient history.
#[must_use]
pub fn sample_wireless_flyout_detail_no_history() -> FlyoutSpec {
    wrap_sample_panel(
        sample_devices_catalog(),
        WirelessFlyoutView::Detail(7),
        0,
        None,
        false,
    )
}

/// Deterministic Layout B detail fixture for multi-part earbuds (`0`=Left, `1`=Right, `2`=Case).
#[must_use]
pub fn sample_wireless_flyout_detail_earbuds(part_idx: usize) -> FlyoutSpec {
    wrap_sample_panel(
        sample_devices_catalog(),
        WirelessFlyoutView::Detail(1),
        part_idx.min(2),
        None,
        false,
    )
}

/// Deterministic Layout B empty-state fixture.
#[must_use]
pub fn sample_wireless_flyout_empty(all_hidden: bool) -> FlyoutSpec {
    wrap_sample_panel(Vec::new(), WirelessFlyoutView::Grid, 0, None, all_hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wireless_panel_tracks_selection_and_hiding_without_polling() {
        let rows = [BluetoothBatteryDevice::new(
            "fixture".into(),
            "Mouse".into(),
            8,
            BluetoothDeviceKind::Mouse,
        )];
        let history = WirelessBatteryHistoryStore::default();
        let mut settings = DockSettings::default();
        let session = WirelessFlyoutSession {
            selected_device_key: Some(rows[0].id.clone()),
            ..Default::default()
        };
        let spec =
            build_wireless_battery_flyout(&rows, true, &history, 100_000, &settings, &session);
        let FlyoutBlock::WirelessBatteryPanel(panel) = &spec.blocks[0] else {
            panic!("missing panel")
        };
        assert!(panel.refreshing);
        assert_eq!(panel.view, WirelessFlyoutView::Detail(0));
        assert!(panel.devices[0].forecast.is_none());
        assert!(panel.chart_labels.chart_accessible_name.contains("Mouse"));
        settings.ignored_wireless_devices = member_ids_for_group_key(&rows, &panel.devices[0].key);
        let spec =
            build_wireless_battery_flyout(&rows, false, &history, 100_000, &settings, &session);
        let FlyoutBlock::WirelessBatteryPanel(panel) = &spec.blocks[0] else {
            panic!("missing panel")
        };
        assert_eq!(panel.view, WirelessFlyoutView::Grid);
        assert!(panel.devices.is_empty() && panel.empty_action_is_restore);
    }

    #[test]
    fn switched_off_headset_with_live_spare_never_shows_zero_and_exposes_secondary_level() {
        use opentaskbar_platform::wireless_battery::{
            BatterySource, WirelessDeviceKind, WirelessReading,
        };

        let reading = WirelessReading {
            id: "steelseries:1038:12E0:BASE".to_owned(),
            name: "Arctis Nova Pro Wireless".to_owned(),
            level_01: -1.0,
            sampled_at: Instant::now(),
            is_connected: false,
            is_charging: false,
            source: BatterySource::SteelSeriesHid,
            stale: false,
            device_kind: WirelessDeviceKind::Headphones,
            secondary_level: Some(0.87),
        };
        let (rows, none_found) = crate::connected_wireless_rows(vec![reading]);
        assert!(!none_found);
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].connected && !rows[0].stale && rows[0].has_live_spare());
        assert_eq!(rows[0].secondary_level, Some(87));

        let history = WirelessBatteryHistoryStore::default();
        let settings = DockSettings::default();
        let session = WirelessFlyoutSession {
            selected_device_key: Some(rows[0].id.clone()),
            ..Default::default()
        };
        let spec =
            build_wireless_battery_flyout(&rows, false, &history, 100_000, &settings, &session);
        let FlyoutBlock::WirelessBatteryPanel(panel) = &spec.blocks[0] else {
            panic!("missing panel")
        };
        assert_eq!(panel.view, WirelessFlyoutView::Detail(0));
        let dev = &panel.devices[0];
        assert_eq!(dev.state, WirelessChipState::Disconnected);
        assert_eq!(dev.percent, None);
        assert_eq!(dev.percent_text, "—");
        assert!(!dev.percent_text.contains('0') && !dev.percent_text.contains("-1"));
        assert_eq!(dev.secondary_level, Some(87));
        assert!(dev.accessible_name.contains("87"));

        // Dock chip view must also keep it Disconnected rather than 0%.
        let runtime = crate::WidgetRuntime::with_settings(&settings);
        if let Ok(mut guard) = runtime.bt_battery.lock() {
            guard.devices = rows;
        }
        let chip_devs = runtime.bluetooth_chip_devices(&settings);
        assert_eq!(chip_devs.len(), 1);
        assert_eq!(chip_devs[0].state, WirelessChipState::Disconnected);
    }
}
