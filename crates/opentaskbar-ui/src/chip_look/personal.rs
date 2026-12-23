//! Looks of the notes, task, file, clipboard and email widgets, and of user-created ones.

use super::*;
use crate::chip_marks::percent_text;

const MUTED: MarkInk = MarkInk::Tone(MarkTone::Muted);
/// Shown in place of a count or value that is not known.
const UNKNOWN: &str = "—";
/// Size of a widget icon and of one inside a progress ring.
const ICON_SIZE: f32 = 14.0;
const RING_ICON_SIZE: f32 = 11.0;

/// What a personal list holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Notes,
    Tasks,
    Files,
    Clips,
    Mail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemState {
    Filled,
    /// Read and empty: no notes, every task done or no unread email.
    Empty,
    /// Not read yet, or the source did not report a count.
    Unknown,
    /// Switched off or signed out, so there is nothing to read.
    Blocked,
}

impl ItemState {
    const fn ink(self, kind: ItemKind) -> MarkInk {
        MarkInk::Tone(match (self, kind) {
            (Self::Filled, ItemKind::Notes) => MarkTone::Warn,
            (Self::Filled, _) => MarkTone::Accent,
            (Self::Empty, ItemKind::Tasks) => MarkTone::Good,
            (Self::Unknown, _) => MarkTone::Warn,
            (Self::Empty | Self::Blocked, _) => MarkTone::Muted,
        })
    }
}

