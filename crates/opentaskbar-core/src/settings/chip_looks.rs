//! Opt-in dock chip looks shared by simple widgets.
//!
//! A [`ChipLookFamily`] groups widgets that show the same kind of data and lists the
//! looks that data can fill. A new widget joins by naming its family; it needs no
//! settings field of its own. A widget without a stored look keeps
//! [`ChipLook::Original`]: the existing painter and width.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Bound;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::{
    DockSettings, custom_widget_slug, parse_crypto_instance_id, parse_currency_instance_id,
    parse_git_status_instance_id, parse_github_activity_instance_id,
    parse_stock_market_instance_id, prayer_instance_id_at, split_location_instance,
    widget_comparison_id,
};

/// Catalog ID of the widget behind a dock chip. Unlike [`widget_comparison_id`] it also
/// resolves the pair, symbol and numbered chips, such as `crypto:SOL` and `gitstatus:1`.
///
/// The number of an `email:<n>` chip is only a position in the account list, and the
/// address is too private for a settings key, so every email chip shares the widget's look.
pub(super) fn look_widget_id(id: &str) -> &str {
    if id.contains(':') {
        if parse_currency_instance_id(id).is_some() {
            return "Currency";
        }
        if parse_crypto_instance_id(id).is_some() {
            return "Crypto";
        }
        if parse_stock_market_instance_id(id).is_some() {
            return "StockMarket";
        }
        if parse_git_status_instance_id(id).is_some() {
            return "GitStatus";
        }
        if parse_github_activity_instance_id(id).is_some() {
            return "GitHubActivity";
        }
        if is_numbered_email(id) {
            return "Email";
        }
    }
    widget_comparison_id(id)
}

fn is_numbered_email(id: &str) -> bool {
    id.trim().split_once(':').is_some_and(|(base, index)| {
        base.eq_ignore_ascii_case("email") && index.parse::<usize>().is_ok()
    })
}

/// Map key of a user-created widget. Every slug has a look of its own.
fn custom_look_key(id: &str) -> Option<Cow<'_, str>> {
    const PREFIX: &str = "custom:";
    let id = id.trim();
    let slug = custom_widget_slug(id)?;
    Some(if id.starts_with(PREFIX) {
        Cow::Borrowed(id)
    } else {
        Cow::Owned(format!("{PREFIX}{slug}"))
    })
}

/// Slug of the chip that shows the main repository or account on its own. Its dock chip
/// keeps the plain widget ID, which stands for every chip when a look is stored.
const PRIMARY_SLUG: &str = "primary";

/// Widget part of a stored key or chip ID that names one location, pair, symbol,
/// repository or account.
fn instance_base(id: &str) -> Option<&str> {
    match split_location_instance(id) {
        // A repository path after the first `:` may hold an `@` of its own.
        Some((base, _)) if !base.contains(':') => Some(base),
        _ => id.trim().split_once(':').map(|(base, _)| base),
    }
}

/// Kind of data a widget's chip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChipLookFamily {
    /// Day, week, month and year progress.
    Progress,
    WorldClock,
    Prayer,
    Stopwatch,
    Countdown,
    Focus,
    /// Battery of this PC.
    Battery,
    Audio,
    Brightness,
    QuickSettings,
    Keyboard,
    Awake,
    Screenshot,
    /// Exchange rate, crypto and stock prices.
    Quote,
    /// Open pull requests and issues.
    Pulls,
    /// Contributions of the last days.
    Contributions,
    /// Repository stars.
    Stars,
    /// Branch and state of a local repository.
    Repo,
    /// Emails sent and delivered.
    Delivery,
    /// Assigned issues and the started ones.
    Issues,
    /// Requests, health and region of a hosted project.
    Project,
    /// Solved problems and the practice of the last days.
    Solved,
    /// Traffic of a period whose source reports no daily values.
    Traffic,
    /// Traffic of a period with daily values.
    DailyTraffic,
    /// Live state and viewers of the watched channels.
    Stream,
    /// Subscribers or followers of one account.
    Audience,
    /// Followers and followed accounts of one account.
    AudiencePair,
    /// Latest note and the number of notes.
    Notes,
    /// Next task and the number of tasks left.
    Tasks,
    /// Number and types of the shelved files.
    Files,
    /// Kind of the latest clip and the number of clips.
    Clips,
    /// Unread emails of an account.
    Mail,
    /// Label, value and optional level of a user-created widget.
    Custom,
}

impl ChipLookFamily {
    #[must_use]
    pub fn for_widget(id: &str) -> Option<Self> {
        if custom_look_key(id).is_some() {
            return Some(Self::Custom);
        }
        Self::for_key(look_widget_id(id))
    }

