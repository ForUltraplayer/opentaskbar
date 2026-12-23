//! Opt-in visual styles, formatting, and width helpers for the System Resources
//! (`stats`) and Storage (`storage`) widgets.
//!
//! `Original` appearances always delegate to the legacy width and drawing paths so
//! existing users see zero layout, metric, or behavior changes by default.

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    DockSettings, StorageAppearance, StorageCapacityUnit, StorageMetric, SystemStatsAppearance,
};
use opentaskbar_design::{Palette, Rgb};
use opentaskbar_ui::chip_spec::StorageChipEntry;
use opentaskbar_widgets::telemetry::{DriveSpace, culture_number};

use crate::catalog_ops::setting_bool;
use crate::format::format_percent;
use crate::registry::{stats_width_dips, storage_width_dips_for};

/// Reference TB promotion threshold (`0.95 TiB`), matching `DriveSpace::format_capacity_pair`.
pub const TB_THRESHOLD_GB: f64 = 972.8;

/// Maximum number of sparkline points copied into `WidgetChipSpec::SystemStats`
/// when `SystemStatsAppearance::Sparklines` is active.
pub const SPARKLINE_POINTS: usize = 16;

/// Accent color for an opt-in System Resources meter (`>= 80%` warning, `>= 90%` danger).
#[must_use]
pub fn stats_opt_in_tone(pal: &Palette, pct: u32, base: Rgb, alert_colors: bool) -> Rgb {
    if alert_colors {
        if pct >= 90 {
            return pal.danger;
        }
        if pct >= 80 {
            return pal.warning;
        }
    }
    base
}

/// Accent color for an opt-in Storage drive (`>= 75%` warning, `>= 90%` danger).
#[must_use]
pub fn storage_opt_in_tone(pal: &Palette, used_ratio: f32, alert_colors: bool) -> Rgb {
    if alert_colors {
        if used_ratio >= 0.90 {
            return pal.danger;
        }
        if used_ratio >= 0.75 {
            return pal.warning;
        }
    }
    pal.accent
}

/// Dynamic System Resources chip width for the selected appearance.
///
/// `Original` returns the exact legacy `stats_width_dips(col_count)`.
#[must_use]
pub fn stats_width_dips_for_appearance(
    appearance: SystemStatsAppearance,
    meter_count: u8,
    has_temp_chip: bool,
) -> f32 {
    let resolved = appearance.resolved();
    if resolved == SystemStatsAppearance::Original {
        let total = meter_count
            .saturating_add(u8::from(has_temp_chip))
            .clamp(1, 4);
        return stats_width_dips(total);
    }
    let meters = f32::from(meter_count.clamp(1, 3));
    let temp_extra = if has_temp_chip { 40.0 } else { 0.0 };
    match resolved {
        SystemStatsAppearance::Original | SystemStatsAppearance::Unknown => {
            stats_width_dips(meter_count.clamp(1, 4))
        }
        SystemStatsAppearance::Columns => (meters * 56.0 + 18.0 + temp_extra).max(76.0),
        SystemStatsAppearance::Sparklines => (meters * 72.0 + 18.0 + temp_extra).max(96.0),
        SystemStatsAppearance::Rings => (meters * 58.0 + 18.0 + temp_extra).max(80.0),
        SystemStatsAppearance::InlineCompact => {
            (28.0 + meters * 48.0 + (meters - 1.0).max(0.0) * 8.0 + temp_extra).max(84.0)
        }
        SystemStatsAppearance::StackedBars => 144.0,
        SystemStatsAppearance::DominantCapsule => {
            let others = (meters - 1.0).max(0.0);
            (86.0 + others * 48.0 + if has_temp_chip { 34.0 } else { 0.0 }).max(138.0)
        }
    }
}

