//! Per-part battery rows of grouped devices.

use crate::telemetry::BluetoothBatteryDevice;
use crate::wireless_history::{
    EarbudPartKind, EarbudPartReading, ForecastOutcome, ForecastUnavailableReason,
    WirelessBatteryHistoryStore, estimate_measured_discharge, group_wireless_devices,
};

/// Measured status of one component of a connected split wireless device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WirelessPartStatus {
    /// Connected, live, discharging, with a measured remaining-time estimate.
    Remaining { percent: u8, remaining_mins: u32 },
    /// Connected, live, currently charging.
    Charging { percent: u8 },
    /// Connected, live, discharging, but not enough measured history yet.
    Collecting { percent: u8 },
    /// Connected, live, coarse-step battery reporting.
    Coarse { percent: u8 },
    /// Stale or sleeping reading: must not show a live-looking value.
    Sleeping,
    /// Disconnected or missing reading: must not show a live-looking value.
    Disconnected,
}

/// One display row for a part (Left / Right / Case) of a connected grouped device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WirelessPartRow {
    pub device_name: String,
    pub part: EarbudPartKind,
    pub status: WirelessPartStatus,
}

fn classify_part(
    part: &EarbudPartReading,
    history: &WirelessBatteryHistoryStore,
    now_unix: u64,
) -> WirelessPartStatus {
    if !part.connected {
        return WirelessPartStatus::Disconnected;
    }
    if part.stale {
        return WirelessPartStatus::Sleeping;
    }
    if part.charging {
        return WirelessPartStatus::Charging {
            percent: part.percent,
        };
    }

    let samples = history.samples_for(&part.id);
    match estimate_measured_discharge(&samples, now_unix, part.percent, false, false, false, false)
    {
        ForecastOutcome::Ready { remaining_mins, .. } => WirelessPartStatus::Remaining {
            percent: part.percent,
            remaining_mins,
        },
        ForecastOutcome::Unavailable(ForecastUnavailableReason::Charging) => {
            WirelessPartStatus::Charging {
                percent: part.percent,
            }
        }
        ForecastOutcome::Unavailable(ForecastUnavailableReason::Sleeping) => {
            WirelessPartStatus::Sleeping
        }
        ForecastOutcome::Unavailable(ForecastUnavailableReason::Disconnected) => {
            WirelessPartStatus::Disconnected
        }
        ForecastOutcome::Unavailable(ForecastUnavailableReason::CoarseLevel) => {
            WirelessPartStatus::Coarse {
                percent: part.percent,
            }
        }
        ForecastOutcome::Unavailable(
            ForecastUnavailableReason::NotEnoughHistory
            | ForecastUnavailableReason::ErraticReadings,
        ) => WirelessPartStatus::Collecting {
            percent: part.percent,
        },
    }
}

/// Groups `visible_devices` (already filtered for ignored devices) and produces one
/// [`WirelessPartRow`] per part of each connected split device.
pub fn collect_wireless_part_rows(
    visible_devices: &[BluetoothBatteryDevice],
    history: &WirelessBatteryHistoryStore,
    now_unix: u64,
) -> Vec<WirelessPartRow> {
    let grouped = group_wireless_devices(visible_devices);
    let mut rows = Vec::new();
    for device in grouped {
        if !device.connected || device.earbud_parts.is_empty() {
            continue;
        }
        for part in &device.earbud_parts {
            rows.push(WirelessPartRow {
                device_name: device.name.clone(),
                part: part.part,
                status: classify_part(part, history, now_unix),
            });
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::BluetoothDeviceKind;

    fn bud_device(
        id: &str,
        name: &str,
        percent: u32,
        charging: bool,
        stale: bool,
        connected: bool,
    ) -> BluetoothBatteryDevice {
        BluetoothBatteryDevice {
            id: id.to_owned(),
            name: name.to_owned(),
            percent,
            kind: BluetoothDeviceKind::Headphones,
            source_label: "Bluetooth".to_owned(),
            charging,
            stale,
            connected,
            sampled_at: None,
            secondary_level: None,
        }
    }

    #[test]
    fn charging_stale_and_disconnected_parts_are_classified_distinctly() {
        let now = 200_000u64;
        let devices = vec![
            bud_device(
                "bt:AABBCCDDEEFF#1",
                "Studio Buds (Left)",
                80,
                true,
                false,
                true,
            ),
            bud_device(
                "bt:AABBCCDDEEFF#2",
                "Studio Buds (Right)",
                70,
                false,
                true,
                true,
            ),
            bud_device(
                "bt:AABBCCDDEEFF#3",
                "Studio Buds (Case)",
                50,
                false,
                false,
                false,
            ),
        ];
        let history = WirelessBatteryHistoryStore::default();

        let rows = collect_wireless_part_rows(&devices, &history, now);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].device_name, "Studio Buds");
        assert_eq!(rows[0].part, EarbudPartKind::Left);
        assert_eq!(rows[0].status, WirelessPartStatus::Charging { percent: 80 });
        assert_eq!(rows[1].part, EarbudPartKind::Right);
        assert_eq!(rows[1].status, WirelessPartStatus::Sleeping);
        assert_eq!(rows[2].part, EarbudPartKind::Case);
        assert_eq!(rows[2].status, WirelessPartStatus::Disconnected);
    }

    #[test]
    fn measured_history_yields_remaining_time_and_missing_part_is_omitted() {
        let now = 200_000u64;
        // Only Left and Case are reported (Right is missing).
        let devices = vec![
            bud_device(
                "bt:112233445566#1",
                "Earbuds (Left)",
                80,
                false,
                false,
                true,
            ),
            bud_device(
                "bt:112233445566#3",
                "Earbuds (Case)",
                90,
                false,
                false,
                true,
            ),
        ];
        let mut history = WirelessBatteryHistoryStore::default();
        // Steady 10%/hour discharge over 2 hours for Left -> ~8 hours (480 min) remaining.
        // Readings further apart than `GAP_THRESHOLD_SECS` count as time switched off.
        for (ago, percent) in [(7_200, 100), (5_400, 95), (3_600, 90), (1_800, 85), (0, 80)] {
            history.record_sample("bt:112233445566#1", now - ago, percent, false, false);
        }

        let rows = collect_wireless_part_rows(&devices, &history, now);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].part, EarbudPartKind::Left);
        assert_eq!(
            rows[0].status,
            WirelessPartStatus::Remaining {
                percent: 80,
                remaining_mins: 480,
            }
        );
        assert_eq!(rows[1].part, EarbudPartKind::Case);
        assert_eq!(
            rows[1].status,
            WirelessPartStatus::Collecting { percent: 90 }
        );
    }

    #[test]
    fn non_split_or_disconnected_devices_produce_no_rows() {
        let now = 200_000u64;
        let mouse = BluetoothBatteryDevice {
            id: "bt:998877665544".to_owned(),
            name: "Wireless Mouse".to_owned(),
            percent: 65,
            kind: BluetoothDeviceKind::Mouse,
            source_label: "Bluetooth".to_owned(),
            charging: false,
            stale: false,
            connected: true,
            sampled_at: None,
            secondary_level: None,
        };
        let offline_left = bud_device("bt:001122334455#1", "Buds (Left)", 50, false, false, false);
        let offline_right =
            bud_device("bt:001122334455#2", "Buds (Right)", 50, false, false, false);
        let history = WirelessBatteryHistoryStore::default();

        let rows = collect_wireless_part_rows(&[mouse, offline_left, offline_right], &history, now);
        assert_eq!(rows, Vec::<WirelessPartRow>::new());
    }
}