    /// Family of a canonical ID from [`look_widget_id`].
    fn for_key(key: &str) -> Option<Self> {
        match key {
            "DayProgress" | "WeekProgress" | "MonthProgress" | "YearProgress" => {
                Some(Self::Progress)
            }
            "WorldClock" => Some(Self::WorldClock),
            "Prayer" => Some(Self::Prayer),
            "Stopwatch" => Some(Self::Stopwatch),
            "Countdown" => Some(Self::Countdown),
            "Focus" => Some(Self::Focus),
            "Battery" => Some(Self::Battery),
            "Audio" => Some(Self::Audio),
            "Brightness" => Some(Self::Brightness),
            "QuickSettings" => Some(Self::QuickSettings),
            "KeyboardLayout" => Some(Self::Keyboard),
            "Awake" => Some(Self::Awake),
            "Screenshot" => Some(Self::Screenshot),
            "Currency" | "Crypto" | "StockMarket" => Some(Self::Quote),
            "DevGitHubNotifications" | "GitHubActivity" => Some(Self::Pulls),
            "DevGitHubActivity" => Some(Self::Contributions),
            "DevGitHubOverview" => Some(Self::Stars),
            "GitStatus" => Some(Self::Repo),
            "DevResend" => Some(Self::Delivery),
            "DevLinear" => Some(Self::Issues),
            "DevSupabase" => Some(Self::Project),
            "DevLeetCode" => Some(Self::Solved),
            "DevPlausible" => Some(Self::Traffic),
            "DevDataFast" | "DevDub" => Some(Self::DailyTraffic),
            "Twitch" | "Kick" => Some(Self::Stream),
            "SocialYouTube" | "SocialTwitch" | "SocialKick" => Some(Self::Audience),
            "SocialInstagram" | "SocialX" => Some(Self::AudiencePair),
            "QuickNotes" | "StickyNotes" => Some(Self::Notes),
            "Todo" => Some(Self::Tasks),
            "FileDrop" => Some(Self::Files),
            "ClipboardHistory" => Some(Self::Clips),
            "Email" => Some(Self::Mail),
            _ => None,
        }
    }

