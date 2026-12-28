//! Searchable catalog for the Settings window.
//!
//! Every entry carries a stable `row_id` matching the GPUI id of the row (or widget card)
//! that owns the option. Selecting a result switches to the right page, applies the widget
//! category filter, scrolls that exact row into view and briefly highlights it. The page
//! and filter are only a means to make the target row reachable; the `row_id` is what makes
//! the jump precise.
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::unwrap_used)]
#![allow(clippy::redundant_closure_for_method_calls)]

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::{
    AppearEffect, DockEdge, DockHeightMode, DockSettings, DockWidthMode, IconEffect,
    StartButtonPlacement, VanishEffect,
};

mod keywords;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Dock,
    Widgets,
    DynamicIsland,
    Displays,
    Themes,
    AiAccounts,
    Preferences,
    Troubleshooting,
    About,
}

impl SettingsPage {
    pub const TOP: [Self; 5] = [
        Self::Dock,
        Self::Widgets,
        Self::DynamicIsland,
        Self::Displays,
        Self::Themes,
    ];
    pub const BOTTOM: [Self; 4] = [
        Self::AiAccounts,
        Self::Preferences,
        Self::Troubleshooting,
        Self::About,
    ];

    /// (page, title key, icon, description key) in declaration order; the
    /// single listing behind `title`/`icon`/`description`.
    const TABLE: &[(Self, &str, opentaskbar_design::icons::AppIcon, &str)] = &[
        (
            Self::Dock,
            "Dock",
            opentaskbar_design::icons::AppIcon::NavDock,
            "SettingsPageDockDescription",
        ),
        (
            Self::Widgets,
            "Widgets",
            opentaskbar_design::icons::AppIcon::NavWidgets,
            "SettingsPageWidgetsDescription",
        ),
        (
            Self::DynamicIsland,
            "DynamicIslandTitle",
            opentaskbar_design::icons::AppIcon::NavDynamicIsland,
            "DynamicIslandEnableDescription",
        ),
        (
            Self::Displays,
            "SectionDisplays",
            opentaskbar_design::icons::AppIcon::Monitor,
            "SettingsPageDisplaysDescription",
        ),
        (
            Self::Themes,
            "SettingsPageCustomizationTitle",
            opentaskbar_design::icons::AppIcon::NavThemes,
            "SettingsPageThemesDescription",
        ),
        (
            Self::AiAccounts,
            "AiAccountsHeading",
            opentaskbar_design::icons::AppIcon::Shield,
            "SettingDescAiUsageAccount",
        ),
        (
            Self::Preferences,
            "Preferences",
            opentaskbar_design::icons::AppIcon::Settings,
            "SettingsPagePreferencesDescription",
        ),
        (
            Self::Troubleshooting,
            "Troubleshooting",
            opentaskbar_design::icons::AppIcon::Terminal,
            "SettingsPageTroubleshootingDescription",
        ),
        (
            Self::About,
            "About",
            opentaskbar_design::icons::AppIcon::NavAbout,
            "SettingsPageAboutDescription",
        ),
    ];

    fn entry(
        self,
    ) -> &'static (
        Self,
        &'static str,
        opentaskbar_design::icons::AppIcon,
        &'static str,
    ) {
        // Index by declaration order; TABLE must stay in the same order.
        &Self::TABLE[self as usize]
    }

    pub fn title(self) -> String {
        loc::t(self.entry().1).to_owned()
    }

    pub fn icon(self) -> opentaskbar_design::icons::AppIcon {
        self.entry().2
    }

    pub fn glyph(self) -> &'static str {
        opentaskbar_design::icons::glyph_for_icon(self.icon())
    }

    pub fn description(self) -> String {
        loc::t(self.entry().3).to_owned()
    }
}

#[derive(Clone)]
pub struct SettingsSearchEntry {
    pub page: SettingsPage,
    pub title: String,
    pub section: String,
    pub keywords: String,
    pub widget_filter: Option<String>,
    /// Widget card to auto-expand when jumping to a per-widget inline setting.
    pub expand_widget: Option<String>,
    /// Stable id of the rendered row/card. Defaults to the locale key of `title` and can be
    /// overridden when the same label appears in more than one section.
    pub row_id: String,
}

impl SettingsSearchEntry {
    #[cfg(test)]
    fn new(page: SettingsPage, title_key: &str, section_key: &str, keywords: &'static str) -> Self {
        Self::with_row_id(page, title_key, section_key, keywords, title_key)
    }

    fn with_row_id(
        page: SettingsPage,
        title_key: &str,
        section_key: &str,
        keywords: &'static str,
        row_id: &str,
    ) -> Self {
        Self {
            page,
            title: loc::t(title_key).to_owned(),
            section: loc::t(section_key).to_owned(),
            keywords: keywords.to_owned(),
            widget_filter: None,
            expand_widget: None,
            row_id: row_id.to_owned(),
        }
    }

    fn widget_setting(
        widget_id: &'static str,
        title_key: &str,
        section_key: &str,
        keywords: &'static str,
        row_id: &str,
    ) -> Self {
        Self {
            page: SettingsPage::Widgets,
            title: loc::t(title_key).to_owned(),
            section: loc::t(section_key).to_owned(),
            keywords: keywords.to_owned(),
            widget_filter: Some("All".to_owned()),
            expand_widget: Some(widget_id.to_owned()),
            row_id: row_id.to_owned(),
        }
    }
}

/// One row of the widget catalog the search index is built over. Supplied
/// by the caller (the app's widget registry) so this crate stays free of
/// app-widget internals; `name`/`category_label` are already localized.
pub struct SearchWidgetRef {
    pub id: String,
    pub name: String,
    pub category: String,
    pub category_label: String,
}

/// Width value stepper only makes sense for explicit pixel/percent sizes.
pub fn dock_width_has_value(mode: DockWidthMode) -> bool {
    matches!(mode, DockWidthMode::Pixels | DockWidthMode::Percent)
}

/// Height value stepper only makes sense for explicit pixel/percent sizes.
pub fn dock_height_has_value(mode: DockHeightMode) -> bool {
    matches!(mode, DockHeightMode::Pixels | DockHeightMode::Percent)
}

