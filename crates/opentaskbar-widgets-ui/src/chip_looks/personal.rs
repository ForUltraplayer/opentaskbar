//! Look data of the notes, task, file, clipboard and email widgets and of user-created ones.
//!
//! A look carries only what it may show: never clipboard contents, a file path, an email
//! address, a subject or a sender.

use super::*;
use local_widgets::LocalWidgetStore;
use opentaskbar_core::i18n::StrTranslationExt;
use opentaskbar_ui::chip_look::{ItemKind, ItemState};

const GLYPH_NOTE: char = '\u{E70B}';
const GLYPH_DONE: char = '\u{E8FB}';
const GLYPH_TASKS: char = '\u{E9D5}';
const GLYPH_FILES: char = '\u{E8B7}';
const GLYPH_CLIPS: char = '\u{E8C8}';
const GLYPH_PAUSED: char = '\u{E769}';
const GLYPH_MAIL: char = '\u{E715}';
const GLYPH_UNAVAILABLE: char = '\u{E783}';
/// Longest file type shown in its badge.
const FILE_TYPE_CHARS: usize = 6;
/// Values of the settings previews, which never show the user's own items.
const SAMPLE_COUNT: usize = 3;
const SAMPLE_DONE: usize = 2;
const SAMPLE_TYPES: [&str; 3] = ["PDF", "PNG", "ZIP"];
const SAMPLE_LEVEL: f32 = 0.72;

/// Items of a list, or why there are none to count.
enum Reading {
    Count(usize),
    Loading,
    Unavailable,
    /// Localized reason the widget has nothing to read.
    Blocked(String),
}

/// Parts of a list look that depend on the widget and not on its state.
struct Texts {
    kind: ItemKind,
    glyph: char,
    /// Name of the widget.
    name: String,
    /// Latest or next item.
    title: Option<String>,
    counted: fn(usize) -> String,
    /// Text of a list that was read and is empty.
    empty: loc::Key,
    tags: Vec<String>,
}

fn items(texts: Texts, reading: Reading) -> ChipLookData {
    let Texts {
        kind,
        glyph,
        name,
        title,
        counted,
        empty,
        tags,
    } = texts;
    let (state, count, summary) = match reading {
        Reading::Count(0) => (ItemState::Empty, Some(0), loc::t(empty).to_owned()),
        Reading::Count(count) => (ItemState::Filled, Some(count), counted(count)),
        Reading::Loading => (
            ItemState::Unknown,
            None,
            loc::t(loc::Key::AiUsageStatusLoading).to_owned(),
        ),
        Reading::Unavailable => (
            ItemState::Unknown,
            None,
            loc::t(loc::Key::SystemDataUnavailable).to_owned(),
        ),
        Reading::Blocked(reason) => (ItemState::Blocked, None, reason),
    };
    // States differ by their icon as well, so an icon alone tells them apart.
    let glyph = match (state, kind) {
        (ItemState::Unknown, _) => GLYPH_UNAVAILABLE,
        (ItemState::Blocked, ItemKind::Clips) => GLYPH_PAUSED,
        (ItemState::Empty, ItemKind::Tasks) => GLYPH_DONE,
        _ => glyph,
    };
    ChipLookData::Items {
        kind,
        state,
        glyph,
        title: title.filter(|_| state == ItemState::Filled).unwrap_or(name),
        count: count.map(|count| count.to_string()),
        summary,
        tags,
        done: None,
    }
}

fn notes(name: loc::Key, title: Option<String>, sticky: bool, read: Reading) -> ChipLookData {
    items(
        Texts {
            kind: ItemKind::Notes,
            glyph: GLYPH_NOTE,
            name: loc::t(name).to_owned(),
            title,
            counted: if sticky {
                sticky_notes::count_text
            } else {
                |count| loc::t("QuickNotesCount".count(count as i64))
            },
            empty: if sticky {
                loc::Key::StickyNotesNone
            } else {
                loc::Key::QuickNotesEmpty
            },
            tags: Vec::new(),
        },
        read,
    )
}