    /// Looks offered in Settings, in display order, for the widget behind `id`.
    #[must_use]
    pub fn looks_for_widget(id: &str) -> &'static [ChipLook] {
        if custom_look_key(id).is_some() {
            return Self::Custom.looks();
        }
        Self::looks_for_key(look_widget_id(id))
    }

    /// Default dock chip look for the widget behind `id`.
    #[must_use]
    pub fn default_look_for_widget(id: &str) -> ChipLook {
        if custom_look_key(id).is_some() {
            return ChipLook::Original;
        }
        Self::default_look_for_key(look_widget_id(id))
    }

    pub(super) fn looks_for_key(key: &str) -> &'static [ChipLook] {
        use ChipLook as Look;
        match key {
            "SocialKick" | "SocialTwitch" => &[
                Look::Stacked,
                Look::Labels,
                Look::Stripe,
                Look::Badge,
                Look::Minimal,
            ],
            _ => Self::for_key(key).map_or(&[Look::Original], Self::looks),
        }
    }

    pub(super) fn default_look_for_key(key: &str) -> ChipLook {
        match key {
            "SocialKick" | "SocialTwitch" => ChipLook::Stacked,
            _ => ChipLook::Original,
        }
    }

    /// Looks offered in Settings, in display order.
    #[must_use]
    pub const fn looks(self) -> &'static [ChipLook] {
        use ChipLook as Look;
        match self {
            Self::Progress => &[
                Look::Original,
                Look::Ring,
                Look::Segments,
                Look::Remaining,
                Look::Capsule,
                Look::Minimal,
            ],
            Self::WorldClock => &[
                Look::Original,
                Look::City,
                Look::UtcBadge,
                Look::Stacked,
                Look::DayNight,
                Look::Minimal,
            ],
            Self::Prayer => &[
                Look::Original,
                Look::Remaining,
                Look::Stacked,
                Look::Bar,
                Look::Capsule,
                Look::Minimal,
            ],
            Self::Stopwatch => &[
                Look::Original,
                Look::Badge,
                Look::Dot,
                Look::Stripe,
                Look::Capsule,
                Look::Minimal,
            ],
            Self::Countdown => &[
                Look::Original,
                Look::Ring,
                Look::Capsule,
                Look::Stacked,
                Look::Badge,
                Look::Minimal,
            ],
            Self::Focus => &[
                Look::Original,
                Look::Ring,
                Look::Badge,
                Look::Capsule,
                Look::Stacked,
                Look::Minimal,
            ],
            Self::Battery => &[
                Look::Original,
                Look::Ring,
                Look::Capsule,
                Look::Bar,
                Look::Stacked,
                Look::Minimal,
            ],
            Self::Audio => &[
                Look::Original,
                Look::Slider,
                Look::Levels,
                Look::Capsule,
                Look::Ring,
                Look::Icon,
            ],
            Self::Brightness => &[
                Look::Original,
                Look::Minimal,
                Look::Badge,
                Look::Ring,
                Look::Capsule,
                Look::Icon,
            ],
            Self::QuickSettings => &[
                Look::Original,
                Look::Dot,
                Look::Count,
                Look::Joined,
                Look::Labels,
            ],
            Self::Keyboard => &[Look::Original, Look::Keycap, Look::Name, Look::Stacked],
            Self::Awake => &[
                Look::Original,
                Look::Badge,
                Look::Stripe,
                Look::Stacked,
                Look::Capsule,
                Look::Icon,
            ],
            Self::Screenshot => &[Look::Original, Look::Labels, Look::Single, Look::Split],
            Self::Quote => &[
                Look::Original,
                Look::Badge,
                Look::Stacked,
                Look::Arrow,
                Look::Trend,
                Look::Minimal,
            ],
            Self::Pulls => &[
                Look::Original,
                Look::Badge,
                Look::Count,
                Look::Stacked,
                Look::Stripe,
                Look::Minimal,
            ],
            Self::Contributions | Self::Solved => &[
                Look::Original,
                Look::Streak,
                Look::Days,
                Look::Stacked,
                Look::Capsule,
                Look::Minimal,
            ],
            Self::Stars => &[
                Look::Original,
                Look::Badge,
                Look::Stacked,
                Look::Stripe,
                Look::Capsule,
            ],
            Self::Repo => &[
                Look::Original,
                Look::Badge,
                Look::Stacked,
                Look::Commit,
                Look::Stripe,
                Look::Minimal,
            ],
            Self::Delivery | Self::Issues | Self::Project => &[
                Look::Original,
                Look::Badge,
                Look::Stacked,
                Look::Stripe,
                Look::Capsule,
                Look::Minimal,
            ],
            Self::Notes | Self::Tasks | Self::Files | Self::Mail => &[
                Look::Original,
                Look::Badge,
                Look::Stacked,
                Look::Capsule,
                Look::Minimal,
            ],
            Self::Traffic => &[
                Look::Original,
                Look::Badge,
                Look::Stacked,
                Look::Dot,
                Look::Bar,
                Look::Minimal,
            ],
            Self::DailyTraffic => &[
                Look::Original,
                Look::Badge,
                Look::Stacked,
                Look::Dot,
                Look::Trend,
                Look::Minimal,
            ],
            Self::Stream => &[
                Look::Original,
                Look::Dot,
                Look::Count,
                Look::Stacked,
                Look::Stripe,
                Look::Minimal,
            ],
            Self::Audience => &[
                Look::Original,
                Look::Labels,
                Look::Stacked,
                Look::Stripe,
                Look::Badge,
                Look::Minimal,
            ],
            Self::AudiencePair => &[
                Look::Original,
                Look::Labels,
                Look::Single,
                Look::Split,
                Look::Stripe,
                Look::Badge,
            ],
            Self::Clips => &[
                Look::Original,
                Look::Labels,
                Look::Badge,
                Look::Stacked,
                Look::Icon,
            ],
            Self::Custom => &[
                Look::Original,
                Look::Labels,
                Look::Ring,
                Look::Capsule,
                Look::Stripe,
                Look::Minimal,
            ],
        }
    }
}