/// Dynamic Storage chip width for the selected appearance.
///
/// `Original` returns the exact legacy `storage_width_dips_for(...)`.
#[must_use]
pub fn storage_width_dips_for_appearance(
    appearance: StorageAppearance,
    shown_drive_count: usize,
    all_drive_count: usize,
    primary_only: bool,
    density_compact: bool,
) -> f32 {
    let resolved = appearance.resolved();
    if resolved == StorageAppearance::Original {
        return storage_width_dips_for(all_drive_count, primary_only, density_compact);
    }
    if all_drive_count == 0 {
        return 76.0;
    }
    let shown = shown_drive_count.clamp(1, 3) as f32;
    let all = all_drive_count.clamp(1, 3) as f32;
    match resolved {
        StorageAppearance::Original | StorageAppearance::Unknown => {
            storage_width_dips_for(all_drive_count, primary_only, density_compact)
        }
        StorageAppearance::DriveBar => {
            if shown_drive_count <= 1 {
                122.0
            } else {
                (shown * 86.0 + 18.0).max(122.0)
            }
        }
        StorageAppearance::RingGauge => {
            let visible = shown_drive_count.clamp(1, 2) as f32;
            (visible * 96.0 + 16.0).max(114.0)
        }
        StorageAppearance::CompactBadge => (30.0 + shown * 84.0).max(118.0),
        StorageAppearance::SplitRatio => {
            let visible = shown_drive_count.clamp(1, 2) as f32;
            (visible * 108.0 + 16.0).max(126.0)
        }
        StorageAppearance::MultiStrip => (all * 56.0 + 18.0).max(90.0),
        StorageAppearance::FillCapsule => 154.0,
    }
}

/// Formats a single capacity value (`GB` or `TB` depending on `unit` and `total_gb`).
#[must_use]
pub fn format_storage_value(gb: f64, total_gb: f64, unit: StorageCapacityUnit) -> String {
    let use_tb = unit.resolved() == StorageCapacityUnit::Auto && total_gb >= TB_THRESHOLD_GB;
    if use_tb {
        format!("{} TB", culture_number(gb / 1024.0, 1))
    } else {
        format!("{} GB", culture_number(gb, 0))
    }
}

/// Formats a `free / total` capacity pair according to `unit`.
#[must_use]
pub fn format_storage_pair(drive: &DriveSpace, unit: StorageCapacityUnit) -> String {
    let use_tb = unit.resolved() == StorageCapacityUnit::Auto && drive.total_gb >= TB_THRESHOLD_GB;
    if use_tb {
        format!(
            "{} / {} TB",
            culture_number(drive.free_gb / 1024.0, 1),
            culture_number(drive.total_gb / 1024.0, 1)
        )
    } else {
        format!(
            "{} / {} GB",
            culture_number(drive.free_gb, 0),
            culture_number(drive.total_gb, 0)
        )
    }
}

