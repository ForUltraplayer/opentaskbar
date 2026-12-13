//! Dynamic Island presentation of the productivity widgets (World Clock, Sticky
//! Notes, Clipboard History and Keep Awake): the compact capsule content and the
//! expanded card, both built from live widget state without disk I/O.

use std::time::Instant;

use opentaskbar_core::settings::DockSettings;

use super::{
    CaffeineMood, WidgetRuntime, awake, format, loc, local_widgets, registry, sticky_notes,
    telemetry,
};

/// Separates a widget from its island instance, e.g. `worldclock@tokyo`.
const INSTANCE_SEPARATOR: char = '@';
/// Most notes or clips the expanded card lists.
const MAX_LIST_ROWS: usize = 4;
/// Cities that fit side by side in the expanded World Clock card.
const MAX_FLIP_CITIES: usize = 3;
/// Characters of a note or clip kept for the compact capsule.
const COMPACT_TEXT_CHARS: usize = 28;
/// Characters of a note or clip kept for an expanded row.
const ROW_TEXT_CHARS: usize = 96;
/// Keep Awake durations offered in the expanded card (`0` = indefinite).
pub(crate) const AWAKE_ISLAND_PRESETS: [u32; 4] = [30, 60, 120, 0];

/// What a compact productivity capsule shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProductivityChip {
    /// Flip-clock digits only; the city and offset live in the hover tooltip.
    FlipClock {
        hours: String,
        minutes: String,
        tooltip: String,
    },
    /// Note icon, latest note and note count.
    Notes { latest: String, count: usize },
    /// Clipboard icon and the latest clip in a monospace face.
    Clipboard { latest: String },
    /// Cup icon, `HH:MM:SS` countdown and the session switch.
    Awake { countdown: String, active: bool },
}

/// One city of the expanded World Clock card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlipCity {
    pub hours: String,
    pub minutes: String,
    pub name: String,
    /// `Local`, `+6 h` or `−2:30 h`, relative to this PC.
    pub offset: String,
}

/// One note row of the expanded Sticky Notes card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteLine {
    pub text: String,
    /// `2/5` for checklists, otherwise empty.
    pub meta: String,
}

/// One clip row of the expanded Clipboard History card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipLine {
    pub text: String,
    pub mono: bool,
    pub copied: bool,
}

/// One Keep Awake duration pill.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AwakePreset {
    pub minutes: u32,
    pub label: String,
    pub selected: bool,
}

/// The expanded card of a productivity widget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProductivityDetail {
    WorldClock {
        date: String,
        cities: Vec<FlipCity>,
    },
    Notes {
        notes: Vec<NoteLine>,
        empty: String,
        placeholder: String,
        submit: String,
    },
    Clipboard {
        clips: Vec<ClipLine>,
        empty: String,
        copied_label: String,
    },
    Awake {
        countdown: String,
        active: bool,
        /// `Ends 14:30` while a timed session runs, otherwise empty.
        ends: String,
        presets: Vec<AwakePreset>,
        keep_display_label: String,
        keep_display: bool,
    },
}

/// What a hit target of the expanded card does; the order matches the layout's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProductivityTarget {
    OpenNotes,
    AddNote,
    CopyClip(usize),
    AwakeToggle,
    AwakePreset(u32),
    AwakeKeepDisplay,
}

impl ProductivityChip {
    /// Primary and secondary text for surfaces without a dedicated capsule.
    pub fn summary(&self) -> (String, String) {
        match self {
            Self::FlipClock {
                hours,
                minutes,
                tooltip,
            } => (format!("{hours}:{minutes}"), tooltip.clone()),
            Self::Notes { latest, count } => (latest.clone(), count.to_string()),
            Self::Clipboard { latest } => (latest.clone(), String::new()),
            Self::Awake { countdown, .. } => (countdown.clone(), String::new()),
        }
    }

    /// Hover tooltip of the capsule, when it hides information.
    pub fn tooltip(&self) -> Option<&str> {
        match self {
            Self::FlipClock { tooltip, .. } => Some(tooltip),
            _ => None,
        }
    }
}