/// Dock chip look of a widget in a [`ChipLookFamily`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChipLook {
    /// Existing chip of the widget.
    #[default]
    Original,
    /// Progress ring beside the value.
    Ring,
    /// Value over a short stepped meter.
    Segments,
    /// Time left as the main value.
    Remaining,
    /// Whole chip filled to the current share, or tinted by its state.
    Capsule,
    /// Main value only.
    Minimal,
    /// Clock face, time and city name.
    City,
    /// Time with a UTC offset badge.
    UtcBadge,
    /// Two lines: value and details.
    Stacked,
    /// Chip tinted for day or night.
    DayNight,
    /// Value over a thin progress bar.
    Bar,
    /// Time with a state label.
    Badge,
    /// Small state sign: a turning ring, a switch or an arrow, depending on the data.
    Dot,
    /// Lines that carry the state, the parts or the number of the items.
    Stripe,
    /// Icon, level bar and value.
    Slider,
    /// Icon and five rising level steps.
    Levels,
    /// Icon in its state colour, without text.
    Icon,
    /// Controls with the number of active ones.
    Count,
    /// Controls in one divided strip.
    Joined,
    /// Icons of the active controls only.
    Active,
    /// Controls named by short labels.
    Labels,
    /// Keyboard layout code on a key beside its language.
    Keycap,
    /// Full keyboard layout name.
    Name,
    /// One button for the primary action.
    Single,
    /// Primary action beside two quick ones.
    Split,
    /// Direction arrow, price and symbol.
    Arrow,
    /// Price with a line of its recent values.
    Trend,
    /// Current streak beside the last days.
    Streak,
    /// Today's count beside the last days.
    Days,
    /// Branch and short ID of its last commit.
    Commit,
    /// Unrecognised value written by another build; behaves as [`Self::Original`].
    #[serde(other)]
    Unknown,
}

impl ChipLook {
    #[must_use]
    pub const fn is_original(self) -> bool {
        matches!(self, Self::Original | Self::Unknown)
    }