/// `progress` holds the finished and all tasks of the list.
fn tasks(title: Option<String>, read: Reading, progress: Option<(usize, usize)>) -> ChipLookData {
    let mut data = items(
        Texts {
            kind: ItemKind::Tasks,
            glyph: GLYPH_TASKS,
            name: loc::t(loc::Key::WidgetTodo).to_owned(),
            title,
            counted: |count| loc::t(loc::Key::TodoRemainingCount.arg(&count.to_string())),
            empty: loc::Key::TodoAllClear,
            tags: Vec::new(),
        },
        read,
    );
    if let ChipLookData::Items { done, .. } = &mut data {
        *done = progress.filter(|&(_, all)| all > 0).map(|(ready, all)| {
            let share = permille(ready as f32 / all as f32);
            (format!("{ready}/{all}"), share)
        });
    }
    data
}

/// The number of files is the main text, over or beside their types.
fn files(types: Vec<String>, read: Reading) -> ChipLookData {
    let counted = |count: usize| loc::t("FileDropCount".count(count as i64));
    let title = match read {
        Reading::Count(count) => Some(counted(count)),
        _ => None,
    };
    let mut data = items(
        Texts {
            kind: ItemKind::Files,
            glyph: GLYPH_FILES,
            name: loc::t(loc::Key::WidgetFileDrop).to_owned(),
            title,
            counted,
            empty: loc::Key::ChipLookShelfEmpty,
            tags: types,
        },
        read,
    );
    if let ChipLookData::Items { summary, tags, .. } = &mut data
        && !tags.is_empty()
    {
        *summary = tags.join(" · ");
    }
    data
}

fn clips(kind: Option<String>, read: Reading) -> ChipLookData {
    items(
        Texts {
            kind: ItemKind::Clips,
            glyph: GLYPH_CLIPS,
            name: loc::t(loc::Key::WidgetClipboard).to_owned(),
            title: kind,
            counted: local_widgets::localized_clipboard_count,
            empty: loc::Key::DetailClipboardNoHistory,
            tags: Vec::new(),
        },
        read,
    )
}

fn mail(provider: telemetry::EmailProvider, read: Reading) -> ChipLookData {
    let counted = |count: usize| loc::t(loc::Key::EmailUnreadCount.arg(&count.to_string()));
    let name = match provider {
        telemetry::EmailProvider::Generic => loc::t(loc::Key::WidgetEmail).to_owned(),
        provider => provider.brand_name().to_owned(),
    };
    let zero = matches!(read, Reading::Count(0));
    let mut data = items(
        Texts {
            kind: ItemKind::Mail,
            glyph: GLYPH_MAIL,
            name,
            title: None,
            counted,
            empty: loc::Key::WidgetEmail,
            tags: Vec::new(),
        },
        read,
    );
    if zero && let ChipLookData::Items { summary, .. } = &mut data {
        *summary = counted(0);
    }
    data
}

fn custom(base: &WidgetChipSpec, tone: MarkTone) -> Option<ChipLookData> {
    let WidgetChipSpec::Custom {
        label,
        value,
        ratio,
        icon,
        ..
    } = base
    else {
        return None;
    };
    Some(ChipLookData::Custom {
        label: label.clone(),
        value: value.clone(),
        share: ratio.filter(|ratio| ratio.is_finite()).map(permille),
        icon: icon.clone(),
        tone,
    })
}

/// Number of entries `count` finds in the local store, or why they cannot be read.
fn stored(
    store: &LocalWidgetStore,
    count: impl FnOnce(&opentaskbar_core::local_widget_data::LocalWidgetData) -> usize,
) -> Reading {
    match store.data() {
        Some(data) => Reading::Count(count(data)),
        None if store.failed() => Reading::Unavailable,
        None => Reading::Loading,
    }
}

