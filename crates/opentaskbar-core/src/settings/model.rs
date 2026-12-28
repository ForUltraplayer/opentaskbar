// `DockSettings`/`DockProfile` mirror the reference C# persisted JSON schema;
// their boolean fields are part of that contract and cannot be grouped into an enum.
#![allow(clippy::struct_excessive_bools)]

use crate::settings::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockPosition {
    Left,
    #[default]
    Center,
    Right,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

impl DockPosition {
    /// Normalized horizontal anchor along a bottom edge (`0.0` = left,
    /// `0.5` = center, `1.0` = right).
    #[must_use]
    pub fn horizontal_ratio(self) -> f32 {
        match self {
            Self::Left => 0.0,
            Self::Center | Self::Unknown => 0.5,
            Self::Right => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockEdge {
    #[default]
    Bottom,
    Left,
    Right,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockSize {
    ExtraSmall,
    Small,
    #[default]
    Compact,
    Medium,
    Large,
    ExtraLarge,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AppTheme {
    Dark,
    Light,
    #[default]
    System,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoHideMode {
    #[default]
    Disabled,
    Smart,
    Always,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SurfaceBackground {
    #[default]
    Glass,
    Solid,
    None,
    /// Opaque, pure-black fill with no rim, sheen or shadow (OLED display care).
    TrueBlack,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockLayout {
    #[default]
    Floating,
    FullWidth,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// Dock container silhouette of the curated shell styles. `FloatingPill` is the
/// classic single pill used by every build before the theme gallery existed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockShellStyle {
    #[default]
    FloatingPill,
    SplitIslands,
    FullWidthBar,
    Bare,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// Corner geometry source for the dock surface. `Theme` keeps resolving through
/// `dock_corner_radius` / the size-profile token, so the default reproduces the
/// exact corner radius rendered today.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockCornerStyle {
    #[default]
    Theme,
    Capsule,
    Squircle,
    Subtle,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// Optional per-icon container drawn behind each icon. `None` keeps bare icon
/// cells exactly as rendered before the shell-style settings existed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum IconContainerStyle {
    #[default]
    None,
    FrostedBubble,
    SolidBubble,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// Shape of the running-app indicator. `Dot` matches the historic dot badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActiveIndicatorStyle {
    #[default]
    Dot,
    Bar,
    Tile,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// Optical rim treatment of the glass surface. `Sheen` is the classic Clear
/// Crystal 1 px edge highlight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GlassRimStyle {
    #[default]
    Sheen,
    GradientRim,
    SoftHalo,
    None,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// Glass look of the dock surface. `Original` follows the shared glass sliders;
/// the clear looks draw a curved rim and add no tint. Glass menus and
/// the glass Settings window follow a clear dock with a colourless frosted body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockGlassMaterial {
    #[default]
    Original,
    ThinClear,
    LensEdge,
    LightFrost,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockContentAlignment {
    Left,
    #[default]
    Center,
    Right,
    /// Windows taskbar layout: Start and apps at the start edge, widgets and
    /// the trailing tray group at the end edge.
    Split,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartButtonAction {
    #[default]
    WindowsStart,
    Launcher,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartButtonPlacement {
    #[default]
    Start,
    End,
    Hidden,
    InWidgets,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClockDateStyle {
    #[default]
    DayAndShortDate,
    ShortDateOnly,
    NumericDate,
    /// Compact `M/D weekday` form (issue #406), e.g. `12/8 Tue`.
    MonthDayWeekday,
    Hidden,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClockDateFormat {
    #[default]
    System,
    DdMmYyyy,
    DdMmYy,
    MmDdYyyy,
    YyyyMmDd,
    DdMmYyyyDots,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClockDateLayout {
    #[default]
    Beside,
    Below,
    DateFirst,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TemperatureUnit {
    #[default]
    Celsius,
    Fahrenheit,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// Dock chip visual appearance for the Network Speed widget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NetSpeedAppearance {
    /// Pre-redesign sparkline lanes + download/upload speeds (or compact speeds-only).
    #[default]
    #[serde(alias = "original", alias = "default", alias = "classic")]
    Original,
    /// Two stacked rows for download and upload speeds.
    #[serde(alias = "stacked")]
    Stacked,
    /// Single-line horizontal download and upload flow separated by a divider.
    #[serde(alias = "horizontal")]
    Horizontal,
    /// Download and upload values over one bar that grows from the middle to both sides.
    #[serde(
        alias = "bars",
        alias = "direction-bars",
        alias = "direction_bars",
        alias = "directionbars"
    )]
    DirectionBars,
    /// Vertical level columns paired with compact numeric readouts.
    #[serde(
        alias = "columns",
        alias = "compact-columns",
        alias = "compact_columns",
        alias = "compactcolumns"
    )]
    CompactColumns,
    /// Dual capsules filled horizontally in proportion to throughput.
    #[serde(
        alias = "capsule",
        alias = "filled-capsule",
        alias = "filled_capsule",
        alias = "filledcapsule"
    )]
    FilledCapsule,
    /// Dominant direction focus with progress bar and secondary speed badge.
    #[serde(
        alias = "focus",
        alias = "single-focus",
        alias = "single_focus",
        alias = "singlefocus"
    )]
    SingleFocus,
    /// Unrecognised value written by another build; behaves as [`Self::Original`].
    #[serde(other)]
    Unknown,
}

impl NetSpeedAppearance {
    /// Ordered user-selectable appearances shown in the Settings drawer picker.
    pub const ALL: [Self; 5] = [
        Self::Original,
        Self::Stacked,
        Self::Horizontal,
        Self::DirectionBars,
        Self::CompactColumns,
    ];

    /// Resolves `Unknown` to [`Self::Original`].
    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Original,
            other => other,
        }
    }

    /// Returns `true` when this appearance preserves the pre-redesign default layout.
    #[must_use]
    pub const fn is_original(self) -> bool {
        matches!(self.resolved(), Self::Original)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "original",
            Self::Stacked => "stacked",
            Self::Horizontal => "horizontal",
            Self::DirectionBars => "bars",
            Self::CompactColumns => "columns",
            Self::FilledCapsule => "capsule",
            Self::SingleFocus => "focus",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "original" | "default" | "classic" => Some(Self::Original),
            "stacked" => Some(Self::Stacked),
            "horizontal" => Some(Self::Horizontal),
            "bars" | "direction-bars" | "direction_bars" | "directionbars" => {
                Some(Self::DirectionBars)
            }
            "columns" | "compact-columns" | "compact_columns" | "compactcolumns" => {
                Some(Self::CompactColumns)
            }
            "capsule" | "filled-capsule" | "filled_capsule" | "filledcapsule" => {
                Some(Self::FilledCapsule)
            }
            "focus" | "single-focus" | "single_focus" | "singlefocus" => Some(Self::SingleFocus),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "NetSpeedAppearanceOriginal",
            Self::Stacked => "NetSpeedAppearanceStacked",
            Self::Horizontal => "NetSpeedAppearanceHorizontal",
            Self::DirectionBars => "NetSpeedAppearanceDirectionBars",
            Self::CompactColumns => "NetSpeedAppearanceCompactColumns",
            Self::FilledCapsule => "NetSpeedAppearanceFilledCapsule",
            Self::SingleFocus => "NetSpeedAppearanceSingleFocus",
        }
    }

    #[must_use]
    pub const fn desc_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "NetSpeedAppearanceOriginalDesc",
            Self::Stacked => "NetSpeedAppearanceStackedDesc",
            Self::Horizontal => "NetSpeedAppearanceHorizontalDesc",
            Self::DirectionBars => "NetSpeedAppearanceDirectionBarsDesc",
            Self::CompactColumns => "NetSpeedAppearanceCompactColumnsDesc",
            Self::FilledCapsule => "NetSpeedAppearanceFilledCapsuleDesc",
            Self::SingleFocus => "NetSpeedAppearanceSingleFocusDesc",
        }
    }
}

/// Speed display unit for the Network Speed widget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NetSpeedUnit {
    /// Bytes per second (`B/s`, `KB/s`, `MB/s`).
    #[default]
    #[serde(alias = "bytes", alias = "default")]
    Bytes,
    /// Bits per second (`bps`, `Kbps`, `Mbps`).
    #[serde(alias = "bits", alias = "mbps")]
    Bits,
    /// Unrecognised value written by another build; behaves as [`Self::Bytes`].
    #[serde(other)]
    Unknown,
}

impl NetSpeedUnit {
    /// Ordered user-selectable units shown in the Settings dropdown.
    pub const ALL: [Self; 2] = [Self::Bytes, Self::Bits];

    /// Resolves `Unknown` to [`Self::Bytes`].
    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Bytes,
            other => other,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self.resolved() {
            Self::Bytes | Self::Unknown => "bytes",
            Self::Bits => "bits",
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Bytes | Self::Unknown => "NetSpeedUnitBytes",
            Self::Bits => "NetSpeedUnitBits",
        }
    }
}

/// Dock chip visual appearance for the System Resources (`stats`) widget.
///
/// `Original` preserves the pre-existing column layout, dimensions and typography.
/// The six additional styles are opt-in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SystemStatsAppearance {
    /// Original side-by-side monochrome columns with 2 px bottom hairline bars.
    #[default]
    #[serde(alias = "original", alias = "classic", alias = "default")]
    Original,
    /// Upright level bar beside each value and its name, and an optional temperature chip.
    #[serde(alias = "columns")]
    Columns,
    /// Live 60-sample sparklines paired with labels and percentages.
    #[serde(alias = "sparklines")]
    Sparklines,
    /// Circular progress rings per meter with label and percentage.
    #[serde(alias = "rings")]
    Rings,
    /// Single-line chip icon with dot-separated meter readings.
    #[serde(alias = "inline-compact", alias = "inline_compact")]
    InlineCompact,
    /// Stacked horizontal thin progress bars with label and right-aligned value.
    #[serde(alias = "stacked-bars", alias = "stacked_bars")]
    StackedBars,
    /// Capsule filled proportionally to the highest-load meter.
    #[serde(alias = "dominant-capsule", alias = "dominant_capsule")]
    DominantCapsule,
    /// Unrecognised value written by another build; behaves as [`Self::Original`].
    #[serde(other)]
    Unknown,
}

impl SystemStatsAppearance {
    /// Ordered user-selectable appearances shown in the Settings drawer picker.
    pub const ALL: [Self; 7] = [
        Self::Original,
        Self::Columns,
        Self::Sparklines,
        Self::Rings,
        Self::InlineCompact,
        Self::StackedBars,
        Self::DominantCapsule,
    ];

    /// Resolves `Unknown` to [`Self::Original`].
    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Original,
            other => other,
        }
    }

    /// True when this appearance uses the original pre-redesign drawing and width.
    #[must_use]
    pub const fn is_original(self) -> bool {
        matches!(self.resolved(), Self::Original)
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "StatsAppearanceOriginal",
            Self::Columns => "StatsAppearanceColumns",
            Self::Sparklines => "StatsAppearanceSparklines",
            Self::Rings => "StatsAppearanceRings",
            Self::InlineCompact => "StatsAppearanceInlineCompact",
            Self::StackedBars => "StatsAppearanceStackedBars",
            Self::DominantCapsule => "StatsAppearanceDominantCapsule",
        }
    }

    #[must_use]
    pub const fn desc_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "StatsAppearanceOriginalDesc",
            Self::Columns => "StatsAppearanceColumnsDesc",
            Self::Sparklines => "StatsAppearanceSparklinesDesc",
            Self::Rings => "StatsAppearanceRingsDesc",
            Self::InlineCompact => "StatsAppearanceInlineCompactDesc",
            Self::StackedBars => "StatsAppearanceStackedBarsDesc",
            Self::DominantCapsule => "StatsAppearanceDominantCapsuleDesc",
        }
    }
}

