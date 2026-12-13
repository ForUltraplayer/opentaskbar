//! Semantic moods and contrast-safe header palettes for all reactive built-in flyouts.
//!
//! Unifies the reactive atmospheres for Audio, NetSpeed, Storage, Focus, Stopwatch,
//! Countdown, DayProgress, QuickSettings, Battery, Bluetooth, SystemStats (Thermal),
//! and Brightness behind one WCAG AA contrast-verified palette builder.

use super::atmosphere::{SurfaceAtmosphere, lerp_rgb};
use crate::design::Rgb;
use crate::widgets::media_ambient::AmbientPalette;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum AudioMood {
    Muted,
    Quiet,
    Balanced,
    Loud,
}

impl AudioMood {
    #[must_use]
    pub const fn from_output(volume: u32, muted: bool) -> Self {
        match (muted, volume) {
            (true, _) | (_, 0) => Self::Muted,
            (_, 1..=35) => Self::Quiet,
            (_, 36..=75) => Self::Balanced,
            _ => Self::Loud,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum NetworkMood {
    Offline,
    Idle,
    Active,
    HighThroughput,
}

impl NetworkMood {
    #[must_use]
    pub fn from_sample(download: Option<u64>, upload: Option<u64>, testing: bool) -> Self {
        // The network sampler reports bytes per second. Use decimal MB/s.
        let combined = download.unwrap_or(0).saturating_add(upload.unwrap_or(0));
        if testing || combined >= 25_000_000 {
            Self::HighThroughput
        } else if combined >= 1_000_000 {
            Self::Active
        } else if download.is_some() || upload.is_some() {
            Self::Idle
        } else {
            Self::Offline
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum StorageMood {
    Healthy,
    Filling,
    Critical,
}

impl StorageMood {
    #[must_use]
    pub fn from_usage(ratio: f64) -> Self {
        if ratio >= 0.90 {
            Self::Critical
        } else if ratio >= 0.75 {
            Self::Filling
        } else {
            Self::Healthy
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum FocusMood {
    Idle,
    Focusing,
    Break,
    Paused,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum TimerMood {
    Idle,
    Running,
    Paused,
}

impl TimerMood {
    #[must_use]
    pub const fn from_stopwatch(running: bool, has_elapsed: bool) -> Self {
        match (running, has_elapsed) {
            (true, _) => Self::Running,
            (false, true) => Self::Paused,
            (false, false) => Self::Idle,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum CountdownMood {
    Idle,
    Running,
    FinalMinute,
    Finished,
}

impl CountdownMood {
    #[must_use]
    pub const fn from_remaining(running: bool, remaining: u64, total: u64) -> Self {
        match (running, remaining) {
            (_, 0) if total > 0 => Self::Finished,
            (true, 1..=60) => Self::FinalMinute,
            (true, _) => Self::Running,
            (false, _) => Self::Idle,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum DayArcPhase {
    Dawn,
    Morning,
    Midday,
    Sunset,
    Night,
}

impl DayArcPhase {
    #[must_use]
    pub const fn from_hour(hour: u32) -> Self {
        match hour {
            5..=8 => Self::Dawn,
            9..=11 => Self::Morning,
            12..=16 => Self::Midday,
            17..=20 => Self::Sunset,
            _ => Self::Night,
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BatteryMood {
    Charging,
    Healthy,
    Low,
    Critical,
    PowerSaver,
}

impl BatteryMood {
    #[must_use]
    pub const fn from_telemetry(percent: u32, charging: bool, power_saver: bool) -> Self {
        if charging {
            Self::Charging
        } else if power_saver {
            Self::PowerSaver
        } else if percent < 20 {
            Self::Critical
        } else if percent < 50 {
            Self::Low
        } else {
            Self::Healthy
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BluetoothMood {
    Connected,
    LowDevice,
    Idle,
}

impl BluetoothMood {
    #[must_use]
    pub fn from_percents(percents: &[u32]) -> Self {
        if percents.is_empty() {
            Self::Idle
        } else if percents.iter().any(|&pct| pct < 20) {
            Self::LowDevice
        } else {
            Self::Connected
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ThermalLoad {
    Cool,
    Active,
    Hot,
}

impl ThermalLoad {
    #[must_use]
    pub const fn from_metrics(cpu_pct: u32, gpu_pct: u32, gpu_temp_c: Option<u32>) -> Self {
        let peak_load = if cpu_pct >= gpu_pct { cpu_pct } else { gpu_pct };
        let temp_hot = matches!(gpu_temp_c, Some(t) if t >= 80);
        let temp_active = matches!(gpu_temp_c, Some(t) if t >= 65);
        if peak_load > 80 || temp_hot {
            Self::Hot
        } else if peak_load >= 50 || temp_active {
            Self::Active
        } else {
            Self::Cool
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum BrightnessMood {
    Dim,
    Balanced,
    Bright,
    NightWarm,
}

impl BrightnessMood {
    #[must_use]
    pub fn from_levels(levels: impl Iterator<Item = u8>, night_light: bool) -> Self {
        if night_light {
            return Self::NightWarm;
        }
        let (sum, count) = levels.fold((0_u32, 0_u32), |(sum, count), level| {
            (sum + u32::from(level), count + 1)
        });
        if count == 0 {
            return Self::Balanced;
        }
        match (sum + count / 2) / count {
            0..=30 => Self::Dim,
            31..=74 => Self::Balanced,
            _ => Self::Bright,
        }
    }
}

impl SurfaceAtmosphere {
    /// Source colors double as the identity of each mood. The accent retains more
    /// chroma than the wash because the renderer keeps it in a dedicated pocket.
    pub(super) fn builtin_colors(self) -> Option<[u32; 3]> {
        use SurfaceAtmosphere::{
            Audio, Battery, Bluetooth, Brightness, Clock, ControlCenter, Countdown, DayProgress,
            Focus, Network, Prayer, Stopwatch, Storage, Thermal, Weather, WorldClock,
        };
        Some(match self {
            Audio(AudioMood::Muted) => [0x0016_1b26, 0x0033_4155, 0x0064_748b],
            Audio(AudioMood::Quiet) => [0x000b_2832, 0x000e_7490, 0x0022_d3ee],
            Audio(AudioMood::Balanced) => [0x0018_143b, 0x004f_46e5, 0x0081_8cf8],
            Audio(AudioMood::Loud) => [0x003b_0d2c, 0x00db_2777, 0x00fb_7185],
            Network(NetworkMood::Offline) => [0x001a_1c24, 0x003b_4252, 0x0071_798c],
            Network(NetworkMood::Idle) => [0x000c_1b33, 0x001d_4ed8, 0x0060_a5fa],
            Network(NetworkMood::Active) => [0x0006_2c3d, 0x0002_84c7, 0x0038_bdf8],
            Network(NetworkMood::HighThroughput) => [0x0005_2e2b, 0x000d_9488, 0x002d_d4bf],
            Storage(StorageMood::Healthy) => [0x000a_2922, 0x0005_9669, 0x0034_d399],
            Storage(StorageMood::Filling) => [0x0033_2009, 0x00d9_7706, 0x00fb_bf24],
            Storage(StorageMood::Critical) => [0x003f_0c17, 0x00dc_2626, 0x00f8_7171],
            Focus(FocusMood::Idle) => [0x001b_1930, 0x0043_38ca, 0x00a5_b4fc],
            Focus(FocusMood::Focusing) => [0x0036_1019, 0x00be_123c, 0x00fb_7185],
            Focus(FocusMood::Break) => [0x0007_2c22, 0x0005_9669, 0x006e_e7b7],
            Focus(FocusMood::Paused) => [0x002d_220e, 0x00b4_5309, 0x00fc_d34d],
            Stopwatch(TimerMood::Idle) => [0x0013_1c2e, 0x0025_63eb, 0x0093_c5fd],
            Stopwatch(TimerMood::Running) => [0x0006_302d, 0x000d_9488, 0x005e_ead4],
            Stopwatch(TimerMood::Paused) => [0x002e_200c, 0x00d9_7706, 0x00fc_d34d],
            Countdown(CountdownMood::Idle) => [0x0017_1a30, 0x004f_46e5, 0x00a5_b4fc],
            Countdown(CountdownMood::Running) => [0x001a_133d, 0x007c_3aed, 0x00c4_b5fd],
            Countdown(CountdownMood::FinalMinute) => [0x0043_1407, 0x00ea_580c, 0x00fb_923c],
            Countdown(CountdownMood::Finished) => [0x003f_0d1c, 0x00e1_1d48, 0x00fb_bf24],
            DayProgress(DayArcPhase::Dawn) => [0x0033_1727, 0x00e1_1d48, 0x00fd_ba74],
            DayProgress(DayArcPhase::Morning) => [0x000c_2f4f, 0x0002_84c7, 0x007d_d3fc],
            DayProgress(DayArcPhase::Midday) => [0x000f_2e59, 0x0025_63eb, 0x00fd_e047],
            DayProgress(DayArcPhase::Sunset) => [0x002e_1233, 0x00c2_410c, 0x00fb_923c],
            DayProgress(DayArcPhase::Night) => [0x000b_1026, 0x0031_2e81, 0x0081_8cf8],
            // Focus takes priority for the wash. Both toggles still appear in the motif.
            ControlCenter { focus: true, .. } => [0x0021_1038, 0x006d_28d9, 0x00c0_84fc],
            ControlCenter {
                night_light: true, ..
            } => [0x002b_1b0e, 0x00b4_5309, 0x00fb_bf24],
            ControlCenter { .. } => [0x000f_172a, 0x001e_3a8a, 0x0038_bdf8],
            Battery(BatteryMood::Charging) => [0x0008_4c41, 0x000d_9488, 0x002d_d4bf],
            Battery(BatteryMood::Healthy) => [0x000b_3b2c, 0x0015_803d, 0x004a_de80],
            Battery(BatteryMood::Low) => [0x0042_2507, 0x00b4_5309, 0x00fb_bf24],
            Battery(BatteryMood::Critical) => [0x0045_0f16, 0x00be_123c, 0x00fb_7185],
            Battery(BatteryMood::PowerSaver) => [0x000f_3b3e, 0x000f_766e, 0x005e_ead4],
            Bluetooth(BluetoothMood::Connected) => [0x000c_2a5c, 0x001d_4ed8, 0x0060_a5fa],
            Bluetooth(BluetoothMood::LowDevice) => [0x001e_1b4b, 0x009f_1239, 0x00fb_7185],
            Bluetooth(BluetoothMood::Idle) => [0x001e_293b, 0x0033_4155, 0x0064_748b],
            Thermal(ThermalLoad::Cool) => [0x000b_2e3d, 0x000e_7490, 0x0038_bdf8],
            Thermal(ThermalLoad::Active) => [0x003b_1d5e, 0x007c_3aed, 0x00f5_9e0b],
            Thermal(ThermalLoad::Hot) => [0x0048_1016, 0x00c2_410c, 0x00fb_923c],
            Brightness(BrightnessMood::Dim) => [0x0011_132b, 0x0031_2e81, 0x0081_8cf8],
            Brightness(BrightnessMood::Balanced) => [0x002b_1e0a, 0x00b4_5309, 0x00fb_bf24],
            Brightness(BrightnessMood::Bright) => [0x000c_2d52, 0x0002_84c7, 0x00fd_e047],
            Brightness(BrightnessMood::NightWarm) => [0x002c_1408, 0x00c2_410c, 0x00fb_923c],
            Prayer(_)
            | Clock(_)
            | Weather(..)
            | WorldClock { .. }
            | SurfaceAtmosphere::Caffeine(_)
            | SurfaceAtmosphere::Developer(_)
            | SurfaceAtmosphere::Analytics(_)
            | SurfaceAtmosphere::Market(_)
            | SurfaceAtmosphere::MediaCover { .. }
            | SurfaceAtmosphere::Calendar(_)
            | SurfaceAtmosphere::KickLive { .. }
            | SurfaceAtmosphere::LiveStream { .. } => return None,
        })
    }

    #[must_use]
    pub(crate) fn has_builtin_header(self) -> bool {
        self.builtin_colors().is_some()
    }

    #[must_use]
    pub(crate) fn builtin_subtitle_ink(dark: bool) -> Rgb {
        if dark { (226, 233, 245) } else { (53, 61, 77) }
    }
}

pub(super) fn builtin_palette(source: [u32; 3], dark: bool) -> AmbientPalette {
    let [base, middle, accent] = source.map(|rgb| {
        let [_, r, g, b] = rgb.to_be_bytes();
        (r, g, b)
    });
    let (colors, accent) = if dark {
        let shadow = (10, 15, 28);
        (
            [
                base,
                lerp_rgb(middle, shadow, 0.45),
                lerp_rgb(accent, shadow, 0.62),
            ],
            lerp_rgb(accent, (255, 255, 255), 0.28),
        )
    } else {
        let paper = (252, 250, 248);
        (
            [
                lerp_rgb(base, paper, 0.91),
                lerp_rgb(middle, paper, 0.77),
                lerp_rgb(accent, paper, 0.62),
            ],
            lerp_rgb(middle, (20, 24, 40), 0.42),
        )
    };
    AmbientPalette {
        colors,
        accent,
        is_monochrome: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::media_ambient::wcag_contrast_ratio;

    #[test]
    fn all_builtin_headers_preserve_three_stops_and_aa_ink() {
        use SurfaceAtmosphere::{
            Audio, Battery, Bluetooth, Brightness, ControlCenter, Countdown, DayProgress, Focus,
            Network, Stopwatch, Storage, Thermal,
        };
        let moods = [
            Audio(AudioMood::Muted),
            Audio(AudioMood::Quiet),
            Audio(AudioMood::Balanced),
            Audio(AudioMood::Loud),
            Network(NetworkMood::Offline),
            Network(NetworkMood::Idle),
            Network(NetworkMood::Active),
            Network(NetworkMood::HighThroughput),
            Storage(StorageMood::Healthy),
            Storage(StorageMood::Filling),
            Storage(StorageMood::Critical),
            Focus(FocusMood::Idle),
            Focus(FocusMood::Focusing),
            Focus(FocusMood::Break),
            Focus(FocusMood::Paused),
            Stopwatch(TimerMood::Idle),
            Stopwatch(TimerMood::Running),
            Stopwatch(TimerMood::Paused),
            Countdown(CountdownMood::Idle),
            Countdown(CountdownMood::Running),
            Countdown(CountdownMood::FinalMinute),
            Countdown(CountdownMood::Finished),
            DayProgress(DayArcPhase::Dawn),
            DayProgress(DayArcPhase::Morning),
            DayProgress(DayArcPhase::Midday),
            DayProgress(DayArcPhase::Sunset),
            DayProgress(DayArcPhase::Night),
            ControlCenter {
                night_light: false,
                focus: false,
            },
            ControlCenter {
                night_light: true,
                focus: false,
            },
            ControlCenter {
                night_light: false,
                focus: true,
            },
            ControlCenter {
                night_light: true,
                focus: true,
            },
            Battery(BatteryMood::Charging),
            Battery(BatteryMood::Healthy),
            Battery(BatteryMood::Low),
            Battery(BatteryMood::Critical),
            Battery(BatteryMood::PowerSaver),
            Bluetooth(BluetoothMood::Connected),
            Bluetooth(BluetoothMood::LowDevice),
            Bluetooth(BluetoothMood::Idle),
            Thermal(ThermalLoad::Cool),
            Thermal(ThermalLoad::Active),
            Thermal(ThermalLoad::Hot),
            Brightness(BrightnessMood::Dim),
            Brightness(BrightnessMood::Balanced),
            Brightness(BrightnessMood::Bright),
            Brightness(BrightnessMood::NightWarm),
        ];
        for scene in moods {
            assert!(scene.has_builtin_header());
            for dark in [false, true] {
                let sky = scene.palette(dark);
                assert!(!sky.is_monochrome);
                assert_ne!(sky.colors[0], sky.colors[1]);
                assert_ne!(sky.colors[1], sky.colors[2]);

                for pair in sky.colors.windows(2) {
                    for step in 0..=100 {
                        let bg = lerp_rgb(pair[0], pair[1], step as f32 / 100.0);
                        for ink in [
                            SurfaceAtmosphere::ink(dark),
                            SurfaceAtmosphere::builtin_subtitle_ink(dark),
                        ] {
                            assert!(
                                wcag_contrast_ratio(ink, bg) >= 4.5,
                                "{scene:?}, dark={dark}, ink={ink:?}, background={bg:?}",
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn reactive_mood_classifiers_follow_live_thresholds() {
        assert_eq!(AudioMood::from_output(95, true), AudioMood::Muted);
        assert_eq!(AudioMood::from_output(0, false), AudioMood::Muted);
        assert_eq!(AudioMood::from_output(35, false), AudioMood::Quiet);
        assert_eq!(AudioMood::from_output(75, false), AudioMood::Balanced);
        assert_eq!(AudioMood::from_output(76, false), AudioMood::Loud);

        assert_eq!(
            NetworkMood::from_sample(None, None, false),
            NetworkMood::Offline
        );
        assert_eq!(
            NetworkMood::from_sample(Some(500_000), None, false),
            NetworkMood::Idle
        );
        assert_eq!(
            NetworkMood::from_sample(Some(2_000_000), None, false),
            NetworkMood::Active
        );
        assert_eq!(
            NetworkMood::from_sample(None, None, true),
            NetworkMood::HighThroughput
        );

        assert_eq!(StorageMood::from_usage(0.74), StorageMood::Healthy);
        assert_eq!(StorageMood::from_usage(0.75), StorageMood::Filling);
        assert_eq!(StorageMood::from_usage(0.90), StorageMood::Critical);

        assert_eq!(
            CountdownMood::from_remaining(false, 0, 300),
            CountdownMood::Finished
        );
        assert_eq!(
            CountdownMood::from_remaining(true, 60, 300),
            CountdownMood::FinalMinute
        );
        assert_eq!(
            CountdownMood::from_remaining(true, 61, 300),
            CountdownMood::Running
        );

        assert_eq!(DayArcPhase::from_hour(6), DayArcPhase::Dawn);
        assert_eq!(DayArcPhase::from_hour(10), DayArcPhase::Morning);
        assert_eq!(DayArcPhase::from_hour(14), DayArcPhase::Midday);
        assert_eq!(DayArcPhase::from_hour(19), DayArcPhase::Sunset);
        assert_eq!(DayArcPhase::from_hour(23), DayArcPhase::Night);

        assert_eq!(
            BatteryMood::from_telemetry(15, true, true),
            BatteryMood::Charging
        );
        assert_eq!(
            BatteryMood::from_telemetry(80, false, true),
            BatteryMood::PowerSaver
        );
        assert_eq!(
            BatteryMood::from_telemetry(19, false, false),
            BatteryMood::Critical
        );
        assert_eq!(
            BatteryMood::from_telemetry(49, false, false),
            BatteryMood::Low
        );
        assert_eq!(
            BatteryMood::from_telemetry(50, false, false),
            BatteryMood::Healthy
        );

        assert_eq!(BluetoothMood::from_percents(&[]), BluetoothMood::Idle);
        assert_eq!(
            BluetoothMood::from_percents(&[85, 15]),
            BluetoothMood::LowDevice
        );
        assert_eq!(
            BluetoothMood::from_percents(&[85, 60]),
            BluetoothMood::Connected
        );

        assert_eq!(
            ThermalLoad::from_metrics(20, 30, Some(50)),
            ThermalLoad::Cool
        );
        assert_eq!(
            ThermalLoad::from_metrics(55, 20, Some(55)),
            ThermalLoad::Active
        );
        assert_eq!(
            ThermalLoad::from_metrics(15, 10, Some(82)),
            ThermalLoad::Hot
        );

        assert_eq!(
            BrightnessMood::from_levels([20].into_iter(), false),
            BrightnessMood::Dim
        );
        assert_eq!(
            BrightnessMood::from_levels([60].into_iter(), false),
            BrightnessMood::Balanced
        );
        assert_eq!(
            BrightnessMood::from_levels([90].into_iter(), false),
            BrightnessMood::Bright
        );
        assert_eq!(
            BrightnessMood::from_levels([90].into_iter(), true),
            BrightnessMood::NightWarm
        );
    }
}
