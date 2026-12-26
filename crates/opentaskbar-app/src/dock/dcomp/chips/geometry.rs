#![allow(clippy::struct_excessive_bools)]
use crate::dock::dcomp::*;
pub use opentaskbar_widgets_ui::{
    IslandEmailDetail, IslandEmailRow, IslandFileDropDetail, IslandFileTile, IslandKeyboardDetail,
    IslandKeyboardRow, IslandPack7Detail, IslandScreenshotDetail, IslandTodoDetail, IslandTodoRow,
};

/// Everything `create_island_chrome_surface` needs; the island resolves colours,
/// geometry and the symmetric header layout before asking for a surface.
pub struct IslandChromeRender<'a> {
    pub width_dips: f32,
    pub height_dips: f32,
    pub dpi: f32,
    pub is_dark: bool,
    /// Windows text and window colours when forced colours are enabled.
    pub system_colors: Option<(Rgb, Rgb)>,
    pub opacity: f32,
    pub background: SurfaceBackground,
    /// Solid / tint fill (custom `#RRGGBB`, active theme surface or neutral pill).
    pub fill_rgb: Rgb,
    /// `Notch`: flat top edge flush with the monitor, rounded bottom corners.
    /// `Floating`: four rounded corners (a detached capsule).
    pub top_flush: bool,
    /// When `Some(shape)`, draws the concave-shoulder Attached Dynamic Island
    /// silhouette (open border on the attached edge, body shifted by `shoulder_radius_dips`).
    pub attached: Option<opentaskbar_design::attached_island::AttachedIslandShape>,
    pub radius_dips: f32,
    pub layout: &'a crate::dock::dynamic_island::IslandHeaderLayout,
    pub current_page: usize,
    pub expanded: bool,
    pub maximized: bool,
    pub hovered_btn: Option<IslandButton>,
    pub pressed_btn: Option<IslandButton>,
    /// Hover / expanded / pinned: draw navigation and any detail controls in the layout.
    pub controls_visible: bool,
    pub border_rgb: Rgb,
    pub border_width_dips: f32,
    pub glass_host_active: bool,
    /// Strip layout hairline divider x positions (island DIPs).
    pub dividers_dips: &'a [f32],
    /// Draw the pin toggle in expanded details.
    pub show_pin: bool,
    pub pinned: bool,
    pub waveform_active: bool,
    /// Slim resting capsule (`DynamicIslandIdleMode::Minimal`): no navigation chrome, only
    /// `lyric_pill` (lyric / clock / track / AI usage line) and the waveform.
    pub minimal: bool,
    /// Trimmed one-line text of the minimal capsule.
    pub lyric_pill: Option<&'a str>,
    /// Overlay presentation: capsule only, the overlay node draws the content on top.
    pub bare: bool,
}

/// Content of the single lazily allocated island overlay node.
pub enum IslandOverlayContent<'a> {
    /// N1 transient system HUD pill (progress bar for level HUDs, badge otherwise).
    Hud {
        icon: &'a str,
        title: &'a str,
        subtitle: &'a str,
        progress: Option<f32>,
        accent_rgb: Option<Rgb>,
    },
    /// O5 mirrored notification pill.
    Notification {
        app_name: &'a str,
        title: &'a str,
        body: &'a str,
    },
}

/// Everything `create_island_overlay_surface` needs; geometry comes from
/// `IslandOverlayLayout` so hit testing always matches what is drawn.
pub struct IslandOverlayRender<'a> {
    pub content: IslandOverlayContent<'a>,
    pub layout: &'a crate::dock::dynamic_island::IslandOverlayLayout,
    pub dpi: f32,
    pub is_dark: bool,
    pub hovered: Option<IslandOverlayButton>,
    pub pressed: Option<IslandOverlayButton>,
}

/// Media-specific data rendered inside the expanded Dynamic Island Media card.
pub struct IslandMediaDetail {
    pub has_media: bool,
    pub playing: bool,
    pub position_text: String,
    pub duration_text: String,
    pub progress: Option<f32>,
    /// Whether the provider supports seeking (hover shows the thumb instead of a read-only bar).
    pub can_seek: bool,
    /// Pointer is over the timeline bar (thumb grows; 1 s tick repaints so no new timer).
    pub hovered: bool,
    pub cover_pixels: Option<std::sync::Arc<(u32, u32, Vec<u8>)>>,
    pub cover_path: Option<String>,
    pub artwork_revision: u64,
}

/// One day note or timed reminder shown in the Dynamic Island Clock note drawer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IslandClockNoteEntry {
    pub id: u64,
    pub text: String,
    pub is_reminder: bool,
}