impl ProductivityDetail {
    /// Clickable controls in layout order.
    pub fn targets(&self) -> Vec<ProductivityTarget> {
        match self {
            Self::WorldClock { .. } => Vec::new(),
            Self::Notes { notes, .. } => {
                let mut targets = vec![ProductivityTarget::OpenNotes; notes.len()];
                targets.push(ProductivityTarget::AddNote);
                targets
            }
            Self::Clipboard { clips, .. } => {
                (0..clips.len()).map(ProductivityTarget::CopyClip).collect()
            }
            Self::Awake { presets, .. } => std::iter::once(ProductivityTarget::AwakeToggle)
                .chain(
                    presets
                        .iter()
                        .map(|preset| ProductivityTarget::AwakePreset(preset.minutes)),
                )
                .chain(std::iter::once(ProductivityTarget::AwakeKeepDisplay))
                .collect(),
        }
    }
}

/// Whether `id` is a productivity widget with a dedicated island presentation.
pub fn is_productivity_page(id: &str) -> bool {
    matches!(
        registry::canonical_widget_id(id),
        "worldclock" | "clipboardhistory" | "awake" | sticky_notes::WIDGET_ID
    )
}

/// The page id of one World Clock city shown as its own island widget.
pub fn worldclock_page_id(city_id: &str) -> String {
    format!("worldclock{INSTANCE_SEPARATOR}{city_id}")
}

/// Splits `widget@instance` into the widget and its instance.
pub fn split_instance(id: &str) -> (&str, Option<&str>) {
    match id.split_once(INSTANCE_SEPARATOR) {
        Some((base, instance)) if !instance.is_empty() => (base, Some(instance)),
        _ => (id, None),
    }
}

/// Replaces the World Clock page with one page per city once the user picked the
/// cities, so every configured city is its own island widget. Without a picked
/// watchlist the single page keeps cycling through the default cities as before.
pub fn split_worldclock_pages(pages: &mut Vec<String>, settings: &DockSettings) {
    if settings.worldclock_cities.is_empty() {
        return;
    }
    let Some(index) = pages
        .iter()
        .position(|id| registry::canonical_widget_id(id) == "worldclock")
    else {
        return;
    };
    let cities = telemetry::tracked_world_cities(settings);
    // The first city keeps the plain id so selection, order and placement stay stable.
    let extra = cities
        .iter()
        .skip(1)
        .map(|city| worldclock_page_id(city.id));
    let tail = pages.split_off(index + 1);
    pages.extend(extra);
    pages.extend(tail);
}

/// `Local`, `+6 h`, `−5:30 h` between a city and this PC.
pub fn relative_offset_label(city_offset_minutes: i32, local_offset_minutes: i32) -> String {
    let diff = city_offset_minutes - local_offset_minutes;
    if diff == 0 {
        return loc::t("TimeZoneLocal");
    }
    let sign = if diff > 0 { '+' } else { '\u{2212}' };
    let (hours, minutes) = (diff.abs() / 60, diff.abs() % 60);
    let amount = if minutes == 0 {
        format!("{sign}{hours}")
    } else {
        format!("{sign}{hours}:{minutes:02}")
    };
    loc::t_fmt("WorldClockRelativeHours", &[&amount])
}

/// Two-digit hour and minute tiles; 12-hour clocks drop the meridiem the tiles cannot show.
pub fn flip_digits(hour: u8, minute: u8, clock_24_hour: bool) -> (String, String) {
    let hour = hour % 24;
    let hour = if clock_24_hour {
        hour
    } else {
        match hour % 12 {
            0 => 12,
            value => value,
        }
    };
    (format!("{hour:02}"), format!("{:02}", minute % 60))
}