/// Dock chip visual appearance for the Storage (`storage`) widget.
///
/// `Original` preserves the pre-existing drive list layout, dimensions and `StorageCompactMode`.
/// The six additional styles are opt-in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StorageAppearance {
    /// Original drive list with drive letter, percent, capacity pair and 2 px bar.
    #[default]
    #[serde(alias = "original", alias = "classic", alias = "default")]
    Original,
    /// Drive letter badge, selected capacity metric and bottom progress bar.
    #[serde(alias = "drive-bar", alias = "drive_bar")]
    DriveBar,
    /// Circular usage ring paired with drive letter and capacity readout.
    #[serde(alias = "ring-gauge", alias = "ring_gauge")]
    RingGauge,
    /// Drive icon with compact single-line capacity text.
    #[serde(alias = "compact-badge", alias = "compact_badge")]
    CompactBadge,
    /// Vertical tone bar with two-line drive/usage and capacity pair layout.
    #[serde(alias = "split-ratio", alias = "split_ratio")]
    SplitRatio,
    /// Vertical usage strips for multiple fixed drives side by side.
    #[serde(alias = "multi-strip", alias = "multi_strip")]
    MultiStrip,
    /// Capsule filled proportionally to the primary drive's used percentage.
    #[serde(alias = "fill-capsule", alias = "fill_capsule")]
    FillCapsule,
    /// Unrecognised value written by another build; behaves as [`Self::Original`].
    #[serde(other)]
    Unknown,
}

impl StorageAppearance {
    /// Ordered user-selectable appearances shown in the Settings drawer picker.
    pub const ALL: [Self; 6] = [
        Self::Original,
        Self::DriveBar,
        Self::RingGauge,
        Self::SplitRatio,
        Self::MultiStrip,
        Self::FillCapsule,
    ];

    /// Resolves `Unknown` to [`Self::Original`].
    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Original,
            other => other,
        }
    }

    /// True when this appearance uses the original pre-redesign drawing and width.
    #[must_use]
    pub const fn is_original(self) -> bool {
        matches!(self.resolved(), Self::Original)
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "StorageAppearanceOriginal",
            Self::DriveBar => "StorageAppearanceDriveBar",
            Self::RingGauge => "StorageAppearanceRingGauge",
            Self::CompactBadge => "StorageAppearanceCompactBadge",
            Self::SplitRatio => "StorageAppearanceSplitRatio",
            Self::MultiStrip => "StorageAppearanceMultiStrip",
            Self::FillCapsule => "StorageAppearanceFillCapsule",
        }
    }

    #[must_use]
    pub const fn desc_key(self) -> &'static str {
        match self.resolved() {
            Self::Original | Self::Unknown => "StorageAppearanceOriginalDesc",
            Self::DriveBar => "StorageAppearanceDriveBarDesc",
            Self::RingGauge => "StorageAppearanceRingGaugeDesc",
            Self::CompactBadge => "StorageAppearanceCompactBadgeDesc",
            Self::SplitRatio => "StorageAppearanceSplitRatioDesc",
            Self::MultiStrip => "StorageAppearanceMultiStripDesc",
            Self::FillCapsule => "StorageAppearanceFillCapsuleDesc",
        }
    }
}

/// Capacity metric shown by opt-in Storage widget appearances.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StorageMetric {
    /// Free space remaining (e.g. `118 GB free`).
    #[default]
    #[serde(alias = "free")]
    Free,
    /// Used space consumed (e.g. `358 GB used`).
    #[serde(alias = "used")]
    Used,
    /// Free / total capacity pair (e.g. `118 / 476 GB`).
    #[serde(alias = "pair")]
    Pair,
    /// Used percentage (e.g. `75%`).
    #[serde(alias = "percent")]
    Percent,
    /// Unrecognised value written by another build; behaves as [`Self::Free`].
    #[serde(other)]
    Unknown,
}

impl StorageMetric {
    pub const ALL: [Self; 4] = [Self::Free, Self::Used, Self::Pair, Self::Percent];

    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Free,
            other => other,
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Free | Self::Unknown => "StorageMetricFree",
            Self::Used => "StorageMetricUsed",
            Self::Pair => "StorageMetricPair",
            Self::Percent => "StorageMetricPercent",
        }
    }
}

/// Capacity unit mode for opt-in Storage widget appearances.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StorageCapacityUnit {
    /// Automatically promote drives `>= 972.8 GiB` to TB.
    #[default]
    #[serde(alias = "auto")]
    Auto,
    /// Always format capacities in GB.
    #[serde(alias = "gb", alias = "gb_only", alias = "gbonly")]
    GbOnly,
    /// Unrecognised value written by another build; behaves as [`Self::Auto`].
    #[serde(other)]
    Unknown,
}

impl StorageCapacityUnit {
    pub const ALL: [Self; 2] = [Self::Auto, Self::GbOnly];

    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Auto,
            other => other,
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Auto | Self::Unknown => "StorageUnitAuto",
            Self::GbOnly => "StorageUnitGbOnly",
        }
    }
}

/// Dock chip visual appearance for the Wireless & Bluetooth Batteries widget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WirelessBatteryAppearance {
    /// Icon, percent and 2 px bottom hairline bar (exact pre-redesign layout).
    #[default]
    #[serde(alias = "classic", alias = "default")]
    Classic,
    /// Circular battery ring around the device icon with side state marks.
    #[serde(alias = "ring")]
    Ring,
    /// Circular battery ring with percent below (inline at 40 px, ring-only at 32 px).
    #[serde(alias = "ring-pct", alias = "ring_percent", alias = "ringpercent")]
    RingPercent,
    /// Priority single-device focus capsule with name, bar, percent and overflow counter.
    #[serde(
        alias = "focus",
        alias = "single-focus",
        alias = "single_focus",
        alias = "singlefocus"
    )]
    SingleFocus,
    /// Device icon paired with a compact vertical battery column.
    #[serde(
        alias = "columns",
        alias = "compact-columns",
        alias = "compact_columns",
        alias = "compactcolumns"
    )]
    CompactColumns,
    /// Capsule chamber filled horizontally to the charge level.
    #[serde(
        alias = "pill",
        alias = "filled-capsule",
        alias = "filled_capsule",
        alias = "filledcapsule"
    )]
    FilledCapsule,
    /// Unrecognised value written by another build; behaves as [`Self::Classic`].
    #[serde(other)]
    Unknown,
}

impl WirelessBatteryAppearance {
    /// Ordered user-selectable appearances shown in the Settings drawer picker.
    pub const ALL: [Self; 4] = [
        Self::Classic,
        Self::RingPercent,
        Self::SingleFocus,
        Self::CompactColumns,
    ];

    /// Resolves `Unknown` to [`Self::Classic`].
    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Classic,
            other => other,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self.resolved() {
            Self::Classic | Self::Unknown => "classic",
            Self::Ring => "ring",
            Self::RingPercent => "ring-pct",
            Self::SingleFocus => "focus",
            Self::CompactColumns => "columns",
            Self::FilledCapsule => "pill",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "classic" | "default" => Some(Self::Classic),
            "ring" => Some(Self::Ring),
            "ring-pct" | "ring_percent" | "ringpercent" => Some(Self::RingPercent),
            "focus" | "single-focus" | "single_focus" | "singlefocus" => Some(Self::SingleFocus),
            "columns" | "compact-columns" | "compact_columns" | "compactcolumns" => {
                Some(Self::CompactColumns)
            }
            "pill" | "filled-capsule" | "filled_capsule" | "filledcapsule" => {
                Some(Self::FilledCapsule)
            }
            _ => None,
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Classic | Self::Unknown => "WirelessBatteryClassic",
            Self::Ring => "WirelessBatteryRing",
            Self::RingPercent => "WirelessBatteryRingPercent",
            Self::SingleFocus => "WirelessBatterySingleFocus",
            Self::CompactColumns => "WirelessBatteryCompactColumns",
            Self::FilledCapsule => "WirelessBatteryFilledCapsule",
        }
    }

    #[must_use]
    pub const fn desc_key(self) -> &'static str {
        match self.resolved() {
            Self::Classic | Self::Unknown => "WirelessBatteryClassicDescription",
            Self::Ring => "WirelessBatteryRingDescription",
            Self::RingPercent => "WirelessBatteryRingPercentDescription",
            Self::SingleFocus => "WirelessBatterySingleFocusDescription",
            Self::CompactColumns => "WirelessBatteryCompactColumnsDescription",
            Self::FilledCapsule => "WirelessBatteryFilledCapsuleDescription",
        }
    }
}

/// Dock chip and Dynamic Island display mode for Period Progress widgets (`dayprogress`,
/// `weekprogress`, `monthprogress`, `yearprogress`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeriodProgressChipMode {
    /// Localized percentage + 10-segment bar (112 DIP).
    #[default]
    Both,
    /// 10-segment bar only (76 DIP).
    Bar,
    /// Localized percentage only (52 DIP).
    Percent,
}

impl PeriodProgressChipMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Bar => "bar",
            Self::Percent => "percent",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "both" => Some(Self::Both),
            "bar" => Some(Self::Bar),
            "percent" => Some(Self::Percent),
            _ => None,
        }
    }

    pub fn from_str_sanitized(raw: &str) -> Self {
        Self::parse(raw).unwrap_or_default()
    }
}

pub fn default_period_progress_chip_mode() -> String {
    PeriodProgressChipMode::Both.as_str().to_owned()
}

/// Dock chip and preview layout style for the Screen Time widget (`screentime`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScreenTimeChipStyle {
    /// Up to 3 overlapping top-app icons + total duration (default, preserves existing view).
    #[default]
    AppStack,
    /// Clock icon + total duration only.
    TimeOnly,
    /// Circular daily goal progress ring + total duration + goal percentage.
    GoalRing,
    /// Total duration + top app label above a 3-segment proportional usage bar.
    SegmentedBar,
    /// Target icon + remaining or over-goal duration + thin bottom progress bar.
    Remaining,
    /// Fill-to-level capsule background proportional to daily goal + total + goal percentage.
    FocusCapsule,
    /// Up to 3 overlapping top-app icons only, with no duration text.
    IconsOnly,
}

impl ScreenTimeChipStyle {
    /// All 7 Screen Time appearance variants in canonical picker order.
    pub const ALL: [Self; 7] = [
        Self::AppStack,
        Self::TimeOnly,
        Self::GoalRing,
        Self::SegmentedBar,
        Self::Remaining,
        Self::FocusCapsule,
        Self::IconsOnly,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AppStack => "app-stack",
            Self::TimeOnly => "time-only",
            Self::GoalRing => "goal-ring",
            Self::SegmentedBar => "segmented-bar",
            Self::Remaining => "remaining",
            Self::FocusCapsule => "focus-capsule",
            Self::IconsOnly => "icons-only",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "app-stack" | "app_stack" | "appstack" => Some(Self::AppStack),
            "time-only" | "time_only" | "timeonly" => Some(Self::TimeOnly),
            "goal-ring" | "goal_ring" | "goalring" => Some(Self::GoalRing),
            "segmented-bar" | "segmented_bar" | "segmentedbar" => Some(Self::SegmentedBar),
            "remaining" => Some(Self::Remaining),
            "focus-capsule" | "focus_capsule" | "focuscapsule" => Some(Self::FocusCapsule),
            "icons-only" | "icons_only" | "iconsonly" => Some(Self::IconsOnly),
            _ => None,
        }
    }

    #[must_use]
    pub fn from_str_sanitized(raw: &str) -> Self {
        Self::parse(raw).unwrap_or_default()
    }
}