    /// Localized title and description keys, worded for the data of `family`.
    #[must_use]
    pub const fn text_keys(self, family: ChipLookFamily) -> (&'static str, &'static str) {
        use ChipLookFamily as Family;
        match (self, family) {
            (Self::Original | Self::Unknown, _) => {
                ("ClockAppearanceOriginal", "ChipLookOriginalDesc")
            }
            (Self::Badge, Family::Pulls) => ("ChipLookPullsBadge", "ChipLookPullsBadgeDesc"),
            (Self::Count, Family::Pulls) => ("ChipLookTotal", "ChipLookTotalDesc"),
            (Self::Stacked, Family::Pulls) => {
                ("ClockAppearanceStackedClassic", "ChipLookPullsStackedDesc")
            }
            (Self::Stripe, Family::Pulls) => ("ChipLookSplitBar", "ChipLookPullsStripeDesc"),
            (Self::Minimal, Family::Pulls) => ("ChipLookMinimal", "ChipLookPullsMinimalDesc"),
            (Self::Stacked, Family::Contributions) => (
                "ClockAppearanceStackedClassic",
                "ChipLookContributionsStackedDesc",
            ),
            (Self::Capsule, Family::Contributions) => (
                "OpenCodeAppearanceCapsules",
                "ChipLookContributionsTintDesc",
            ),
            (Self::Minimal, Family::Contributions) => {
                ("ChipLookMinimal", "ChipLookContributionsMinimalDesc")
            }
            (Self::Badge, Family::Stars) => ("ChipLookStarsBadge", "ChipLookStarsBadgeDesc"),
            (Self::Stacked, Family::Stars) => {
                ("ClockAppearanceStackedClassic", "ChipLookStarsStackedDesc")
            }
            (Self::Stripe, Family::Stars) => ("ChipLookTrend", "ChipLookStarsStripeDesc"),
            (Self::Capsule, Family::Stars) => {
                ("OpenCodeAppearanceCapsules", "ChipLookStarsTintDesc")
            }
            (Self::Minimal, Family::Stars) => ("ChipLookMinimal", "ChipLookStarsMinimalDesc"),
            (Self::Badge, Family::Repo) => ("ChipLookSync", "ChipLookSyncDesc"),
            (Self::Stacked, Family::Repo) => {
                ("ClockAppearanceStackedClassic", "ChipLookRepoStackedDesc")
            }
            (Self::Stripe, Family::Repo) => ("ChipLookStripe", "ChipLookRepoStripeDesc"),
            (Self::Minimal, Family::Repo) => ("ChipLookMinimal", "ChipLookRepoMinimalDesc"),
            (Self::Badge, Family::Delivery) => {
                ("DeveloperDeliveryRate", "ChipLookDeliveryBadgeDesc")
            }
            (Self::Stacked, Family::Delivery) => {
                ("ClockAppearanceStackedClassic", "ChipLookStackedDesc")
            }
            (Self::Stripe, Family::Delivery) => ("ChipLookRing", "ChipLookAttentionStripeDesc"),
            (Self::Capsule, Family::Delivery) => {
                ("OpenCodeAppearanceCapsules", "ChipLookCapsuleDesc")
            }
            (Self::Minimal, Family::Delivery) => ("ChipLookMinimal", "ChipLookMinimalDesc"),
            (Self::Badge, Family::Issues) => ("DeveloperInProgress", "ChipLookIssuesBadgeDesc"),
            (Self::Stacked, Family::Issues) => {
                ("ClockAppearanceStackedClassic", "ChipLookStackedDesc")
            }
            (Self::Stripe, Family::Issues) => ("ChipLookRing", "ChipLookAttentionStripeDesc"),
            (Self::Capsule, Family::Issues) => {
                ("OpenCodeAppearanceCapsules", "ChipLookCapsuleDesc")
            }
            (Self::Minimal, Family::Issues) => ("ChipLookMinimal", "ChipLookMinimalDesc"),
            (Self::Badge, Family::Project) => ("ChipLookBadge", "ChipLookProjectBadgeDesc"),
            (Self::Stacked, Family::Project) => (
                "ClockAppearanceStackedClassic",
                "ChipLookProjectStackedDesc",
            ),
            (Self::Stripe, Family::Project) => ("ChipLookRing", "ChipLookAttentionStripeDesc"),
            (Self::Capsule, Family::Project) => ("ChipLookTint", "ChipLookProjectTintDesc"),
            (Self::Minimal, Family::Project) => ("ChipLookMinimal", "ChipLookMinimalDesc"),
            (Self::Days, Family::Solved) => ("ChipLookDays", "ChipLookSolvedDaysDesc"),
            (Self::Stacked, Family::Solved) => {
                ("ClockAppearanceStackedClassic", "ChipLookStackedDesc")
            }
            (Self::Capsule, Family::Solved) => {
                ("OpenCodeAppearanceCapsules", "ChipLookSolvedTintDesc")
            }
            (Self::Minimal, Family::Solved) => ("ChipLookMinimal", "ChipLookMinimalDesc"),
            (Self::Badge, Family::Traffic | Family::DailyTraffic) => {
                ("ChipLookChange", "ChipLookTrafficBadgeDesc")
            }
            (Self::Stacked, Family::Traffic | Family::DailyTraffic) => {
                ("ClockAppearanceStackedClassic", "ChipLookStackedDesc")
            }
            (Self::Dot, Family::Traffic | Family::DailyTraffic) => {
                ("ChipLookArrow", "ChipLookTrafficDotDesc")
            }
            (Self::Bar, Family::Traffic) => ("ChipLookUnderline", "ChipLookUnderlineDesc"),
            (Self::Trend, Family::DailyTraffic) => ("ChipLookTrend", "ChipLookTrafficTrendDesc"),
            (Self::Minimal, Family::Traffic | Family::DailyTraffic) => {
                ("ChipLookMinimal", "ChipLookMinimalDesc")
            }
            (Self::Dot, Family::Stream) => ("ChipLookDot", "ChipLookLiveDotDesc"),
            (Self::Count, Family::Stream) => ("ChipLookViewers", "ChipLookViewersDesc"),
            (Self::Stacked, Family::Stream) => {
                ("ClockAppearanceStackedClassic", "ChipLookStreamStackedDesc")
            }
            (Self::Stripe, Family::Stream) => ("ChipLookStripe", "ChipLookStreamStripeDesc"),
            (Self::Minimal, Family::Stream) => ("ChipLookMinimal", "ChipLookLiveCountDesc"),
            (Self::Labels, Family::Audience) => ("ChipLookCompact", "ChipLookCompactDesc"),
            (Self::Labels, Family::AudiencePair) => ("ChipLookCompact", "ChipLookPairDesc"),
            (Self::Stacked, Family::Audience) => (
                "ClockAppearanceStackedClassic",
                "ChipLookAudienceStackedDesc",
            ),
            (Self::Stripe, Family::Audience | Family::AudiencePair) => {
                ("ChipLookBrandStripe", "ChipLookBrandStripeDesc")
            }
            (Self::Badge, Family::Audience) => ("ChipLookCountBadge", "ChipLookAudienceBadgeDesc"),
            (Self::Badge, Family::AudiencePair) => {
                ("ChipLookCountBadge", "ChipLookFollowerBadgeDesc")
            }
            (Self::Minimal, Family::Audience) => ("ChipLookMinimal", "ChipLookAudienceMinimalDesc"),
            (Self::Single, Family::AudiencePair) => {
                ("ChipLookFollowersOnly", "ChipLookFollowersOnlyDesc")
            }
            (Self::Split, Family::AudiencePair) => ("ChipLookColumns", "ChipLookColumnsDesc"),
            (Self::Badge, Family::Notes | Family::Tasks | Family::Clips) => {
                ("ChipLookCountBadge", "ChipLookItemsBadgeDesc")
            }
            (Self::Badge, Family::Files) => ("ChipLookFileTypes", "ChipLookFileTypesDesc"),
            (Self::Badge, Family::Mail) => ("ChipLookCountBadge", "ChipLookMailBadgeDesc"),
            (Self::Stacked, Family::Notes | Family::Tasks | Family::Clips) => {
                ("ClockAppearanceStackedClassic", "ChipLookItemsStackedDesc")
            }
            (Self::Stacked, Family::Files) => {
                ("ClockAppearanceStackedClassic", "ChipLookFilesStackedDesc")
            }
            (Self::Stacked, Family::Mail) => {
                ("ClockAppearanceStackedClassic", "ChipLookMailStackedDesc")
            }
            (
                Self::Stripe,
                Family::Notes | Family::Tasks | Family::Files | Family::Clips | Family::Mail,
            ) => ("ChipLookStripe", "ChipLookItemsStripeDesc"),
            (Self::Capsule, Family::Tasks) => {
                ("OpenCodeAppearanceCapsules", "ChipLookTasksTintDesc")
            }
            (Self::Capsule, Family::Files) => ("ChipLookTint", "ChipLookFilesTintDesc"),
            (Self::Capsule, Family::Notes | Family::Mail) => {
                ("ChipLookTint", "ChipLookItemsTintDesc")
            }
            (Self::Minimal, Family::Notes | Family::Tasks | Family::Files | Family::Mail) => {
                ("ChipLookMinimal", "ChipLookAudienceMinimalDesc")
            }
            (Self::Labels, Family::Clips) => ("ChipLookCompact", "ChipLookClipsCompactDesc"),
            (Self::Labels, Family::Custom) => ("ChipLookCompact", "ChipLookCustomCompactDesc"),
            (Self::Ring, Family::Custom) => ("ChipLookRing", "ChipLookCustomRingDesc"),
            (Self::Stripe, Family::Custom) => ("ChipLookStripe", "ChipLookCustomStripeDesc"),
            (Self::Minimal, Family::Custom) => ("ChipLookMinimal", "ChipLookCustomMinimalDesc"),
            (Self::Ring, _) => ("ChipLookRing", "ChipLookRingDesc"),
            (Self::Segments, _) => ("ChipLookSegments", "ChipLookSegmentsDesc"),
            (Self::Remaining, Family::Prayer) => {
                ("ChipLookRemaining", "ChipLookPrayerRemainingDesc")
            }
            (Self::Remaining, _) => ("ChipLookRemaining", "ChipLookRemainingDesc"),
            (Self::Capsule, Family::Stopwatch) => {
                ("OpenCodeAppearanceCapsules", "ChipLookTintDesc")
            }
            (Self::Capsule, Family::Battery) => ("ChipLookCells", "ChipLookCellsDesc"),
            (Self::Capsule, _) => ("OpenCodeAppearanceCapsules", "ChipLookCapsuleDesc"),
            (Self::Minimal, Family::Battery | Family::Brightness) => {
                ("ChipLookMinimal", "ChipLookIconValueDesc")
            }
            (Self::Minimal, Family::Focus) => ("ChipLookMinimal", "ChipLookFocusMinimalDesc"),
            (Self::Minimal, Family::Quote) => ("ChipLookPrice", "ChipLookPriceDesc"),
            (Self::Minimal, _) => ("ChipLookMinimal", "ChipLookMinimalDesc"),
            (Self::City, _) => ("ChipLookCity", "ChipLookCityDesc"),
            (Self::UtcBadge, _) => ("ChipLookUtcBadge", "ChipLookUtcBadgeDesc"),
            (Self::Stacked, Family::Quote) => {
                ("ClockAppearanceStackedClassic", "ChipLookQuoteStackedDesc")
            }
            (Self::Stacked, _) => ("ClockAppearanceStackedClassic", "ChipLookStackedDesc"),
            (Self::DayNight, _) => ("ChipLookDayNight", "ChipLookDayNightDesc"),
            (Self::Bar, Family::Battery) => ("ChipLookBar", "ChipLookPercentBarDesc"),
            (Self::Bar, _) => ("ChipLookBar", "ChipLookBarDesc"),
            (Self::Badge, Family::Brightness) => ("ChipLookDisplays", "ChipLookDisplaysDesc"),
            (Self::Badge, Family::Quote) => ("ChipLookChange", "ChipLookChangeDesc"),
            (Self::Badge, _) => ("ChipLookBadge", "ChipLookBadgeDesc"),
            (Self::Dot, Family::QuickSettings) => ("ChipLookSwitches", "ChipLookControlDotsDesc"),
            (Self::Dot, _) => ("ChipLookRing", "ChipLookDotDesc"),
            (Self::Stripe, Family::Awake) => ("ChipLookStripe", "ChipLookAwakeStripeDesc"),
            (Self::Stripe, _) => ("ChipLookStripe", "ChipLookStripeDesc"),
            (Self::Slider, _) => ("ChipLookSlider", "ChipLookSliderDesc"),
            (Self::Levels, _) => ("ChipLookLevels", "ChipLookLevelsDesc"),
            (Self::Icon, _) => ("ChipLookIcon", "ChipLookIconDesc"),
            (Self::Count, _) => ("ChipLookCount", "ChipLookCountDesc"),
            (Self::Joined, _) => ("ChipLookJoined", "ChipLookJoinedDesc"),
            (Self::Active, _) => ("ChipLookActive", "ChipLookActiveDesc"),
            (Self::Labels, Family::Screenshot) => ("ChipLookLabels", "ChipLookCaptureLabelsDesc"),
            (Self::Labels, _) => ("ChipLookLabels", "ChipLookLabelsDesc"),
            (Self::Keycap, _) => ("ChipLookKeycap", "ChipLookKeycapDesc"),
            (Self::Name, _) => ("ChipLookLayoutName", "ChipLookLayoutNameDesc"),
            (Self::Single, _) => ("ChipLookSingle", "ChipLookSingleDesc"),
            (Self::Split, _) => ("ChipLookSplit", "ChipLookSplitDesc"),
            (Self::Arrow, _) => ("ChipLookArrow", "ChipLookArrowDesc"),
            (Self::Trend, _) => ("ChipLookTrend", "ChipLookTrendDesc"),
            (Self::Streak, _) => ("ChipLookStreak", "ChipLookStreakDesc"),
            (Self::Days, _) => ("ChipLookDays", "ChipLookDaysDesc"),
            (Self::Commit, _) => ("GitStatusLastCommit", "ChipLookCommitDesc"),
        }
    }
}