/// `HH:MM:SS` for the island countdown.
pub fn countdown_hms(secs: u64) -> String {
    let (hours, minutes, seconds) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

/// Whether a clip reads as a command or code, which the card sets in monospace.
pub fn looks_like_code(text: &str) -> bool {
    let text = text.trim();
    if text.starts_with("http://") || text.starts_with("https://") {
        return false;
    }
    const COMMANDS: [&str; 10] = [
        "git ", "cargo ", "npm ", "npx ", "pnpm ", "dotnet ", "winget ", "cd ", "$ ", "> ",
    ];
    const MARKERS: [&str; 9] = ["{", "}", ";", "=>", "->", "::", "()", "==", "`"];
    COMMANDS.iter().any(|command| text.starts_with(command))
        || MARKERS.iter().any(|marker| text.contains(marker))
}

/// Collapses whitespace and shortens `text` to `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= max {
        return cleaned;
    }
    let short: String = cleaned.chars().take(max.saturating_sub(1)).collect();
    format!("{}\u{2026}", short.trim_end())
}

fn flip_city(time: &telemetry::WorldCityTime, local_offset: i32, clock_24: bool) -> FlipCity {
    let (hours, minutes) = flip_digits(time.hour, time.minute, clock_24);
    FlipCity {
        hours,
        minutes,
        name: time.city.name.to_owned(),
        offset: relative_offset_label(time.offset_minutes, local_offset),
    }
}

/// Island page width of a compact productivity capsule.
pub fn compact_width(chip: &ProductivityChip) -> f32 {
    match chip {
        // Four 15 DIP tiles, three 2 DIP gaps, the colon and 12 DIP side padding.
        ProductivityChip::FlipClock { .. } => 4.0 * 15.0 + 3.0 * 2.0 + 7.0 + 24.0,
        ProductivityChip::Notes { .. } => 196.0,
        ProductivityChip::Clipboard { .. } => 208.0,
        ProductivityChip::Awake { .. } => 156.0,
    }
}

/// Expanded island height of a productivity card.
pub fn expanded_height(id: &str) -> Option<f32> {
    match registry::canonical_widget_id(id) {
        "worldclock" => Some(200.0),
        "awake" => Some(252.0),
        "clipboardhistory" => Some(272.0),
        sticky_notes::WIDGET_ID => Some(284.0),
        _ => None,
    }
}