/// Duration formatting style for the Screen Time taskbar widget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenTimeDurationFormat {
    /// Localized short form (`4h 28m` / `4 sa 28 dk`, default).
    #[default]
    Short,
    /// Fixed `HH:MM` tabular colon form (`04:28`).
    Colon,
    /// Decimal hours with locale decimal separator (`4.5h` / `4,5 sa`).
    Decimal,
}

impl ScreenTimeDurationFormat {
    pub const ALL: [Self; 3] = [Self::Short, Self::Colon, Self::Decimal];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Short => "short",
            Self::Colon => "colon",
            Self::Decimal => "decimal",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "short" => Some(Self::Short),
            "colon" => Some(Self::Colon),
            "decimal" => Some(Self::Decimal),
            _ => None,
        }
    }

    #[must_use]
    pub fn from_str_sanitized(raw: &str) -> Self {
        Self::parse(raw).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MiddleClickAction {
    #[default]
    NewWindow,
    CloseWindow,
    Nothing,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// What `Win+D` does. The native, global Windows Show Desktop is preserved
/// unless the user explicitly opts into a per-monitor behavior.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShowDesktopMode {
    /// Leave the shortcut to Windows (global Show Desktop).
    #[default]
    WindowsDefault,
    /// Minimize/restore only the monitor under the pointer.
    MonitorUnderCursor,
    /// Minimize/restore only the monitor of the active window, falling back to
    /// the monitor under the pointer when no eligible window is active.
    ActiveWindowMonitor,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

impl ShowDesktopMode {
    /// Picker order.
    pub const ALL: [Self; 3] = [
        Self::WindowsDefault,
        Self::MonitorUnderCursor,
        Self::ActiveWindowMonitor,
    ];

    #[must_use]
    pub const fn locale_key(self) -> &'static str {
        match self {
            Self::WindowsDefault | Self::Unknown => "SettingShowDesktopModeWindowsDefault",
            Self::MonitorUnderCursor => "SettingShowDesktopModeMonitorUnderCursor",
            Self::ActiveWindowMonitor => "SettingShowDesktopModeActiveWindowMonitor",
        }
    }

    /// Whether OpenTaskbar's keyboard hook owns `Win+D` in this mode.
    #[must_use]
    pub const fn intercepts_win_d(self) -> bool {
        matches!(self, Self::MonitorUnderCursor | Self::ActiveWindowMonitor)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FisheyeIntensity {
    Low,
    #[default]
    Normal,
    Strong,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

impl FisheyeIntensity {
    /// Additional scale factor at the cursor center (`1.0 + peak`).
    pub fn peak(self) -> f32 {
        match self {
            Self::Low => 0.20,
            Self::Normal | Self::Unknown => 0.42,
            Self::Strong => 0.70,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SecondaryAppScope {
    #[default]
    CurrentMonitorOnly,
    AllMonitors,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetDensityMode {
    #[default]
    Auto,
    Compact,
    Full,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidgetFlyoutTrigger {
    #[default]
    Click,
    Hover,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicIslandVisibilityMode {
    #[default]
    Always,
    DesktopOnly,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicIslandStyle {
    Notch,
    Floating,
    #[default]
    Attached,
}

const fn default_legacy_dynamic_island_style() -> DynamicIslandStyle {
    DynamicIslandStyle::Notch
}

fn deserialize_dynamic_island_style<'de, D>(deserializer: D) -> Result<DynamicIslandStyle, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(match raw.as_deref().map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("Floating") => DynamicIslandStyle::Floating,
        Some(s) if s.eq_ignore_ascii_case("Notch") => DynamicIslandStyle::Notch,
        Some(s) if s.eq_ignore_ascii_case("Attached") => DynamicIslandStyle::Attached,
        _ => DynamicIslandStyle::Attached,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DynamicIslandLayout {
    #[default]
    Paged,
    Strip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DynamicIslandIdleMode {
    #[default]
    Full,
    Minimal,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DynamicIslandClosedDisplay {
    #[default]
    MinimalLine,
    Clock,
    Music,
    AiUsage,
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockWidthMode {
    #[default]
    Auto,
    Pixels,
    Percent,
    Fill,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockHeightMode {
    #[default]
    Auto,
    Pixels,
    Percent,
    Fill,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockGapUnit {
    #[default]
    Pixels,
    Percent,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AiUsageRing {
    #[default]
    Highest,
    Session,
    Weekly,
    /// Unrecognised value written by another build; behaves as the default.
    #[serde(other)]
    Unknown,
}

/// Dock chip visual appearance for the OpenCode usage widget.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OpenCodeAppearance {
    /// Three periods with percentages and hairline progress bars (existing default layout).
    #[default]
    #[serde(alias = "bars", alias = "classic", alias = "default")]
    Bars,
    /// Single highest/priority period with a prominent bar, reset time and overflow badge.
    #[serde(
        alias = "focus",
        alias = "single-focus",
        alias = "single_focus",
        alias = "singlefocus"
    )]
    Focus,
    /// Circular progress ring per period with inner percentage and reset readout.
    #[serde(alias = "rings", alias = "ring")]
    Rings,
    /// Logo paired with vertical quota columns and primary percentage readout.
    #[serde(
        alias = "columns",
        alias = "compact-columns",
        alias = "compact_columns",
        alias = "compactcolumns"
    )]
    Columns,
    /// Period capsule chambers filled horizontally to each usage level.
    #[serde(
        alias = "capsules",
        alias = "filled-capsule",
        alias = "filled_capsule",
        alias = "filledcapsule"
    )]
    Capsules,
    /// Priority quota percentage paired with a reset-countdown pill and secondary dots.
    #[serde(
        alias = "reset",
        alias = "reset-timer",
        alias = "reset_timer",
        alias = "resettimer"
    )]
    Reset,
    /// Unrecognised value written by another build; behaves as [`Self::Bars`].
    #[serde(other)]
    Unknown,
}

impl OpenCodeAppearance {
    /// Ordered user-selectable appearances shown in the Settings drawer picker.
    pub const ALL: [Self; 5] = [
        Self::Bars,
        Self::Focus,
        Self::Rings,
        Self::Columns,
        Self::Reset,
    ];

    /// Resolves `Unknown` to [`Self::Bars`].
    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Bars,
            other => other,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self.resolved() {
            Self::Bars | Self::Unknown => "bars",
            Self::Focus => "focus",
            Self::Rings => "rings",
            Self::Columns => "columns",
            Self::Capsules => "capsules",
            Self::Reset => "reset",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bars" | "classic" | "default" => Some(Self::Bars),
            "focus" | "single-focus" | "single_focus" | "singlefocus" => Some(Self::Focus),
            "rings" | "ring" => Some(Self::Rings),
            "columns" | "compact-columns" | "compact_columns" | "compactcolumns" => {
                Some(Self::Columns)
            }
            "capsules" | "filled-capsule" | "filled_capsule" | "filledcapsule" => {
                Some(Self::Capsules)
            }
            "reset" | "reset-timer" | "reset_timer" | "resettimer" => Some(Self::Reset),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Bars | Self::Unknown => "OpenCodeAppearanceBars",
            Self::Focus => "OpenCodeAppearanceFocus",
            Self::Rings => "OpenCodeAppearanceRings",
            Self::Columns => "OpenCodeAppearanceColumns",
            Self::Capsules => "OpenCodeAppearanceCapsules",
            Self::Reset => "OpenCodeAppearanceReset",
        }
    }

    #[must_use]
    pub const fn desc_key(self) -> &'static str {
        match self.resolved() {
            Self::Bars | Self::Unknown => "OpenCodeAppearanceBarsDesc",
            Self::Focus => "OpenCodeAppearanceFocusDesc",
            Self::Rings => "OpenCodeAppearanceRingsDesc",
            Self::Columns => "OpenCodeAppearanceColumnsDesc",
            Self::Capsules => "OpenCodeAppearanceCapsulesDesc",
            Self::Reset => "OpenCodeAppearanceResetDesc",
        }
    }
}

/// Priority quota period highlighted by OpenCode focus views and compact mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OpenCodeFocusPeriod {
    /// Highlight whichever period is closest to its limit.
    #[default]
    #[serde(alias = "highest", alias = "closest")]
    Highest,
    /// 5-hour session window.
    #[serde(alias = "session", alias = "5h")]
    Session,
    /// 7-day weekly window.
    #[serde(alias = "weekly", alias = "7d")]
    Weekly,
    /// 30-day monthly window.
    #[serde(alias = "monthly", alias = "30d")]
    Monthly,
    /// Unrecognised value written by another build; behaves as [`Self::Highest`].
    #[serde(other)]
    Unknown,
}

impl OpenCodeFocusPeriod {
    pub const ALL: [Self; 4] = [Self::Highest, Self::Session, Self::Weekly, Self::Monthly];

    #[must_use]
    pub const fn resolved(self) -> Self {
        match self {
            Self::Unknown => Self::Highest,
            other => other,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self.resolved() {
            Self::Highest | Self::Unknown => "highest",
            Self::Session => "session",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "highest" | "closest" => Some(Self::Highest),
            "session" | "5h" => Some(Self::Session),
            "weekly" | "7d" => Some(Self::Weekly),
            "monthly" | "30d" => Some(Self::Monthly),
            _ => None,
        }
    }

    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self.resolved() {
            Self::Highest | Self::Unknown => "OpenCodeFocusHighest",
            Self::Session => "OpenCodeFocusSession",
            Self::Weekly => "OpenCodeFocusWeekly",
            Self::Monthly => "OpenCodeFocusMonthly",
        }
    }
}

pub const DEFAULT_OPENCODE_WARNING_THRESHOLD: u8 = 75;
pub const OPENCODE_WARNING_THRESHOLDS: [u8; 4] = [70, 75, 80, 90];

fn default_opencode_warning_threshold() -> u8 {
    DEFAULT_OPENCODE_WARNING_THRESHOLD
}

/// Visual layout and animation style of the opt-in Alt+Tab window switcher.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AltTabStyle {
    ReflectiveDeck,
    OverviewGrid,
    IconStrip,
    RadialWheel,
    /// The default, and what any unrecognised or retired value loads as.
    /// `serde(other)` requires it to stay the last variant.
    #[default]
    #[serde(other)]
    CoverFlow,
}

/// Window set shown by the opt-in Alt+Tab switcher.
///
/// `AllMonitors` preserves the Windows default. `CurrentMonitorOnly` scopes
/// the switcher to windows assigned by Windows' `MonitorFromWindow` policy to
/// the monitor that owns the foreground window when the session starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AltTabWindowScope {
    /// Include only windows on the monitor that received Alt+Tab.
    CurrentMonitorOnly,
    /// Include windows from every connected monitor. Unrecognised values also
    /// load with this Windows-compatible default.
    #[default]
    #[serde(other)]
    AllMonitors,
}

impl AltTabWindowScope {
    /// Picker order.
    pub const ALL: [Self; 2] = [Self::AllMonitors, Self::CurrentMonitorOnly];

    #[must_use]
    pub const fn locale_key(self) -> &'static str {
        match self {
            Self::AllMonitors => "AltTabScopeAllMonitors",
            Self::CurrentMonitorOnly => "AltTabScopeCurrentMonitor",
        }
    }
}

impl AltTabStyle {
    /// Picker order.
    pub const ALL: [Self; 5] = [
        Self::CoverFlow,
        Self::ReflectiveDeck,
        Self::OverviewGrid,
        Self::IconStrip,
        Self::RadialWheel,
    ];

    #[must_use]
    pub const fn locale_key(self) -> &'static str {
        match self {
            Self::CoverFlow => "AltTabStyleCoverFlow",
            Self::ReflectiveDeck => "AltTabStyleReflectiveDeck",
            Self::OverviewGrid => "AltTabStyleOverviewGrid",
            Self::IconStrip => "AltTabStyleIconStrip",
            Self::RadialWheel => "AltTabStyleRadialWheel",
        }
    }

    #[must_use]
    pub const fn uses_live_capture(self) -> bool {
        !matches!(self, Self::IconStrip | Self::RadialWheel)
    }
}

/// `DockMetrics`: the single source of truth for dock geometry (all values DIPs).
pub mod dock_metrics {
    use super::{DockGapUnit, DockHeightMode, DockSize};

    pub const MAX_ICON_PADDING: f32 = 12.0;
    /// User range of `DockScale`, applied on top of the size preset.
    pub const MIN_DOCK_SCALE: f64 = 0.5;
    pub const MAX_DOCK_SCALE: f64 = 1.5;
    /// User range of `DockIconScale`: icon artwork size relative to the preset.
    pub const MIN_ICON_SCALE: f64 = 0.7;
    pub const MAX_ICON_SCALE: f64 = 1.2;
    /// Smallest shelf, cell and icon any preset/scale combination can produce.
    pub const MIN_SHELF: f32 = 20.0;
    pub const MIN_CELL: f32 = 18.0;
    pub const MIN_ICON: f32 = 12.0;
    /// `MainWindow.Resizing`: `DockCellSize` (52) plus the horizontal frame chrome (10 + 10).
    pub const MIN_DOCK_SURFACE_WIDTH: f32 = 72.0;
    /// Extent used by the extent-free helpers; reference resolves against the target monitor.
    pub const DEFAULT_MONITOR_EXTENT: f32 = 1920.0;
    /// `DockMetrics.WidgetDesignHeight`.
    pub const WIDGET_DESIGN_HEIGHT: f32 = 46.0;

    /// `DockSizeProfile`.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct SizeProfile {
        pub shelf: f32,
        pub bottom_gap: f32,
        pub cell: f32,
        pub vertical_padding: f32,
        pub icon: f32,
        pub radius: f32,
        pub cell_height: f32,
    }

    impl SizeProfile {
        /// Height used by the layout; icon padding widens cells horizontally only.
        pub fn effective_cell_height(self) -> f32 {
            if self.cell_height > 0.0 {
                self.cell_height
            } else {
                self.cell
            }
        }

        /// `DockSizeProfile.SurfaceHeight`: cell + 2 * vertical padding + 2 px border.
        pub fn surface_height(self) -> f32 {
            self.effective_cell_height() + self.vertical_padding * 2.0 + 2.0
        }

        /// `DockSizeProfile.WidgetScale`.
        pub fn widget_scale(self) -> f32 {
            ((self.effective_cell_height() - 2.0) / WIDGET_DESIGN_HEIGHT).clamp(0.45, 1.35)
        }
    }

    /// `DockMetrics.For(size, scale, padding)`. Compact/Medium/Large shelves are 48/58/66
    /// and their resting icon sizes are 28/34/38 DIPs at 100% scale.
    pub fn for_size(size: DockSize, scale: f64, padding: i32) -> SizeProfile {
        let scale = if scale.is_finite() {
            scale.clamp(MIN_DOCK_SCALE, MAX_DOCK_SCALE)
        } else {
            1.0
        };
        let pad = (padding.max(0) as f32).min(MAX_ICON_PADDING);
        let base = match size {
            DockSize::ExtraSmall => SizeProfile {
                shelf: 32.0,
                bottom_gap: 2.0,
                cell: 26.0,
                vertical_padding: 2.0,
                icon: 19.0,
                radius: 11.0,
                cell_height: 0.0,
            },
            DockSize::Small => SizeProfile {
                shelf: 40.0,
                bottom_gap: 3.0,
                cell: 32.0,
                vertical_padding: 2.0,
                icon: 23.0,
                radius: 13.0,
                cell_height: 0.0,
            },
            DockSize::Compact | DockSize::Unknown => SizeProfile {
                shelf: 48.0,
                bottom_gap: 3.0,
                cell: 38.0,
                vertical_padding: 2.0,
                icon: 28.0,
                radius: 16.0,
                cell_height: 0.0,
            },
            DockSize::Medium => SizeProfile {
                shelf: 58.0,
                bottom_gap: 5.0,
                cell: 44.0,
                vertical_padding: 3.0,
                icon: 34.0,
                radius: 19.0,
                cell_height: 0.0,
            },
            DockSize::Large => SizeProfile {
                shelf: 66.0,
                bottom_gap: 6.0,
                cell: 50.0,
                vertical_padding: 4.0,
                icon: 38.0,
                radius: 22.0,
                cell_height: 0.0,
            },
            DockSize::ExtraLarge => SizeProfile {
                shelf: 76.0,
                bottom_gap: 7.0,
                cell: 58.0,
                vertical_padding: 5.0,
                icon: 44.0,
                radius: 25.0,
                cell_height: 0.0,
            },
        };
        if (scale - 1.0).abs() < 0.001 {
            return SizeProfile {
                cell: base.cell + pad,
                ..base
            };
        }
        let factor = scale as f32;
        let cell_height = (base.cell * factor).round().max(MIN_CELL);
        let cell = cell_height + pad;
        let icon = (base.icon * factor).round().max(MIN_ICON);
        let vertical_padding = (base.vertical_padding * factor).round().max(2.0);
        let bottom_gap = (base.bottom_gap * factor).round().max(2.0);
        let surface = cell_height + vertical_padding * 2.0 + 2.0;
        let shelf = (surface + bottom_gap + 1.0).max(MIN_SHELF);
        let radius = (base.radius * factor).round().clamp(6.0, 30.0);
        SizeProfile {
            shelf,
            bottom_gap,
            cell,
            vertical_padding,
            icon,
            radius,
            cell_height,
        }
    }

    /// `DockMetrics.ResolveGap`.
    pub fn resolve_gap(unit: DockGapUnit, pixels: i32, percent: i32, extent: f32) -> f32 {
        let requested = match unit {
            DockGapUnit::Pixels | DockGapUnit::Unknown => pixels as f32,
            DockGapUnit::Percent => extent.max(0.0) * percent.clamp(0, 100) as f32 / 100.0,
        };
        requested.max(0.0)
    }

    /// `DockMetrics.ResolveHeight`; `Auto`/`Fill` are handled by the caller.
    pub fn resolve_height(
        mode: DockHeightMode,
        pixels: i32,
        percent: i32,
        extent: f32,
        minimum: f32,
    ) -> f32 {
        let requested = match mode {
            DockHeightMode::Percent => extent.max(0.0) * percent.clamp(0, 100) as f32 / 100.0,
            _ => pixels as f32,
        };
        requested.max(minimum)
    }
}