/// All settings that are reachable from the settings pages plus the widget catalog.
/// Keys mirror the rows rendered in `ui::settings` and are translated with the
/// active locale. The catalog is built from the current settings so rows that
/// render only under a condition are listed only while that condition holds;
/// a result therefore never jumps to a row that is not on screen.
pub fn catalog(
    settings: &DockSettings,
    has_selected_display: bool,
    widgets: &[SearchWidgetRef],
    uri_protocol_supported: bool,
) -> Vec<SettingsSearchEntry> {
    let mut entries = Vec::with_capacity(224);

    let mut add = |page: SettingsPage, section: &str, items: &[(&str, &str, &'static str)]| {
        for &(title_key, row_id, keywords) in items {
            let id = if row_id.is_empty() { title_key } else { row_id };
            entries.push(SettingsSearchEntry::with_row_id(
                page, title_key, section, keywords, id,
            ));
        }
    };

    // Animations, master card. The FPS slider is the single frame-rate
    // authority (`animation_fps`); the old DisplayCare cap dropdown is gone.
    add(
        SettingsPage::Themes,
        "Animations",
        &[
            (
                "Animations",
                "AnimMasterSwitch",
                "animations motion effects master enable",
            ),
            (
                "AnimationFps",
                "",
                "fps frame rate hz refresh animations cap",
            ),
            (
                "AnimGenieEffect",
                "",
                "genie window minimize restore transition",
            ),
            (
                "MicroAnimations",
                "",
                "micro animations menu open close fade notification badge",
            ),
            (
                "AnimResetAll",
                "",
                "animation effect mouse-over launch bounce restore attention press close reset",
            ),
        ],
    );
    // Animations, the Alt+Tab rows close the master card.
    add(
        SettingsPage::Themes,
        "Animations",
        &[
            ("Settings3dAltTab", "", "alt+tab alt tab 3d window switcher"),
            (
                "SettingsAltTabStyle",
                "",
                "alt+tab alt tab style layout switcher cover flow reflective deck overview grid icon strip radial wheel",
            ),
            (
                "SettingsAltTabScope",
                "",
                "alt+tab alt tab screens displays monitors all current active this screen",
            ),
        ],
    );
    // Animations, magnification card (switch, dock growth, fisheye preset,
    // then the tuning sliders the card actually renders).
    add(
        SettingsPage::Themes,
        "AnimMagnifySection",
        &[
            (
                "Magnification",
                "AnimMagnifySwitch",
                "magnify zoom hover size spread speed lift",
            ),
            (
                "MagnificationExpandsDock",
                "",
                "magnification expands dock grow widen cursor",
            ),
            (
                "FisheyeIntensity",
                "",
                "fisheye magnification strength intensity subtle normal strong preset",
            ),
            ("AnimMagnifySize", "", "magnify size percent peak"),
            ("AnimMagnifyRange", "", "magnify range radius distance"),
            ("AnimMagnifySpeed", "", "magnify speed follow cursor"),
            ("AnimMagnifyLift", "", "magnify lift pixels raised"),
        ],
    );
    add(
        SettingsPage::Themes,
        "AnimPressSection",
        &[("AnimPressDepth", "", "press depth click shrink percent")],
    );
    // Animation event/appear/vanish rows render only for the controls the
    // chosen effect uses, mirroring `pages/themes/animations.rs`.
    let anim = settings.icon_animations.sanitized();
    for (section, effect, loops_while_hovering, prefix) in [
        (
            "AnimMouseoverSection",
            anim.mouseover.effect,
            anim.mouseover_loops,
            "AnimMouseover",
        ),
        ("AnimLaunchSection", anim.launch.effect, false, "AnimLaunch"),
        (
            "AnimRestoreSection",
            anim.restore.effect,
            false,
            "AnimRestore",
        ),
        (
            "AnimAttentionSection",
            anim.attention.effect,
            false,
            "AnimAttention",
        ),
    ] {
        let mut items: Vec<(String, String, &'static str)> = vec![(
            "AnimEffect".into(),
            format!("{prefix}Effect"),
            "effect picker",
        )];
        if effect != IconEffect::None {
            items.push((
                "AnimStrength".into(),
                format!("{prefix}Strength"),
                "effect strength amount",
            ));
            items.push((
                "AnimDuration".into(),
                format!("{prefix}Duration"),
                "effect duration milliseconds",
            ));
            if prefix == "AnimMouseover" {
                items.push((
                    "AnimLoop".into(),
                    "AnimMouseoverLoop".into(),
                    "loop repeat while hovering mouseover",
                ));
            }
            if !loops_while_hovering {
                items.push((
                    "AnimRepeat".into(),
                    format!("{prefix}Repeat"),
                    "effect repeat count times",
                ));
            }
        }
        let owned: Vec<(&str, &str, &str)> = items
            .iter()
            .map(|(title, row_id, kw)| (title.as_str(), row_id.as_str(), *kw))
            .collect();
        add(SettingsPage::Themes, section, &owned);
    }
    let mut appear_items: Vec<(&str, &str, &str)> =
        vec![("AnimEffect", "AnimAppearEffect", "appear effect picker")];
    if !matches!(anim.appear.effect, AppearEffect::None | AppearEffect::Fade) {
        appear_items.push((
            "AnimStrength",
            "AnimAppearStrength",
            "appear strength grow pop",
        ));
    }
    if anim.appear.effect != AppearEffect::None {
        appear_items.push((
            "AnimDuration",
            "AnimAppearDuration",
            "appear duration milliseconds",
        ));
    }
    add(SettingsPage::Themes, "AnimAppearSection", &appear_items);
    let mut vanish_items: Vec<(&str, &str, &str)> =
        vec![("AnimEffect", "AnimVanishEffect", "vanish effect picker")];
    if matches!(
        anim.vanish.effect,
        VanishEffect::ShrinkFade | VanishEffect::Drop
    ) {
        vanish_items.push((
            "AnimDistance",
            "AnimVanishStrength",
            "vanish distance shrink",
        ));
    }
    if anim.vanish.effect != VanishEffect::None {
        vanish_items.push((
            "AnimDuration",
            "AnimVanishDuration",
            "vanish duration milliseconds",
        ));
    }
    add(SettingsPage::Themes, "AnimVanishSection", &vanish_items);
    // Dock, position & alignment, size & scale, and spacing. Conditional
    // rows mirror `pages/dock.rs`: width/height value steppers exist only
    // for explicit sizes, and the top gap only on side docks without fill
    // height. The start-widget index exists only for an in-widgets start
    // button and lives with the other start controls under Interactions.
    add(
        SettingsPage::Dock,
        "SectionDockPosition",
        &[
            (
                "DockAlignment",
                "",
                "position edge bottom left right top alignment",
            ),
            (
                "ContentAlignment",
                "",
                "content align start center end icons",
            ),
            ("DockWidthMode", "", "width mode pixels percent fill auto"),
            ("DockHeightMode", "", "height mode pixels percent fill auto"),
        ],
    );
    if dock_width_has_value(settings.dock_width_mode) {
        add(
            SettingsPage::Dock,
            "SectionDockPosition",
            &[(
                "DockWidthMode",
                "DockWidthValue",
                "width value pixels percent stepper",
            )],
        );
    }
    if dock_height_has_value(settings.dock_height_mode) {
        add(
            SettingsPage::Dock,
            "SectionDockPosition",
            &[(
                "DockHeightMode",
                "DockHeightValue",
                "height value pixels percent stepper",
            )],
        );
    }
    add(
        SettingsPage::Dock,
        "SectionDockSizeScale",
        &[
            ("DockSize", "", "icon size tiny small compact medium large"),
            ("DockScale", "", "zoom scale percentage"),
            ("DockIconScale", "", "icon size scale percentage"),
        ],
    );
    add(
        SettingsPage::Dock,
        "SectionDockSpacing",
        &[
            ("DockBottomGap", "", "bottom margin distance pixels"),
            (
                "DockContentEdgePad",
                "",
                "edge padding margin side right left pixels",
            ),
            ("DockIconPadding", "", "icon spacing padding pixels"),
        ],
    );
    if settings.edge != DockEdge::Bottom && settings.dock_height_mode != DockHeightMode::Fill {
        add(
            SettingsPage::Dock,
            "SectionDockSpacing",
            &[
                (
                    "DockTopGapUnit",
                    "DockTopGap",
                    "top gap unit pixels percent margin",
                ),
                (
                    "DockTopGap",
                    "DockTopGapValue",
                    "top gap value pixels percent margin",
                ),
            ],
        );
    }
    if settings.start_placement == StartButtonPlacement::InWidgets {
        add(
            SettingsPage::Dock,
            "SectionInteractions",
            &[("StartWidgetIndex", "", "start widget index position order")],
        );
    }
    // Dock, behavior
    add(
        SettingsPage::Dock,
        "SectionBehavior",
        &[
            ("AutoHide", "", "hide smart always never"),
            ("FocusMode", "", "focus mode minimal widgets"),
            (
                "RevealDockOnWinKey",
                "",
                "windows key reveal show hotkey fullscreen",
            ),
            (
                "RevealDockOnAttention",
                "",
                "attention flash notification message reveal auto-hide",
            ),
            (
                "PreviewsEnabled",
                "",
                "hover thumbnail preview disabled hint",
            ),
        ],
    );
    // Displays (unified Dock & Dynamic Island multi-monitor settings). The
    // selected-display card renders only while a monitor is selected.
    if has_selected_display {
        add(
            SettingsPage::Displays,
            "DisplaySelectedHeading",
            &[
                (
                    "TargetDisplay",
                    "",
                    "main dock display monitor screen 2 secondary ekran ikinci coklu ekran",
                ),
                (
                    "DisplayDockMode",
                    "",
                    "selected display dock mode profile light strip widgets mirror monitor ekran",
                ),
                (
                    "DisplayDockScale",
                    "",
                    "selected display dock size scale percent monitor ekran",
                ),
                (
                    "DisplayDockHorizontalPosition",
                    "",
                    "selected display dock position horizontal left center right reset drag monitor ekran konum",
                ),
                (
                    "DisplayIslandEnabled",
                    "",
                    "selected display dynamic island enable disable monitor",
                ),
                (
                    "DynamicIslandHorizontalPosition",
                    "",
                    "dynamic island position horizontal left center right reset display monitor konum",
                ),
                (
                    "DynamicIslandFollowMouse",
                    "",
                    "dynamic island follow active mouse cursor display monitor fare",
                ),
            ],
        );
    }
    add(
        SettingsPage::Displays,
        "DisplayDockBehaviorHeading",
        &[
            (
                "AllMonitors",
                "",
                "multi monitor displays all screens coklu ekran",
            ),
            ("CurrentDesktopOnly", "", "virtual desktop current only"),
            (
                "MirrorMainDock",
                "",
                "mirror main dock secondary display monitor duplicate ekran",
            ),
            (
                "SecondaryApps",
                "",
                "secondary monitor apps windows current all ekran",
            ),
            (
                "SecondaryWidgets",
                "",
                "secondary monitor widgets clock stats ekran",
            ),
        ],
    );
    // Dock, interactions (row_ids must stay identical to `setting_row` ids in `ui/settings.rs`)
    add(
        SettingsPage::Dock,
        "SectionInteractions",
        &[
            (
                "ShowStartButton",
                "",
                "start button windows logo show hide baslat gizle",
            ),
            (
                "StartPlacement",
                "",
                "start button placement end hidden in widgets trailing",
            ),
            ("ShowSearchButton", "", "search button show hide ara gizle"),
            (
                "ShowTaskViewButton",
                "",
                "task view virtual desktop gizle gorev gorunumu",
            ),
            (
                "ShowNotificationCenterButton",
                "",
                "notification center notifications action center bell bildirim merkezi gizle",
            ),
            ("TrayApps", "", "system tray icons apps"),
            (
                "TrayPinsInFlyoutOnly",
                "",
                "pinned background tray apps flyout only menu icons",
            ),
            ("RecycleBin", "", "trash delete files"),
            ("WidgetShowDesktop", "", "show desktop button"),
            (
                "SettingShowDesktopAllMonitors",
                "",
                "show desktop all screens monitors this screen only",
            ),
            (
                "AppVolumeControl",
                "",
                "app volume mute sound audio dock icon ctrl wheel",
            ),
            (
                "MiddleClickAction",
                "",
                "middle click close new window mouse wheel",
            ),
        ],
    );
    // Dynamic Island
    add(
        SettingsPage::DynamicIsland,
        "DynamicIslandTitle",
        &[
            (
                "DynamicIslandEnable",
                "",
                "dynamic island enable disable turn on master switch",
            ),
            (
                "DynamicIslandStyleLabel",
                "",
                "dynamic island style notch floating pill",
            ),
            (
                "DynamicIslandLayoutLabel",
                "",
                "dynamic island layout paged strip carousel",
            ),
            (
                "DynamicIslandShowFocusWidgets",
                "",
                "dynamic island focus mode widgets show",
            ),
            (
                "DynamicIslandVisibility",
                "",
                "dynamic island visibility desktop always top above windows full screen",
            ),
            (
                "DynamicIslandHideFullscreen",
                "",
                "dynamic island fullscreen hide app display",
            ),
            (
                "DynamicIslandAutoHide",
                "",
                "dynamic island auto hide top edge hover",
            ),
            (
                "DynamicIslandClickThrough",
                "",
                "dynamic island mouse click through passthrough pointer input overlay",
            ),
            (
                "DynamicIslandIdleMode",
                "",
                "dynamic island idle resting mode full minimal closed hidden",
            ),
            (
                "DynamicIslandClosedDisplay",
                "",
                "dynamic island closed minimal display line clock music ai usage off",
            ),
            (
                "DynamicIslandHoverExpand",
                "",
                "dynamic island hover expand mouse open",
            ),
            (
                "DynamicIslandAutoClose",
                "",
                "dynamic island auto collapse close delay seconds timeout",
            ),
            (
                "DynamicIslandScale",
                "",
                "dynamic island scale size zoom percent",
            ),
            (
                "PrivacyIndicatorsEnabled",
                "",
                "privacy indicators camera microphone dots indicator green orange",
            ),
        ],
    );
    add(
        SettingsPage::DynamicIsland,
        "Appearance",
        &[
            (
                "DynamicIslandTitle",
                "DynamicIslandSurface",
                "dynamic island glass solid black surface material",
            ),
            (
                "SurfaceOpacityLabel",
                "DynamicIslandOpacity",
                "dynamic island transparency opacity",
            ),
            (
                "DynamicIslandUseTheme",
                "",
                "dynamic island theme colour match dock",
            ),
            (
                "DynamicIslandBackground",
                "",
                "dynamic island background colour custom hex",
            ),
        ],
    );
    add(
        SettingsPage::DynamicIsland,
        "SectionIslandHuds",
        &[
            (
                "HudVolumeEnabled",
                "",
                "hud volume audio sound pill dynamic island",
            ),
            (
                "DynamicIslandReplaceVolumeOsd",
                "",
                "replace windows volume overlay osd hud dynamic island",
            ),
            (
                "HudBrightnessEnabled",
                "",
                "hud brightness screen backlight display dynamic island",
            ),
            (
                "HudCapsLockEnabled",
                "",
                "hud caps lock num lock keyboard indicator dynamic island",
            ),
            (
                "HudKeyboardLangEnabled",
                "",
                "hud keyboard layout language input switcher dynamic island",
            ),
            (
                "HudPowerEnabled",
                "",
                "hud power charging battery plugged unplugged dynamic island",
            ),
            (
                "HudNetworkEnabled",
                "",
                "hud network wifi ethernet connection status dynamic island",
            ),
            (
                "HudBluetoothEnabled",
                "",
                "hud bluetooth device connected wireless dynamic island",
            ),
            (
                "HudDurationMs",
                "",
                "hud display duration timeout milliseconds dynamic island",
            ),
            (
                "IslandNotificationsEnabled",
                "",
                "notifications mirror toast alert windows dynamic island",
            ),
            (
                "IslandNotificationsDuration",
                "",
                "notification duration timeout milliseconds dynamic island",
            ),
            (
                "IslandNotificationsRespectFocus",
                "",
                "notifications pause focus mode quiet dynamic island",
            ),
        ],
    );
    // Widgets, inline card settings
    const WIDGET_SETTINGS: &[(&str, &str, &str, &str, &str)] = &[
        (
            "dayprogress",
            "PeriodProgressChipMode",
            "WidgetDayProgress",
            "",
            "day week month year progress dock chip bar percent display",
        ),
        (
            "dev_resend",
            "AiUsageApiKeyLabel",
            "WidgetDevResend",
            "dev_resend_api_key",
            "resend api key token",
        ),
        (
            "dev_linear",
            "AiUsageApiKeyLabel",
            "WidgetDevLinear",
            "dev_linear_api_key",
            "linear api key token",
        ),
        (
            "dev_supabase",
            "DeveloperAccessToken",
            "WidgetDevSupabase",
            "dev_supabase_token",
            "supabase api key pat token",
        ),
        (
            "dev_supabase",
            "DeveloperProjectRef",
            "WidgetDevSupabase",
            "supabase_project_ref",
            "supabase project ref id",
        ),
        (
            "dev_github_notifications",
            "DeveloperGitHubToken",
            "WidgetDevGitHub",
            "dev_github_token",
            "github pr pull requests issues stars activity api key pat token",
        ),
        (
            "dev_leetcode",
            "DeveloperUsername",
            "WidgetDevLeetCode",
            "leetcode_username",
            "leetcode user username account",
        ),
        (
            "clock",
            "ClockFormat24Hour",
            "WidgetClock",
            "",
            "time 24 hour am pm clock",
        ),
        (
            "clock",
            "ClockShowSeconds",
            "WidgetClock",
            "",
            "clock seconds time",
        ),
        (
            "clock",
            "CalendarRegion",
            "WidgetClock",
            "",
            "calendar holiday region china hong kong",
        ),
        (
            "clock",
            "CalendarFestivals",
            "WidgetClock",
            "",
            "calendar festivals holidays observances",
        ),
        (
            "clock",
            "CalendarLunar",
            "WidgetClock",
            "",
            "calendar chinese lunar date",
        ),
        (
            "clock",
            "CalendarTerms",
            "WidgetClock",
            "",
            "calendar solar terms",
        ),
        (
            "clock",
            "CalendarSchedule",
            "WidgetClock",
            "",
            "calendar days off makeup workdays",
        ),
        (
            "clock",
            "CalendarAutoUpdate",
            "WidgetClock",
            "",
            "calendar holidays automatic updates",
        ),
        (
            "clock",
            "CalendarData",
            "WidgetClock",
            "",
            "calendar holidays data check updates",
        ),
        (
            "clock",
            "DateStyleDayShort",
            "WidgetClock",
            "",
            "weekday date day month numeric hidden",
        ),
        (
            "clock",
            "ClockDateLayout",
            "WidgetClock",
            "",
            "date beside below layout",
        ),
        (
            "clock",
            "ClockDateFormat",
            "WidgetClock",
            "",
            "date format yyyy mm dd",
        ),
        (
            "worldclock",
            "WorldClockWatchlist",
            "WidgetWorldClock",
            "",
            "world clock timezone utc cities istanbul london new york tokyo globe saat",
        ),
        (
            "prayer",
            "PrayerCountryLabel",
            "WidgetPrayer",
            "",
            "prayer namaz ezan adhan country location",
        ),
        (
            "prayer",
            "PrayerCityLabel",
            "WidgetPrayer",
            "",
            "prayer namaz ezan adhan city location",
        ),
        (
            "prayer",
            "PrayerMethodLabel",
            "WidgetPrayer",
            "",
            "prayer namaz calculation method diyanet mwl isna umm al qura",
        ),
        (
            "prayer",
            "PrayerReminders",
            "WidgetPrayer",
            "",
            "prayer namaz reminder notification alert dynamic island lead minutes",
        ),
        (
            "prayer",
            "PrayerReminderAtTime",
            "WidgetPrayer",
            "",
            "prayer namaz reminder at time lead minutes",
        ),
        (
            "social_youtube",
            "SocialYoutubeChannelLabel",
            "WidgetSocialYouTube",
            "",
            "youtube social channel handle subscribers views videos",
        ),
        (
            "social_youtube",
            "SocialYoutubeApiKeyLabel",
            "WidgetSocialYouTube",
            "",
            "youtube social api key dpapi token googleapis",
        ),
        (
            "social_twitch",
            "SocialHandleLabelTwitch",
            "WidgetSocialTwitch",
            "",
            "twitch followers social counter handle dynamic island",
        ),
        (
            "social_kick",
            "SocialHandleLabelKick",
            "WidgetSocialKick",
            "",
            "kick followers social counter handle dynamic island",
        ),
        (
            "social_instagram",
            "SocialHandleLabelInstagram",
            "WidgetSocialInstagram",
            "",
            "instagram followers following social counter handle dynamic island",
        ),
        (
            "social_x",
            "SocialHandleLabelX",
            "WidgetSocialX",
            "",
            "x twitter followers following social counter handle dynamic island",
        ),
        (
            "stats",
            "Cpu",
            "StatsSettingsHeading",
            "",
            "cpu processor meter percentage",
        ),
        (
            "stats",
            "Memory",
            "StatsSettingsHeading",
            "",
            "ram memory meter percentage",
        ),
        (
            "stats",
            "Gpu",
            "StatsSettingsHeading",
            "",
            "gpu graphics meter percentage",
        ),
        (
            "stats",
            "GpuTemperature",
            "StatsSettingsHeading",
            "",
            "gpu temperature thermal degrees celsius fahrenheit sicaklik",
        ),
        (
            "stats",
            "StatsTempUnit",
            "StatsSettingsHeading",
            "",
            "stats temperature unit celsius fahrenheit gpu thermal",
        ),
        (
            "stats",
            "StatsAlertColors",
            "StatsSettingsHeading",
            "",
            "stats alert colors warning high load cpu ram gpu",
        ),
        (
            "weather",
            "WeatherUnit",
            "WidgetWeather",
            "",
            "weather temperature unit celsius fahrenheit c f",
        ),
        (
            "weather",
            "WeatherDetailMode",
            "WidgetWeather",
            "",
            "weather detail mode city humidity wind precipitation range",
        ),
        (
            "weather",
            "WeatherCompactMode",
            "WidgetWeather",
            "",
            "weather compact mode chip",
        ),
        (
            "storage",
            "StorageCompactMode",
            "WidgetStorage",
            "",
            "storage compact mode drive disk",
        ),
        (
            "storage",
            "StorageDriveSelect",
            "WidgetStorage",
            "",
            "storage drive filter disk volume letter all",
        ),
        (
            "storage",
            "StorageMetricLabel",
            "WidgetStorage",
            "",
            "storage metric free used pair percent capacity",
        ),
        (
            "storage",
            "StorageUnitLabel",
            "WidgetStorage",
            "",
            "storage capacity unit auto gb tb",
        ),
        (
            "storage",
            "StorageAlertColors",
            "WidgetStorage",
            "",
            "storage alert colors low disk space warning",
        ),
        (
            "netspeed",
            "NetSpeedAppearance",
            "WidgetNetSpeed",
            "",
            "net speed network internet appearance layout stacked horizontal bars columns capsule focus",
        ),
        (
            "netspeed",
            "NetSpeedUnit",
            "WidgetNetSpeed",
            "",
            "net speed network internet unit mb/s mbps bytes bits",
        ),
        (
            "netspeed",
            "NetSpeedPollSeconds",
            "WidgetNetSpeed",
            "",
            "net speed network internet poll interval refresh seconds",
        ),
        (
            "netspeed",
            "NetSpeedShowIcon",
            "WidgetNetSpeed",
            "",
            "net speed network internet connection adapter wifi icon",
        ),
        (
            "netspeed",
            "NetSpeedShowDecimals",
            "WidgetNetSpeed",
            "",
            "net speed network internet decimal precision digits",
        ),
        (
            "netspeed",
            "NetSpeedCompactMode",
            "WidgetNetSpeed",
            "",
            "net speed network internet compact mode mini graph",
        ),
        (
            "netspeed",
            "NetSpeedPerAppUsage",
            "WidgetNetSpeed",
            "",
            "net speed network internet apps usage per app process bandwidth",
        ),
        (
            "media",
            "MediaWaveformEnabled",
            "WidgetMedia",
            "",
            "media live audio waveform visualizer bars music",
        ),
        (
            "media",
            "MediaLyricsEnabled",
            "WidgetMedia",
            "",
            "media synced song lyrics lrclib music",
        ),
        (
            "media",
            "MediaLyricsPillEnabled",
            "WidgetMedia",
            "",
            "media lyric line closed island pill music",
        ),
        (
            "media",
            "MediaAppearance",
            "WidgetMedia",
            "",
            "media appearance style layout cover controls ring capsule progress",
        ),
        (
            "media",
            "MediaTitleWidth",
            "WidgetMedia",
            "",
            "media title width narrow standard wide long track name",
        ),
        (
            "media",
            "MediaAdaptiveBackground",
            "WidgetMedia",
            "",
            "media adaptive background ambient artwork glow",
        ),
        (
            "media",
            "MediaAnimatedGradient",
            "WidgetMedia",
            "",
            "media animated gradient ambient background",
        ),
        (
            "media",
            "MediaAnimationSpeed",
            "WidgetMedia",
            "",
            "media animation speed gradient ambient",
        ),
        (
            "media",
            "MediaColorIntensity",
            "WidgetMedia",
            "",
            "media color intensity ambient saturation",
        ),
        (
            "media",
            "MediaPauseWhenIdle",
            "WidgetMedia",
            "",
            "media pause ambient idle animation battery",
        ),
        (
            "media",
            "ResetDefaults",
            "WidgetMedia",
            "ResetMediaAmbient",
            "media ambient reset defaults background gradient",
        ),
        (
            "audio",
            "WheelVolume",
            "WidgetAudio",
            "",
            "audio wheel volume mouse wheel over dock change volume",
        ),
        (
            "brightness",
            "BrightnessUnison",
            "WidgetBrightness",
            "BrightnessUnison",
            "brightness monitorian ddc ci screen backlight display dimmer sun unison link",
        ),
        (
            "brightness",
            "BrightnessShowPercent",
            "WidgetBrightness",
            "BrightnessShowPercent",
            "brightness percentage sun icon dock chip display",
        ),
        (
            "brightness",
            "BrightnessWheel",
            "WidgetBrightness",
            "BrightnessWheelEnabled",
            "brightness mouse wheel scroll step display",
        ),
        (
            "brightness",
            "BrightnessWheelStep",
            "WidgetBrightness",
            "BrightnessWheelStep",
            "brightness wheel step percent increment display",
        ),
        (
            "countdown",
            "CountdownDefaultMinutes",
            "WidgetCountdown",
            "",
            "countdown timer default minutes duration",
        ),
        (
            "bluetoothbattery",
            "WirelessBatteryAlertLabel",
            "WidgetBluetoothBattery",
            "WirelessBatteryLowThreshold",
            "wireless bluetooth battery low alert threshold percent",
        ),
        (
            "bluetoothbattery",
            "RestoreIgnoredDevices",
            "WidgetBluetoothBattery",
            "",
            "wireless bluetooth restore ignored hidden devices",
        ),
        (
            "bluetoothbattery",
            "WirelessMultiBrandEnabled",
            "WidgetBluetoothBattery",
            "",
            "wireless bluetooth multi brand headset mouse protocols hid logitech razer corsair steelseries",
        ),
        (
            "bluetoothbattery",
            "WirelessBatteryPollIntervalLabel",
            "WidgetBluetoothBattery",
            "WirelessBatteryPollSeconds",
            "wireless bluetooth battery poll interval refresh seconds",
        ),
        (
            "bluetoothbattery",
            "WirelessBatteryListenOnlyLabel",
            "WidgetBluetoothBattery",
            "WirelessBatteryListenOnly",
            "wireless bluetooth listen only hid queries battery preserve",
        ),
        (
            "awake",
            "AwakeKeepDisplay",
            "WidgetAwake",
            "AwakeKeepDisplay",
            "keep awake caffeine coffee sleep screen display on dim",
        ),
        (
            "awake",
            "AwakeDefaultDuration",
            "WidgetAwake",
            "AwakeDefaultMinutes",
            "keep awake caffeine coffee sleep duration minutes hours indefinite timer",
        ),
        (
            "powermode",
            "PowerModeLabelMode",
            "WidgetPowerMode",
            "",
            "power mode label short full plan balanced performance efficiency",
        ),
        (
            "powermode",
            "PowerModeColorEmphasis",
            "WidgetPowerMode",
            "",
            "power mode color emphasis accent badge",
        ),
        (
            "screentime",
            "ScreenTimeDailyGoal",
            "WidgetScreenTime",
            "ScreenTimeDailyGoalSecs",
            "screen time daily goal limit hours target ring remaining capsule",
        ),
        (
            "screentime",
            "ScreenTimeDurationFormat",
            "WidgetScreenTime",
            "ScreenTimeDurationFormat",
            "screen time duration format short numeric colon decimal hours",
        ),
        (
            "screentime",
            "ScreenTimeTrackingToggle",
            "WidgetScreenTime",
            "ScreenTimeTrackingEnabled",
            "screen time track activity usage apps foreground local",
        ),
        (
            "screentime",
            "ScreenTimeClearHistory",
            "WidgetScreenTime",
            "ScreenTimeClearHistory",
            "screen time clear delete reset history data local",
        ),
        (
            "focus",
            "FocusMinutesLabel",
            "WidgetFocus",
            "FocusMinutes",
            "pomodoro focus minutes duration",
        ),
        (
            "focus",
            "FocusBreakMinutesLabel",
            "WidgetFocus",
            "FocusBreakMinutes",
            "pomodoro break minutes rest",
        ),
        (
            "focus",
            "FocusSessionsLabel",
            "WidgetFocus",
            "FocusSessions",
            "pomodoro sessions count rounds",
        ),
        (
            "aiusage_claude",
            "AiUsageRingLabel",
            "WidgetAiUsage",
            "",
            "ai usage ring quota highest session weekly",
        ),
        (
            "twitch",
            "TwitchChannelsLabel",
            "WidgetTwitch",
            "TwitchChannels",
            "twitch live stream channel channels viewers following",
        ),
        (
            "kick",
            "KickChannelsLabel",
            "WidgetKick",
            "KickChannels",
            "kick live stream channel channels viewers followers following",
        ),
        (
            "gitstatus",
            "GitStatusShowBranch",
            "WidgetGitStatus",
            "",
            "git status show branch repository",
        ),
        (
            "gitstatus",
            "GitStatusShowChanges",
            "WidgetGitStatus",
            "",
            "git status show changes repository dirty files",
        ),
        (
            "githubactivity",
            "GitHubActivityReviewAlerts",
            "WidgetGitHubActivity",
            "",
            "github activity review alerts pull requests",
        ),
        (
            "clock",
            "ClockSecondHand",
            "WidgetClock",
            "",
            "clock analog second hand sweep tick",
        ),
        (
            "clock",
            "ClockFontFamily",
            "WidgetClock",
            "",
            "clock font family typeface custom",
        ),
        (
            "weather",
            "WeatherHourlyForecast",
            "WidgetWeather",
            "",
            "weather hourly forecast next hours details",
        ),
        (
            "weather",
            "WeatherRainCountdown",
            "WidgetWeather",
            "",
            "weather rain countdown precipitation start stop",
        ),
        (
            "stats",
            "StatsMiniGraphs",
            "StatsSettingsHeading",
            "",
            "stats cpu gpu memory mini graphs sparkline live",
        ),
        (
            "stats",
            "StatsTemperatureCard",
            "StatsSettingsHeading",
            "",
            "stats temperature card gpu thermal degrees",
        ),
        (
            "netspeed",
            "NetSpeedDailyUsage",
            "WidgetNetSpeed",
            "",
            "net speed network daily data usage download upload totals",
        ),
        (
            "netspeed",
            "NetSpeedLatencyCheck",
            "WidgetNetSpeed",
            "",
            "net speed network latency ping connection check ms",
        ),
        (
            "netspeed",
            "NetSpeedLatencyTarget",
            "WidgetNetSpeed",
            "",
            "net speed network latency ping address target host ipv4 router",
        ),
        (
            "bluetoothbattery",
            "WirelessBatteryPartsSummary",
            "WidgetBluetoothBattery",
            "",
            "wireless bluetooth battery left right case earbuds parts summary time",
        ),
        (
            "media",
            "MediaCoverProgress",
            "WidgetMedia",
            "",
            "media cover artwork progress bar tint color music",
        ),
        (
            "aiusage_claude",
            "AiUsageForecast",
            "WidgetAiUsage",
            "",
            "ai usage quota forecast estimate remaining run out",
        ),
        (
            "aiusage_claude",
            "AiUsageComparison",
            "WidgetAiUsage",
            "",
            "ai usage compare providers remaining quota widgets",
        ),
        (
            "crypto",
            "CryptoCandles",
            "WidgetCrypto",
            "",
            "crypto candlestick chart ohlc candles bitcoin",
        ),
        (
            "crypto",
            "FinancePriceAlerts",
            "WidgetCrypto",
            "",
            "crypto finance price alerts notify limit threshold",
        ),
        (
            "stockmarket",
            "FinancePriceAlerts",
            "WidgetStockMarket",
            "FinancePriceAlerts:Stock",
            "stock share finance price alerts notify limit threshold",
        ),
        (
            "githubactivity",
            "GitHubContributionCalendar",
            "WidgetGitHubActivity",
            "",
            "github contribution calendar heatmap activity history",
        ),
        (
            "screentime",
            "ScreenTimeGoalRingDetails",
            "WidgetScreenTime",
            "",
            "screen time daily goal ring details progress",
        ),
        (
            "screentime",
            "ScreenTimeMostUsedApp",
            "WidgetScreenTime",
            "",
            "screen time most used top app highlight",
        ),
        (
            "focus",
            "FocusStreak",
            "WidgetFocus",
            "",
            "focus pomodoro streak days consecutive sessions",
        ),
        (
            "focus",
            "FocusDailySessions",
            "WidgetFocus",
            "",
            "focus pomodoro daily sessions history finished",
        ),
        (
            "storage",
            "StorageDiskHealth",
            "WidgetStorage",
            "",
            "storage disk drive smart health status",
        ),
        (
            "storage",
            "StorageLiveThroughput",
            "WidgetStorage",
            "",
            "storage disk drive live read write throughput speed",
        ),
    ];
    if !settings.widget_density_per_widget() {
        add(
            SettingsPage::Widgets,
            "WidgetDensity",
            &[(
                "General",
                "WidgetDensityCompact",
                "density global general compact full auto scope",
            )],
        );
    }
    add(
        SettingsPage::Widgets,
        "WidgetDensity",
        &[
            (
                "WidgetFlyoutTrigger",
                "",
                "widget flyout trigger click hover open popup",
            ),
            (
                "ShrinkPriority",
                "",
                "shrink priority overflow compact bias",
            ),
            (
                "WidgetPresetsTitle",
                "",
                "preset profile gaming work minimal streamer developer undo",
            ),
            (
                "WidgetGroupsTitle",
                "",
                "rotate group carousel take turns interval stack",
            ),
        ],
    );
    // Themes, each block's section is the rendered card's title key.
    add(
        SettingsPage::Themes,
        "ThemePack",
        &[(
            "ThemePack",
            "",
            "theme pack gallery presets catppuccin gruvbox nord prism solarized tokyo night",
        )],
    );
    add(
        SettingsPage::Themes,
        "AppearanceShareSection",
        &[(
            "AppearanceShare",
            "",
            "share look theme export import file undo preview",
        )],
    );
    add(
        SettingsPage::Themes,
        "ThemeStudioTitle",
        &[
            (
                "ThemeStudioTitle",
                "ThemeStudio",
                "theme studio custom preset liquid glass acrylic mica oled flat minimal vibrant",
            ),
            (
                "ThemeAdvancedTokens",
                "ThemeTokens",
                "theme tokens editor advanced color brush",
            ),
            (
                "ThemeBrushPicker",
                "",
                "hsv gradient alpha hex stops angle brush picker",
            ),
        ],
    );
    add(
        SettingsPage::Themes,
        "SectionTheme",
        &[
            ("Theme", "", "dark light system appearance"),
            ("DockCornerRadius", "", "round corners radius visual"),
        ],
    );
    // The glass optics rows render inside the SectionTheme card.
    add(
        SettingsPage::Themes,
        "SectionTheme",
        &[
            (
                "GlassMaterialLabel",
                "",
                "dock glass material clear lens refraction frost cam berrak mercek buzlu",
            ),
            (
                "GlassBlurLabel",
                "",
                "glass blur bulaniklik clear crystal frost",
            ),
            (
                "GlassSaturationLabel",
                "",
                "glass vibrancy saturation canlilik doygunluk clear crystal",
            ),
            (
                "GlassEdgeGlowLabel",
                "",
                "glass edge glow light kenar isigi clear crystal",
            ),
            (
                "GlassReadabilityLabel",
                "",
                "glass readability contrast text bright backdrop okunurluk kontrast",
            ),
            (
                "SmartGlass",
                "",
                "smart glass adaptive readability contrast text background akilli cam",
            ),
            (
                "GlassPointerLightLabel",
                "",
                "glass pointer cursor reflection imlec yansima clear crystal",
            ),
        ],
    );
    add(
        SettingsPage::Themes,
        "SectionSurfaces",
        &[
            (
                "DockBackground",
                "",
                "glass solid none transparent background",
            ),
            ("SurfaceDock", "", "dock acrylic material surface"),
            ("SurfaceMenu", "", "menu acrylic material surface"),
            ("SurfaceWidget", "", "widget acrylic material surface"),
            ("SurfaceSettings", "", "settings acrylic material surface"),
            (
                "SurfaceOpacityLabel",
                "SurfaceOpacityLabel:Dock",
                "dock transparency opacity",
            ),
            (
                "SurfaceOpacityLabel",
                "SurfaceOpacityLabel:Surfaces",
                "surface transparent opacity menu",
            ),
            (
                "SurfaceOpacityLabel",
                "SurfaceOpacityLabel:Widget",
                "widget transparency opacity",
            ),
            (
                "SurfaceOpacityLabel",
                "SurfaceOpacityLabel:Settings",
                "settings transparency opacity",
            ),
            (
                "BorderStyleLabel",
                "SurfaceBorderDock",
                "dock border thickness color style",
            ),
            (
                "BorderStyleLabel",
                "SurfaceBorderMenu",
                "menu border thickness color style",
            ),
            (
                "BorderStyleLabel",
                "SurfaceBorderWidget",
                "widget border thickness color style",
            ),
            (
                "BorderStyleLabel",
                "SurfaceBorderSettings",
                "settings border thickness color style",
            ),
        ],
    );
    add(
        SettingsPage::Themes,
        "SectionIconAppearance",
        &[
            (
                "IconStyleLabel",
                "IconStyle",
                "icon style look monochrome frosted liquid glass neon round squircle minimal line",
            ),
            (
                "AppIconStylesLabel",
                "AppIconStyles",
                "per app icon style override reset single app look",
            ),
        ],
    );
    add(
        SettingsPage::Themes,
        "SectionShellButtonColors",
        &[
            (
                "StartButtonColor",
                "",
                "start button windows logo color colour",
            ),
            ("SearchButtonColor", "", "search button icon color colour"),
            (
                "TaskViewButtonColor",
                "",
                "task view button icon color colour",
            ),
        ],
    );
    add(
        SettingsPage::Themes,
        "ThemeSectionTypography",
        &[
            (
                "UiFontFamily",
                "",
                "font family typeface ui google fonts download",
            ),
            ("UiFontSize", "", "font size text pixels ui"),
        ],
    );
    add(
        SettingsPage::Themes,
        "SectionDisplayCare",
        &[
            ("OledReduceGlow", "", "oled reduce glow shadows"),
            ("BurnInShift", "", "burn in shift oled protection"),
            ("BurnInShiftInterval", "", "burn in shift interval minutes"),
            ("OledAutoTrigger", "", "oled auto trigger low battery"),
            (
                "OledLowBatteryThreshold",
                "",
                "oled low battery threshold percent",
            ),
            ("OledAutoOnNightLight", "", "oled automatic night light"),
            ("AmbientMode", "", "ambient mode idle clock oled"),
        ],
    );
    // AI Accounts
    add(
        SettingsPage::AiAccounts,
        "AiAccountsHeading",
        &[
            (
                "AiUsageCursorAccountLabel",
                "SettingDescAiUsageCursorAccount",
                "cursor oauth pkce sign in account ai",
            ),
            (
                "AiUsageApiKeyLabel",
                "AiUsageApiKeyPlaceholder",
                "api key token dpapi claude codex opencode copilot deepseek ollama kimi moonshot openrouter cursor ai account",
            ),
            (
                "AiUsageAccountLabel",
                "SettingDescAiUsageAccount",
                "ai accounts provider connection test claude codex opencode copilot deepseek ollama kimi moonshot openrouter cursor",
            ),
        ],
    );
    // Preferences
    add(
        SettingsPage::Preferences,
        "SectionHotkeys",
        &[
            ("LauncherHotkey", "", "hotkey shortcut launcher search open"),
            ("DockHotkey", "", "hotkey shortcut dock focus keyboard"),
            (
                "HotkeyIslandToggle",
                "",
                "hotkey shortcut dynamic island toggle show hide",
            ),
            (
                "SettingShowDesktopMode",
                "",
                "show desktop win+d win d minimize restore windows monitor cursor active screen shortcut",
            ),
        ],
    );
    add(
        SettingsPage::Preferences,
        "SectionSystem",
        &[
            ("Startup", "", "run at startup boot launch"),
            (
                "CommandPaletteCompat",
                "",
                "command palette launcher powertoys cmdpal flow raycast fluent search listary ueli keypirinha everything wox topmost focus flyout",
            ),
        ],
    );
    // Same gate as the rendered row (`pages/preferences.rs`).
    if uri_protocol_supported || opentaskbar_platform::app_identity::is_packaged() {
        add(
            SettingsPage::Preferences,
            "SectionSystem",
            &[(
                "UriProtocolRegistration",
                "",
                "uri protocol deep link opentaskbar scheme command palette powertoys flow launcher raycast cli",
            )],
        );
    }
    add(
        SettingsPage::Preferences,
        "SectionSystem",
        &[("Language", "", "locale culture language translation")],
    );
    add(
        SettingsPage::Preferences,
        "SectionSystem",
        &[(
            "ReplaceWindowsTaskbar",
            "",
            "windows taskbar dock replace alongside",
        )],
    );
    if opentaskbar_platform::app_identity::is_packaged() {
        add(
            SettingsPage::Preferences,
            "CheckForUpdates",
            &[("StoreUpdates", "", "microsoft store update version")],
        );
    } else {
        add(
            SettingsPage::Preferences,
            "CheckForUpdates",
            &[
                ("CheckUpdatesSetting", "", "update check automatic version"),
                ("AutoUpdateSetting", "", "auto update install background"),
            ],
        );
    }
    add(
        SettingsPage::Preferences,
        "Backup",
        &[
            ("SettingsBackup", "", "export import backup restore json"),
            ("ResetDefaults", "", "reset restore defaults factory"),
        ],
    );
    // Troubleshooting
    add(
        SettingsPage::Troubleshooting,
        "Diagnostics",
        &[
            (
                "DiagnosticIncludeSystem",
                "sw-diagnostic-system",
                "system information windows version build cpu architecture gpu driver monitor dpi",
            ),
            (
                "DiagnosticIncludeSettings",
                "sw-diagnostic-settings",
                "settings snapshot allowlist privacy",
            ),
            (
                "DiagnosticIncludeLogs",
                "sw-diagnostic-logs",
                "logs log file redacted text",
            ),
            (
                "DiagnosticIncludeCrash",
                "sw-diagnostic-crash-summary",
                "crash panic errors summary",
            ),
            (
                "DiagnosticIncludeJournal",
                "sw-diagnostic-recovery-journal",
                "recovery journal taskbar state shutdown marker",
            ),
            (
                "DiagnosticCreatePreview",
                "btn-diagnostic-preview",
                "create preview collect package",
            ),
            (
                "DiagnosticSavePackage",
                "btn-diagnostic-save",
                "save export package zip archive",
            ),
            (
                "DiagnosticSafeModeTitle",
                "",
                "safe mode no hooks no widgets no taskbar hide recovery",
            ),
        ],
    );
    // About
    add(
        SettingsPage::About,
        "Application",
        &[
            ("Version", "", "build version"),
            ("GitHubRepository", "", "github repository open source code"),
            ("PrivacyPolicy", "", "privacy policy data collection"),
        ],
    );
    add(
        SettingsPage::About,
        "Diagnostics",
        &[
            ("DataFolder", "", "data folder path files"),
            ("OpenLogFile", "", "log file diagnostics open"),
            ("WindowsTaskbar", "", "restore windows original taskbar"),
        ],
    );

    for &(widget_id, title_key, section_key, row_id, keywords) in WIDGET_SETTINGS {
        let id = if row_id.is_empty() { title_key } else { row_id };
        entries.push(SettingsSearchEntry::widget_setting(
            widget_id,
            title_key,
            section_key,
            keywords,
            id,
        ));
    }

    for widget in widgets {
        let keywords = match widget.id.as_str() {
            "brightness" => "brightness monitorian ddc ci screen backlight display dimmer sun unison link \
                 appearance style ring capsule icon"
                .to_owned(),
            "battery" => "battery appearance style look charge level ring capsule bar".to_owned(),
            "audio" => "audio appearance style look volume slider steps ring capsule icon".to_owned(),
            "quicksettings" => "quicksettings appearance style look quick settings network bluetooth night light dots count strip labels".to_owned(),
            "keyboard" => "keyboard appearance style look layout language keycap name".to_owned(),
            "awake" => "keep awake appearance style look caffeine coffee sleep state label stripe capsule icon".to_owned(),
            "screenshot" => "screenshot appearance style look capture region window split button".to_owned(),
            "currency" => "currency appearance style look exchange rate forex pair change badge arrow trend price".to_owned(),
            "crypto" => "crypto appearance style look coin bitcoin symbol change badge arrow trend price".to_owned(),
            "stockmarket" => "stockmarket appearance style look stock share ticker change badge arrow trend price".to_owned(),
            "dev_github_notifications" => "dev_github_notifications appearance style look pull requests issues badge total stripe".to_owned(),
            "githubactivity" => "githubactivity appearance style look repository pull requests issues badge total stripe".to_owned(),
            "dev_github_activity" => "dev_github_activity appearance style look contributions commits streak daily tint capsule".to_owned(),
            "dev_github_overview" => "dev_github_overview appearance style look stars growth badge stripe tint capsule".to_owned(),
            "gitstatus" => "gitstatus appearance style look repository branch sync ahead behind commit badge stripe".to_owned(),
            "dev_resend" => "dev_resend appearance style look email sent delivered delivery rate bounced badge stripe capsule".to_owned(),
            "dev_linear" => "dev_linear appearance style look issues tasks assigned progress priority badge stripe capsule".to_owned(),
            "dev_supabase" => "dev_supabase appearance style look database project health region requests badge stripe tint capsule".to_owned(),
            "dev_leetcode" => "dev_leetcode appearance style look problems solved streak daily tint capsule".to_owned(),
            "dev_plausible" => "dev_plausible appearance style look analytics visitors traffic change badge dot trend underline".to_owned(),
            "dev_datafast" => "dev_datafast appearance style look analytics visitors traffic change badge dot trend line daily".to_owned(),
            "dev_dub" => "dev_dub appearance style look analytics link clicks traffic change badge dot trend line daily".to_owned(),
            "twitch" => "twitch appearance style look live offline state dot viewers channel stripe count".to_owned(),
            "kick" => "kick appearance style look live offline state dot viewers channel stripe count".to_owned(),
            "social_youtube" => "social_youtube appearance style look subscribers count compact badge brand stripe".to_owned(),
            "social_twitch" => "social_twitch appearance style look followers count compact badge brand stripe".to_owned(),
            "social_kick" => "social_kick appearance style look followers count compact badge brand stripe".to_owned(),
            "social_instagram" => "social_instagram appearance style look followers following count compact badge brand stripe columns".to_owned(),
            "social_x" => "social_x appearance style look followers following count compact badge brand stripe columns".to_owned(),
            "quicknotes" => "quicknotes appearance style look notes title count badge stripe tint capsule".to_owned(),
            "stickynotes" => "stickynotes appearance style look sticky notes title count badge stripe tint capsule".to_owned(),
            "todo" => "todo appearance style look tasks remaining count badge stripe tint capsule".to_owned(),
            "filedrop" => "filedrop appearance style look files shelf types count badge stripe tint capsule".to_owned(),
            "clipboardhistory" => "clipboardhistory appearance style look clipboard copy clips kind count badge stripe icon".to_owned(),
            "email" => "email appearance style look mail inbox unread count badge stripe tint capsule".to_owned(),
            id if id.starts_with("custom:") => {
                format!("{id} appearance style look compact ring capsule stripe icon")
            }
            "powermode" => {
                "power mode plan efficiency balanced performance battery plugged ac dc gauge"
                    .to_owned()
            }
            other => other.to_owned(),
        };
        entries.push(SettingsSearchEntry {
            page: SettingsPage::Widgets,
            title: widget.name.clone(),
            section: widget.category_label.clone(),
            keywords,
            widget_filter: Some(widget.category.clone()),
            expand_widget: None,
            row_id: format!("widget-{}", widget.id),
        });
    }

    entries
}