impl WidgetRuntime {
    /// The city one World Clock chip/page shows: its own instance city for
    /// `worldclock@<city>`, the first tracked city for the plain id of a
    /// configured watchlist (each extra city gets its own `worldclock@…` chip),
    /// or the cycled active city when no watchlist is picked.
    pub(crate) fn worldclock_chip_city(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> telemetry::WorldCity {
        split_instance(id)
            .1
            .and_then(telemetry::find_world_city)
            .or_else(|| {
                (!settings.worldclock_cities.is_empty())
                    .then(|| telemetry::tracked_world_cities(settings).first().copied())
                    .flatten()
            })
            .unwrap_or_else(|| self.worldclock_active_city(settings))
    }

    /// The page's World Clock cities, its own city first.
    fn worldclock_page_times(
        &self,
        id: &str,
        settings: &DockSettings,
    ) -> Vec<telemetry::WorldCityTime> {
        let mut times = telemetry::live_tracked_city_times(settings);
        let own = self.worldclock_chip_city(id, settings);
        if let Some(position) = times.iter().position(|time| time.city.id == own.id) {
            let time = times.remove(position);
            times.insert(0, time);
        } else {
            times.insert(0, telemetry::live_city_time(own));
        }
        times
    }

    /// Compact capsule content for a productivity page; `None` for other widgets.
    pub fn productivity_chip(&self, id: &str, settings: &DockSettings) -> Option<ProductivityChip> {
        Some(match registry::canonical_widget_id(id) {
            "worldclock" => {
                let times = self.worldclock_page_times(id, settings);
                let time = times.first()?;
                let local = telemetry::local_utc_offset_minutes();
                let city = flip_city(time, local, settings.clock_24_hour);
                let mut tooltip = if time.offset_minutes == local {
                    city.name
                } else {
                    format!("{} \u{00B7} {}", city.name, city.offset)
                };
                if !settings.clock_24_hour {
                    tooltip = format!(
                        "{tooltip} \u{00B7} {}",
                        time.formatted_time(settings.clock_24_hour)
                    );
                }
                ProductivityChip::FlipClock {
                    hours: city.hours,
                    minutes: city.minutes,
                    tooltip,
                }
            }
            sticky_notes::WIDGET_ID => {
                let book = self.sticky_notes.loaded();
                ProductivityChip::Notes {
                    latest: one_line(&sticky_notes::chip_text(book), COMPACT_TEXT_CHARS),
                    count: book.map_or(0, |book| book.notes().len()),
                }
            }
            "clipboardhistory" => {
                let latest = self
                    .clip_lines(settings, None)
                    .into_iter()
                    .next()
                    .map_or_else(
                        || {
                            if settings.clipboard_history_enabled() {
                                loc::t("DetailClipboardNoHistory")
                            } else {
                                loc::t("DetailClipboardPaused")
                            }
                        },
                        |clip| one_line(&clip.text, COMPACT_TEXT_CHARS),
                    );
                ProductivityChip::Clipboard { latest }
            }
            "awake" => {
                let snap = self.awake.snapshot(settings, Instant::now());
                ProductivityChip::Awake {
                    countdown: awake_countdown(&snap),
                    active: snap.mood.is_active(),
                }
            }
            _ => return None,
        })
    }

    /// Newest clips first; `copied` is the entry id that was just copied again.
    fn clip_lines(&self, settings: &DockSettings, copied: Option<u64>) -> Vec<ClipLine> {
        if !settings.clipboard_history_enabled() {
            return Vec::new();
        }
        let Ok(store) = self.local_widget_store.lock() else {
            return Vec::new();
        };
        let Some(data) = store.data() else {
            return Vec::new();
        };
        local_widgets::ordered_clipboard_entries(data)
            .into_iter()
            .take(MAX_LIST_ROWS)
            .map(|entry| {
                let (text, mono) = match &entry.content {
                    opentaskbar_core::local_widget_data::ClipboardEntryContent::Text(text) => {
                        (one_line(text, ROW_TEXT_CHARS), looks_like_code(text))
                    }
                    opentaskbar_core::local_widget_data::ClipboardEntryContent::PngBase64(_) => {
                        (loc::t("ClipboardImage"), false)
                    }
                };
                ClipLine {
                    text,
                    mono,
                    copied: copied == Some(entry.id),
                }
            })
            .collect()
    }

    /// Expanded card for a productivity page; `None` for other widgets.
    pub fn productivity_detail(
        &self,
        id: &str,
        settings: &DockSettings,
        copied_clip: Option<u64>,
    ) -> Option<ProductivityDetail> {
        Some(match registry::canonical_widget_id(id) {
            "worldclock" => {
                let local = telemetry::local_utc_offset_minutes();
                let cities = self
                    .worldclock_page_times(id, settings)
                    .iter()
                    .take(MAX_FLIP_CITIES)
                    .map(|time| flip_city(time, local, settings.clock_24_hour))
                    .collect();
                ProductivityDetail::WorldClock {
                    date: telemetry::local_clock_info().full_date,
                    cities,
                }
            }
            sticky_notes::WIDGET_ID => {
                let notes = self
                    .sticky_notes
                    .loaded()
                    .map(|book| {
                        book.notes()
                            .iter()
                            .rev()
                            .take(MAX_LIST_ROWS - 1)
                            .map(|note| NoteLine {
                                text: one_line(&note.title, ROW_TEXT_CHARS),
                                meta: if note.items.is_empty() {
                                    String::new()
                                } else {
                                    let done = note.items.iter().filter(|item| item.done).count();
                                    format!("{done}/{}", note.items.len())
                                },
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                ProductivityDetail::Notes {
                    notes,
                    empty: loc::t("StickyNotesNone"),
                    placeholder: loc::t("StickyNoteNew"),
                    submit: loc::t("IslandSubmitEnter"),
                }
            }
            "clipboardhistory" => ProductivityDetail::Clipboard {
                clips: self.clip_lines(settings, copied_clip),
                empty: loc::t(if settings.clipboard_history_enabled() {
                    "DetailClipboardNoHistory"
                } else {
                    "DetailClipboardPaused"
                }),
                copied_label: loc::t("ClipboardCopied"),
            },
            "awake" => {
                let snap = self.awake.snapshot(settings, Instant::now());
                let selected = snap.preset_minutes.unwrap_or(snap.default_minutes);
                let ends = match (snap.mood, snap.remaining_secs) {
                    (CaffeineMood::ActiveTimed, Some(secs)) => {
                        let info = telemetry::local_clock_info();
                        let now = info.hour * 60 + info.minute;
                        let end = now + u32::try_from(secs.div_ceil(60)).unwrap_or(u32::MAX / 2);
                        loc::t_fmt(
                            "AwakeEndsAt",
                            &[&format::time_of_day_text(end, settings.clock_24_hour)],
                        )
                    }
                    _ => String::new(),
                };
                ProductivityDetail::Awake {
                    countdown: awake_countdown(&snap),
                    active: snap.mood.is_active(),
                    ends,
                    presets: AWAKE_ISLAND_PRESETS
                        .iter()
                        .map(|&minutes| AwakePreset {
                            minutes,
                            label: if minutes == 0 {
                                loc::t("AwakeIndefiniteShort")
                            } else {
                                awake::duration_label(u64::from(minutes))
                            },
                            selected: minutes == selected,
                        })
                        .collect(),
                    keep_display_label: loc::t("AwakeKeepDisplayToo"),
                    keep_display: snap.keep_display,
                }
            }
            _ => return None,
        })
    }

    /// Adds a sticky note typed into the island; `false` when nothing was saved.
    pub fn add_sticky_note(&mut self, text: &str) -> bool {
        let added = self.sticky_notes.add(text);
        if added {
            self.tooltip_text = None;
        }
        added
    }

    /// Entry id and content of the clip at `index` of the island list.
    pub fn island_clip(
        &self,
        index: usize,
    ) -> Option<(
        u64,
        opentaskbar_core::local_widget_data::ClipboardEntryContent,
    )> {
        let store = self.local_widget_store.lock().ok()?;
        local_widgets::clipboard_entry_at(&store, index, "")
            .ok()
            .map(|(id, content, _)| (id, content))
    }
}

/// Countdown shown by the island: running time, `∞`, or the default duration while Off.
fn awake_countdown(snap: &awake::AwakeSnapshot) -> String {
    match snap.mood {
        CaffeineMood::ActiveTimed => countdown_hms(snap.remaining_secs.unwrap_or(0)),
        CaffeineMood::ActiveIndefinite => "\u{221E}".to_owned(),
        CaffeineMood::Off if snap.default_minutes == 0 => "\u{221E}".to_owned(),
        CaffeineMood::Off => countdown_hms(u64::from(snap.default_minutes) * 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_with_cities(cities: &[&str]) -> DockSettings {
        DockSettings {
            worldclock_cities: cities.iter().map(|&city| city.to_owned()).collect(),
            ..DockSettings::default()
        }
    }

    #[test]
    fn worldclock_splits_into_one_page_per_picked_city() {
        let mut pages = vec![
            "clock".to_owned(),
            "worldclock".to_owned(),
            "awake".to_owned(),
        ];
        split_worldclock_pages(&mut pages, &settings_with_cities(&["tokyo", "london"]));
        assert_eq!(pages, ["clock", "worldclock", "worldclock@london", "awake"]);
        assert_eq!(
            registry::canonical_widget_id("worldclock@london"),
            "worldclock"
        );
        assert_eq!(
            split_instance("worldclock@london"),
            ("worldclock", Some("london"))
        );
        assert_eq!(split_instance("worldclock"), ("worldclock", None));
    }

    #[test]
    fn worldclock_keeps_one_page_without_a_picked_watchlist() {
        let mut pages = vec!["worldclock".to_owned()];
        split_worldclock_pages(&mut pages, &DockSettings::default());
        assert_eq!(pages, ["worldclock"]);
        let mut without = vec!["clock".to_owned()];
        split_worldclock_pages(&mut without, &settings_with_cities(&["tokyo", "paris"]));
        assert_eq!(without, ["clock"]);
    }

    #[test]
    fn flip_digits_pad_both_tiles_in_both_clock_styles() {
        assert_eq!(flip_digits(9, 5, true), ("09".to_owned(), "05".to_owned()));
        assert_eq!(flip_digits(0, 0, false), ("12".to_owned(), "00".to_owned()));
        assert_eq!(
            flip_digits(23, 59, false),
            ("11".to_owned(), "59".to_owned())
        );
        assert_eq!(
            flip_digits(25, 61, true),
            ("01".to_owned(), "01".to_owned())
        );
    }

    #[test]
    fn relative_offset_is_local_or_signed_hours() {
        assert_eq!(relative_offset_label(180, 180), loc::t("TimeZoneLocal"));
        let ahead = relative_offset_label(540, 180);
        assert!(ahead.contains("+6"), "{ahead}");
        let behind = relative_offset_label(-300, 30);
        assert!(behind.contains("\u{2212}5:30"), "{behind}");
    }

    #[test]
    fn countdown_is_zero_padded_hours_minutes_seconds() {
        assert_eq!(countdown_hms(0), "00:00:00");
        assert_eq!(countdown_hms(42 * 60 + 18), "00:42:18");
        assert_eq!(countdown_hms(26 * 3600 + 1), "26:00:01");
    }

    #[test]
    fn code_like_clips_use_monospace_but_links_and_prose_do_not() {
        assert!(looks_like_code("git push -u origin feature/pill"));
        assert!(looks_like_code(
            "const island = new DynamicIsland({ inset: 8 });"
        ));
        assert!(!looks_like_code(
            "https://github.com/alztrk/opentaskbar/pull/177"
        ));
        assert!(!looks_like_code("Bağdat Cad. No: 214, Kadıköy / İstanbul"));
    }

    #[test]
    fn one_line_collapses_whitespace_and_ellipsizes_by_characters() {
        assert_eq!(one_line("  a \n b  ", 10), "a b");
        assert_eq!(one_line("İstanbulİstanbul", 5), "İsta\u{2026}");
    }

    #[test]
    fn detail_targets_follow_card_controls() {
        let notes = ProductivityDetail::Notes {
            notes: vec![
                NoteLine {
                    text: "a".to_owned(),
                    meta: String::new(),
                };
                2
            ],
            empty: String::new(),
            placeholder: String::new(),
            submit: String::new(),
        };
        assert_eq!(
            notes.targets(),
            [
                ProductivityTarget::OpenNotes,
                ProductivityTarget::OpenNotes,
                ProductivityTarget::AddNote
            ]
        );
        let awake = ProductivityDetail::Awake {
            countdown: String::new(),
            active: false,
            ends: String::new(),
            presets: AWAKE_ISLAND_PRESETS
                .iter()
                .map(|&minutes| AwakePreset {
                    minutes,
                    label: String::new(),
                    selected: false,
                })
                .collect(),
            keep_display_label: String::new(),
            keep_display: false,
        };
        let targets = awake.targets();
        assert_eq!(targets.first(), Some(&ProductivityTarget::AwakeToggle));
        assert_eq!(targets.last(), Some(&ProductivityTarget::AwakeKeepDisplay));
        assert!(targets.contains(&ProductivityTarget::AwakePreset(0)));
        assert_eq!(targets.len(), AWAKE_ISLAND_PRESETS.len() + 2);
    }

    #[test]
    fn every_productivity_widget_has_an_expanded_height() {
        for id in [
            "worldclock",
            "worldclock@tokyo",
            "awake",
            "clipboardhistory",
            "stickynotes",
        ] {
            assert!(is_productivity_page(id), "{id}");
            assert!(expanded_height(id).is_some(), "{id}");
        }
        assert!(!is_productivity_page("clock"));
        assert_eq!(expanded_height("clock"), None);
    }
}