/// Short type names from the summary of the original chip, at most three.
fn file_types(summary: &str) -> Vec<String> {
    summary
        .split(" · ")
        .filter(|name| !name.is_empty())
        .map(|name| name.chars().take(FILE_TYPE_CHARS).collect())
        .collect()
}

impl WidgetRuntime {
    /// Titles come from the original chip, which already honours the setting that hides
    /// them. Clipboard entries are read here, so only their kind leaves the store.
    pub(super) fn personal_look_data(
        &self,
        id: &str,
        family: ChipLookFamily,
        settings: &DockSettings,
        base: &WidgetChipSpec,
    ) -> Option<ChipLookData> {
        Some(match (family, base) {
            (ChipLookFamily::Notes, WidgetChipSpec::Simple { top, .. }) => {
                let read = self
                    .sticky_notes
                    .loaded()
                    .map_or(Reading::Loading, |book| Reading::Count(book.notes().len()));
                notes(loc::Key::WidgetStickyNotes, Some(top.clone()), true, read)
            }
            (
                ChipLookFamily::Notes,
                WidgetChipSpec::IslandProductivity(island_productivity::ProductivityChip::Notes {
                    latest,
                    ..
                }),
            ) => {
                let read = stored(&*self.local_widget_store.lock().ok()?, |data| {
                    data.notes().len()
                });
                notes(
                    loc::Key::WidgetQuickNotes,
                    Some(latest.clone()),
                    false,
                    read,
                )
            }
            (ChipLookFamily::Tasks, WidgetChipSpec::Todo { active_task, .. }) => {
                let mut progress = None;
                let read = stored(&*self.local_widget_store.lock().ok()?, |data| {
                    let all = data.tasks();
                    let left = all.iter().filter(|task| !task.completed).count();
                    progress = Some((all.len() - left, all.len()));
                    left
                });
                tasks(Some(active_task.clone()), read, progress)
            }
            (ChipLookFamily::Files, WidgetChipSpec::FileDrop { types_summary, .. }) => {
                let read = stored(&*self.local_widget_store.lock().ok()?, |data| {
                    data.file_drop_entries().len()
                });
                files(file_types(types_summary), read)
            }
            (ChipLookFamily::Clips, _) => {
                if !settings.clipboard_history_enabled() {
                    let paused = loc::t(loc::Key::StopwatchStatePaused).to_owned();
                    return Some(clips(None, Reading::Blocked(paused)));
                }
                let store = self.local_widget_store.lock().ok()?;
                let kind = store.data().and_then(local_widgets::latest_clipboard_kind);
                let read = stored(&store, |data| data.clipboard_history_entries().len());
                drop(store);
                clips(kind, read)
            }
            (
                ChipLookFamily::Mail,
                WidgetChipSpec::Email {
                    provider,
                    unread_count,
                    signed_out,
                    sign_in_label,
                    ..
                },
            ) => {
                let read = match unread_count {
                    _ if *signed_out => Reading::Blocked((*sign_in_label).to_owned()),
                    Some(count) => Reading::Count(*count as usize),
                    None => Reading::Unavailable,
                };
                mail(*provider, read)
            }
            (ChipLookFamily::Custom, base) => {
                // The original chip already refused to read a widget without consent.
                let tone = if !custom_widgets::is_approved(id, settings) {
                    MarkTone::Warn
                } else if custom_widgets::error(id).is_some() {
                    MarkTone::Alert
                } else {
                    MarkTone::Accent
                };
                return custom(base, tone);
            }
            _ => return None,
        })
    }
}