/// `SystemMeters` flags. Bit 8 (CpuTemperature) and bit 4 (Battery) are retired but their
/// numeric values must stay stable in existing settings files.
pub mod stats_meters {
    pub const NONE: u64 = 0;
    pub const CPU: u64 = 1;
    pub const MEMORY: u64 = 2;
    pub const GPU: u64 = 16;
    pub const GPU_TEMPERATURE: u64 = 32;
    pub const ALL: u64 = CPU | MEMORY | GPU | GPU_TEMPERATURE;
}

/// `AiProviders` flags; the retired single "AiUsage" widget is split by these bits.
/// Bit 4 belonged to a provider removed from both builds and stays unused so older numeric
/// settings values keep their meaning for every other bit.
pub mod ai_providers {
    pub const CLAUDE: u32 = 1;
    pub const CODEX: u32 = 2;
    pub const OPEN_CODE: u32 = 8;
    pub const COPILOT: u32 = 16;
    pub const DEEP_SEEK: u32 = 32;
    pub const OPEN_ROUTER: u32 = 64;
    pub const CURSOR: u32 = 128;
    pub const OLLAMA: u32 = 256;
    pub const KIMI: u32 = 512;
    pub const ALL: u32 =
        OLLAMA | KIMI | CLAUDE | CODEX | OPEN_CODE | COPILOT | DEEP_SEEK | OPEN_ROUTER | CURSOR;
    /// Bit retired together with the removed provider; still masked out on load.
    pub const RETIRED_BIT: u32 = 4;

    /// Widget IDs in the same order as `DockWidgetService.AiUsageWidgets`.
    pub const WIDGETS: [(u32, &str); 9] = [
        (CLAUDE, "AiUsageClaude"),
        (CODEX, "AiUsageCodex"),
        (OPEN_CODE, "AiUsageOpenCode"),
        (COPILOT, "AiUsageCopilot"),
        (DEEP_SEEK, "AiUsageDeepSeek"),
        (OLLAMA, "AiUsageOllama"),
        (KIMI, "AiUsageKimi"),
        (OPEN_ROUTER, "AiUsageOpenRouter"),
        (CURSOR, "AiUsageCursor"),
    ];
}

/// `AiProviders` flag spellings shared by serde and legacy migration.
pub const AI_PROVIDER_NAMES: [(u32, &str); 9] = [
    (ai_providers::CLAUDE, "Claude"),
    (ai_providers::CODEX, "Codex"),
    (ai_providers::OPEN_CODE, "OpenCode"),
    (ai_providers::COPILOT, "Copilot"),
    (ai_providers::DEEP_SEEK, "DeepSeek"),
    (ai_providers::OLLAMA, "Ollama"),
    (ai_providers::KIMI, "Kimi"),
    (ai_providers::OPEN_ROUTER, "OpenRouter"),
    (ai_providers::CURSOR, "Cursor"),
];

/// Single comparison key for legacy ID spellings: keep ASCII alphanumerics and lowercase them.
///
/// Non-ASCII characters (and separators such as `_`, `-` and `:`) are dropped deliberately so a
/// localized or user-created slug can never alias a catalog widget. This is only used for
/// comparisons; persisted IDs keep their original slug via `canonical_widget_setting_id`.
pub fn compact_id(id: &str) -> String {
    id.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect()
}

/// A per-provider widget ID that is not one of the catalogued providers is retired data,
/// even when an old file still lists it. Comparing the compact form also covers aliases written
/// by earlier port builds (`aiusage_*`, `widget:AiUsage*`).
pub fn is_retired_ai_provider_widget(id: &str) -> bool {
    let compact = compact_id(id);
    let compact = compact.strip_prefix("widget").unwrap_or(&compact);
    let Some(rest) = compact.strip_prefix("aiusage") else {
        return false;
    };
    !rest.is_empty()
        && !AI_PROVIDER_NAMES
            .iter()
            .any(|(_, name)| compact_id(name) == rest)
}

/// All `DockWidgetService` IDs, including the hidden legacy aliases `Date` and `ShowDesktop`.
pub const SUPPORTED_WIDGET_IDS: [&str; 64] = [
    "Clock",
    "WorldClock",
    "Prayer",
    "Weather",
    "DayProgress",
    "WeekProgress",
    "MonthProgress",
    "YearProgress",
    "Stopwatch",
    "Countdown",
    "SystemStats",
    "NetSpeed",
    "Battery",
    "PowerMode",
    "BluetoothBattery",
    "Storage",
    "AiUsageClaude",
    "AiUsageCodex",
    "AiUsageOpenCode",
    "AiUsageCopilot",
    "AiUsageDeepSeek",
    "AiUsageOllama",
    "AiUsageKimi",
    "AiUsageOpenRouter",
    "AiUsageCursor",
    "Media",
    "Audio",
    "Brightness",
    "QuickSettings",
    "KeyboardLayout",
    "Focus",
    "Awake",
    "Screenshot",
    "Twitch",
    "QuickNotes",
    "StickyNotes",
    "Todo",
    "FileDrop",
    "ClipboardHistory",
    "ScreenTime",
    "Currency",
    "Crypto",
    "StockMarket",
    "GitStatus",
    "GitHubActivity",
    "Email",
    "Kick",
    "DevResend",
    "DevLinear",
    "DevSupabase",
    "DevGitHubNotifications",
    "DevGitHubActivity",
    "DevGitHubOverview",
    "DevLeetCode",
    "DevPlausible",
    "DevDataFast",
    "DevDub",
    "SocialYouTube",
    "SocialTwitch",
    "SocialKick",
    "SocialInstagram",
    "SocialX",
    "Date",
    "ShowDesktop",
];