/// Formats the selected metric for a drive in full or compact form.
#[must_use]
pub fn format_storage_metric(
    drive: &DriveSpace,
    metric: StorageMetric,
    unit: StorageCapacityUnit,
    compact: bool,
) -> String {
    let used_gb = (drive.total_gb - drive.free_gb).max(0.0);
    let used_pct = ((used_gb / drive.total_gb.max(1.0)) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u32;
    match metric.resolved() {
        StorageMetric::Used => {
            let value = format_storage_value(used_gb, drive.total_gb, unit);
            if compact {
                value
            } else {
                loc::t_fmt("StorageUsedValue", &[&value])
            }
        }
        StorageMetric::Pair => format_storage_pair(drive, unit),
        StorageMetric::Percent => format_percent(used_pct),
        StorageMetric::Free | StorageMetric::Unknown => {
            let value = format_storage_value(drive.free_gb, drive.total_gb, unit);
            if compact {
                value
            } else {
                loc::t_fmt("StorageFreeValue", &[&value])
            }
        }
    }
}

/// Selects the drives visible for opt-in Storage appearances and builds rich entries.
///
/// Returns `(selected_entries, all_entries, show_all_drives)`.
#[must_use]
pub fn build_storage_entries(
    fixed_drives: &[DriveSpace],
    settings: &DockSettings,
) -> (Vec<StorageChipEntry>, Vec<StorageChipEntry>, bool) {
    let metric = settings.storage_metric.resolved();
    let unit = settings.storage_capacity_unit.resolved();
    let filter_letter = settings.normalized_storage_drive_filter();
    let primary_only = setting_bool(settings, "StorageCompactMode", false);
    let show_all_drives = filter_letter.is_none() && !primary_only && fixed_drives.len() > 1;

    let to_entry = |drive: &DriveSpace, multi: bool, focused: bool| -> StorageChipEntry {
        let used_gb = (drive.total_gb - drive.free_gb).max(0.0);
        let used_ratio = (used_gb / drive.total_gb.max(1.0)).clamp(0.0, 1.0) as f32;
        StorageChipEntry {
            letter: format!("{}:", drive.letter),
            metric_text: format_storage_metric(drive, metric, unit, multi),
            compact_text: format_storage_metric(drive, metric, unit, true),
            pair_text: format_storage_pair(drive, unit),
            used_ratio,
            focused,
        }
    };

    let matched_filter = filter_letter.filter(|letter| {
        fixed_drives
            .iter()
            .any(|d| d.letter.eq_ignore_ascii_case(letter))
    });

    let all_entries: Vec<StorageChipEntry> = fixed_drives
        .iter()
        .take(3)
        .enumerate()
        .map(|(index, drive)| {
            let focused = match matched_filter {
                Some(letter) => drive.letter.eq_ignore_ascii_case(&letter),
                None => {
                    if filter_letter.is_some() || primary_only {
                        index == 0
                    } else {
                        true
                    }
                }
            };
            to_entry(drive, fixed_drives.len() > 1, focused)
        })
        .collect();

    let selected_slice: Vec<&DriveSpace> = if let Some(letter) = filter_letter {
        fixed_drives
            .iter()
            .find(|d| d.letter.eq_ignore_ascii_case(&letter))
            .or_else(|| fixed_drives.first())
            .into_iter()
            .collect()
    } else if primary_only {
        fixed_drives.iter().take(1).collect()
    } else {
        fixed_drives.iter().take(3).collect()
    };

    let multi = selected_slice.len() > 1;
    let selected_entries = selected_slice
        .into_iter()
        .map(|drive| to_entry(drive, multi, true))
        .collect();

    (selected_entries, all_entries, show_all_drives)
}

/// Extracts up to `SPARKLINE_POINTS` trailing normalized samples from a history slice.
#[must_use]
pub fn trailing_sparkline_samples(history: &[f32]) -> Vec<f32> {
    if history.is_empty() {
        return Vec::new();
    }
    let start = history.len().saturating_sub(SPARKLINE_POINTS);
    history[start..].iter().map(|v| v.clamp(0.0, 1.0)).collect()
}

/// Deterministic sample sparkline curves for Settings preview cards (no polling).
#[must_use]
pub fn sample_stats_histories(count: usize) -> Vec<Vec<f32>> {
    const CURVES: [&[f32]; 3] = [
        &[
            0.22, 0.26, 0.31, 0.28, 0.35, 0.42, 0.38, 0.33, 0.29, 0.36, 0.40, 0.34,
        ],
        &[
            0.58, 0.59, 0.60, 0.60, 0.61, 0.62, 0.62, 0.61, 0.62, 0.63, 0.62, 0.62,
        ],
        &[
            0.30, 0.34, 0.41, 0.45, 0.52, 0.49, 0.44, 0.47, 0.51, 0.50, 0.46, 0.48,
        ],
    ];
    (0..count.min(3)).map(|idx| CURVES[idx].to_vec()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_drives() -> Vec<DriveSpace> {
        vec![
            DriveSpace {
                letter: 'C',
                free_gb: 118.4,
                total_gb: 476.0,
            },
            DriveSpace {
                letter: 'D',
                free_gb: 1126.4,
                total_gb: 1863.0,
            },
            DriveSpace {
                letter: 'E',
                free_gb: 82.0,
                total_gb: 931.5,
            },
        ]
    }

    #[test]
    fn original_appearances_preserve_exact_legacy_widths() {
        for cols in 1..=4 {
            assert_eq!(
                stats_width_dips_for_appearance(SystemStatsAppearance::Original, cols, false),
                stats_width_dips(cols)
            );
        }
        assert_eq!(
            stats_width_dips_for_appearance(SystemStatsAppearance::Original, 3, true),
            stats_width_dips(4)
        );
        for drives in 0..=3 {
            for primary_only in [false, true] {
                for density_compact in [false, true] {
                    assert_eq!(
                        storage_width_dips_for_appearance(
                            StorageAppearance::Original,
                            drives,
                            drives,
                            primary_only,
                            density_compact,
                        ),
                        storage_width_dips_for(drives, primary_only, density_compact)
                    );
                }
            }
        }
    }

    #[test]
    fn capacity_unit_auto_promotes_at_972_8_gib_while_gb_only_keeps_gb() {
        let drives = sample_drives();
        let d_auto = format_storage_pair(&drives[1], StorageCapacityUnit::Auto);
        let d_gb = format_storage_pair(&drives[1], StorageCapacityUnit::GbOnly);
        assert!(d_auto.ends_with("TB"), "expected TB for 1863 GB: {d_auto}");
        assert!(d_gb.ends_with("GB"), "expected GB for GbOnly: {d_gb}");

        let c_auto = format_storage_pair(&drives[0], StorageCapacityUnit::Auto);
        assert!(c_auto.ends_with("GB"), "expected GB for 476 GB: {c_auto}");
    }

    #[test]
    fn drive_filter_selects_single_drive_and_marks_focus_in_all_entries() {
        let drives = sample_drives();
        let settings = DockSettings {
            storage_drive_filter: "d".to_owned(),
            storage_metric: StorageMetric::Percent,
            ..DockSettings::default()
        };
        let (selected, all, show_all) = build_storage_entries(&drives, &settings);
        assert!(!show_all);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].letter, "D:");
        assert_eq!(all.len(), 3);
        assert!(!all[0].focused);
        assert!(all[1].focused);
        assert!(!all[2].focused);
    }

    #[test]
    fn alert_tones_respect_toggle_and_thresholds() {
        let pal = opentaskbar_design::active_palette(true);
        let base = pal.widget_blue;
        assert_eq!(stats_opt_in_tone(&pal, 79, base, true), base);
        assert_eq!(stats_opt_in_tone(&pal, 80, base, true), pal.warning);
        assert_eq!(stats_opt_in_tone(&pal, 90, base, true), pal.danger);
        assert_eq!(stats_opt_in_tone(&pal, 95, base, false), base);

        assert_eq!(storage_opt_in_tone(&pal, 0.74, true), pal.accent);
        assert_eq!(storage_opt_in_tone(&pal, 0.75, true), pal.warning);
        assert_eq!(storage_opt_in_tone(&pal, 0.90, true), pal.danger);
        assert_eq!(storage_opt_in_tone(&pal, 0.95, false), pal.accent);
    }

    #[test]
    fn ejected_filtered_drive_falls_back_focus_to_first_available_drive() {
        let drives = sample_drives();
        let settings = DockSettings {
            storage_drive_filter: "Z".to_owned(),
            ..DockSettings::default()
        };
        let (selected, all, show_all) = build_storage_entries(&drives, &settings);
        assert!(!show_all);
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].letter, "C:");
        assert!(all[0].focused);
        assert!(!all[1].focused);
        assert!(!all[2].focused);
    }

    #[test]
    fn empty_drives_list_produces_empty_entries_and_safe_fallback_width() {
        let settings = DockSettings {
            storage_appearance: StorageAppearance::MultiStrip,
            ..DockSettings::default()
        };
        let (selected, all, show_all) = build_storage_entries(&[], &settings);
        assert_eq!(selected.len(), 0);
        assert_eq!(all.len(), 0);
        assert!(!show_all);
        assert_eq!(
            storage_width_dips_for_appearance(StorageAppearance::MultiStrip, 0, 0, false, false),
            76.0
        );
    }
}
