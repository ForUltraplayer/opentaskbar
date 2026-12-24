//! Left, right and case rows of the wireless battery flyout.

use std::borrow::Cow;

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{DockSettings, WidgetInsight};
use opentaskbar_ui::flyout::FlyoutBlock;
use opentaskbar_widgets::insights::wireless::{
    WirelessPartRow, WirelessPartStatus, collect_wireless_part_rows,
};
use opentaskbar_widgets::telemetry::BluetoothBatteryDevice;
use opentaskbar_widgets::wireless_history::{EarbudPartKind, WirelessBatteryHistoryStore};

use crate::WidgetRuntime;
use crate::wireless_battery_flyout::{
    format_remaining_full, now_unix_secs, shared_wireless_history,
};

pub(super) fn blocks(
    rt: &WidgetRuntime,
    settings: &DockSettings,
    _is_dark: bool,
) -> Vec<FlyoutBlock> {
    if !settings.insight_enabled(WidgetInsight::WirelessParts) {
        return Vec::new();
    }

    let raw_devices = rt
        .bt_battery
        .lock()
        .map(|cache| cache.devices.clone())
        .unwrap_or_default();
    let ignored = &settings.ignored_wireless_devices;
    let visible_raw: Vec<BluetoothBatteryDevice> = raw_devices
        .into_iter()
        .filter(|d| !crate::bt_is_ignored(ignored, d))
        .collect();

    let now_unix = now_unix_secs();
    let rows = if rt.insights.live {
        let slot = shared_wireless_history();
        let guard = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tracker) = guard.as_ref() {
            collect_wireless_part_rows(&visible_raw, tracker.store(), now_unix)
        } else {
            drop(guard);
            let empty = WirelessBatteryHistoryStore::default();
            collect_wireless_part_rows(&visible_raw, &empty, now_unix)
        }
    } else {
        let empty = WirelessBatteryHistoryStore::default();
        collect_wireless_part_rows(&visible_raw, &empty, now_unix)
    };

    build_part_blocks(&rows)
}

fn part_label(part: EarbudPartKind) -> &'static str {
    match part {
        EarbudPartKind::Left => loc::t(loc::Key::WirelessBatteryEarbudLeft),
        EarbudPartKind::Right => loc::t(loc::Key::WirelessBatteryEarbudRight),
        EarbudPartKind::Case => loc::t(loc::Key::WirelessBatteryEarbudCase),
    }
}

fn format_part_value(status: WirelessPartStatus) -> String {
    match status {
        WirelessPartStatus::Remaining {
            percent,
            remaining_mins,
        } => format!(
            "{} · {}",
            crate::format_percent(u32::from(percent.min(100))),
            format_remaining_full(remaining_mins),
        ),
        WirelessPartStatus::Charging { percent } => format!(
            "{} · {}",
            crate::format_percent(u32::from(percent.min(100))),
            loc::t(loc::Key::WirelessBatteryStateCharging),
        ),
        WirelessPartStatus::Collecting { percent } => format!(
            "{} · {}",
            crate::format_percent(u32::from(percent.min(100))),
            loc::t(loc::Key::WirelessBatteryDetailCollecting),
        ),
        WirelessPartStatus::Coarse { percent } => format!(
            "{} · {}",
            crate::format_percent(u32::from(percent.min(100))),
            loc::t(loc::Key::WirelessBatteryDetailCoarse),
        ),
        WirelessPartStatus::Sleeping => loc::t(loc::Key::WirelessBatteryDetailSleeping).to_owned(),
        WirelessPartStatus::Disconnected => {
            loc::t(loc::Key::WirelessBatteryStateDisconnected).to_owned()
        }
    }
}