/// Catalog cards only (`CatalogDescriptors`): the two hidden legacy IDs (`Date`,
/// `ShowDesktop`) are deliberately excluded. Kept for reference parity; island limits use the
/// dedicated caps below because custom widgets are valid IDs too.
pub const CATALOG_WIDGET_COUNT: usize = SUPPORTED_WIDGET_IDS.len() - 2;

/// Safety caps for persisted Dynamic Island maps. They bound memory/disk usage and are
/// intentionally larger than the catalog count: `custom:` IDs and the hidden legacy widgets are
/// valid placements/order entries as well.
pub const MAX_ISLAND_PLACEMENTS: usize = 128;
pub const MAX_ISLAND_ORDER_IDS: usize = 128;
pub const MAX_ISLAND_MONITOR_ORDERS: usize = 32;

pub const RETIRED_WIDGET_IDS: [&str; 22] = [
    "Memory",
    "Search",
    "Desktops",
    "Tray",
    "Clipboard",
    "FileShelf",
    "Shelf",
    "Tasks",
    "AiAgents",
    "FinTotalRevenue",
    "FinStripe",
    "FinPolar",
    "FinLemonSqueezy",
    "FinPaddle",
    "FinGumroad",
    "FinDodo",
    "FinShopify",
    "Uptime",
    "Privacy",
    "ColorPicker",
    "Markets",
    "Calendar",
];
pub const MAX_PINNED_TRAY_ICONS: usize = 64;
pub const MAX_PINNED_TRAY_KEY_LEN: usize = 512;
pub const MAX_ICON_PADDING: i32 = 12;
/// Negative spacing pulls dock icons closer than the standard gap.
pub const MIN_ICON_PADDING: i32 = -16;

/// Validates and returns the slug of a user-created widget ID. The prefix is ASCII
/// case-insensitive so older files written as `CUSTOM:...` stay supported; the slug itself is
/// preserved verbatim (including its case) by the canonicalizer.
pub fn custom_widget_slug(id: &str) -> Option<&str> {
    const PREFIX: &str = "custom:";
    let slug = id
        .get(..PREFIX.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
        .map(|_| &id[PREFIX.len()..])?;
    (!slug.is_empty()
        && slug.len() <= 128
        && slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    .then_some(slug)
}

pub fn is_supported_widget_id(id: &str) -> bool {
    let id = id.trim();
    // User-created widgets live in the `custom:<slug>` namespace. The slug is
    // validated here so a settings file can never smuggle a path or a shell token.
    if custom_widget_slug(id).is_some() {
        return true;
    }
    // Retired provider IDs are deliberately absent from the catalog, so old files that still
    // mention one are rejected here instead of being silently accepted by an alias lookup.
    SUPPORTED_WIDGET_IDS
        .iter()
        .any(|known| known.eq_ignore_ascii_case(id))
}

/// Maps a UI catalog ID or legacy alias to the exact ID persisted by reference
/// `DockWidgetService` (`Widgets` / `InstalledWidgets` are validated against case-sensitive
/// PascalCase IDs). The Rust settings page uses snake_case catalog IDs such as `stats`,
/// `aiusage_claude` and `keyboard`; writing those verbatim made the next `load_from()` reject
/// the whole file as `UnsupportedWidgetId`, which is the "widgets vanished after adding a few"
/// failure. Normalizing every ID at the settings boundary keeps both builds reading the same
/// file and keeps `validate()`'s `enabled ⊆ installed` rule satisfiable.
///
/// Custom IDs always get the lowercase `custom:` prefix: two spellings of the same custom
/// widget would otherwise become two distinct map keys and trip the case-insensitive duplicate
/// check in `validate()`, resetting the whole file on the next load.
/// Zero-allocation comparison under the same compact ASCII alphanumeric key as [`compact_id`].
pub fn eq_compact_ascii(a: &str, b: &str) -> bool {
    let mut ai = a
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|byte| byte.to_ascii_lowercase());
    let mut bi = b
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|byte| byte.to_ascii_lowercase());
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) if ac == bc => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Zero-allocation helper resolving a widget ID to a static canonical ID when it matches
/// any built-in widget or legacy alias.
pub fn canonical_builtin_widget_id(id: &str) -> Option<&'static str> {
    let id = id.trim();
    let first = id
        .bytes()
        .find(u8::is_ascii_alphanumeric)?
        .to_ascii_lowercase();
    // Compact catalog IDs are unique, so this also finds every exact spelling. The first
    // letter rules out most of the catalog, because each dock pass resolves every chip.
    if let Some(&canonical) = SUPPORTED_WIDGET_IDS.iter().find(|known| {
        known.as_bytes()[0].to_ascii_lowercase() == first && eq_compact_ascii(known, id)
    }) {
        return Some(canonical);
    }
    // Historic snake_case spellings that do not compact to a catalog ID.
    if eq_compact_ascii(id, "stats") {
        return Some("SystemStats");
    }
    if eq_compact_ascii(id, "keyboard") {
        return Some("KeyboardLayout");
    }
    if eq_compact_ascii(id, "plausible") {
        return Some("DevPlausible");
    }
    if eq_compact_ascii(id, "datafast") {
        return Some("DevDataFast");
    }
    if eq_compact_ascii(id, "dub") {
        return Some("DevDub");
    }
    if eq_compact_ascii(id, "youtube") {
        return Some("SocialYouTube");
    }
    if eq_compact_ascii(id, "instagram") {
        return Some("SocialInstagram");
    }
    if eq_compact_ascii(id, "twitter") || eq_compact_ascii(id, "x") {
        return Some("SocialX");
    }
    None
}

/// Borrow the comparison key. Case-insensitive comparisons already ignore
/// the case of a custom prefix, so only persistence needs to rewrite it.
pub(crate) fn widget_comparison_id(id: &str) -> &str {
    let id = id.trim();
    if let Some(canonical) = canonical_builtin_widget_id(id) {
        return canonical;
    }
    // Dynamic Island instances such as `worldclock@tokyo` belong to their widget.
    if let Some((base, _)) = id.split_once('@')
        && let Some(canonical) = canonical_builtin_widget_id(base)
    {
        return canonical;
    }
    id
}

pub fn canonical_widget_setting_id(id: &str) -> String {
    let id = widget_comparison_id(id);
    if let Some(slug) = custom_widget_slug(id) {
        return format!("custom:{slug}");
    }
    id.to_owned()
}

/// Canonical ID for a dock-order entry. Instance suffixes distinguish separate
/// dock chips such as individual World Clock city clocks.
pub fn canonical_widget_order_id(id: &str) -> String {
    let id = id.trim();
    if let Some((base, instance)) = id.split_once('@')
        && let Some(canonical) = canonical_builtin_widget_id(base)
    {
        return format!("{canonical}@{}", instance.trim());
    }
    canonical_widget_setting_id(id)
}

/// Canonicalizes a free-form dock-order item. Only `widget:` tokens carry a widget
/// ID; shell/app/stack tokens are returned unchanged.
pub fn canonicalize_widget_token(item: &str) -> String {
    let trimmed = item.trim();
    let Some((prefix, id)) = trimmed.split_once(':') else {
        return trimmed.to_owned();
    };
    if !prefix.eq_ignore_ascii_case("widget") {
        return trimmed.to_owned();
    }
    format!("widget:{}", canonical_widget_order_id(id))
}

/// A precise weather location inside `DockSettings::weather_city`, such as a
/// district of a large city or a detected position. The forecast is read for
/// these coordinates instead of the geocoded city centre.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WeatherPlace {
    /// Short label shown on the Weather chip, e.g. `Kadıköy`.
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl WeatherPlace {
    /// A usable place: a short non-empty name and finite, in-range coordinates.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let name = self.name.trim();
        !name.is_empty()
            && name.len() <= 80
            && self.latitude.is_finite()
            && self.longitude.is_finite()
            && (-90.0..=90.0).contains(&self.latitude)
            && (-180.0..=180.0).contains(&self.longitude)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DockAppGroup {
    pub id: String,
    pub name: String,
    pub executable_paths: Vec<String>,
}

/// A `DockProfile` snapshot. All reference properties are typed with defaults, and any future
/// property is preserved in `extra` for a lossless round-trip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct DockProfile {
    pub name: String,
    pub position: DockPosition,
    pub size: DockSize,
    pub auto_hide: AutoHideMode,
    /// reference calls this `Widgets`; the port's historic name is `EnabledWidgets`.
    #[serde(alias = "Widgets", deserialize_with = "deserialize_null_default")]
    pub enabled_widgets: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub hidden_apps: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub installed_widgets: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub widget_order: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub dock_item_order: Vec<String>,
    pub dock_width_mode: Option<DockWidthMode>,
    pub dock_width_pixels: Option<i32>,
    pub dock_width_percent: Option<i32>,
    pub theme: Option<AppTheme>,
    pub theme_pack: Option<String>,
    pub launcher_hotkey: Option<HotkeyChoice>,
    pub dock_hotkey: Option<HotkeyChoice>,
    pub custom_launcher_hotkey: Option<String>,
    pub custom_dock_hotkey: Option<String>,
    /// Unknown keys from newer/older builds preserved on round-trip save.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MonitorDockPins {
    pub user_pinned_apps: Vec<String>,
    pub user_unpinned_apps: Vec<String>,
    pub pin_order: Option<Vec<String>>,
    pub dock_item_order: Vec<String>,
    pub stack_folders: Vec<String>,
}