/// Reads the look map entry by entry, so one malformed value falls back to the original
/// chip instead of rejecting the whole settings document.
pub(super) fn deserialize_chip_looks<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, ChipLook>, D::Error>
where
    D: Deserializer<'de>,
{
    let Value::Object(entries) = Value::deserialize(deserializer)? else {
        return Ok(BTreeMap::new());
    };
    Ok(entries
        .into_iter()
        .filter_map(|(id, look)| Some((id, serde_json::from_value(look).ok()?)))
        .collect())
}

impl DockSettings {
    /// Effective look of a dock chip. A single location, currency pair, symbol, repository
    /// or account uses its own look when it has one and the widget's look otherwise.
    #[must_use]
    pub fn chip_look(&self, id: &str) -> ChipLook {
        if let Some(key) = custom_look_key(id) {
            if self.chip_looks.is_empty() {
                return ChipLook::Original;
            }
            return self.stored_chip_look(&key).unwrap_or_default();
        }
        // Every chip is resolved on each dock pass, so the ID is looked up once and an
        // instance key is only built for a widget with a look of its own on some chip.
        let key = look_widget_id(id);
        let default = ChipLookFamily::default_look_for_key(key);
        if self.chip_looks.is_empty() {
            return default;
        }
        if ChipLookFamily::for_key(key).is_none() {
            return ChipLook::Original;
        }
        let from_key = (Bound::Included(key), Bound::Unbounded);
        let has_instance_look = self
            .chip_looks
            .range::<str, _>(from_key)
            .take_while(|(stored, _)| stored.starts_with(key))
            .any(|(stored, _)| stored.len() > key.len());
        has_instance_look
            .then(|| self.chip_look_instance_key(key, id))
            .flatten()
            .and_then(|instance| self.stored_chip_look_for_key(key, &instance))
            .or_else(|| self.stored_chip_look_for_key(key, key))
            .unwrap_or(default)
    }