impl Pen<'_> {
    pub(super) fn draw_items(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Items {
            kind,
            state,
            glyph,
            title,
            count,
            summary,
            tags,
        } = data
        else {
            return;
        };
        let (kind, state) = (*kind, *state);
        let ink = state.ink(kind);
        let lit = state == ItemState::Filled;
        if look == Look::Icon {
            return self.lone_glyph(*glyph, ink, detail);
        }
        // A count that does not exist is a word, never a zero.
        let short = match (count, state) {
            (Some(count), _) => count.as_str(),
            (None, ItemState::Blocked) => summary,
            (None, _) => UNKNOWN,
        };
        // Finished tasks keep a tint of their own colour.
        let tinted = lit || (state == ItemState::Empty && kind == ItemKind::Tasks);
        if look == Look::Capsule && tinted {
            self.body(Some(1.0), ink);
        }
        if detail == Detail::Tiny {
            return self.tiny(short);
        }
        if look == Look::Stripe {
            self.stripe(lit, ink);
        } else {
            self.glyph(*glyph, ink);
        }
        if detail == Detail::Lean {
            return self.main_value(short, 12.0);
        }
        match look {
            Look::Minimal => self.main_value(short, 14.0),
            Look::Stacked => self.detailed(title, summary, 12.5),
            Look::Badge if kind == ItemKind::Mail && count.is_some() => {
                self.main_value(title, 12.5);
                self.x += 8.0;
                self.badge(short, ink);
            }
            // Without items the state is the message.
            _ if !lit || kind == ItemKind::Mail => self.main_value(summary, 12.0),
            Look::Badge if !tags.is_empty() => {
                self.main_value(title, 12.5);
                self.x += 3.0;
                for tag in tags {
                    self.x += 4.0;
                    self.badge(tag, ink);
                }
            }
            Look::Badge => {
                self.main_value(title, 12.5);
                self.x += 8.0;
                self.badge(short, ink);
            }
            _ => {
                self.main_value(title, 12.5);
                let extra = match look {
                    Look::Labels => true,
                    Look::Stripe => matches!(kind, ItemKind::Files | ItemKind::Clips),
                    _ => false,
                };
                if extra {
                    self.x += 7.0;
                    self.caption(summary);
                }
            }
        }
    }

    fn picture(&mut self, icon: &WidgetIcon, ink: MarkInk) {
        self.marks.push(ChipMark::Picture {
            icon: icon.clone(),
            cx: self.x + ICON_SIZE * 0.5,
            size: ICON_SIZE,
            ink,
        });
        self.x += ICON_SIZE + 7.0;
    }

    pub(super) fn draw_custom(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Custom {
            label,
            value,
            share,
            icon,
            tone,
        } = data
        else {
            return;
        };
        let ink = MarkInk::Tone(*tone);
        let share = share.map(ratio);
        let (label, value) = (label.trim(), value.trim());
        let full = detail == Detail::Full;
        let shown = match (value, look) {
            ("", Look::Minimal) if !label.is_empty() => label,
            ("", _) => UNKNOWN,
            (value, _) => value,
        };
        if look == Look::Capsule {
            if share.is_some() {
                self.body(share, ink);
            } else if full {
                // A neutral chamber: the chip reports no level, so none is suggested.
                self.marks.push(ChipMark::Pill {
                    left: self.x - 6.0,
                    right: self.x,
                    height: self.graphic.min(26.0),
                    ratio: None,
                    ink: MUTED,
                });
            }
        }
        if detail == Detail::Tiny {
            return self.tiny(shown);
        }
        match look {
            Look::Ring if share.is_some() => {
                let center = self.x - 3.0 + self.graphic * 0.5;
                self.ring(share, ink);
                self.marks.push(ChipMark::Picture {
                    icon: icon.clone(),
                    cx: center,
                    size: RING_ICON_SIZE,
                    ink,
                });
            }
            Look::Stripe => self.stripe(true, ink),
            _ => self.picture(icon, ink),
        }
        if !full {
            return self.main_value(shown, 12.0);
        }
        match (look, share) {
            (Look::Minimal, _) => self.main_value(shown, 14.0),
            (Look::Ring, _) if !label.is_empty() => self.detailed(shown, label, 12.5),
            (Look::Labels, Some(_)) => {
                let value_width = self.time_width(shown, 12.5).min(NAME_MAX);
                let label_width = if label.is_empty() {
                    0.0
                } else {
                    self.text_width(label, 11.0, false).min(NAME_MAX)
                };
                let gap = if label.is_empty() { 0.0 } else { 7.0 };
                let left = self.x;
                let middle = left + value_width;
                let right = (middle + gap + label_width).max(left + 44.0);
                let lead = MarkAlign::Leading;
                self.text(
                    shown,
                    12.5,
                    true,
                    lead,
                    left,
                    middle,
                    -3.0,
                    MarkInk::Primary,
                );
                self.text(
                    label,
                    11.0,
                    false,
                    lead,
                    middle + gap,
                    right,
                    -3.0,
                    MarkInk::Secondary,
                );
                self.bar(left, right, 10.0, 3.0, share, ink);
                self.x = right;
            }
            (Look::Stripe, Some(_)) => {
                let right = self.x + self.time_width(shown, 12.0).clamp(52.0, NAME_MAX);
                let lead = MarkAlign::Leading;
                self.text(
                    shown,
                    12.0,
                    true,
                    lead,
                    self.x,
                    right,
                    -5.0,
                    MarkInk::Primary,
                );
                self.segments(5, right, share, ink);
                self.x = right;
                self.label(label);
            }
            (Look::Capsule, Some(level)) => {
                self.main_value(shown, 13.0);
                self.label(label);
                // The number tells an empty level from a missing one without the fill.
                let percent = percent_text(level);
                if percent != shown {
                    self.label(&percent);
                }
            }
            _ => {
                self.main_value(shown, 13.0);
                self.label(label);
            }
        }
        if look == Look::Capsule && share.is_none() {
            let end = self.x + 6.0;
            if let Some(ChipMark::Pill { right, .. }) = self.marks.first_mut() {
                *right = end;
            }
        }
    }

    /// Caption after the value, when there is one.
    fn label(&mut self, text: &str) {
        if !text.is_empty() {
            self.x += 7.0;
            self.caption(text);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{measure, texts};
    use super::*;
    use opentaskbar_core::settings::ChipLookFamily as Family;

    fn items(
        kind: ItemKind,
        state: ItemState,
        (title, count, summary): (&str, Option<&str>, &str),
        tags: &[&str],
    ) -> ChipLookData {
        ChipLookData::Items {
            kind,
            state,
            glyph: '\u{E70B}',
            title: title.into(),
            count: count.map(Into::into),
            summary: summary.into(),
            tags: tags.iter().map(|&tag| tag.into()).collect(),
        }
    }

    fn custom(value: &str, label: &str, share: Option<u16>) -> ChipLookData {
        ChipLookData::Custom {
            label: label.into(),
            value: value.into(),
            share,
            icon: WidgetIcon::Glyph(0xE81E),
            tone: MarkTone::Accent,
        }
    }

    pub(in crate::chip_look) fn samples() -> Vec<(Family, ChipLookData)> {
        use ItemKind as Kind;
        use ItemState::{Blocked, Empty, Filled, Unknown};
        let long = "A note title that is far longer than any chip";
        let mut samples = Vec::new();
        for (family, kind, tags) in [
            (Family::Notes, Kind::Notes, &[][..]),
            (Family::Tasks, Kind::Tasks, &[]),
            (Family::Files, Kind::Files, &["PDF", "PNG", "XLSX"]),
            (Family::Clips, Kind::Clips, &[]),
            (Family::Mail, Kind::Mail, &[]),
        ] {
            samples.extend([
                (
                    family,
                    items(kind, Filled, (long, Some("128"), "128 items"), tags),
                ),
                (
                    family,
                    items(kind, Empty, ("Widget", Some("0"), "Nothing here"), &[]),
                ),
                (
                    family,
                    items(kind, Unknown, ("Widget", None, "Unavailable"), &[]),
                ),
                (
                    family,
                    items(kind, Blocked, ("Widget", None, "Sign in first"), &[]),
                ),
            ]);
        }
        for share in [None, Some(0), Some(725), Some(1000)] {
            samples.push((Family::Custom, custom("72.5%", "Disk usage", share)));
            samples.push((Family::Custom, custom("", "", share)));
            samples.push((Family::Custom, custom(long, long, share)));
        }
        samples
    }

    fn drawn(data: &ChipLookData, look: Look, size: Option<(f32, f32)>) -> ChipLayout {
        layout(data, look, size, &measure)
    }

    #[test]
    fn missing_blocked_and_empty_lists_never_look_the_same() {
        for (family, kind) in [
            (Family::Notes, ItemKind::Notes),
            (Family::Tasks, ItemKind::Tasks),
            (Family::Files, ItemKind::Files),
            (Family::Mail, ItemKind::Mail),
        ] {
            let states = [
                items(kind, ItemState::Filled, ("Item", Some("5"), "5 items"), &[]),
                items(kind, ItemState::Empty, ("Name", Some("0"), "Empty"), &[]),
                items(kind, ItemState::Unknown, ("Name", None, "Unavailable"), &[]),
                items(kind, ItemState::Blocked, ("Name", None, "Sign in"), &[]),
            ];
            for &look in &family.looks()[1..] {
                for size in [None, Some((60.0, 40.0)), Some((44.0, 40.0))] {
                    let shown = states.each_ref().map(|state| {
                        texts(&drawn(state, look, size))
                            .into_iter()
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    });
                    for (index, state) in shown.iter().enumerate() {
                        assert!(
                            !shown[..index].contains(state),
                            "{look:?} {size:?}: {shown:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn file_types_are_separate_badges() {
        let data = items(
            ItemKind::Files,
            ItemState::Filled,
            ("3 items", Some("3"), "PDF · PNG"),
            &["PDF", "PNG"],
        );
        let chip = drawn(&data, Look::Badge, None);
        assert_eq!(texts(&chip), ["3 items", "PDF", "PNG"]);
        let pills = |mark: &&ChipMark| matches!(mark, ChipMark::Pill { .. });
        assert_eq!(chip.marks.iter().filter(pills).count(), 2);
    }

    #[test]
    fn a_custom_level_is_drawn_only_when_it_is_reported() {
        let level = |mark: &ChipMark| {
            matches!(
                mark,
                ChipMark::Arc { .. } | ChipMark::Bar { .. } | ChipMark::Body { .. }
            )
        };
        for look in [Look::Labels, Look::Ring, Look::Capsule, Look::Stripe] {
            let marks = |share| drawn(&custom("12", "Queue", share), look, None).marks;
            assert!(!marks(None).iter().any(level), "{look:?}");
            assert!(marks(Some(0)).iter().any(level), "{look:?}");
            assert_ne!(marks(None), marks(Some(0)), "{look:?}");
            assert_ne!(marks(Some(0)), marks(Some(1000)), "{look:?}");
        }
        // The capsule also spells its level, so high contrast keeps the difference.
        let capsule = |share| drawn(&custom("12", "Queue", share), Look::Capsule, None);
        assert!(!texts(&capsule(None)).iter().any(|text| text.contains('%')));
        assert!(
            texts(&capsule(Some(0)))
                .iter()
                .any(|text| text.contains('%'))
        );
    }

    #[test]
    fn an_empty_custom_value_is_a_dash_or_the_label() {
        for &look in &Family::Custom.looks()[1..] {
            let chip = drawn(&custom(" ", "Queue", None), look, None);
            let wanted = if look == Look::Minimal {
                "Queue"
            } else {
                "—"
            };
            assert!(texts(&chip).contains(&wanted), "{look:?}");
            assert!(texts(&drawn(&custom("", "", None), look, None)).contains(&"—"));
        }
    }

    #[test]
    fn a_custom_icon_sits_in_the_middle_of_its_ring() {
        let chip = drawn(&custom("12", "Queue", Some(500)), Look::Ring, None);
        let ring = chip.marks.iter().find_map(|mark| match mark {
            ChipMark::Arc { cx, .. } => Some(*cx),
            _ => None,
        });
        let icon = chip.marks.iter().find_map(|mark| match mark {
            ChipMark::Picture { cx, .. } => Some(*cx),
            _ => None,
        });
        assert!(ring.is_some() && ring == icon);
    }
}