/// An explicit secondary display policy. Missing profiles retain the legacy
/// global display settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MonitorDockMode {
    Disabled,
    LightStrip,
    FullDock,
    WidgetsOnly,
    MirrorMain,
    #[default]
    #[serde(other)]
    Inherit,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct MonitorDockProfile {
    pub mode: MonitorDockMode,
    pub background: Option<SurfaceBackground>,
    pub opacity: Option<f64>,
    pub size: Option<DockSize>,
    pub edge: Option<DockEdge>,
    pub shell_style: Option<DockShellStyle>,
    pub auto_hide: Option<AutoHideMode>,
    pub width_mode: Option<DockWidthMode>,
    pub width_pixels: Option<i32>,
    pub width_percent: Option<i32>,
    pub height_mode: Option<DockHeightMode>,
    pub height_pixels: Option<i32>,
    pub height_percent: Option<i32>,
    pub apps: Option<SecondaryAppScope>,
    pub widgets: Option<Vec<String>>,
    pub widget_order: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct DockSettings {
    pub position: DockPosition,
    pub edge: DockEdge,
    pub size: DockSize,
    pub theme: AppTheme,
    pub auto_hide: AutoHideMode,
    pub dock_background: SurfaceBackground,
    pub dock_opacity: f64,
    pub dock_border_thickness: f64,
    pub dock_corner_radius: Option<i32>,
    #[serde(deserialize_with = "null_as_i32")]
    pub dock_bottom_gap_pixels: i32,
    pub dock_icon_padding: i32,
    pub dock_scale: f64,
    /// Icon artwork size relative to the size preset (`1.0` = preset proportions).
    pub dock_icon_scale: f64,
    /// Per-event dock icon effects and magnification tuning.
    pub icon_animations: IconAnimationSettings,
    pub animations_enabled: bool,
    #[serde(default)]
    pub genie_effect: bool,
    /// Short badge and menu transitions (default off). Follows `animations_enabled` and the
    /// system animation preference.
    #[serde(default)]
    pub micro_animations: bool,
    /// Target animation frame rate (`None` = monitor VSync/Hz, `Some(fps)` = `15..=monitor_hz`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animation_fps: Option<u32>,
    pub magnification_enabled: bool,
    /// Whether the magnified icon may push its neighbours aside and grow the dock surface.
    /// reference feature request #182: older builds only scaled icons in place.
    #[serde(default = "default_true")]
    pub magnification_expands_dock: bool,
    #[serde(default)]
    pub fisheye_intensity: FisheyeIntensity,
    #[serde(default)]
    pub middle_click_action: MiddleClickAction,
    /// Ctrl + wheel, Ctrl + middle click and the matching keys change the volume of the app
    /// under a dock icon (default off). The plain gestures are never affected.
    #[serde(default)]
    pub app_volume_control: bool,
    #[serde(alias = "FocusModeEnabled")]
    pub focus_mode: bool,
    pub show_recycle_bin: bool,
    pub show_tray_button: bool,
    pub show_on_all_monitors: bool,
    pub show_desktop_button: bool,
    /// Show Desktop hides and restores windows on every monitor when enabled.
    /// The default keeps the operation local to the dock that was clicked.
    #[serde(default)]
    pub show_desktop_all_monitors: bool,
    /// What `Win+D` does. The default preserves the native Windows behavior.
    #[serde(default)]
    pub show_desktop_mode: ShowDesktopMode,
    pub dock_custom_width_dips: Option<f32>,
    pub reveal_dock_on_win_key: bool,
    /// Temporarily reveal an auto-hidden dock (up to 15 s, never over fullscreen)
    /// when a taskbar window flashes for attention (`HSHELL_FLASH`).
    #[serde(default)]
    pub reveal_dock_on_attention: bool,
    pub current_desktop_only: bool,
    /// Whether the user answered the first-run prompt that asks before the
    /// Windows taskbar is hidden. Older settings without this key are unknown,
    /// not proof of consent.
    #[serde(default)]
    pub taskbar_replacement_consented: bool,
    /// Whether the dock hides and replaces the Windows taskbar. `false` keeps the
    /// native taskbar visible and runs the dock alongside it.
    #[serde(default = "default_true")]
    pub replace_windows_taskbar: bool,
    /// Whether OpenTaskBar yields topmost Z-order, avoids aggressive edge/hover
    /// reveal, and auto-dismisses open flyouts/menus when an external Command
    /// Palette or launcher window is foreground.
    #[serde(default = "default_true")]
    pub command_palette_compat_enabled: bool,
    /// Opt in to replacing the system Alt+Tab switcher.
    #[serde(default)]
    pub enable_3d_alt_tab: bool,
    /// Visual layout style of the Alt+Tab window switcher (default `CoverFlow`).
    #[serde(default)]
    pub alt_tab_style: AltTabStyle,
    /// Window monitor scope of the Alt+Tab switcher (default `AllMonitors`).
    #[serde(default)]
    pub alt_tab_window_scope: AltTabWindowScope,

    // ---- WIP settings kept from the pre-integration port ----
    /// BCP 47 UI culture. `AppLanguageConverter` values are normalized on load.
    #[serde(
        default = "default_language",
        deserialize_with = "deserialize_language"
    )]
    pub language: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub ui_font_family: String,
    #[serde(default = "default_font_size")]
    pub ui_font_size: f32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub theme_pack: String,
    pub clock_24_hour: bool,
    pub clock_show_seconds: bool,
    pub calendar: CalendarSettings,
    pub date_style: ClockDateStyle,
    pub date_format: ClockDateFormat,
    pub clock_date_layout: ClockDateLayout,
    #[serde(default)]
    pub clock_appearance: ClockAppearance,
    #[serde(default)]
    pub power_mode_appearance: PowerModeAppearance,
    #[serde(default)]
    pub power_mode_label_mode: PowerModeLabelMode,
    #[serde(default)]
    pub power_mode_color_emphasis: bool,
    /// `SystemMeters` bit flags: Cpu=1, Memory=2, Gpu=16, GpuTemperature=32.
    #[serde(deserialize_with = "deserialize_stats_meters")]
    pub stats_meters: u32,
    /// Dock chip visual style for System Resources (`Original` preserves the pre-redesign layout).
    #[serde(default)]
    pub stats_appearance: SystemStatsAppearance,
    /// Apply warning/critical load accent colors (`>= 80%` warning, `>= 90%` danger) in opt-in styles.
    #[serde(default = "default_true")]
    pub stats_alert_colors: bool,
    /// Optional temperature unit override for System Resources GPU °C (`None` follows `weather_unit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats_temperature_unit: Option<TemperatureUnit>,
    /// Dock chip visual style for Storage (`Original` preserves the pre-redesign layout).
    #[serde(default)]
    pub storage_appearance: StorageAppearance,
    /// Drive letter filter for opt-in Storage styles (`""` or `"ALL"` = all fixed drives, `"C"` = C:).
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "String::is_empty"
    )]
    pub storage_drive_filter: String,
    /// Space readout format for opt-in Storage styles (`Free`, `Used`, `Pair`, `Percent`).
    #[serde(default)]
    pub storage_metric: StorageMetric,
    /// Capacity unit mode for opt-in Storage styles (`Auto` GB/TB or `GbOnly`).
    #[serde(default)]
    pub storage_capacity_unit: StorageCapacityUnit,
    /// Apply warning/critical usage accent colors (`>= 75%` warning, `>= 90%` danger) in opt-in styles.
    #[serde(default = "default_true")]
    pub storage_alert_colors: bool,
    pub global_widget_density: WidgetDensityMode,
    #[serde(default)]
    pub widget_flyout_trigger: WidgetFlyoutTrigger,
    #[serde(default = "default_true")]
    pub check_updates: bool,
    /// When enabled alongside `check_updates`, downloads, verifies, and applies
    /// updates automatically via the native background updater helper.
    #[serde(default)]
    pub auto_update: bool,
    pub menu_background: SurfaceBackground,
    pub widget_background: SurfaceBackground,
    pub settings_background: SurfaceBackground,
    /// Clear Crystal optical glass blur sigma in DIPs (`0.0..=36.0`, default `9.0`).
    #[serde(default = "default_glass_blur_sigma")]
    pub glass_blur_sigma: f64,
    /// Clear Crystal color vibrancy multiplier (`0.80..=2.00`, default `1.32`).
    #[serde(default = "default_glass_saturation")]
    pub glass_saturation: f64,
    /// Clear Crystal razor 1 px optical edge highlight intensity (`0.0..=1.0`, default `0.88`).
    #[serde(default = "default_glass_edge_glow")]
    pub glass_edge_glow: f64,
    /// Clear Crystal cursor-tracking 3D edge light toggle (default `true`).
    #[serde(default = "default_true")]
    pub glass_pointer_light: bool,
    pub dock_border_color: Option<String>,
    pub menu_border_thickness: f64,
    pub menu_border_color: Option<String>,
    pub widget_border_thickness: f64,
    pub widget_border_color: Option<String>,
    pub settings_border_thickness: f64,
    pub settings_border_color: Option<String>,
    /// Island widget placements: widget id -> display name (`"*"` = all displays).
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "HashMap::is_empty"
    )]
    pub dynamic_island_placements: HashMap<String, String>,
    pub dynamic_island_visibility: DynamicIslandVisibilityMode,
    #[serde(default = "default_true")]
    pub dynamic_island_hide_in_fullscreen: bool,
    pub dynamic_island_click_through: bool,
    /// reference writes `DynamicIslandEnabled`; the port's historic spelling is `DynamicIslandEnable`.
    #[serde(alias = "DynamicIslandEnabled", default = "default_true")]
    pub dynamic_island_enable: bool,
    pub dynamic_island_auto_hide: bool,
    pub dynamic_island_background: SurfaceBackground,
    /// `DynamicIslandBackgroundColor` (`#RRGGBB`). Kept as text so an invalid value from an
    /// older build is preserved; `dynamic_island_background_hex()` validates before use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_island_background_color: Option<String>,
    #[serde(default = "default_dynamic_island_opacity")]
    pub dynamic_island_opacity: f64,
    #[serde(default = "default_true")]
    pub dynamic_island_use_theme: bool,
    #[serde(
        default = "default_legacy_dynamic_island_style",
        deserialize_with = "deserialize_dynamic_island_style"
    )]
    pub dynamic_island_style: DynamicIslandStyle,
    #[serde(
        default,
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "HashMap::is_empty"
    )]
    pub dynamic_island_widget_orders: HashMap<String, Vec<String>>,

    #[serde(alias = "ShowClock")]
    pub show_clock_widget: bool,
    #[serde(alias = "ShowSystemStats")]
    pub show_system_stats_widget: bool,
    /// Explicitly enabled widget IDs. reference writes this key as `Widgets`.
    #[serde(alias = "Widgets", deserialize_with = "deserialize_null_default")]
    pub enabled_widgets: Vec<String>,
    pub weather_city: String,
    /// A district or detected position inside `weather_city`; `None` reads the
    /// forecast for the city itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather_place: Option<WeatherPlace>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub supabase_project_ref: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub leetcode_username: String,
    // ---- Prayer Times widget (opt-in; empty location until the user picks one) ----
    /// ISO 3166-1 alpha-2 country code of the prayer location.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prayer_country: String,
    /// Prayer location city name (kept verbatim, including custom/typed names).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prayer_city: String,
    /// Aladhan calculation method id (`None` = auto by country).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prayer_method: Option<u8>,
    /// Opt-in Dynamic Island prayer reminders (default off).
    #[serde(default)]
    pub prayer_reminder_enabled: bool,
    /// Minutes before the event a reminder fires (`0` = at prayer time).
    #[serde(default)]
    pub prayer_reminder_lead_minutes: u8,
    // ---- Analytics widgets (opt-in; API keys live exclusively in DPAPI) ----
    /// Plausible Analytics site domain (`site_id`, e.g. `example.com`).
    #[serde(
        default,
        alias = "plausible_site_id",
        skip_serializing_if = "String::is_empty"
    )]
    pub plausible_site_id: String,
    /// Tracked World Clock city IDs (empty falls back to the 4 default cities).
    #[serde(
        default,
        alias = "worldclock_cities",
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub worldclock_cities: Vec<String>,
    // ---- Social widgets (opt-in; credentials live strictly in the DPAPI secret store) ----
    /// Non-secret YouTube channel ID (`UC...`) or `@handle`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub youtube_channel_id: String,
    /// Non-secret Twitch handle for the minimal Twitch Followers counter widget.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub social_twitch_handle: String,
    /// Non-secret Kick handle for the minimal Kick Followers counter widget.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub social_kick_handle: String,
    /// Non-secret Instagram `@handle` for the Instagram Followers/Following widget.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub social_instagram_handle: String,
    /// Non-secret X (Twitter) `@handle` for the X Followers/Following widget.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub social_x_handle: String,
    /// Primary pinned ticker for the Markets widget (`"BTC"`, `"ETH"`, `"USDTRY"`, `"EURTRY"`, `"GOLD"`).
    #[serde(default = "default_markets_primary_symbol")]
    pub markets_primary_symbol: String,
    /// Crypto ticker pinned to the primary `crypto` dock chip without reordering `CryptoWatchlist`.
    #[serde(rename = "CryptoPinnedSymbol", default)]
    pub crypto_pinned_symbol: String,
    /// Dock chip display mode for Day Progress (`"both"`, `"bar"`, or `"percent"`).
    #[serde(default = "default_period_progress_chip_mode")]
    pub day_progress_chip_mode: String,
    /// Dock chip display mode for Week Progress (`"both"`, `"bar"`, or `"percent"`).
    #[serde(default = "default_period_progress_chip_mode")]
    pub week_progress_chip_mode: String,
    /// Dock chip display mode for Month Progress (`"both"`, `"bar"`, or `"percent"`).
    #[serde(default = "default_period_progress_chip_mode")]
    pub month_progress_chip_mode: String,
    /// Dock chip display mode for Year Progress (`"both"`, `"bar"`, or `"percent"`).
    #[serde(default = "default_period_progress_chip_mode")]
    pub year_progress_chip_mode: String,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub stack_folders: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub app_groups: Vec<DockAppGroup>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub profiles: Vec<DockProfile>,
    pub active_profile: Option<String>,
    pub pin_order: Option<Vec<String>>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub user_pinned_apps: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub user_unpinned_apps: Vec<String>,
    /// reference persistent tray pins (`PinnedTrayIcons`) map onto this historic port field.
    #[serde(
        alias = "PinnedTrayIcons",
        deserialize_with = "deserialize_null_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub user_pinned_background_apps: Vec<String>,

    // ---- 49 reference properties added for full settings parity ----
    pub previews_enabled: bool,
    pub notification_badges_enabled: bool,
    pub menu_opacity: f64,
    pub widget_opacity: f64,
    pub settings_opacity: f64,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub installed_widgets: Vec<String>,
    pub content_alignment: DockContentAlignment,
    pub focus_minutes: i32,
    pub focus_break_minutes: i32,
    pub focus_sessions: i32,
    /// Keep Awake: also hold the display on (`ES_DISPLAY_REQUIRED`) while a session runs.
    pub awake_keep_display: bool,
    /// Keep Awake duration used by the chip middle-click and the primary flyout action.
    /// `0` means indefinite; any other value must be one of [`AWAKE_DURATION_PRESETS`].
    pub awake_default_minutes: u32,
    pub start_action: StartButtonAction,
    pub start_placement: StartButtonPlacement,
    pub start_widget_index: i32,
    pub target_display: Option<String>,
    pub secondary_apps: SecondaryAppScope,
    pub secondary_widgets: bool,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub widget_order: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub widget_density_overrides: BTreeMap<String, WidgetDensityMode>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub dock_item_order: Vec<String>,
    pub ai_usage_ring: AiUsageRing,
    #[serde(rename = "OpenCodeAppearance", alias = "opencode_appearance", default)]
    pub opencode_appearance: OpenCodeAppearance,
    #[serde(
        rename = "OpenCodeFocusPeriod",
        alias = "opencode_focus_period",
        default
    )]
    pub opencode_focus_period: OpenCodeFocusPeriod,
    #[serde(
        rename = "OpenCodeWarningThreshold",
        alias = "opencode_warning_threshold",
        default = "default_opencode_warning_threshold"
    )]
    pub opencode_warning_threshold: u8,
    #[serde(
        rename = "OpenCodeShowReset",
        alias = "opencode_show_reset",
        default = "default_true"
    )]
    pub opencode_show_reset: bool,
    #[serde(rename = "OpenCodeCompact", alias = "opencode_compact", default)]
    pub opencode_compact: bool,
    /// Opt-in chip styles of the other AI usage widgets, keyed by widget ID.
    #[serde(
        rename = "AiWidgetStyles",
        default,
        deserialize_with = "deserialize_ai_widget_styles",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub ai_widget_styles: BTreeMap<String, AiWidgetStyle>,
    /// Opt-in chip looks, keyed by widget ID or by `<widget>@<location>`.
    #[serde(
        rename = "WidgetChipLooks",
        default,
        deserialize_with = "deserialize_chip_looks",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub chip_looks: BTreeMap<String, ChipLook>,
    /// Opt-in chip layouts, visibility rules, widget glass and rotating groups.
    #[serde(
        rename = "WidgetPersonalization",
        default,
        skip_serializing_if = "WidgetPersonalization::is_empty"
    )]
    pub personalization: WidgetPersonalization,
    #[serde(default = "default_true")]
    pub show_start_button: bool,
    pub show_search_button: bool,
    pub show_task_view_button: bool,
    #[serde(default)]
    pub show_notification_center_button: bool,
    /// `#RRGGBB` / `#AARRGGBB` colours of the Start, Search and Task View
    /// icons. `None` follows the theme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_button_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_button_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_view_button_color: Option<String>,
    pub dock_width_mode: DockWidthMode,
    pub dock_width_pixels: i32,
    pub dock_width_percent: i32,
    pub dock_top_gap_unit: DockGapUnit,
    pub dock_top_gap_pixels: i32,
    pub dock_top_gap_percent: i32,
    pub dock_bottom_gap_unit: DockGapUnit,
    pub dock_bottom_gap_percent: i32,
    pub dock_height_mode: DockHeightMode,
    pub dock_height_pixels: i32,
    pub dock_height_percent: i32,
    pub wireless_battery_poll_seconds: i32,
    pub wireless_battery_low_threshold: i32,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "deserialize_null_default"
    )]
    pub wireless_battery_device_alerts: BTreeMap<String, i32>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub ignored_wireless_devices: Vec<String>,
    #[serde(deserialize_with = "deserialize_null_default")]
    pub wireless_device_aliases: BTreeMap<String, String>,
    pub wireless_battery_listen_only: bool,
    #[serde(default)]
    pub wireless_battery_appearance: WirelessBatteryAppearance,
    #[serde(default)]
    pub net_speed_appearance: NetSpeedAppearance,
    #[serde(default)]
    pub net_speed_unit: NetSpeedUnit,
    #[serde(default = "default_net_speed_poll_seconds")]
    pub net_speed_poll_seconds: i32,
    #[serde(default = "default_true")]
    pub net_speed_show_icon: bool,
    #[serde(default = "default_true")]
    pub net_speed_show_decimals: bool,
    pub weather_unit: TemperatureUnit,
    #[serde(default)]
    pub weather_appearance: WeatherAppearance,
    #[serde(default)]
    pub weather_detail_mode: WeatherDetailMode,
    pub mirror_main_dock: bool,
    /// Pins and their order are retained by physical display identity when docks are independent.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub monitor_dock_pins: BTreeMap<String, MonitorDockPins>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub monitor_dock_profiles: BTreeMap<String, MonitorDockProfile>,
    /// Stable display ID that receives widgets overflowing the main dock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dock_widget_overflow_display: Option<String>,

    // Hotkeys are needed by `validate()` (`IsValid` rejects launcher/dock conflicts).
    pub launcher_hotkey: HotkeyChoice,
    pub dock_hotkey: HotkeyChoice,
    pub custom_launcher_hotkey: Option<String>,
    pub custom_dock_hotkey: Option<String>,

    // ---- OLED / display care (reference DockSettings tail properties) ----
    /// Suppresses the spatial glass edge glow and cursor light on OLED panels.
    #[serde(default)]
    pub oled_reduce_glow_enabled: bool,
    /// Periodically nudges static content to reduce burn-in.
    #[serde(default)]
    pub burn_in_shift_enabled: bool,
    /// Interval between burn-in shifts in minutes (`5..=120`, default `30`).
    /// Field-level `serde(default)` must use this helper: a bare `i32::default()` is `0`.
    #[serde(default = "default_burn_in_shift_minutes")]
    pub burn_in_shift_minutes: i32,
    #[serde(default)]
    pub oled_auto_trigger_enabled: bool,
    /// Battery level that automatically enables OLED care; `0` disables the trigger.
    #[serde(default)]
    pub oled_low_battery_threshold: i32,
    #[serde(default)]
    pub oled_auto_on_night_light: bool,
    #[serde(default)]
    pub ambient_mode_enabled: bool,
    /// Separate animation frame cap (`0` = unlimited, `30`/`60`/`120` FPS).
    /// `animation_fps` above is the older VSync-relative setting and stays independent.
    #[serde(default)]
    pub animation_fps_cap: i32,

    // ---- Shell style & curated theme presets (theme gallery slice T1) ----
    // All additive: older settings files deserialize with the exact pre-gallery look.
    /// Dock container silhouette (default `FloatingPill`).
    #[serde(default)]
    pub dock_shell_style: DockShellStyle,
    /// Corner geometry source of the dock surface (default `Theme`).
    #[serde(default)]
    pub dock_corner_style: DockCornerStyle,
    /// Gap between split islands in DIPs (`0..=200`, default `14`).
    #[serde(default = "default_island_gap_dips")]
    pub island_gap_dips: i32,
    /// Optional per-icon bubble container (default `None` = bare icon cells).
    #[serde(default)]
    pub icon_container_style: IconContainerStyle,
    /// Global look applied to dock app icons (default `Original`).
    #[serde(default)]
    pub icon_style: IconStyle,
    /// Per-app icon look overrides, keyed by launch spec (case-insensitive).
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub app_icon_styles: Vec<AppIconStyle>,
    /// Icon bubble fill opacity (`0.0..=1.0`, default `0.35`).
    #[serde(default = "default_icon_container_opacity")]
    pub icon_container_opacity: f64,
    /// Running-app indicator shape (default `Dot`).
    #[serde(default)]
    pub active_indicator_style: ActiveIndicatorStyle,
    /// Optical rim treatment of the glass surface (default `Sheen`).
    #[serde(default)]
    pub glass_rim_style: GlassRimStyle,
    /// Glass look of the dock only (default `Original`).
    #[serde(default)]
    pub dock_glass_material: DockGlassMaterial,
    /// Fine film-grain intensity mixed into the glass fill (`0.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub glass_noise: f64,
    /// How strongly glass keeps a bright backdrop from washing out dark-theme text (and a
    /// dark backdrop from muddying light-theme text): `0.0` is off, `1.0` the strongest
    /// limit (default `0.5`). Backdrops darker than the limit are left untouched.
    #[serde(default = "default_glass_readability")]
    pub glass_readability: f64,
    /// The original glass adapts every pixel to the luminance behind it (default off).
    /// Replaces `glass_readability` while on; clear and frosted looks are not affected.
    #[serde(default)]
    pub smart_glass: bool,
    /// Gallery preset currently applied (`None` = fully custom look). Tracked so the
    /// Settings theme gallery can highlight the active card; not a rendering input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_shell_preset: Option<String>,

    /// Unknown keys from other OpenTaskbar builds preserved on round-trip save.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HolidayRegion {
    Japan,
    SouthKorea,
    Singapore,
    UnitedStates,
    France,
    Germany,
    MainlandChina,
    HongKong,
    #[default]
    #[serde(other)]
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct CalendarSettings {
    pub region: HolidayRegion,
    pub festivals: bool,
    pub lunar: bool,
    pub terms: bool,
    pub schedule: bool,
    pub auto_update: bool,
}