    /// Look shared by every chip of a widget without its own look.
    #[must_use]
    pub fn widget_chip_look(&self, id: &str) -> ChipLook {
        if custom_look_key(id).is_some() {
            return self.chip_look(id);
        }
        let key = look_widget_id(id);
        let default = ChipLookFamily::default_look_for_key(key);
        ChipLookFamily::for_key(key)
            .and_then(|_| self.stored_chip_look_for_key(key, key))
            .unwrap_or(default)
    }

    fn stored_chip_look(&self, key: &str) -> Option<ChipLook> {
        self.chip_looks
            .get(key)
            .copied()
            .filter(|look| ChipLookFamily::Custom.looks().contains(look))
    }

    fn stored_chip_look_for_key(&self, widget_key: &str, stored_key: &str) -> Option<ChipLook> {
        self.chip_looks
            .get(stored_key)
            .copied()
            .filter(|look| ChipLookFamily::looks_for_key(widget_key).contains(look))
    }

    /// ID that names the primary prayer location on its own. Its dock chip keeps the
    /// plain `prayer` ID, which stands for every location when a look is stored.
    #[must_use]
    pub fn primary_prayer_look_id(&self) -> Option<String> {
        let (country, city) = self.prayer_location()?;
        Some(prayer_instance_id_at(country, city, 0))
    }