/// Match every whitespace-separated term against the entry's title, section, page and
/// extra keywords. Matching is locale-tolerant so Turkish `ı`/`İ` also match plain `i`.
pub fn search<'a>(entries: &'a [SettingsSearchEntry], query: &str) -> Vec<&'a SettingsSearchEntry> {
    search_entries(entries, query, false)
}

pub fn search_widgets<'a>(
    entries: &'a [SettingsSearchEntry],
    query: &str,
) -> Vec<&'a SettingsSearchEntry> {
    search_entries(entries, query, true)
}

fn search_entries<'a>(
    entries: &'a [SettingsSearchEntry],
    query: &str,
    widgets_only: bool,
) -> Vec<&'a SettingsSearchEntry> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(normalize)
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }

    let mut haystack = String::with_capacity(128);
    let mut expanded = String::new();
    let translations = keywords::Translations::new(loc::language());
    let mut results = Vec::new();
    for entry in entries {
        if widgets_only && entry.page != SettingsPage::Widgets {
            continue;
        }
        haystack.clear();
        normalize_into(&entry.title, &mut haystack);
        haystack.push(' ');
        normalize_into(&entry.section, &mut haystack);
        haystack.push(' ');
        if !widgets_only {
            normalize_into(&entry.page.title(), &mut haystack);
        } else if let Some(id) = entry.row_id.strip_prefix("widget-") {
            normalize_into(id, &mut haystack);
        }
        haystack.push(' ');
        normalize_into(&entry.keywords, &mut haystack);
        // Localized synonyms for the frequent English keyword terms, so a
        // query in the active language also matches synonym-only terms.
        expanded.clear();
        translations.append(&entry.keywords, &mut expanded);
        if !expanded.is_empty() {
            haystack.push(' ');
            normalize_into(&expanded, &mut haystack);
        }
        if terms.iter().all(|term| haystack.contains(term.as_str())) {
            results.push(entry);
            if !widgets_only && results.len() >= 80 {
                break;
            }
        }
    }
    results
}

fn normalize_into(value: &str, out: &mut String) {
    if value.is_ascii() {
        let start = out.len();
        out.push_str(value);
        out[start..].make_ascii_lowercase();
        return;
    }
    for ch in value.chars() {
        match ch {
            'ı' | 'İ' | 'I' => out.push('i'),
            '\u{0307}' => {}
            c if c.is_ascii() => out.push(c.to_ascii_lowercase()),
            c => {
                for lc in c.to_lowercase() {
                    if lc == 'ı' {
                        out.push('i');
                    } else if lc != '\u{0307}' {
                        out.push(lc);
                    }
                }
            }
        }
    }
}

fn normalize(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    normalize_into(value, &mut out);
    out
}

#[cfg(test)]
mod tests;
