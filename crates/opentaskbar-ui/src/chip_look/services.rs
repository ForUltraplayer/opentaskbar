//! Looks of the hosted service and web analytics widgets.

use super::*;

const MUTED: MarkInk = MarkInk::Tone(MarkTone::Muted);
/// Longest state name shown as the main value.
const VALUE_MAX: f32 = 120.0;

impl Pen<'_> {
    /// Main value, trimmed only when it is a long state name.
    pub(super) fn main_value(&mut self, value: &str, size: f32) {
        let width = self.time_width(value, size).min(VALUE_MAX);
        self.value_only(value, size, width);
    }

    /// Filled dot while `on`, otherwise an empty track that differs without its colour.
    pub(super) fn state_dot(&mut self, on: bool) {
        if on {
            self.dot(MarkInk::Tone(MarkTone::Good));
        } else {
            self.bar(self.x, self.x + 7.0, 0.0, 7.0, None, MUTED);
            self.x += 13.0;
        }
    }

    pub(super) fn draw_service(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Service {
            icon,
            value,
            caption,
            badge,
            lines,
            tone,
            attention,
            fill,
            ..
        } = data
        else {
            return;
        };
        let ink = MarkInk::Tone(*tone);
        if look == Look::Capsule {
            self.body(fill.map(ratio), ink);
        }
        if detail == Detail::Tiny {
            return self.tiny(value);
        }
        if look == Look::Stripe {
            self.stripe(*attention, MarkInk::Tone(MarkTone::Warn));
        }
        self.icon(*icon, MarkInk::Brand);
        if detail == Detail::Lean {
            return self.main_value(value, 12.0);
        }
        match look {
            Look::Stacked => self.detailed(&lines[0], &lines[1], 12.5),
            Look::Minimal => self.main_value(value, 14.0),
            _ => {
                self.main_value(value, 13.0);
                match (look, badge) {
                    (Look::Badge, Some(badge)) => {
                        self.x += 8.0;
                        self.badge(badge, ink);
                    }
                    (Look::Capsule, Some(badge)) => {
                        self.x += 7.0;
                        self.caption(badge);
                    }
                    (Look::Stripe, _) => {
                        self.x += 7.0;
                        self.caption(caption);
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn draw_traffic(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Traffic {
            icon,
            name,
            period,
            count,
            change,
            movement,
            trend,
            active,
            ..
        } = data
        else {
            return;
        };
        if detail == Detail::Tiny {
            return self.tiny(count);
        }
        let ink = match movement {
            QuoteMove::Up => MarkInk::Tone(MarkTone::Good),
            QuoteMove::Down => MarkInk::Tone(MarkTone::Alert),
            QuoteMove::Flat | QuoteMove::Unknown => MUTED,
        };
        let start = self.x;
        if look == Look::Dot {
            self.state_dot(*active);
        } else {
            self.icon(*icon, MarkInk::Brand);
        }
        if detail == Detail::Lean {
            return self.time(count, 12.0);
        }
        match look {
            Look::Stacked => return self.captioned_time(&format!("{name} · {period}"), count),
            Look::Minimal => return self.time(count, 14.0),
            _ => self.time(count, 13.0),
        }
        self.x += 7.0;
        if look == Look::Dot {
            return self.caption(&format!("{name} · {period}"));
        }
        self.caption(period);
        match (look, change) {
            (Look::Badge, Some(change)) => {
                self.x += 8.0;
                self.badge(change, ink);
            }
            (Look::Trend, _) if trend.len() > 1 => {
                self.x += 9.0;
                self.marks.push(ChipMark::Trend {
                    left: self.x,
                    right: self.x + 44.0,
                    height: self.graphic * 0.55,
                    points: trend.clone(),
                    ink,
                });
                self.x += 44.0;
            }
            // Too few days for a line leave the reported change in its place.
            (Look::Bar | Look::Trend, Some(change)) => {
                self.x += 7.0;
                let width = self.time_width(change, 11.0);
                self.run(change, 11.0, true, width, ink);
            }
            _ => {}
        }
        if look == Look::Bar {
            // The line marks the direction of the change and measures nothing.
            let known = matches!(movement, QuoteMove::Up | QuoteMove::Down);
            self.bar(start, self.x, 11.0, 2.0, known.then_some(1.0), ink);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{measure, texts};
    use super::*;
    use opentaskbar_core::settings::ChipLookFamily as Family;

    fn service(value: &str, badge: Option<&str>, attention: bool, stale: bool) -> ChipLookData {
        ChipLookData::Service {
            icon: IslandDevIcon::Resend,
            value: value.into(),
            caption: "Last 7 days".into(),
            badge: badge.map(Into::into),
            lines: [value.into(), "Delivered · 99%".into()],
            tone: MarkTone::Good,
            attention,
            fill: badge.map(|_| 990),
            stale,
        }
    }

    fn traffic(count: &str, percent: Option<f64>, days: &[f64]) -> ChipLookData {
        ChipLookData::Traffic {
            icon: IslandDevIcon::Dub,
            name: "DataFast".into(),
            period: "14 days".into(),
            count: count.into(),
            change: percent.map(|percent| format!("{percent:+.0}%")),
            movement: QuoteMove::from_percent(percent),
            trend: trend_points(days.iter().copied()),
            active: count != "0",
            stale: false,
        }
    }

    pub(in crate::chip_look) fn samples() -> Vec<(Family, ChipLookData)> {
        let waiting = ChipLookData::Waiting {
            icon: IslandDevIcon::Dub,
            placeholder: "—".into(),
            status: "API key required".into(),
        };
        let mut samples = Vec::new();
        for family in [Family::Delivery, Family::Issues, Family::Project] {
            samples.extend([
                (family, service("124", Some("99%"), false, false)),
                (family, service("0", None, false, true)),
                (
                    family,
                    service(
                        "ACTIVE_UNHEALTHY_FOR_A_LONG_TIME",
                        Some("A long localized state of a service"),
                        true,
                        true,
                    ),
                ),
                (family, waiting.clone()),
            ]);
        }
        for family in [Family::Traffic, Family::DailyTraffic] {
            samples.extend([
                (family, traffic("8.2K", Some(16.0), &[3.0, 5.0, 4.0])),
                (family, traffic("940", Some(-6.0), &[])),
                (family, traffic("0", None, &[0.0])),
                (family, waiting.clone()),
            ]);
        }
        samples
    }

    #[test]
    fn a_line_needs_two_days_and_gives_way_to_the_change() {
        let line = |data: &ChipLookData| {
            let chip = layout(data, Look::Trend, None, &measure);
            let drawn = chip
                .marks
                .iter()
                .any(|mark| matches!(mark, ChipMark::Trend { .. }));
            (drawn, texts(&chip).contains(&"+9%"))
        };
        assert_eq!(line(&traffic("40", Some(9.0), &[1.0, 2.0])), (true, false));
        assert_eq!(line(&traffic("40", Some(9.0), &[1.0])), (false, true));
        assert_eq!(line(&traffic("40", None, &[])), (false, false));
    }

    #[test]
    fn traffic_looks_name_their_period_and_never_invent_a_change() {
        for family in [Family::Traffic, Family::DailyTraffic] {
            for &look in &family.looks()[1..] {
                let chip = layout(&traffic("0", None, &[]), look, None, &measure);
                let shown = texts(&chip);
                assert!(shown.contains(&"0"), "{look:?} hides a real zero");
                assert!(!shown.iter().any(|text| text.contains('%')), "{look:?}");
                assert_eq!(
                    shown.iter().any(|text| text.contains("14 days")),
                    look != Look::Minimal,
                    "{look:?}"
                );
                let lit = chip.marks.iter().any(|mark| {
                    matches!(
                        mark,
                        ChipMark::Dot { .. } | ChipMark::Bar { ratio: Some(_), .. }
                    )
                });
                assert!(!lit, "{look:?} lights an unknown reading");
            }
        }
        let chip = layout(&traffic("9", Some(-6.0), &[]), Look::Bar, None, &measure);
        assert!(texts(&chip).contains(&"-6%"));
        assert!(chip.marks.iter().any(|mark| matches!(
            mark,
            ChipMark::Bar {
                ratio: Some(1.0),
                ink: MarkInk::Tone(MarkTone::Alert),
                ..
            }
        )));
    }

    #[test]
    fn services_light_the_stripe_only_for_attention_and_fill_known_shares() {
        let lit = |data: &ChipLookData, look| {
            layout(data, look, None, &measure).marks.iter().any(|mark| {
                matches!(
                    mark,
                    ChipMark::Body { ratio: Some(_), .. } | ChipMark::Column { ratio: Some(_), .. }
                )
            })
        };
        let calm = service("0", None, false, false);
        let busy = service("9", Some("99%"), true, false);
        for look in [Look::Stripe, Look::Capsule] {
            assert!(!lit(&calm, look) && lit(&busy, look), "{look:?}");
        }
    }
}