impl Default for CalendarSettings {
    fn default() -> Self {
        Self {
            region: HolidayRegion::System,
            festivals: true,
            lunar: true,
            terms: true,
            schedule: true,
            auto_update: true,
        }
    }
}

impl Default for DockSettings {
    fn default() -> Self {
        Self {
            position: DockPosition::Center,
            edge: DockEdge::Bottom,
            size: DockSize::Compact,
            theme: AppTheme::System,
            auto_hide: AutoHideMode::Disabled,
            dock_background: SurfaceBackground::Glass,
            dock_opacity: 0.9,
            dock_border_thickness: 1.0,
            dock_corner_radius: None,
            dock_bottom_gap_pixels: 6,
            dock_icon_padding: 0,
            dock_scale: 1.0,
            dock_icon_scale: 1.0,
            icon_animations: IconAnimationSettings::default(),
            animations_enabled: true,
            genie_effect: false,
            micro_animations: false,
            animation_fps: None,
            magnification_enabled: true,
            magnification_expands_dock: true,
            fisheye_intensity: FisheyeIntensity::Normal,
            middle_click_action: MiddleClickAction::NewWindow,
            app_volume_control: false,
            focus_mode: false,
            show_recycle_bin: true,
            show_tray_button: true,
            show_on_all_monitors: true,
            show_desktop_button: true,
            show_desktop_all_monitors: false,
            show_desktop_mode: ShowDesktopMode::WindowsDefault,
            dock_custom_width_dips: None,
            reveal_dock_on_win_key: true,
            reveal_dock_on_attention: false,
            current_desktop_only: false,
            taskbar_replacement_consented: false,
            replace_windows_taskbar: true,
            command_palette_compat_enabled: true,
            enable_3d_alt_tab: false,
            alt_tab_style: AltTabStyle::CoverFlow,
            alt_tab_window_scope: AltTabWindowScope::AllMonitors,

            language: default_language(),
            ui_font_family: String::new(),
            ui_font_size: default_font_size(),
            theme_pack: String::new(),
            clock_24_hour: true,
            clock_show_seconds: false,
            calendar: CalendarSettings::default(),
            date_style: ClockDateStyle::DayAndShortDate,
            date_format: ClockDateFormat::System,
            clock_date_layout: ClockDateLayout::Beside,
            clock_appearance: ClockAppearance::Original,
            power_mode_appearance: PowerModeAppearance::GaugeLabel,
            power_mode_label_mode: PowerModeLabelMode::Short,
            power_mode_color_emphasis: false,
            stats_meters: stats_meters::ALL as u32,
            stats_appearance: SystemStatsAppearance::Original,
            stats_alert_colors: true,
            stats_temperature_unit: None,
            storage_appearance: StorageAppearance::Original,
            storage_drive_filter: String::new(),
            storage_metric: StorageMetric::Free,
            storage_capacity_unit: StorageCapacityUnit::Auto,
            storage_alert_colors: true,
            global_widget_density: WidgetDensityMode::Auto,
            widget_flyout_trigger: WidgetFlyoutTrigger::Click,
            check_updates: true,
            auto_update: false,
            menu_background: SurfaceBackground::Glass,
            widget_background: SurfaceBackground::Glass,
            settings_background: SurfaceBackground::Glass,
            glass_blur_sigma: default_glass_blur_sigma(),
            glass_saturation: default_glass_saturation(),
            glass_edge_glow: default_glass_edge_glow(),
            glass_pointer_light: true,
            dock_border_color: None,
            menu_border_thickness: 1.0,
            menu_border_color: None,
            widget_border_thickness: 1.0,
            widget_border_color: None,
            settings_border_thickness: 1.0,
            settings_border_color: None,
            dynamic_island_placements: HashMap::new(),
            dynamic_island_visibility: DynamicIslandVisibilityMode::Always,
            dynamic_island_hide_in_fullscreen: true,
            dynamic_island_click_through: false,
            dynamic_island_enable: true,
            dynamic_island_auto_hide: false,
            dynamic_island_background: SurfaceBackground::Glass,
            dynamic_island_background_color: None,
            dynamic_island_opacity: default_dynamic_island_opacity(),
            dynamic_island_use_theme: true,
            dynamic_island_style: DynamicIslandStyle::Attached,
            dynamic_island_widget_orders: HashMap::new(),

            show_clock_widget: false,
            show_system_stats_widget: false,
            enabled_widgets: Vec::new(),
            weather_city: String::new(),
            weather_place: None,
            supabase_project_ref: String::new(),
            leetcode_username: String::new(),
            prayer_country: String::new(),
            prayer_city: String::new(),
            prayer_method: None,
            prayer_reminder_enabled: false,
            prayer_reminder_lead_minutes: 0,
            plausible_site_id: String::new(),
            worldclock_cities: Vec::new(),
            youtube_channel_id: String::new(),
            social_twitch_handle: String::new(),
            social_kick_handle: String::new(),
            social_instagram_handle: String::new(),
            social_x_handle: String::new(),
            markets_primary_symbol: default_markets_primary_symbol(),
            crypto_pinned_symbol: String::new(),
            day_progress_chip_mode: default_period_progress_chip_mode(),
            week_progress_chip_mode: default_period_progress_chip_mode(),
            month_progress_chip_mode: default_period_progress_chip_mode(),
            year_progress_chip_mode: default_period_progress_chip_mode(),
            stack_folders: Vec::new(),
            app_groups: Vec::new(),
            profiles: Vec::new(),
            active_profile: None,
            pin_order: None,
            user_pinned_apps: Vec::new(),
            user_unpinned_apps: Vec::new(),
            user_pinned_background_apps: Vec::new(),

            previews_enabled: true,
            notification_badges_enabled: true,
            menu_opacity: 0.9,
            widget_opacity: 0.9,
            settings_opacity: 0.9,
            installed_widgets: Vec::new(),
            content_alignment: DockContentAlignment::Center,
            focus_minutes: 25,
            focus_break_minutes: 5,
            focus_sessions: 4,
            awake_keep_display: true,
            awake_default_minutes: AWAKE_DEFAULT_MINUTES,
            start_action: StartButtonAction::WindowsStart,
            start_placement: StartButtonPlacement::Start,
            start_widget_index: 0,
            target_display: None,
            secondary_apps: SecondaryAppScope::AllMonitors,
            secondary_widgets: true,
            widget_order: Vec::new(),
            widget_density_overrides: BTreeMap::new(),
            dock_item_order: Vec::new(),
            ai_usage_ring: AiUsageRing::Highest,
            opencode_appearance: OpenCodeAppearance::Bars,
            opencode_focus_period: OpenCodeFocusPeriod::Highest,
            opencode_warning_threshold: DEFAULT_OPENCODE_WARNING_THRESHOLD,
            opencode_show_reset: true,
            opencode_compact: false,
            ai_widget_styles: BTreeMap::new(),
            chip_looks: BTreeMap::new(),
            personalization: WidgetPersonalization::default(),
            show_start_button: true,
            show_search_button: true,
            show_task_view_button: true,
            show_notification_center_button: false,
            start_button_color: None,
            search_button_color: None,
            task_view_button_color: None,
            dock_width_mode: DockWidthMode::Auto,
            dock_width_pixels: 900,
            dock_width_percent: 60,
            dock_top_gap_unit: DockGapUnit::Pixels,
            dock_top_gap_pixels: 0,
            dock_top_gap_percent: 0,
            dock_bottom_gap_unit: DockGapUnit::Pixels,
            dock_bottom_gap_percent: 0,
            dock_height_mode: DockHeightMode::Auto,
            dock_height_pixels: 48,
            dock_height_percent: 7,
            wireless_battery_poll_seconds: 30,
            wireless_battery_low_threshold: 0,
            wireless_battery_device_alerts: BTreeMap::new(),
            ignored_wireless_devices: Vec::new(),
            wireless_device_aliases: BTreeMap::new(),
            wireless_battery_listen_only: false,
            wireless_battery_appearance: WirelessBatteryAppearance::Classic,
            net_speed_appearance: NetSpeedAppearance::Original,
            net_speed_unit: NetSpeedUnit::Bytes,
            net_speed_poll_seconds: default_net_speed_poll_seconds(),
            net_speed_show_icon: true,
            net_speed_show_decimals: true,
            weather_unit: TemperatureUnit::Celsius,
            weather_appearance: WeatherAppearance::Original,
            weather_detail_mode: WeatherDetailMode::City,
            mirror_main_dock: true,
            monitor_dock_pins: BTreeMap::new(),
            monitor_dock_profiles: BTreeMap::new(),
            dock_widget_overflow_display: None,

            launcher_hotkey: HotkeyChoice::AltSpace,
            dock_hotkey: HotkeyChoice::CtrlAltD,
            custom_launcher_hotkey: None,
            custom_dock_hotkey: None,

            oled_reduce_glow_enabled: false,
            burn_in_shift_enabled: false,
            burn_in_shift_minutes: 30,
            oled_auto_trigger_enabled: false,
            oled_low_battery_threshold: 0,
            oled_auto_on_night_light: false,
            ambient_mode_enabled: false,
            animation_fps_cap: 0,

            dock_shell_style: DockShellStyle::FloatingPill,
            dock_corner_style: DockCornerStyle::Theme,
            island_gap_dips: default_island_gap_dips(),
            icon_container_style: IconContainerStyle::None,
            icon_style: IconStyle::Original,
            app_icon_styles: Vec::new(),
            icon_container_opacity: default_icon_container_opacity(),
            active_indicator_style: ActiveIndicatorStyle::Dot,
            glass_rim_style: GlassRimStyle::Sheen,
            dock_glass_material: DockGlassMaterial::Original,
            glass_noise: 0.0,
            glass_readability: default_glass_readability(),
            smart_glass: false,
            active_shell_preset: None,

            extra: Map::new(),
        }
    }
}

