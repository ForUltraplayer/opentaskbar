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

    /// Share as a ring around the brand icon.
    fn icon_ring(&mut self, icon: IslandDevIcon, ratio: Option<f32>, ink: MarkInk) {
        let cx = self.x - 3.0 + self.graphic * 0.5;
        self.ring(ratio, ink);
        self.marks.push(ChipMark::Icon {
            icon,
            cx,
            dy: 0.0,
            size: 11.0,
            ink: MarkInk::Brand,
        });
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
        let ink = if *attention {
            MarkInk::Tone(MarkTone::Warn)
        } else {
            MarkInk::Tone(*tone)
        };
        if look == Look::Capsule {
            self.body(fill.map(ratio), ink);
        }
        if detail == Detail::Tiny {
            return self.tiny(value);
        }
        if look == Look::Stripe {
            self.icon_ring(*icon, fill.map(ratio), ink);
        } else if detail == Detail::Full || look != Look::Stacked {
            self.icon(*icon, MarkInk::Brand);
        }
        if detail == Detail::Lean {
            match look {
                Look::Stacked => self.detailed(&lines[0], &lines[1], 12.0),
                Look::Badge => {
                    let value: String = value.chars().take(16).collect();
                    self.badge(&value, ink);
                }
                Look::Capsule => self.main_value(badge.as_ref().unwrap_or(value), 12.0),
                _ => self.main_value(value, 12.0),
            }
            if *attention {
                self.x += 7.0;
                self.dot(MarkInk::Tone(MarkTone::Warn));
                self.x -= 6.0;
            }
            return;
        }
        match look {
            Look::Stacked => self.detailed(&lines[0], &lines[1], 12.5),
            Look::Minimal => self.main_value(value, 14.0),
            // The filled capsule is about the rate or state it shows; the count follows.
            Look::Capsule if let Some(badge) = badge => {
                self.main_value(badge, 13.0);
                self.x += 7.0;
                if *icon == IslandDevIcon::Linear {
                    self.caption(&format!("/ {value}"));
                } else {
                    self.caption(value);
                }
            }
            _ => {
                self.main_value(value, 13.0);
                match (look, badge) {
                    (Look::Badge, Some(badge)) => {
                        self.x += 8.0;
                        self.badge(badge, ink);
                    }
                    (Look::Stripe, _) => {
                        self.x += 7.0;
                        self.caption(caption);
                    }
                    _ => {}
                }
            }
        }
        if *attention {
            // Tells what needs attention apart without a colour across every look.
            self.x += 7.0;
            self.dot(MarkInk::Tone(MarkTone::Warn));
            self.x -= 6.0;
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
            periods,
            active,
            ..
        } = data
        else {
            return;
        };
        if detail == Detail::Tiny {
            return self.tiny(count);
        }
        let full = detail == Detail::Full;
        let ink = match movement {
            QuoteMove::Up => MarkInk::Tone(MarkTone::Good),
            QuoteMove::Down => MarkInk::Tone(MarkTone::Alert),
            QuoteMove::Flat | QuoteMove::Unknown => MUTED,
        };
        match look {
            Look::Dot => {
                let Some(change) = change else {
                    self.state_dot(*active);
                    self.time(count, if full { 13.0 } else { 12.0 });
                    if full {
                        self.x += 7.0;
                        self.caption(&format!("{name} · {period}"));
                    }
                    return;
                };
                // The change is the message; the count it belongs to follows.
                self.move_mark(*movement, ink);
                let size = if full { 14.0 } else { 12.0 };
                let width = self.time_width(change, size);
                self.run(change, size, true, width, MarkInk::Primary);
                if full {
                    self.x += 8.0;
                    let width = self.time_width(count, 11.0);
                    self.run(count, 11.0, true, width, MarkInk::Secondary);
                    self.x += 5.0;
                    self.caption(period);
                }
            }
            Look::Bar => {
                if full {
                    self.icon(*icon, MarkInk::Brand);
                }
                let caption = if full { period.as_str() } else { "" };
                let change = change.as_deref().unwrap_or_default();
                self.period_bars((count, caption, change), *periods, ink);
            }
            Look::Stacked => {
                if full {
                    self.icon(*icon, MarkInk::Brand);
                    self.captioned_time(&format!("{name} · {period}"), count);
                } else {
                    self.captioned_time(period, count);
                }
            }
            Look::Badge if !full => {
                self.icon(*icon, MarkInk::Brand);
                self.badge(count, ink);
            }
            Look::Trend if trend.len() > 1 => {
                if full {
                    self.icon(*icon, MarkInk::Brand);
                }
                self.time(count, if full { 13.0 } else { 12.0 });
                self.x += 7.0;
                if full {
                    self.caption(period);
                    self.x += 9.0;
                }
                self.trend(trend, if full { 44.0 } else { 28.0 }, ink);
            }
            _ => {
                self.icon(*icon, MarkInk::Brand);
                if look == Look::Minimal || !full {
                    return self.time(count, if full { 14.0 } else { 12.0 });
                }
                self.time(count, 13.0);
                self.x += 7.0;
                self.caption(period);
                match (look, change) {
                    (Look::Badge, Some(change)) => {
                        self.x += 8.0;
                        self.badge(change, ink);
                    }
                    // Too few days for a line leave the reported change in its place.
                    (Look::Trend, Some(change)) => {
                        self.x += 7.0;
                        let width = self.time_width(change, 11.0);
                        self.run(change, 11.0, true, width, ink);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Count over a bar of this period and one of the period before it.
    fn period_bars(
        &mut self,
        (count, period, change): (&str, &str, &str),
        periods: Option<(u16, u16)>,
        ink: MarkInk,
    ) {
        let (left, dy, lead) = (self.x, -6.0, MarkAlign::Leading);
        self.x += self.time_width(count, 12.5);
        let primary = MarkInk::Primary;
        self.text(count, 12.5, true, lead, left, self.x, dy, primary);
        for (text, bold, ink) in [(period, false, MarkInk::Secondary), (change, true, ink)] {
            if !text.is_empty() {
                self.x += 6.0;
                let right = self.x + self.text_width(&steady(text), 10.0, bold).min(NAME_MAX);
                self.text(text, 10.0, bold, lead, self.x, right, dy + 0.5, ink);
                self.x = right;
            }
        }
        self.x = self.x.max(left + 44.0);
        let (now, before) = periods.map_or((None, None), |(now, before)| {
            (Some(ratio(now)), Some(ratio(before)))
        });
        self.bar(left, self.x, 5.0, 3.5, now, ink);
        self.bar(left, self.x, 11.0, 2.5, before, MUTED);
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
            periods: percent.map(|percent| {
                if percent < 0.0 {
                    ((1000.0 + percent * 10.0) as u16, 1000)
                } else {
                    (1000, (100_000.0 / (100.0 + percent)) as u16)
                }
            }),
            trend: trend_points(days.iter().copied()),
            active: count != "0",
            stale: false,
        }
    }

    pub(in crate::chip_look) fn samples() -> Vec<(Family, ChipLookData)> {
        let waiting = ChipLookData::Waiting {
            icon: IslandDevIcon::Dub,
            placeholder: "–".into(),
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
        // Both periods share one scale: a smaller one now, the larger one before.
        let chip = layout(&traffic("9", Some(-6.0), &[]), Look::Bar, None, &measure);
        assert!(texts(&chip).contains(&"-6%"));
        let bars: Vec<_> = chip
            .marks
            .iter()
            .filter_map(|mark| match mark {
                ChipMark::Bar { ratio, ink, .. } => Some((*ratio, *ink)),
                _ => None,
            })
            .collect();
        let falling = MarkInk::Tone(MarkTone::Alert);
        assert_eq!(bars, [(Some(0.94), falling), (Some(1.0), MUTED)]);
    }

    #[test]
    fn the_change_leads_the_dot_look_and_leaves_no_gap_when_it_is_missing() {
        let first = |percent| {
            let chip = layout(&traffic("940", percent, &[]), Look::Dot, None, &measure);
            texts(&chip)[0].to_owned()
        };
        assert_eq!(first(Some(-6.0)), "-6%");
        assert_eq!(first(None), "940");
    }

    #[test]
    fn services_fill_only_known_shares_and_mark_attention_without_a_colour() {
        let lit = |data: &ChipLookData, look| {
            layout(data, look, None, &measure).marks.iter().any(|mark| {
                matches!(
                    mark,
                    ChipMark::Body { ratio: Some(_), .. } | ChipMark::Arc { ratio: Some(_), .. }
                )
            })
        };
        let calm = service("0", None, false, false);
        let busy = service("9", Some("99%"), true, false);
        for look in [Look::Stripe, Look::Capsule] {
            assert!(!lit(&calm, look) && lit(&busy, look), "{look:?}");
        }
        let dot = |look, attention| {
            let data = service("9", Some("99%"), attention, false);
            layout(&data, look, None, &measure)
                .marks
                .iter()
                .any(|mark| matches!(mark, ChipMark::Dot { .. }))
        };
        for look in [
            Look::Stripe,
            Look::Badge,
            Look::Stacked,
            Look::Capsule,
            Look::Minimal,
        ] {
            assert!(dot(look, true) && !dot(look, false), "{look:?}");
        }
    }
}