fn build_part_blocks(rows: &[WirelessPartRow]) -> Vec<FlyoutBlock> {
    let mut blocks = Vec::with_capacity(rows.len().max(1) + 1);
    blocks.push(super::heading(loc::Key::WirelessBatteryPartsSummary));
    if rows.is_empty() {
        blocks.push(FlyoutBlock::Note(Cow::Borrowed(loc::t(
            loc::Key::WirelessBatteryPartsUnavailable,
        ))));
        return blocks;
    }
    for row in rows {
        let label = loc::t(
            loc::Key::WirelessBatteryPartName.args(&[&row.device_name, part_label(row.part)]),
        );
        blocks.push(FlyoutBlock::StatRow {
            label: Cow::Owned(label),
            value: format_part_value(row.status),
        });
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_parts_shows_unavailable_note() {
        let blocks = build_part_blocks(&[]);
        assert_eq!(
            blocks,
            vec![
                super::super::heading(loc::Key::WirelessBatteryPartsSummary),
                FlyoutBlock::Note(Cow::Borrowed(loc::t(
                    loc::Key::WirelessBatteryPartsUnavailable
                ))),
            ]
        );
    }

    #[test]
    fn part_rows_format_remaining_charging_stale_and_disconnected() {
        let rows = vec![
            WirelessPartRow {
                device_name: "Buds".to_owned(),
                part: EarbudPartKind::Left,
                status: WirelessPartStatus::Remaining {
                    percent: 82,
                    remaining_mins: 150,
                },
            },
            WirelessPartRow {
                device_name: "Buds".to_owned(),
                part: EarbudPartKind::Right,
                status: WirelessPartStatus::Charging { percent: 60 },
            },
            WirelessPartRow {
                device_name: "Buds".to_owned(),
                part: EarbudPartKind::Case,
                status: WirelessPartStatus::Sleeping,
            },
            WirelessPartRow {
                device_name: "Other".to_owned(),
                part: EarbudPartKind::Left,
                status: WirelessPartStatus::Disconnected,
            },
        ];

        let blocks = build_part_blocks(&rows);
        assert_eq!(blocks.len(), 5);
        assert_eq!(
            blocks[1],
            FlyoutBlock::StatRow {
                label: Cow::Owned(loc::t(
                    loc::Key::WirelessBatteryPartName
                        .args(&["Buds", loc::t(loc::Key::WirelessBatteryEarbudLeft)]),
                )),
                value: format!(
                    "{} · {}",
                    crate::format_percent(82),
                    format_remaining_full(150),
                ),
            }
        );
        assert_eq!(
            blocks[2],
            FlyoutBlock::StatRow {
                label: Cow::Owned(loc::t(
                    loc::Key::WirelessBatteryPartName
                        .args(&["Buds", loc::t(loc::Key::WirelessBatteryEarbudRight)]),
                )),
                value: format!(
                    "{} · {}",
                    crate::format_percent(60),
                    loc::t(loc::Key::WirelessBatteryStateCharging),
                ),
            }
        );
        // Stale / sleeping and disconnected parts must never show a live-looking percent.
        assert_eq!(
            blocks[3],
            FlyoutBlock::StatRow {
                label: Cow::Owned(loc::t(
                    loc::Key::WirelessBatteryPartName
                        .args(&["Buds", loc::t(loc::Key::WirelessBatteryEarbudCase)]),
                )),
                value: loc::t(loc::Key::WirelessBatteryDetailSleeping).to_owned(),
            }
        );
        assert_eq!(
            blocks[4],
            FlyoutBlock::StatRow {
                label: Cow::Owned(loc::t(
                    loc::Key::WirelessBatteryPartName
                        .args(&["Other", loc::t(loc::Key::WirelessBatteryEarbudLeft)]),
                )),
                value: loc::t(loc::Key::WirelessBatteryStateDisconnected).to_owned(),
            }
        );
    }

    #[test]
    fn disabled_setting_returns_empty() {
        let rt = WidgetRuntime::default();
        let settings = DockSettings::default();
        assert_eq!(blocks(&rt, &settings, true), Vec::<FlyoutBlock>::new());
    }
}