/// Clock & mini-calendar data rendered inside the expanded Dynamic Island Clock card.
pub struct IslandClockDetail {
    pub time_text: String,
    pub weekday_text: String,
    pub date_text: String,
    pub tz_label: String,
    pub day_progress: f32,
    pub day_progress_text: String,
    pub month_year_label: String,
    pub weekday_headers: [String; 7],
    pub year: i32,
    pub month: u32,
    pub today_day: u32,
    pub first_day_of_week: u32,
    /// Bit `day - 1` is set when `(year, month, day)` has at least one note/reminder.
    pub noted_days_mask: u32,
    /// Currently selected day `(year, month, day)` when the bottom note drawer is open.
    pub selected_day: Option<(i32, u32, u32)>,
    pub selected_day_heading: String,
    pub selected_day_notes: Vec<IslandClockNoteEntry>,
    pub note_draft: String,
    pub note_input_focused: bool,
    pub note_placeholder: String,
    pub note_empty_label: String,
    pub note_add_label: String,
    pub hovered_day: Option<u32>,
    pub focused_day: Option<u32>,
    pub hovered_close: bool,
    pub hovered_input: bool,
    pub hovered_add: bool,
    pub hovered_delete_note: Option<usize>,
}

/// One forecast day row inside the expanded Dynamic Island Weather card.
pub struct IslandWeatherForecastRow {
    pub day: String,
    pub kind: crate::widgets::WeatherKind,
    pub low_text: String,
    pub high_text: String,
    /// Normalized `[0.0, 1.0]` start/end of this day's temperature bar within the 3-day span.
    pub bar_start: f32,
    pub bar_end: f32,
}

/// Weather-specific data rendered inside the expanded Dynamic Island Weather card.
pub struct IslandWeatherDetail {
    pub available: bool,
    pub kind: crate::widgets::WeatherKind,
    pub temp_text: String,
    pub city_text: String,
    pub condition_text: String,
    pub today_range_text: String,
    pub feels_like_pill: String,
    pub humidity_pill: String,
    pub wind_pill: String,
    pub forecast_title: String,
    pub forecast: Vec<IslandWeatherForecastRow>,
}

#[derive(Debug, Default)]
pub struct IslandPrayerDetail {
    pub city: String,
    pub countdown: String,
    pub current: String,
    pub day: String,
    pub progress: Option<f32>,
    pub next_row: Option<usize>,
    pub current_row: Option<usize>,
    pub accent: (u8, u8, u8),
    pub configured: bool,
}

/// Everything `create_island_detail_surface` needs to draw the expanded detail card.
pub struct IslandDetailRender<'a> {
    pub spec: &'a crate::widgets::IslandDetailSpec,
    pub layout: &'a crate::dock::dynamic_island::IslandDetailLayout,
    pub dpi: f32,
    pub is_dark: bool,
    pub system_colors: Option<(Rgb, Rgb)>,
    pub hovered_button: Option<usize>,
    pub pressed_button: Option<usize>,
    /// Localized label of the trailing "open the full flyout" button.
    pub open_full_label: &'a str,
    pub media: Option<&'a IslandMediaDetail>,
    pub prayer: Option<&'a IslandPrayerDetail>,
    pub clock: Option<&'a IslandClockDetail>,
    pub weather: Option<&'a IslandWeatherDetail>,
    pub stats: Option<&'a crate::widgets::IslandStatsDetail>,
    pub(crate) quotes: Option<&'a [crate::widgets::island_quotes::QuoteRow]>,
    pub live: Option<&'a crate::widgets::IslandLiveDetail>,
    pub pack7: Option<&'a IslandPack7Detail>,
}

/// Keep the compact network unit column fixed, with room for the speed-test units.
/// The remaining width is for the right-aligned number, after the arrow and gaps.
pub(crate) fn compact_netspeed_number_width(width: f32, unit_width: f32) -> f32 {
    // Left inset, arrow slot, number/unit gap and right inset.
    (width - 8.0 - 12.5 - 2.0 - 5.0 - unit_width).max(1.0)
}

pub use opentaskbar_ui::chip_spec::chip_motif_fits;

#[cfg(test)]
mod netspeed_layout_tests {
    use super::*;

    #[test]
    fn compact_network_reserves_the_same_unit_column_for_both_rows() {
        assert_eq!(compact_netspeed_number_width(88.0, 30.0), 30.5);
        assert_eq!(compact_netspeed_number_width(98.0, 30.0), 40.5);
        assert_eq!(compact_netspeed_number_width(88.0, 40.0), 20.5);
        assert_eq!(compact_netspeed_number_width(48.0, 40.0), 1.0);
    }
}
