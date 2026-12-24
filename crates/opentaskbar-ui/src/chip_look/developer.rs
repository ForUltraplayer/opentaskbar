//! Looks of the source code widgets: open pull requests and issues, contributions, stars
//! and local repositories.

use super::*;

/// Shown in place of a count the source did not report.
const UNKNOWN_COUNT: &str = "–";
/// Longest repository name in front of a branch, so the branch stays visible.
const REPOSITORY_MAX: f32 = 72.0;
const BRANCH_MAX: f32 = 100.0;
/// Longest branch in front of both state badges.
const BADGED_BRANCH_MAX: f32 = 84.0;
/// Shortest branch name worth drawing beside its icon.
const BRANCH_MIN: f32 = 24.0;

const GOOD: MarkInk = MarkInk::Tone(MarkTone::Good);
const WARN: MarkInk = MarkInk::Tone(MarkTone::Warn);
const ACCENT: MarkInk = MarkInk::Tone(MarkTone::Accent);
const MUTED: MarkInk = MarkInk::Tone(MarkTone::Muted);

impl Pen<'_> {
    pub(super) fn draw_developer(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let stale = match data {
            ChipLookData::Pulls { stale, .. }
            | ChipLookData::Contributions { stale, .. }
            | ChipLookData::Stars { stale, .. }
            | ChipLookData::Repo { stale, .. }
            | ChipLookData::Service { stale, .. }
            | ChipLookData::Traffic { stale, .. }
            | ChipLookData::Stream { stale, .. }
            | ChipLookData::Audience { stale, .. } => *stale,
            _ => false,
        };
        if stale && detail != Detail::Tiny {
            // Tells old data apart without a colour.
            self.clock_mark();
        }
        match data {
            ChipLookData::Pulls { .. } => self.draw_pulls(data, look, detail),
            ChipLookData::Contributions {
                icon,
                count,
                label,
                active,
                streak,
                days,
                ..
            } => {
                let texts = (count.as_str(), label.as_str(), streak.as_str());
                self.draw_contributions(*icon, texts, *active, days, look, detail);
            }
            ChipLookData::Stars {
                stars,
                growth,
                growing,
                period,
                trend,
                goal,
                ..
            } => {
                let texts = (stars.as_str(), growth.as_str(), period.as_str());
                let goal = (goal.0.as_str(), ratio(goal.1));
                self.draw_stars(texts, *growing, trend, goal, look, detail);
            }
            ChipLookData::Repo { .. } => self.draw_repo(data, look, detail),
            ChipLookData::Service { .. } => self.draw_service(data, look, detail),
            ChipLookData::Traffic { .. } => self.draw_traffic(data, look, detail),
            ChipLookData::Stream { .. } => self.draw_stream(data, look, detail),
            ChipLookData::Audience { .. } => self.draw_audience(data, look, detail),
            ChipLookData::Waiting {
                icon,
                placeholder,
                status,
            } => {
                if detail == Detail::Tiny {
                    return self.tiny(placeholder);
                }
                self.icon(*icon, MUTED);
                self.time(placeholder, 13.0);
                if detail == Detail::Full && look != Look::Minimal {
                    self.x += 7.0;
                    self.caption(status);
                }
            }
            _ => {}
        }
    }

    pub(super) fn icon(&mut self, icon: IslandDevIcon, ink: MarkInk) {
        self.small_icon(icon, 14.0, 0.0, ink);
        self.x += 6.0;
    }

    fn small_icon(&mut self, icon: IslandDevIcon, size: f32, dy: f32, ink: MarkInk) {
        self.marks.push(ChipMark::Icon {
            icon,
            cx: self.x + size * 0.5,
            dy: dy * self.font * self.scale,
            size,
            ink,
        });
        self.x += size;
    }

    /// Icon and count in a pill.
    fn icon_badge(&mut self, icon: IslandDevIcon, text: &str, ink: MarkInk) {
        let width = self.time_width(text, 11.0);
        let left = self.x;
        self.marks.push(ChipMark::Pill {
            left,
            right: left + width + 32.0,
            height: 22.0 * self.font * self.scale,
            ratio: Some(1.0),
            ink,
        });
        self.x += 8.0;
        self.small_icon(icon, 11.0, 0.0, MarkInk::Primary);
        self.x += 5.0;
        self.value_only(text, 11.0, width);
        self.x = left + width + 32.0;
    }

    /// Icon and count on the line at `dy`.
    fn icon_count(
        &mut self,
        icon: IslandDevIcon,
        text: &str,
        (size, dy): (f32, f32),
        tone: MarkInk,
        ink: MarkInk,
    ) {
        self.small_icon(icon, size, dy, tone);
        self.x += 4.0;
        let right = self.x + self.time_width(text, size);
        let lead = MarkAlign::Leading;
        self.text(text, size, true, lead, self.x, right, dy, ink);
        self.x = right;
    }

    /// Both counts side by side on the line at `dy`.
    fn both_counts(&mut self, pulls: &str, issues: &str, line: (f32, f32), ink: MarkInk) {
        self.icon_count(IslandDevIcon::PullRequest, pulls, line, GOOD, ink);
        self.x += 8.0;
        self.icon_count(IslandDevIcon::Issue, issues, line, ACCENT, ink);
    }

    fn draw_pulls(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Pulls {
            title,
            pulls,
            issues,
            total,
            share,
            ..
        } = data
        else {
            return;
        };
        let known =
            |count: &Option<String>| count.clone().unwrap_or_else(|| UNKNOWN_COUNT.to_owned());
        let (pulls, issues) = (known(pulls), known(issues));
        let total = total.as_ref().filter(|_| look == Look::Count);
        match detail {
            Detail::Tiny => return self.tiny(total.unwrap_or(&pulls)),
            Detail::Lean => match look {
                Look::Badge => return self.icon_badge(IslandDevIcon::PullRequest, &pulls, GOOD),
                Look::Stacked => {
                    return self.both_counts(&pulls, &issues, (11.0, 0.0), MarkInk::Primary);
                }
                Look::Stripe => {
                    return self.split_counts(&pulls, &issues, share.map(ratio), 10.0);
                }
                _ => {
                    if let Some(total) = total {
                        self.icon(IslandDevIcon::GitHub, MarkInk::Secondary);
                        return self.time(total, 12.0);
                    }
                    self.icon(IslandDevIcon::PullRequest, GOOD);
                    return self.time(&pulls, 12.0);
                }
            },
            Detail::Full => {}
        }
        match look {
            Look::Badge => {
                self.icon_badge(IslandDevIcon::PullRequest, &pulls, GOOD);
                self.x += 5.0;
                self.icon_badge(IslandDevIcon::Issue, &issues, ACCENT);
            }
            Look::Count => {
                self.icon(IslandDevIcon::GitHub, MarkInk::Secondary);
                if let Some(total) = total {
                    self.time(total, 13.0);
                    self.x += 9.0;
                }
                self.both_counts(&pulls, &issues, (10.0, 0.0), MarkInk::Secondary);
            }
            Look::Stacked => {
                self.icon(IslandDevIcon::GitHub, MarkInk::Secondary);
                let left = self.x;
                let title_width = self.text_width(title, 9.5, false).min(NAME_MAX);
                self.both_counts(&pulls, &issues, (11.0, 6.0), MarkInk::Primary);
                let right = self.x.max(left + title_width);
                self.text(
                    title,
                    9.5,
                    false,
                    MarkAlign::Leading,
                    left,
                    right,
                    -7.0,
                    MarkInk::Secondary,
                );
                self.x = right;
            }
            Look::Stripe => self.split_counts(&pulls, &issues, share.map(ratio), 24.0),
            _ => {
                self.icon(IslandDevIcon::PullRequest, GOOD);
                self.time(&pulls, 14.0);
            }
        }
    }

    /// Both counts at the ends of a bar that is split in their proportion.
    fn split_counts(&mut self, pulls: &str, issues: &str, share: Option<f32>, gap: f32) {
        const SIZE: f32 = 12.0;
        const JOINT: f32 = 2.0;
        let left = self.x;
        let ink = MarkInk::Primary;
        self.icon_count(IslandDevIcon::PullRequest, pulls, (SIZE, -4.5), GOOD, ink);
        self.x += gap;
        self.icon_count(IslandDevIcon::Issue, issues, (SIZE, -4.5), ACCENT, ink);
        let right = self.x;
        let Some(share) = share else {
            return self.bar(left, right, 9.0, 4.0, None, MUTED);
        };
        let middle = left + (right - left) * share;
        if share <= 0.0 || share >= 1.0 {
            let ink = if share > 0.0 { GOOD } else { ACCENT };
            return self.bar(left, right, 9.0, 4.0, Some(1.0), ink);
        }
        // Neither side of a split gets thinner than its own round end.
        let middle = middle.clamp(left + 4.0 + JOINT, right - 4.0 - JOINT);
        self.bar(left, middle - JOINT * 0.5, 9.0, 4.0, Some(1.0), GOOD);
        self.bar(middle + JOINT * 0.5, right, 9.0, 4.0, Some(1.0), ACCENT);
    }

    /// The last week as a chain with a link for every active day, today last.
    fn chain(&mut self, days: &[u8]) {
        const LINK: f32 = 6.0;
        for day in days {
            if *day > 0 {
                self.marks.push(ChipMark::Dot {
                    cx: self.x + LINK * 0.5,
                    radius: LINK * 0.5,
                    ink: GOOD,
                });
            } else {
                self.bar(self.x, self.x + LINK, 0.0, 2.0, None, MUTED);
            }
            self.x += LINK + 2.0;
        }
        self.x -= 2.0;
    }

    fn day_columns(&mut self, days: &[u8; DAY_COLUMNS], width: f32) {
        self.marks.push(ChipMark::Days {
            left: self.x,
            right: self.x + width,
            height: self.graphic * 0.6,
            levels: *days,
            ink: GOOD,
        });
        self.x += width;
    }

    fn draw_contributions(
        &mut self,
        icon: IslandDevIcon,
        (count, label, streak): (&str, &str, &str),
        active: bool,
        days: &[u8; DAY_COLUMNS],
        look: Look,
        detail: Detail,
    ) {
        let ink = if active { GOOD } else { MUTED };
        let value = if look == Look::Streak { streak } else { count };
        let busy = days.iter().filter(|day| **day > 0).count();
        if look == Look::Capsule {
            let share = busy as f32 / DAY_COLUMNS as f32;
            self.body((busy > 0).then_some(share), GOOD);
        }
        if detail == Detail::Tiny {
            return self.tiny(value);
        }
        if detail == Detail::Lean {
            match look {
                Look::Days => {
                    self.time(value, 12.0);
                    self.x += 7.0;
                    return self.day_columns(days, 34.0);
                }
                Look::Stacked => return self.detailed(count, streak, 12.0),
                Look::Streak => {
                    self.time(value, 12.0);
                    self.x += 7.0;
                    return self.chain(&days[DAY_COLUMNS - 3..]);
                }
                _ => {
                    self.icon(icon, ink);
                    return self.time(value, 12.0);
                }
            }
        }
        self.icon(icon, ink);
        match look {
            Look::Streak => {
                self.time(value, 13.0);
                self.x += 9.0;
                self.chain(&days[DAY_COLUMNS - 7..]);
            }
            Look::Days => {
                self.time(value, 13.0);
                self.x += 9.0;
                self.day_columns(days, 46.0);
            }
            Look::Stacked => {
                self.detailed(&format!("{count} · {label}"), streak, 12.0);
            }
            Look::Capsule => {
                self.time(count, 13.0);
                self.x += 7.0;
                // Spells the fill out, so it does not depend on its colour.
                self.caption(&format!("{busy}/{DAY_COLUMNS}"));
            }
            _ => self.time(count, 14.0),
        }
    }

    fn draw_stars(
        &mut self,
        (stars, growth, period): (&str, &str, &str),
        growing: bool,
        trend: &[u16],
        (goal, reached): (&str, f32),
        look: Look,
        detail: Detail,
    ) {
        let ink = if growing { GOOD } else { MUTED };
        if look == Look::Capsule {
            self.body(Some(reached), WARN);
        }
        if detail == Detail::Tiny {
            return self.tiny(stars);
        }
        let full = detail == Detail::Full;
        if look == Look::Stacked && !full {
            return self.detailed(stars, growth, 12.0);
        }
        self.icon(IslandDevIcon::Star, WARN);
        let size = if full { 13.0 } else { 12.0 };
        match look {
            Look::Badge if full => {
                // What is new comes first, the total is the footnote.
                let width = self.time_width(growth, 14.0);
                self.run(growth, 14.0, true, width, ink);
                self.x += 8.0;
                self.badge(stars, WARN);
            }
            Look::Badge => self.badge(stars, WARN),
            Look::Stacked => self.detailed(stars, &format!("{growth} · {period}"), 12.5),
            Look::Stripe => {
                self.time(stars, size);
                self.x += 8.0;
                if trend.len() > 1 {
                    self.trend(trend, if full { 46.0 } else { 28.0 }, ink);
                } else {
                    let width = self.time_width(growth, 11.0);
                    self.run(growth, 11.0, true, width, ink);
                }
            }
            Look::Capsule => {
                self.time(stars, size);
                if full {
                    self.x += 6.0;
                    self.caption(&format!("/ {goal}"));
                }
            }
            _ => self.time(stars, if full { 14.0 } else { size }),
        }
    }

    fn draw_repo(&mut self, data: &ChipLookData, look: Look, detail: Detail) {
        let ChipLookData::Repo {
            name,
            branch,
            sync,
            changes,
            clean,
            commit,
            tone,
            ..
        } = data
        else {
            return;
        };
        let ink = MarkInk::Tone(*tone);
        let heading = branch.as_deref().unwrap_or(name);
        if detail == Detail::Tiny {
            return self.tiny(heading);
        }
        if look == Look::Stripe {
            self.stripe(true, ink);
        } else {
            self.icon(IslandDevIcon::GitBranch, ink);
        }
        let joined = |parts: [Option<&str>; 2]| {
            let parts: Vec<_> = parts.into_iter().flatten().collect();
            parts.join(" · ")
        };
        let status = joined([sync.as_deref(), changes.as_deref()]);
        if detail == Detail::Lean {
            // A long branch gives way before the mark of its state does.
            let room = self.available.map_or(NAME_MAX, |chip| {
                (chip - self.x - self.trailing - 1.0).max(BRANCH_MIN)
            });
            let caption = match look {
                Look::Badge => sync.as_deref().or(changes.as_deref()),
                Look::Commit => commit.as_deref(),
                Look::Stacked => Some(name.as_str()),
                Look::Stripe => changes.as_deref(),
                _ => None,
            };
            let size = if caption.is_some() { 11.0 } else { 12.0 };
            let width = self.text_width(heading, size, true).min(NAME_MAX).min(room);
            let Some(caption) = caption else {
                return self.value_only(heading, size, width);
            };
            // Both lines share the room; the first one names the branch in every look.
            let caption_width = self.text_width(caption, 9.0, false).min(room);
            let (left, right) = (self.x, self.x + width.max(caption_width));
            let lead = MarkAlign::Leading;
            self.text(
                heading,
                size,
                true,
                lead,
                left,
                right,
                -5.5,
                MarkInk::Primary,
            );
            self.text(
                caption,
                9.0,
                false,
                lead,
                left,
                right,
                7.5,
                MarkInk::Secondary,
            );
            self.x = right;
            return;
        }
        if look == Look::Stripe
            && let Some(changes) = changes
        {
            // The state of the working tree leads, its place follows.
            let place = joined([Some(heading), sync.as_deref()]);
            return self.detailed(changes, &place, 12.5);
        }
        if look == Look::Stacked && !status.is_empty() {
            return self.repo_lines(name, branch.as_deref(), &status);
        }
        if look == Look::Stacked && branch.is_some() {
            return self.detailed(heading, name, 12.0);
        }
        let longest = match look {
            Look::Badge => BADGED_BRANCH_MAX,
            Look::Stripe => BRANCH_MAX,
            _ => NAME_MAX,
        };
        let width = self.text_width(heading, 12.5, true).min(longest);
        self.value_only(heading, 12.5, width);
        match look {
            Look::Badge => {
                if let Some(sync) = sync {
                    self.x += 7.0;
                    let behind = *tone == MarkTone::Warn;
                    self.badge(sync, if behind { WARN } else { ACCENT });
                }
                if let Some(changes) = changes {
                    self.x += if sync.is_some() { 5.0 } else { 7.0 };
                    let dirty = *clean == Some(false);
                    self.badge(changes, if dirty { WARN } else { GOOD });
                }
            }
            Look::Commit => {
                if let Some(commit) = commit {
                    self.x += 8.0;
                    self.badge(commit, MUTED);
                }
            }
            Look::Stripe if !status.is_empty() => {
                self.x += 7.0;
                self.caption(&status);
            }
            _ => {}
        }
    }

    /// Repository and branch over the state. Both names are trimmed on their own, so a
    /// long repository never pushes the branch out.
    fn repo_lines(&mut self, name: &str, branch: Option<&str>, status: &str) {
        let (left, dy, lead) = (self.x, -5.5, MarkAlign::Leading);
        if let Some(branch) = branch {
            let width = self.text_width(name, 10.0, false).min(REPOSITORY_MAX);
            let right = left + width;
            self.text(name, 10.0, false, lead, left, right, dy, MarkInk::Secondary);
            let slash = right + 2.0;
            let slash_right = slash + self.text_width("/", 10.0, false);
            self.text(
                "/",
                10.0,
                false,
                lead,
                slash,
                slash_right,
                dy,
                MarkInk::Secondary,
            );
            let start = slash_right + 2.0;
            self.x = start + self.text_width(branch, 11.5, true).min(BRANCH_MAX);
            self.text(
                branch,
                11.5,
                true,
                lead,
                start,
                self.x,
                dy,
                MarkInk::Primary,
            );
        } else {
            self.x = left + self.text_width(name, 11.5, true).min(NAME_MAX);
            self.text(name, 11.5, true, lead, left, self.x, dy, MarkInk::Primary);
        }
        let width = self.text_width(status, 9.0, false).min(NAME_MAX + 40.0);
        let right = self.x.max(left + width);
        self.text(
            status,
            9.0,
            false,
            lead,
            left,
            right,
            7.5,
            MarkInk::Secondary,
        );
        self.x = right;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{measure, texts};
    use super::*;
    use opentaskbar_core::settings::ChipLookFamily as Family;

    const LONG: &str = "feature/a-very-long-branch-name-that-never-ends";

    fn pulls(pulls: Option<&str>, issues: Option<&str>, total: Option<&str>) -> ChipLookData {
        ChipLookData::Pulls {
            title: "opentaskbar".into(),
            pulls: pulls.map(Into::into),
            issues: issues.map(Into::into),
            total: total.map(Into::into),
            share: total.filter(|total| *total != "0").map(|_| 360),
            stale: issues.is_none(),
        }
    }

    fn contributions(count: &str, days: [u8; DAY_COLUMNS]) -> ChipLookData {
        ChipLookData::Contributions {
            icon: IslandDevIcon::GitHub,
            count: count.into(),
            label: "Today".into(),
            active: count != "0",
            streak: "14d".into(),
            days,
            stale: false,
        }
    }

    fn stars(growth: &str, stale: bool) -> ChipLookData {
        ChipLookData::Stars {
            stars: "18.4K".into(),
            growth: growth.into(),
            growing: growth != "0",
            period: "Last 30 days".into(),
            trend: if growth == "0" {
                Vec::new()
            } else {
                vec![0, 300, 1000]
            },
            goal: ("20K".into(), 920),
            stale,
        }
    }

    fn repo(name: &str, branch: Option<&str>, sync: Option<&str>) -> ChipLookData {
        ChipLookData::Repo {
            name: name.into(),
            branch: branch.map(Into::into),
            sync: sync.map(Into::into),
            changes: Some("3 changed".into()),
            clean: Some(false),
            commit: Some("0496ac2".into()),
            tone: MarkTone::Warn,
            stale: sync.is_none(),
        }
    }

    pub(in crate::chip_look) fn samples() -> Vec<(Family, ChipLookData)> {
        let mut hidden = repo("opentaskbar", None, None);
        if let ChipLookData::Repo {
            changes,
            clean,
            commit,
            ..
        } = &mut hidden
        {
            (*changes, *clean, *commit) = (None, None, None);
        }
        let mut samples = vec![
            (Family::Pulls, pulls(Some("4"), Some("7"), Some("11"))),
            (Family::Pulls, pulls(Some("1.2K"), Some("18K"), Some("19K"))),
            (Family::Pulls, pulls(Some("0"), Some("0"), Some("0"))),
            (Family::Pulls, pulls(Some("4"), None, None)),
            (
                Family::Contributions,
                contributions("6", [1, 3, 2, 4, 3, 2, 4, 0, 2, 4]),
            ),
            (Family::Contributions, contributions("0", [0; DAY_COLUMNS])),
            (
                Family::Solved,
                contributions("1.2K", [0, 0, 1, 0, 4, 2, 0, 0, 3, 0]),
            ),
            (Family::Stars, stars("+142", false)),
            (Family::Stars, stars("0", true)),
            (Family::Repo, repo("opentaskbar", Some("main"), Some("↑2"))),
            (Family::Repo, repo(LONG, Some(LONG), Some("↑12 ↓104"))),
            (Family::Repo, hidden),
        ];
        for family in [
            Family::Pulls,
            Family::Contributions,
            Family::Stars,
            Family::Repo,
        ] {
            samples.push((
                family,
                ChipLookData::Waiting {
                    icon: IslandDevIcon::GitHub,
                    placeholder: "—".into(),
                    status: "Choose a repository in Settings".into(),
                },
            ));
        }
        samples
    }

    #[test]
    fn unknown_counts_are_dashes_and_never_join_a_total() {
        let known = pulls(Some("4"), Some("0"), Some("4"));
        let missing = pulls(Some("4"), None, None);
        for &look in &Family::Pulls.looks()[1..] {
            let chip = layout(&missing, look, None, &measure);
            let shown = texts(&chip);
            assert!(!shown.contains(&"0"), "{look:?} invents a count");
            let dash = shown.contains(&UNKNOWN_COUNT);
            assert_eq!(dash, look != Look::Minimal, "{look:?}");
            if look != Look::Minimal {
                let chip = layout(&known, look, None, &measure);
                assert!(texts(&chip).contains(&"0"), "{look:?} hides a real zero");
            }
        }
        // Without a total the count look keeps its breakdown only.
        assert_eq!(
            texts(&layout(&missing, Look::Count, None, &measure)),
            ["4", UNKNOWN_COUNT]
        );
    }

    #[test]
    fn stale_data_is_marked_by_a_clock_and_not_by_colour_alone() {
        let clock = |data: &ChipLookData, look| {
            layout(data, look, None, &measure)
                .marks
                .iter()
                .any(|mark| matches!(mark, ChipMark::Clock { .. }))
        };
        for &look in &Family::Stars.looks()[1..] {
            assert!(clock(&stars("+3", true), look) && !clock(&stars("+3", false), look));
        }
    }

    #[test]
    fn long_names_leave_the_branch_and_the_state_visible() {
        let data = repo(LONG, Some(LONG), Some("↑12 ↓104"));
        for &look in &Family::Repo.looks()[1..] {
            let natural = layout(&data, look, None, &measure);
            assert!(natural.width < 300.0, "{look:?}: {}", natural.width);
            let narrow = layout(&data, look, Some((90.0, 40.0)), &measure);
            let state = narrow
                .marks
                .iter()
                .any(|mark| matches!(mark, ChipMark::Icon { .. } | ChipMark::Column { .. }));
            assert!(state && texts(&narrow).contains(&LONG), "{look:?}");
        }
        let chip = layout(&data, Look::Stacked, None, &measure);
        let names: Vec<_> = chip
            .marks
            .iter()
            .filter(|mark| matches!(mark, ChipMark::Text { text, .. } if text == LONG))
            .map(|mark| mark.span().1 - mark.span().0)
            .collect();
        assert_eq!(names, [REPOSITORY_MAX, BRANCH_MAX]);
    }

    #[test]
    fn quiet_days_and_empty_lists_light_nothing() {
        let lit = |data: &ChipLookData, look| {
            layout(data, look, None, &measure)
                .marks
                .iter()
                .filter(|mark| {
                    matches!(
                        mark,
                        ChipMark::Body { ratio: Some(_), .. }
                            | ChipMark::Bar { ratio: Some(_), .. }
                            | ChipMark::Dot { .. }
                    )
                })
                .count()
        };
        let quiet = contributions("0", [0; DAY_COLUMNS]);
        let busy = contributions("6", [4; DAY_COLUMNS]);
        assert_eq!(
            (lit(&quiet, Look::Capsule), lit(&busy, Look::Capsule)),
            (0, 1)
        );
        // One link for every active day of the last week.
        let mixed = contributions("6", [4, 4, 4, 0, 1, 0, 2, 3, 0, 1]);
        assert_eq!(
            [&quiet, &mixed, &busy].map(|days| lit(days, Look::Streak)),
            [0, 4, 7]
        );
        let nothing_open = pulls(Some("0"), Some("0"), Some("0"));
        let unknown = pulls(Some("4"), None, None);
        let open = pulls(Some("4"), Some("7"), Some("11"));
        assert_eq!(
            [&nothing_open, &unknown, &open].map(|data| lit(data, Look::Stripe)),
            [0, 0, 2]
        );
    }

    #[test]
    fn the_level_of_days_and_stars_is_spelled_beside_its_fill() {
        let body = |data: &ChipLookData| {
            let chip = layout(data, Look::Capsule, None, &measure);
            let level = chip.marks.iter().find_map(|mark| match mark {
                ChipMark::Body { ratio, .. } => *ratio,
                _ => None,
            });
            let texts = texts(&chip).join(" ");
            (level, texts)
        };
        let (level, shown) = body(&contributions("6", [1, 0, 2, 0, 3, 4, 1, 0, 2, 4]));
        assert_eq!(level, Some(0.7));
        assert!(shown.contains("7/10"), "{shown}");
        let (level, shown) = body(&stars("0", false));
        assert_eq!(level, Some(0.92));
        assert!(shown.contains("/ 20K"), "{shown}");
    }

    #[test]
    fn a_month_without_a_series_shows_its_growth_instead_of_a_line() {
        let line = |data: &ChipLookData| {
            layout(data, Look::Stripe, None, &measure)
                .marks
                .iter()
                .any(|mark| matches!(mark, ChipMark::Trend { .. }))
        };
        assert!(line(&stars("+9", false)) && !line(&stars("0", false)));
        let chip = layout(&stars("0", false), Look::Stripe, None, &measure);
        assert!(texts(&chip).contains(&"0"));
    }

    #[test]
    fn repository_state_leads_only_while_it_is_shown() {
        let lead = |data: &ChipLookData| {
            let chip = layout(data, Look::Stripe, None, &measure);
            texts(&chip)[0].to_owned()
        };
        assert_eq!(
            lead(&repo("opentaskbar", Some("main"), Some("↑2"))),
            "3 changed"
        );
        let mut hidden = repo("opentaskbar", Some("main"), Some("↑2"));
        if let ChipLookData::Repo { changes, clean, .. } = &mut hidden {
            (*changes, *clean) = (None, None);
        }
        assert_eq!(lead(&hidden), "main");
    }
}
