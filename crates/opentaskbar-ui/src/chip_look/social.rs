//! Looks of the live stream and follower count widgets.

use super::*;

const GOOD: MarkInk = MarkInk::Tone(MarkTone::Good);
const MUTED: MarkInk = MarkInk::Tone(MarkTone::Muted);
const GLYPH_VIEWERS: char = '\u{E7B3}';
/// Shown in place of a count the source did not report.
const UNKNOWN_COUNT: &str = "—";

impl Pen<'_> {
    fn viewer_count(&mut self, viewers: Option<&str>, size: f32) {
        self.glyph(GLYPH_VIEWERS, MarkInk::Secondary);
        self.time(viewers.unwrap_or(UNKNOWN_COUNT), size);
    }

    pub(super) fn draw_stream(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Stream {
            icon,
            name,
            status,
            live,
            count,
            viewers,
            ..
        } = data
        else {
            return;
        };
        let (live, viewers) = (*live, viewers.as_deref());
        // The offline state is always a word, so it cannot be read as zero viewers.
        let short = match look {
            Look::Minimal => count,
            _ => viewers.unwrap_or(status),
        };
        if detail == Detail::Tiny {
            return self.tiny(short);
        }
        if look == Look::Minimal && detail == Detail::Lean {
            // The line under the number is lit while anything is on air.
            let (left, width) = (self.x, self.time_width(count, 14.0).max(16.0));
            let (right, center) = (left + width, MarkAlign::Center);
            let ink = MarkInk::Primary;
            self.text(count, 14.0, true, center, left, right, -1.5, ink);
            self.bar(left, right, 10.0, 2.0, live.then_some(1.0), GOOD);
            self.x = right;
            return;
        }
        if look == Look::Stacked && detail == Detail::Lean {
            return self.detailed(short, name, 12.0);
        }
        if look == Look::Stripe {
            self.stripe(live, GOOD);
        }
        if look == Look::Dot {
            self.state_dot(live);
        } else {
            self.icon(*icon, if live { MarkInk::Brand } else { MUTED });
        }
        if detail == Detail::Lean {
            return self.main_value(short, 12.0);
        }
        match look {
            Look::Minimal => {
                self.time(count, 14.0);
                // Tells the number apart from viewers: it counts what is on air.
                self.x += 7.0;
                self.state_dot(live);
                self.x -= 6.0;
            }
            Look::Stacked => {
                let details = if live {
                    format!("{status} · {}", viewers.unwrap_or(UNKNOWN_COUNT))
                } else {
                    status.clone()
                };
                self.detailed(name, &details, 12.5);
            }
            Look::Count => {
                // How many watch comes before who is on air.
                if live {
                    self.time(viewers.unwrap_or(UNKNOWN_COUNT), 15.0);
                    self.x += 5.0;
                    self.glyph(GLYPH_VIEWERS, MarkInk::Secondary);
                    self.x += 2.0;
                } else {
                    self.main_value(status, 12.5);
                    self.x += 8.0;
                }
                self.caption(name);
            }
            Look::Stripe => {
                self.main_value(status, 12.5);
                if live {
                    self.x += 9.0;
                    self.viewer_count(viewers, 12.0);
                }
            }
            _ => {
                self.main_value(name, 12.5);
                self.x += 8.0;
                if live {
                    self.badge(status, GOOD);
                } else {
                    self.caption(status);
                }
            }
        }
    }

    pub(super) fn draw_audience(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Audience {
            icon,
            name,
            count,
            label,
            following,
            goal,
            ..
        } = data
        else {
            return;
        };
        if detail == Detail::Tiny {
            return self.tiny(count);
        }
        let goal = goal
            .as_ref()
            .map(|(goal, share)| (goal.as_str(), ratio(*share)));
        // Whose count it is; an account without a name keeps what is counted.
        let account = if name.is_empty() { label } else { name };
        if detail == Detail::Lean {
            match (look, following) {
                (Look::Stacked, _) => return self.detailed(count, account, 12.0),
                (Look::Labels, Some((following, _))) => {
                    self.time(count, 12.0);
                    self.x += 6.0;
                    return self.caption(&format!("· {following}"));
                }
                (Look::Split, Some((following, _))) => {
                    self.time(count, 12.0);
                    self.x += 7.0;
                    let height = self.graphic * 0.6;
                    self.marks.push(ChipMark::Divider { x: self.x, height });
                    self.x += 8.0;
                    return self.time(following, 12.0);
                }
                (Look::Labels, None) => {
                    self.time(count, 12.0);
                    self.x += 6.0;
                    return self.caption(label);
                }
                _ => {}
            }
        }
        self.icon(*icon, MarkInk::Brand);
        if look == Look::Stripe {
            return self.towards_goal(count, goal, MarkInk::Brand, detail);
        }
        if detail == Detail::Lean {
            if look == Look::Badge {
                return self.badge(count, MarkInk::Brand);
            }
            return self.time(count, 12.0);
        }
        match (look, following) {
            (Look::Minimal, _) => self.time(count, 14.0),
            (Look::Stacked, _) => self.detailed(count, account, 13.5),
            (Look::Labels, Some((following, _))) => {
                self.time(count, 13.0);
                self.x += 6.0;
                self.caption(&format!("· {following}"));
            }
            (Look::Split, Some((following, following_label))) => {
                self.detailed(count, label, 12.5);
                self.x += 9.0;
                self.marks.push(ChipMark::Divider {
                    x: self.x,
                    height: self.graphic * 0.7,
                });
                self.x += 9.0;
                self.detailed(following, following_label, 12.5);
            }
            (Look::Badge, _) => {
                self.main_value(name, 12.5);
                self.x += 8.0;
                self.badge(count, MarkInk::Brand);
            }
            _ => {
                self.time(count, 13.0);
                self.x += 7.0;
                self.caption(label);
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{measure, texts};
    use super::*;
    use opentaskbar_core::settings::ChipLookFamily as Family;

    fn stream(name: &str, live: u16, viewers: Option<&str>, stale: bool) -> ChipLookData {
        ChipLookData::Stream {
            icon: IslandDevIcon::Twitch,
            name: name.into(),
            status: match live {
                0 => "Offline".into(),
                1 => "Live".into(),
                live => format!("{live} Live Now"),
            },
            live: live > 0,
            count: live.to_string(),
            viewers: viewers.map(Into::into),
            stale,
        }
    }

    fn audience(name: &str, count: &str, following: Option<&str>, stale: bool) -> ChipLookData {
        ChipLookData::Audience {
            icon: IslandDevIcon::Instagram,
            name: name.into(),
            count: count.into(),
            label: "Followers".into(),
            following: following.map(|count| (count.into(), "Following".into())),
            goal: (count != "—").then(|| ("20K".into(), 945)),
            stale,
        }
    }

    pub(in crate::chip_look) fn samples() -> Vec<(Family, ChipLookData)> {
        let waiting = ChipLookData::Waiting {
            icon: IslandDevIcon::Kick,
            placeholder: "—".into(),
            status: "Add channels in Settings".into(),
        };
        let long = "a_channel_name_of_the_greatest_length";
        let mut samples = vec![
            (Family::Stream, stream("denizplays", 1, Some("2.4K"), false)),
            (Family::Stream, stream(long, 0, None, true)),
            (Family::Stream, stream("Twitch", 12, None, false)),
            (Family::Stream, waiting.clone()),
        ];
        for (family, following) in [
            (Family::Audience, None),
            (Family::AudiencePair, Some("312")),
        ] {
            samples.extend([
                (family, audience("@arda.dev", "18.9K", following, false)),
                (family, audience(long, "—", following.map(|_| "—"), true)),
                (family, audience("@new", "0", following.map(|_| "0"), false)),
                (family, waiting.clone()),
            ]);
        }
        samples
    }

    fn shown(data: &ChipLookData, look: Look, size: Option<(f32, f32)>) -> Vec<String> {
        let chip = layout(data, look, size, &measure);
        texts(&chip).into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn live_offline_and_missing_channels_never_look_the_same() {
        let missing = ChipLookData::Waiting {
            icon: IslandDevIcon::Twitch,
            placeholder: "—".into(),
            status: "Add channels in Settings".into(),
        };
        // Same number on air as viewers: the texts still have to tell the states apart.
        let states = [
            stream("deniz", 1, Some("0"), false),
            stream("deniz", 0, None, false),
            missing,
        ];
        for &look in &Family::Stream.looks()[1..] {
            for size in [None, Some((76.0, 40.0)), Some((44.0, 40.0))] {
                let [live, offline, missing] =
                    states.each_ref().map(|state| shown(state, look, size));
                let context = format!("{look:?} {size:?}");
                assert!(
                    live != offline && offline != missing && live != missing,
                    "{context}"
                );
                if look != Look::Minimal {
                    assert!(
                        offline.iter().any(|text| text.contains("Offline")),
                        "{context}: {offline:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn unreported_viewers_are_a_dash_and_zero_stays_zero() {
        for look in [Look::Count, Look::Stacked, Look::Stripe] {
            let has = |viewers, wanted: &str| {
                shown(&stream("deniz", 1, viewers, false), look, None)
                    .iter()
                    .any(|text| text.ends_with(wanted))
            };
            assert!(has(None, "—") && !has(None, "0"), "{look:?}");
            assert!(has(Some("0"), "0") && !has(Some("0"), "—"), "{look:?}");
        }
        for (family, following) in [(Family::Audience, None), (Family::AudiencePair, Some("—"))] {
            for &look in &family.looks()[1..] {
                for count in ["0", "—"] {
                    let texts = shown(&audience("@a", count, following, false), look, None);
                    assert!(texts.iter().any(|text| text == count), "{look:?} {count}");
                }
            }
        }
    }

    #[test]
    fn only_the_pair_looks_show_the_followed_accounts() {
        let data = audience("@arda.dev", "18.9K", Some("312"), false);
        for &look in &Family::AudiencePair.looks()[1..] {
            let texts = shown(&data, look, None);
            assert!(texts.iter().any(|text| text == "18.9K"), "{look:?}");
            assert_eq!(
                texts.iter().any(|text| text.contains("312")),
                matches!(look, Look::Labels | Look::Split),
                "{look:?}"
            );
        }
    }

    #[test]
    fn a_hidden_count_has_no_goal_and_an_empty_bar() {
        let bar = |count: &str| {
            let chip = layout(
                &audience("@a", count, None, false),
                Look::Stripe,
                None,
                &measure,
            );
            let level = chip.marks.iter().find_map(|mark| match mark {
                ChipMark::Bar { ratio, .. } => Some(*ratio),
                _ => None,
            });
            (level, texts(&chip).iter().any(|text| text.contains("20K")))
        };
        assert_eq!(bar("18.9K"), (Some(Some(0.945)), true));
        assert_eq!(bar("—"), (Some(None), false));
    }

    #[test]
    fn old_readings_carry_a_clock_until_the_chip_is_too_narrow() {
        for (family, data) in samples() {
            let stale = matches!(
                data,
                ChipLookData::Stream { stale: true, .. }
                    | ChipLookData::Audience { stale: true, .. }
            );
            for &look in &family.looks()[1..] {
                let chip = layout(&data, look, None, &measure);
                let clock = chip
                    .marks
                    .iter()
                    .any(|mark| matches!(mark, ChipMark::Clock { .. }));
                assert_eq!(clock, stale, "{look:?} {data:?}");
            }
        }
    }
}