/// Replaces the values of a personal chip with samples for a settings preview. Unlike the
/// other widgets this happens even when there is real data, which is not for the preview.
pub(super) fn fill_sample(spec: &mut WidgetChipSpec, id: &str, settings: &DockSettings) {
    let Some(family) = ChipLookFamily::for_widget(id) else {
        return;
    };
    let item = || loc::t(loc::Key::CalendarSampleMeeting).to_owned();
    let types = || SAMPLE_TYPES.map(str::to_owned).to_vec();
    let some = Reading::Count(SAMPLE_COUNT);
    let base = match &mut *spec {
        WidgetChipSpec::Styled { base, .. } => &mut **base,
        base => base,
    };
    let sample = match (family, &mut *base) {
        (ChipLookFamily::Notes, WidgetChipSpec::Simple { top, bottom, .. }) => {
            *top = item();
            *bottom = sticky_notes::count_text(SAMPLE_COUNT);
            notes(loc::Key::WidgetStickyNotes, Some(item()), true, some)
        }
        (
            ChipLookFamily::Notes,
            WidgetChipSpec::IslandProductivity(island_productivity::ProductivityChip::Notes {
                latest,
                count,
            }),
        ) => {
            *latest = if setting_bool(settings, "QuickNotesShowTitle", true) {
                item()
            } else {
                loc::t(loc::Key::WidgetQuickNotes).to_owned()
            };
            *count = SAMPLE_COUNT;
            notes(
                loc::Key::WidgetQuickNotes,
                Some(latest.clone()),
                false,
                some,
            )
        }
        (
            ChipLookFamily::Tasks,
            WidgetChipSpec::Todo {
                active_task,
                remaining_label,
                has_remaining,
            },
        ) => {
            *active_task = item();
            *remaining_label = loc::t(loc::Key::TodoRemainingCount.arg(&SAMPLE_COUNT.to_string()));
            *has_remaining = true;
            tasks(
                Some(item()),
                some,
                Some((SAMPLE_DONE, SAMPLE_DONE + SAMPLE_COUNT)),
            )
        }
        (
            ChipLookFamily::Files,
            WidgetChipSpec::FileDrop {
                count_label,
                types_summary,
            },
        ) => {
            *count_label = loc::t("FileDropCount".count(SAMPLE_COUNT as i64));
            *types_summary = SAMPLE_TYPES.join(" · ");
            files(types(), some)
        }
        (
            ChipLookFamily::Clips,
            WidgetChipSpec::IslandProductivity(island_productivity::ProductivityChip::Clipboard {
                count,
            }),
        ) => {
            *count = Some(SAMPLE_COUNT);
            clips(Some(loc::t(loc::Key::ClipboardLink).to_owned()), some)
        }
        (
            ChipLookFamily::Mail,
            WidgetChipSpec::Email {
                provider,
                address,
                unread_count,
                signed_out,
                ..
            },
        ) => {
            "mail@example.com".clone_into(address);
            *unread_count = Some(SAMPLE_COUNT as u32);
            *signed_out = false;
            mail(*provider, some)
        }
        (
            ChipLookFamily::Custom,
            WidgetChipSpec::Custom {
                label,
                value,
                ratio,
                ..
            },
        ) => {
            loc::t(loc::Key::WidgetDetailStatus).clone_into(label);
            *value = format_percent((SAMPLE_LEVEL * 100.0) as u32);
            *ratio = Some(SAMPLE_LEVEL);
            match custom(base, MarkTone::Accent) {
                Some(sample) => sample,
                None => return,
            }
        }
        _ => return,
    };
    if let WidgetChipSpec::Styled { data, .. } = spec {
        *data = sample;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_core::local_widget_data::ClipboardEntryContent;

    /// Kind-independent parts of a list look.
    fn read(data: ChipLookData) -> (ItemState, String, Option<String>, String, Vec<String>) {
        match data {
            ChipLookData::Items {
                state,
                title,
                count,
                summary,
                tags,
                ..
            } => (state, title, count, summary, tags),
            other => panic!("{other:?}"),
        }
    }

    fn look(runtime: &WidgetRuntime, id: &str, settings: &DockSettings) -> ChipLookData {
        let mut settings = settings.clone();
        let choice = if id.starts_with("custom:") {
            ChipLook::Stripe
        } else {
            ChipLook::Badge
        };
        settings.set_chip_look(id, choice);
        match runtime.chip_spec(id, &settings, true) {
            WidgetChipSpec::Styled { data, .. } => data,
            other => panic!("{id}: {other:?}"),
        }
    }

    #[test]
    fn lists_tell_empty_missing_and_blocked_apart() {
        let empty = read(notes(
            loc::Key::WidgetQuickNotes,
            None,
            false,
            Reading::Count(0),
        ));
        assert_eq!((empty.0, empty.2.as_deref()), (ItemState::Empty, Some("0")));
        assert_eq!(empty.1, loc::t(loc::Key::WidgetQuickNotes));
        assert_eq!(empty.3, loc::t(loc::Key::QuickNotesEmpty));
        for missing in [Reading::Loading, Reading::Unavailable] {
            let missing = read(tasks(Some("Old task".into()), missing, None));
            assert_eq!((missing.0, missing.2), (ItemState::Unknown, None));
            assert_eq!(missing.1, loc::t(loc::Key::WidgetTodo), "no stale title");
        }
        let done = read(tasks(None, Reading::Count(0), Some((0, 0))));
        assert_eq!(done.3, loc::t(loc::Key::TodoAllClear));
        let paused = read(clips(None, Reading::Blocked("Paused".into())));
        assert_eq!((paused.0, paused.2), (ItemState::Blocked, None));
        let none = read(clips(None, Reading::Count(0)));
        assert_ne!(paused.3, none.3);
    }

    #[test]
    fn files_show_their_count_and_short_types_only() {
        let types = file_types("PDF · DOWNLOADING · FILE");
        assert_eq!(types, ["PDF", "DOWNLO", "FILE"]);
        assert_eq!(file_types(""), Vec::<String>::new());
        let shelf = read(files(types, Reading::Count(4)));
        assert_eq!(shelf.1, loc::t("FileDropCount".count(4)));
        assert_eq!(shelf.3, "PDF · DOWNLO · FILE");
        let empty = read(files(Vec::new(), Reading::Count(0)));
        assert_eq!(empty.3, loc::t(loc::Key::ChipLookShelfEmpty));
    }

    #[test]
    fn mail_looks_carry_the_state_and_never_the_address() {
        let chip = |unread_count, signed_out| WidgetChipSpec::Email {
            provider: telemetry::EmailProvider::Outlook,
            address: "private.person@example.com".into(),
            unread_count,
            signed_out,
            sign_in_label: "Sign in",
            settings_label: "Settings",
        };
        let runtime = WidgetRuntime::with_settings(&DockSettings::default());
        let settings = DockSettings::default();
        let data = |base: &WidgetChipSpec| {
            let data = runtime
                .personal_look_data("email", ChipLookFamily::Mail, &settings, base)
                .expect("mail look");
            assert!(!format!("{data:?}").contains("private"), "{data:?}");
            let (state, _, count, _, _) = read(data);
            (state, count)
        };
        assert_eq!(
            data(&chip(Some(5), false)),
            (ItemState::Filled, Some("5".into()))
        );
        assert_eq!(
            data(&chip(Some(0), false)),
            (ItemState::Empty, Some("0".into()))
        );
        assert_eq!(data(&chip(None, false)), (ItemState::Unknown, None));
        assert_eq!(data(&chip(None, true)), (ItemState::Blocked, None));
        assert_eq!(data(&chip(Some(5), true)), (ItemState::Blocked, None));
    }

    #[test]
    fn clipboard_kinds_say_nothing_about_the_content() {
        for (content, key) in [
            (
                ClipboardEntryContent::Text("https://example.com/secret".into()),
                loc::Key::ClipboardLink,
            ),
            (
                ClipboardEntryContent::Text("secret".into()),
                loc::Key::ClipboardText,
            ),
            (
                ClipboardEntryContent::PngBase64("secret".into()),
                loc::Key::ClipboardImage,
            ),
        ] {
            assert_eq!(
                local_widgets::clipboard_entry_kind_label(&content),
                loc::t(key)
            );
        }
        let mut settings = DockSettings::default();
        settings.set_clipboard_history_enabled(false);
        let runtime = WidgetRuntime::with_settings(&settings);
        let paused = read(look(&runtime, "clipboardhistory", &settings));
        assert_eq!(paused.0, ItemState::Blocked);
    }

    #[test]
    fn a_hidden_note_title_stays_out_of_the_look() {
        let mut settings = DockSettings::default();
        set_setting(
            &mut settings,
            "QuickNotesShowTitle",
            serde_json::json!(false),
        );
        let runtime = WidgetRuntime::with_settings(&settings);
        let mut hidden = settings.clone();
        hidden.set_chip_look("quicknotes", ChipLook::Badge);
        let mut spec = runtime.chip_spec("quicknotes", &hidden, true);
        fill_sample(&mut spec, "quicknotes", &hidden);
        let WidgetChipSpec::Styled { data, .. } = spec else {
            panic!("quick notes must be styled");
        };
        let (state, title, ..) = read(data);
        assert_eq!(state, ItemState::Filled);
        assert_eq!(title, loc::t(loc::Key::WidgetQuickNotes));
    }

    #[test]
    fn custom_looks_keep_a_missing_level_apart_from_zero() {
        let share = |ratio| {
            let base = WidgetChipSpec::Custom {
                label: "Queue".into(),
                value: "4".into(),
                ratio,
                icon: WidgetIcon::Glyph(0xE81E),
                color: (1, 2, 3),
                details: Vec::new(),
            };
            match custom(&base, MarkTone::Accent) {
                Some(ChipLookData::Custom { share, .. }) => share,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(share(None), None);
        assert_eq!(share(Some(f32::NAN)), None);
        assert_eq!(share(Some(0.0)), Some(0));
        assert_eq!(share(Some(0.725)), Some(725));
        assert_eq!(share(Some(7.0)), Some(1000));
    }

    #[test]
    fn a_custom_widget_without_consent_only_says_so() {
        let settings = DockSettings::default();
        let runtime = WidgetRuntime::with_settings(&settings);
        match look(&runtime, "custom:look-consent", &settings) {
            ChipLookData::Custom {
                label,
                value,
                share,
                tone,
                ..
            } => {
                assert_eq!(label, loc::t(loc::Key::WidgetApprovalRequired));
                assert_eq!((value.as_str(), share, tone), ("!", None, MarkTone::Warn));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn previews_replace_real_items_with_samples() {
        let settings = DockSettings::default();
        let mut specs = [
            (
                "todo",
                WidgetChipSpec::Todo {
                    active_task: "private".into(),
                    remaining_label: "private".into(),
                    has_remaining: true,
                },
            ),
            (
                "stickynotes",
                WidgetChipSpec::Simple {
                    icon: WidgetIcon::Glyph(sticky_notes::NOTE_GLYPH),
                    icon_color: (1, 2, 3),
                    top: "private".into(),
                    bottom: "private".into(),
                },
            ),
            (
                "email:1",
                WidgetChipSpec::Email {
                    provider: telemetry::EmailProvider::Outlook,
                    address: "private@example.com".into(),
                    unread_count: Some(41),
                    signed_out: false,
                    sign_in_label: "",
                    settings_label: "",
                },
            ),
            (
                "clipboardhistory",
                WidgetChipSpec::IslandProductivity(
                    island_productivity::ProductivityChip::Clipboard { count: Some(41) },
                ),
            ),
        ];
        for (id, spec) in &mut specs {
            fill_sample(spec, id, &settings);
            assert!(!format!("{spec:?}").contains("private"), "{id}: {spec:?}");
        }
    }
}