impl DockSettings {
    /// True when startup must ask the user before hiding the Windows taskbar.
    ///
    #[must_use]
    pub const fn taskbar_replacement_consent_required(&self) -> bool {
        !self.taskbar_replacement_consented
    }

    /// Records the answer to the first-run taskbar prompt. Both answers mark the
    /// prompt as answered so it is never shown again; declining keeps the native
    /// Windows taskbar visible.
    pub const fn record_taskbar_replacement_answer(&mut self, accepted: bool) {
        self.taskbar_replacement_consented = true;
        self.replace_windows_taskbar = accepted;
    }

    /// Validated polling interval in seconds (`1`, `2`, `3` or `5`; default `1`) for the
    /// Network Speed widget. Hand-edited values snap to the nearest slower option.
    #[must_use]
    pub const fn net_speed_poll_interval_seconds(&self) -> u64 {
        match self.net_speed_poll_seconds {
            2 => 2,
            3 => 3,
            secs if secs >= 4 => 5,
            _ => 1,
        }
    }

    /// Resolves the temperature unit used by the System Resources widget,
    /// falling back to `weather_unit` when no override is configured.
    #[must_use]
    pub const fn effective_stats_temperature_unit(&self) -> TemperatureUnit {
        match self.stats_temperature_unit {
            Some(TemperatureUnit::Fahrenheit) => TemperatureUnit::Fahrenheit,
            Some(TemperatureUnit::Celsius) => TemperatureUnit::Celsius,
            Some(TemperatureUnit::Unknown) | None => self.weather_unit,
        }
    }

    /// Whether the user chose one of the clear glass looks for a glass dock. Glass menus
    /// and the glass Settings window follow this choice; everything else keeps the
    /// original glass.
    #[must_use]
    pub fn uses_clear_glass(&self) -> bool {
        self.dock_background == SurfaceBackground::Glass
            && matches!(
                self.dock_glass_material,
                DockGlassMaterial::ThinClear
                    | DockGlassMaterial::LensEdge
                    | DockGlassMaterial::LightFrost
            )
    }

    /// Returns a normalized uppercase drive letter (`'A'..='Z'`) when a single drive
    /// is targeted for opt-in Storage styles, or `None` for all drives.
    #[must_use]
    pub fn normalized_storage_drive_filter(&self) -> Option<char> {
        let trimmed = self.storage_drive_filter.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("ALL") {
            return None;
        }
        let mut chars = trimmed.chars();
        let first = chars.next()?;
        if !first.is_ascii_alphabetic() {
            return None;
        }
        match chars.next() {
            None | Some(':') if chars.next().is_none() => Some(first.to_ascii_uppercase()),
            _ => None,
        }
    }
}

// ---- serde helpers: reference writes `null` for unset values and `Layout` as an enum string ----