    /// Stores a chip look. A plain widget ID covers every chip of the widget and drops
    /// their own looks; `worldclock@<city>`, `prayer@<place>`, `currency:<pair>`,
    /// `crypto:<symbol>`, `stockmarket:<symbol>`, `gitstatus:<n>` and `githubactivity:<n>`
    /// change that chip only; `gitstatus@primary` and `githubactivity@primary` name the main
    /// repository or account. `custom:<slug>` is a widget of its own, and `email:<n>` stands
    /// for the whole Email widget.
    pub fn set_chip_look(&mut self, id: &str, look: ChipLook) {
        if let Some(key) = custom_look_key(id) {
            if !ChipLookFamily::Custom.looks().contains(&look) {
                return;
            }
            if look.is_original() {
                self.chip_looks.remove(key.as_ref());
            } else {
                self.chip_looks.insert(key.into_owned(), look);
            }
            return;
        }
        if ChipLookFamily::for_widget(id).is_none() {
            return;
        }
        let key = look_widget_id(id);
        if !ChipLookFamily::looks_for_key(key).contains(&look) {
            return;
        }
        let default = ChipLookFamily::default_look_for_key(key);
        if instance_base(id).is_some() && !is_numbered_email(id) {
            let Some(instance) = self.chip_look_instance_key(key, id) else {
                return;
            };
            if self.chip_looks.get(key).copied().unwrap_or(default) == look {
                self.chip_looks.remove(&instance);
            } else {
                self.chip_looks.insert(instance, look);
            }
            return;
        }
        self.chip_looks
            .retain(|stored, _| instance_base(stored).is_none_or(|base| base != key));
        if look == default {
            self.chip_looks.remove(key);
        } else {
            self.chip_looks.insert(key.to_owned(), look);
        }
    }

    /// Map key of the location, pair, symbol, repository or account a chip shows. The plain widget ID is the
    /// chip of the first one, so its look follows that item when the list is reordered.
    fn chip_look_instance_key(&self, key: &str, id: &str) -> Option<String> {
        // Any accepted spelling of the plain widget ID stands for its primary chip.
        let chip = |primary| {
            if instance_base(id).is_some() {
                id
            } else {
                primary
            }
        };
        match key {
            "WorldClock" | "Prayer" => {}
            "Currency" => {
                let (base, quote) = self.currency_pair_for_widget(chip("currency"))?;
                return Some(format!("{key}:{base}-{quote}"));
            }
            "Crypto" => {
                let symbol = self.crypto_symbol_for_widget(chip("crypto"))?;
                return Some(format!("{key}:{symbol}"));
            }
            "StockMarket" => {
                let symbol = self.stock_market_symbol_for_widget(chip("stockmarket"))?;
                return Some(format!("{key}:{symbol}"));
            }
            "GitStatus" | "GitHubActivity" => {
                let (index, extras) = if key == "GitStatus" {
                    let index = parse_git_status_instance_id(id);
                    (index, index.map(|_| self.git_status_extra_repo_paths()))
                } else {
                    let index = parse_github_activity_instance_id(id);
                    (index, index.map(|_| self.github_activity_extra_usernames()))
                };
                // Numbered chips move up when one is removed, so the look follows the name.
                if let (Some(index), Some(extras)) = (index, extras) {
                    let name = extras.get(index - 1)?;
                    return Some(format!("{key}:{}", name.to_ascii_lowercase()));
                }
                return split_location_instance(id)
                    .is_none_or(|(_, slug)| slug.eq_ignore_ascii_case(PRIMARY_SLUG))
                    .then(|| format!("{key}@{PRIMARY_SLUG}"));
            }
            _ => return None,
        }
        let primary;
        let slug = if let Some((_, slug)) = split_location_instance(id) {
            slug
        } else if key == "Prayer" {
            primary = self.primary_prayer_look_id()?;
            split_location_instance(&primary)?.1
        } else {
            self.worldclock_cities.first()?.trim()
        };
        Some(format!("{key}@{}", slug.to_ascii_lowercase()))
    }
}
