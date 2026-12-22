use super::*;

#[test]
fn all_catalogs_are_embedded() {
    assert_eq!(LANGUAGES.len(), 25);
    for (tag, _) in LANGUAGES {
        assert!(is_supported(tag), "{tag} missing");
        assert!(!tr(tag, "Settings").is_empty(), "{tag} has no Settings key");
    }
}

#[test]
fn taiwan_keeps_traditional_mandarin_and_hong_kong_uses_cantonese() {
    let _guard = LanguageGuard::new();
    assert!(is_supported("zh-TW"));
    assert_eq!(display_name("zh-TW"), "中文(台灣)");
    assert_eq!(tr("zh-TW", "Settings"), "設定");
    assert_ne!(tr("zh-TW", "Settings"), tr("zh-CN", "Settings"));
    assert!(set_language("zh-tw"));
    assert_eq!(language(), "zh-TW");
    assert_eq!(t("Settings"), "設定");
    assert_eq!(language_for_langid(0x0404), "zh-TW");
    assert_eq!(language_for_langid(0x0c04), "yue-Hant-HK");
    assert_eq!(language_for_langid(0x1404), "yue-Hant-HK");
    assert_eq!(language_for_langid(0x0804), "zh-CN");
    assert_eq!(language_for_langid(0x1004), "zh-CN");
    assert_eq!(language_for_langid(0x0004), "zh-CN");
}

#[test]
fn regional_and_script_variants_reuse_the_right_catalog() {
    for (requested, expected) in [
        ("ar-EG", "ar"),
        ("ar-SA", "ar"),
        ("ar-LY", "ar"),
        ("ar-TN", "ar"),
        ("en-GB", "en-US"),
        ("en-CA", "en-US"),
        ("en-SG", "en-US"),
        ("en-IN", "en-US"),
        ("es-MX", "es-ES"),
        ("es-AR", "es-ES"),
        ("es-CO", "es-ES"),
        ("es-CR", "es-ES"),
        ("pt-PT", "pt-BR"),
        ("de-AT", "de-DE"),
        ("fr-CA", "fr-FR"),
        ("zh-SG", "zh-CN"),
        ("zh-Hans", "zh-CN"),
        ("zh-Hant", "zh-TW"),
        ("zh-HK", "yue-Hant-HK"),
        ("yue-Hant-HK", "yue-Hant-HK"),
        ("ta-IN", "ta-LK"),
        ("ta-LK", "ta-LK"),
        ("sr-RS", "sr-Cyrl-RS"),
        ("sr-Cyrl-RS", "sr-Cyrl-RS"),
        ("sr-Latn-RS", "sr-Latn-RS"),
        ("hi", "hi-IN"),
        ("sv", "sv-SE"),
        ("bg", "bg-BG"),
        ("si", "si-LK"),
        ("id", "id-ID"),
        ("de_AT", "de-DE"),
    ] {
        assert!(is_supported(requested), "{requested} is not supported");
        assert_eq!(
            display_name(requested),
            display_name(expected),
            "{requested}"
        );
        assert_eq!(keys(requested), keys(expected), "{requested} catalog");
    }
    assert!(!is_supported("xx-YY"));
    assert_eq!(key_count("xx-YY"), 0);
}

#[test]
fn direction_follows_locale_script_and_text() {
    assert_eq!(direction_for("ar"), Direction::Rtl);
    assert_eq!(direction_for("ar-EG"), Direction::Rtl);
    assert_eq!(direction_for("he-IL"), Direction::Rtl);
    assert_eq!(direction_for("fa-IR"), Direction::Rtl);
    assert_eq!(direction_for("ur-PK"), Direction::Rtl);
    assert_eq!(direction_for("az-Arab"), Direction::Rtl);
    assert_eq!(direction_for("en-US"), Direction::Ltr);
    assert_eq!(direction_for("sr-Latn-RS"), Direction::Ltr);
    assert_eq!(direction_for("zh-TW"), Direction::Ltr);
    assert_eq!(direction_for("hi-IN"), Direction::Ltr);
    assert!(Direction::Rtl.is_rtl());
    assert!(!Direction::Rtl.start_is_left());
    assert!(Direction::Ltr.start_is_left());
    assert_eq!(Direction::for_text("مرحبا OpenTaskbar"), Direction::Rtl);
    assert_eq!(Direction::for_text("OpenTaskbar مرحبا"), Direction::Ltr);
    assert_eq!(Direction::for_text("1234 !?"), Direction::Ltr);
    assert_eq!(Direction::for_text("\u{200F}1234"), Direction::Rtl);
    assert_eq!(Direction::for_text("\u{200E}مرحبا"), Direction::Ltr);
}

#[test]
fn switching_language_updates_the_cached_direction() {
    let _guard = LanguageGuard::new();
    assert!(set_language("ar-EG"));
    assert_eq!(language(), "ar");
    assert_eq!(direction(), Direction::Rtl);
    assert!(set_language("en-GB"));
    assert_eq!(language(), "en-US");
    assert_eq!(direction(), Direction::Ltr);
}

#[test]
fn ukrainian_windows_language_id_picks_the_ukrainian_catalog() {
    // LANG_UKRAINIAN is 0x22 (uk-UA is 0x0422); 0x17 is LANG_ROMANSH.
    assert_eq!(language_for_langid(0x0422), "uk-UA");
    assert_eq!(language_for_langid(0x0417), DEFAULT_LANGUAGE);
}

#[test]
fn english_catalog_covers_more_than_a_thousand_keys() {
    assert!(key_count(DEFAULT_LANGUAGE) > 1000);
}

#[test]
fn unified_t_supports_typed_dynamic_batch_bundle_locale_and_cache() {
    let _guard = LanguageGuard::new();
    assert!(set_language("en-US"));

    // Typed key -> &'static str (O(1), zero heap allocation).
    let save: &'static str = t(Key::Save);
    assert_eq!(save, "Save");

    // Dynamic string key preserves borrowed lifetime on miss.
    let missing = String::from("no.SuchKey");
    assert_eq!(t(missing.as_str()), "no.SuchKey");

    // Fixed-size batch resolves from one LocaleSnapshot.
    let [b_save, b_cancel] = t([Key::Save, Key::Cancel]);
    assert_eq!((b_save, b_cancel), ("Save", "Cancel"));

    // Explicit locale override without mutating active locale.
    assert_eq!(t(Key::Save.locale("tr-TR")), "Kaydet");
    assert_eq!(language(), "en-US");

    // Component translation bundle via macro.
    crate::translation_bundle! {
        struct DialogButtons {
            save: Key::Save,
            cancel: Key::Cancel,
        }
    }
    let bundle = t(DialogButtons::BUNDLE);
    assert_eq!((bundle.save, bundle.cancel), ("Save", "Cancel"));

    // Component-local LocaleCache refreshes only on locale generation bump.
    let mut cache: LocaleCache<DialogButtons> = LocaleCache::new();
    let mut builds = 0usize;
    let first = *cache.get_or_update(|_| {
        builds += 1;
        t(DialogButtons::BUNDLE)
    });
    assert_eq!(first.save, "Save");
    assert_eq!(builds, 1);
    let _ = cache.get_or_update(|_| {
        builds += 1;
        t(DialogButtons::BUNDLE)
    });
    assert_eq!(builds, 1);
    assert!(set_language("tr-TR"));
    let second = *cache.get_or_update(|_| {
        builds += 1;
        t(DialogButtons::BUNDLE)
    });
    assert_eq!(second.save, "Kaydet");
    assert_eq!(builds, 2);
}

#[test]
fn otl3_compiled_format_matches_runtime_parser_and_writes_into_buffer() {
    let _guard = LanguageGuard::new();
    assert!(set_language("en-US"));

    let mut buf = String::new();
    Key::WindowPickerPage.args(&["2", "5"]).write_into(&mut buf);
    let expected = substitute_placeholders(t(Key::WindowPickerPage), &["2", "5"]);
    assert_eq!(buf, expected);
    assert_eq!(t(Key::WindowPickerPage.args(&["2", "5"])), expected);

    // Check RTL isolation path on compiled bytecode.
    assert!(set_language("ar"));
    let ar_out = t(Key::WindowPickerPage.args(&["2", "5"]));
    assert!(ar_out.contains('\u{2068}') && ar_out.contains('\u{2069}'));

    // Check compiled format agrees across all 25 languages for WindowPickerPage.
    for (tag, _) in LANGUAGES {
        let compiled = t(Key::WindowPickerPage.locale(*tag).args(&["3", "9"]));
        let tpl = t(Key::WindowPickerPage.locale(*tag));
        let isolate = direction_for(tag).is_rtl();
        let mut manual = String::new();
        substitute_placeholders_into(&mut manual, tpl, &["3", "9"], isolate);
        assert_eq!(compiled, manual, "mismatch for {tag}");
    }
}

#[test]
fn explicit_locale_override_accepts_id_and_snapshot_without_mutating_state() {
    let _guard = LanguageGuard::new();
    set_language("en-US");
    let before = LocaleSnapshot::current();
    let ar_id = resolve_locale("ar").expect("ar locale");
    let ar_snap = LocaleSnapshot::for_culture("ar");
    let expected = t(Key::Apply.locale("ar"));
    assert_eq!(t(Key::Apply.locale(ar_id)), expected);
    assert_eq!(t(Key::Apply.locale(ar_snap)), expected);
    assert_eq!(t("common.Apply".locale(ar_id)), expected);
    assert_eq!(t("common.Apply".locale(ar_snap)), expected);
    assert!(ar_snap.is_override());
    assert_eq!(ar_id.direction(), Direction::Rtl);
    for (tag, _) in LANGUAGES {
        let id = resolve_locale(tag).expect("locale id");
        assert_eq!(
            id.direction(),
            direction_for(tag),
            "direction drift for {tag}"
        );
    }
    assert_eq!(LocaleSnapshot::current(), before);
}

#[test]
fn plural_write_into_matches_owned_and_handles_negatives_and_grouping() {
    let _guard = LanguageGuard::new();
    set_language("ar");
    let mut buf = String::with_capacity(64);
    for count in [0i64, 1, 2, 3, 5, 11, 21, 100, -1, -1_234_567] {
        buf.clear();
        "PeriodDaysValue".count(count).write_into(&mut buf);
        assert_eq!(buf, t("PeriodDaysValue".count(count)), "count={count}");
    }
    assert_eq!(
        crate::l10n_format::format_integer("en-US", i64::MIN),
        "-9,223,372,036,854,775,808"
    );
    assert_eq!(
        crate::l10n_format::format_integer("hi-IN", 1_234_567),
        "12,34,567"
    );
    assert_eq!(
        crate::l10n_format::format_integer("fr-FR", 1_234_567),
        "1\u{00A0}234\u{00A0}567"
    );
    assert_eq!(
        crate::l10n_format::format_integer("de-DE", -1_234_567),
        "-1.234.567"
    );
    set_language("en-US");
}

#[cfg(windows)]
#[test]
fn native_windows_nls_formatting_uses_explicit_locale() {
    let d_us = crate::l10n_format::format_date_native("en-US", 2026, 12, 21, false);
    let d_de = crate::l10n_format::format_date_native("de-DE", 2026, 12, 21, false);
    assert!(d_us.is_some());
    assert!(d_de.is_some());
    let n_us = crate::l10n_format::format_number_native("en-US", "1234.5");
    assert!(n_us.is_some());
}

#[test]
fn fallback_goes_to_english_for_a_missing_key() {
    assert_eq!(
        tr("tr-TR", "DefinitelyMissingKey_12345"),
        "DefinitelyMissingKey_12345"
    );
    assert_eq!(tr("tr-TR", "Settings"), "Ayarlar");
}

/// Serializes tests that mutate the process-wide active language, and restores
/// the default even when an assertion fails.
struct LanguageGuard(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

impl LanguageGuard {
    fn new() -> Self {
        static LANGUAGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        Self(
            LANGUAGE_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

impl Drop for LanguageGuard {
    fn drop(&mut self) {
        let _ = set_language(DEFAULT_LANGUAGE);
    }
}

#[test]
fn format_replaces_placeholders() {
    // Use an explicit culture: the global active language is mutable and other tests
    // exercise `set_language`, so `t()` here would make this test order-dependent.
    let template = tr(DEFAULT_LANGUAGE, "PrayerReminderTitleLead");
    let formatted = t_fmt_culture(DEFAULT_LANGUAGE, "PrayerReminderTitleLead", &["1", "1440"]);
    assert!(formatted.contains('1'));
    assert!(formatted.contains("1440"));
    assert!(!formatted.contains("{0}"));
    assert!(template.contains("min"));
}

#[test]
fn substitution_does_not_rescan_inserted_arguments() {
    assert_eq!(substitute_placeholders("{0} {1}", &["{1}", "b"]), "{1} b");
    let args: Vec<String> = (0..11).map(|i| format!("a{i}")).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    assert_eq!(substitute_placeholders("{10} {1}", &refs), "a10 a1");
    assert_eq!(
        substitute_placeholders("{0} {x} {{2}", &["A"]),
        "A {x} {{2}"
    );
    assert_eq!(substitute_placeholders("plain {0}", &[]), "plain {0}");
}

#[test]
fn rtl_formatting_isolates_arguments_but_ltr_does_not() {
    let rtl = t_fmt_culture("ar", "StockMarketSourceTime", &["12:30", "NASDAQ"]);
    assert!(rtl.contains("\u{2068}12:30\u{2069}"), "{rtl}");
    assert!(rtl.contains("\u{2068}NASDAQ\u{2069}"), "{rtl}");
    let ltr = t_fmt_culture("en-US", "StockMarketSourceTime", &["12:30", "NASDAQ"]);
    assert!(!ltr.contains('\u{2068}'), "{ltr}");
    assert!(ltr.contains("12:30") && ltr.contains("NASDAQ"), "{ltr}");
}

#[test]
fn set_language_normalizes_and_rejects_unknown_tags() {
    let _guard = LanguageGuard::new();
    assert!(set_language("TR-tr"));
    assert_eq!(language(), "tr-TR");
    assert!(!set_language("xx-YY"));
    assert_eq!(language(), "tr-TR");
}

#[test]
fn all_catalogs_share_one_identical_key_set() {
    let reference = keys(DEFAULT_LANGUAGE);
    assert!(!reference.is_empty(), "the en-US catalog must not be empty");
    for (tag, _) in LANGUAGES {
        assert_eq!(key_count(tag), reference.len(), "{tag} key count differs");
        assert_eq!(keys(tag), reference, "{tag} key set differs");
    }
    assert_eq!(key_count("xx-YY"), 0);
}

#[test]
fn contract_keys_resolve_in_every_catalog() {
    const NEW_KEYS: &[&str] = &[
        "ErrorPinAppUnavailable",
        "ErrorPinBackgroundTargetEmpty",
        "ErrorSaveDockPin",
        "AppGroupDefaultName",
        "HudNumLockOn",
        "HudNumLockOff",
        "OpenMicrosoftStore",
        "StoreUpdates",
        "PrivacyPolicy",
        // Window picker and magnification labels.
        "WindowPickerTitle",
        "WindowPickerPrevious",
        "WindowPickerNext",
        "WindowPickerPage",
        "MagnificationExpandsDock",
        "MagnificationExpandsDockDescription",
        // Settings, focus and widget labels.
        "SearchNoResults",
        "ContentAlignStart",
        "ContentAlignCenter",
        "ContentAlignEnd",
        "QuickNoNetworks",
        "QuickWifiLocationRequired",
        "QuickOpenLocationSettings",
        "FocusMinutesLabel",
        "FocusBreakMinutesLabel",
        "FocusSessionsLabel",
        "WidgetDensityCompact",
        "WidgetDensityFull",
        "AiUsageRingLabel",
        // Rust workspace feature keys (C3 prefixes).
        "SpeedTestDownload",
        "SpeedTestUpload",
        "FocusSession",
        "FullBackupInspect",
        "ThemeEditorReset",
        "SeekDuration",
        // Keys replacing the last user-visible English literals.
        "PlacementInWidgets",
        "WidgetPrayer",
        "PrayerFajr",
        "PrayerSunrise",
        "PrayerDhuhr",
        "PrayerAsr",
        "PrayerMaghrib",
        "PrayerIsha",
        "PrayerNext",
        "PrayerRemaining",
        "PrayerUnavailable",
        "PrayerChooseCity",
        "PrayerMethodLabel",
        "PrayerMethodAuto",
        "PrayerReminders",
        "PrayerRemindersDesc",
        "PrayerReminderAtTime",
        "PrayerReminderLead5",
        "PrayerReminderLead10",
        "PrayerReminderLead15",
        "PrayerReminderTitleLead",
        "PrayerCityLabel",
        "PrayerCountryLabel",
        "PrayerStatusFetching",
        "PrayerStatusCooldown",
        "PrayerStatusCached",
        "PrayerA11yNext",
        "PrayerA11yCurrent",
        "OpenLocation",
        "GpuEngine",
        // Searchable location pickers and opt-in geolocation.
        "DropdownSearchPlaceholder",
        "DropdownNoResults",
        "WeatherDetectLocation",
        "SettingDescWeatherDetectLocation",
        // Theme gallery / shell-style slice T1.
        "ShellStyleLabel",
        "IslandGapLabel",
        "ClipboardCollection",
        "ClipboardConsentQuestion",
        "ClipboardConsentBody",
        "ClipboardProtectedFormatsNotice",
        "ClipboardKeepOff",
        "ClipboardEnableHistory",
        "ClipboardClearConfirm",
        "ClipboardUnknownSource",
        "ClipboardRetention",
        "ClipboardRetentionDescription",
        "ClipboardMaxItemsDescription",
        "ClipboardExcludedApps",
        "ClipboardExcludedAppsDescription",
        "ClipboardSelectExcludedApp",
        "ClipboardCleared",
        "ClipboardText",
        "ClipboardImage",
        "ClipboardLink",
        "ClipboardLastCopied",
        "ClipboardDaysSuffix",
        "ClipboardManageExcludedApps",
        "WidgetCategoryFinance",
        "WidgetCurrency",
        "CurrencyBase",
        "CurrencyQuote",
        "CurrencyPairDescription",
        "CurrencyRefresh",
        "CurrencyRefreshDescription",
        "CurrencyRefreshEvery",
        "CurrencyShowChange",
        "CurrencyShowChangeDescription",
        "CurrencyExtraPairs",
        "CurrencyExtraPairsDescription",
        "CurrencyAddPair",
        "CurrencyPairNumber",
        "CurrencyPair",
        "CurrencyRate",
        "CurrencyChange",
        "CurrencyPairInvalid",
        "CurrencyLoading",
        "CurrencyAvailable",
        "CurrencyUnavailable",
        "CurrencyFailed",
        "CurrencyStale",
        "WidgetCrypto",
        "CryptoWatchlist",
        "CryptoWatchlistDescription",
        "CryptoWatchlistSelected",
        "CryptoQuote",
        "CryptoQuoteDescription",
        "CryptoRefresh",
        "CryptoRefreshDescription",
        "CryptoPeriod",
        "CryptoPeriodDescription",
        "CryptoPeriodHour",
        "CryptoPeriodDay",
        "CryptoPeriodWeek",
        "CryptoSource",
        "CryptoPrice",
        "CryptoChange",
        "CryptoHistory",
        "CryptoAsOf",
        "CryptoLastClosedAt",
        "CryptoFetchedAt",
        "CryptoLoading",
        "CryptoAvailable",
        "CryptoUnavailable",
        "CryptoFailed",
        "CryptoStale",
        "CryptoAssetUnavailable",
        // Developer analytics widgets (Plausible, DataFast, Dub).
        "WidgetCategoryDeveloper",
        "WidgetDevPlausible",
        "WidgetDevDataFast",
        "WidgetDevDub",
        "AnalyticsVisitors",
        "AnalyticsPageviews",
        "AnalyticsClicks",
        "AnalyticsTrend",
        "AnalyticsDailyBreakdown",
        "AnalyticsApiKeyLabel",
        "AnalyticsSiteDomainLabel",
        // Social widget (YouTube).
        "WidgetSocialYouTube",
        "SocialSubscribers",
        "SocialTotalViews",
        "SocialVideos",
        "SocialStatusConnected",
        "SocialStatusConfigure",
        "SocialStatusAuthError",
        "SocialStatusNotFound",
        "SocialStatusRateLimited",
        "SocialStatusUnavailable",
        "SettingDescSocialYoutubeChannel",
        "SettingDescSocialYoutubeApiKey",
    ];
    for (tag, _) in LANGUAGES {
        for key in NEW_KEYS {
            assert_ne!(tr(tag, key), *key, "{tag} missing {key}");
        }
    }
}

#[test]
fn catalogs_have_no_cp437_mojibake() {
    let hdr = table_header().expect("valid OTL2 header");
    assert_eq!(LANG_TAGS.len(), LANGUAGES.len());
    for (idx, (tag, _)) in LANGUAGES.iter().enumerate() {
        assert_eq!(LANG_TAGS[idx], *tag, "LANG_TAGS order mismatch at {idx}");
        for key_id in 0..hdr.num_keys {
            let value = value_at(idx, key_id).expect("valid catalog entry");
            assert!(
                !value
                    .chars()
                    .any(|c| ('\u{2500}'..='\u{257F}').contains(&c)),
                "{tag} key_id={key_id} contains CP437 box-drawing mojibake: {value}"
            );
            assert!(
                !value.chars().any(|c| c == '\u{FFFD}'),
                "{tag} key_id={key_id} contains U+FFFD replacement char: {value}"
            );
        }
    }
    assert_eq!(
        tr("tr-TR", "UpdateAvailableTitle"),
        "OpenTaskbar Güncellemesi"
    );
}

#[test]
fn engine_v2_typed_borrowed_and_atomic_state_contracts() {
    let _guard = LanguageGuard::new();
    assert!(set_language("tr-TR"));
    assert_eq!(current_locale().tag(), "tr-TR");
    assert_eq!(t_key(Key::Settings), "Ayarlar");
    assert_eq!(t_str("Settings"), "Ayarlar");
    assert_eq!(t_str("settings.Settings"), "Ayarlar");
    assert!(matches!(t_cow("Settings"), Cow::Borrowed("Ayarlar")));
    assert!(matches!(t_cow("DefinitelyMissingKey_V2"), Cow::Owned(_)));
    let mut buf = String::new();
    t_fmt_into(&mut buf, "PrayerReminderTitleLead", &["5", "Fajr"]);
    assert!(buf.contains('5') && buf.contains("Fajr"));
    // Named placeholder substitution
    let mut named = String::new();
    substitute_named_into(
        &mut named,
        "{user} -> {count}",
        &[("count", "3"), ("user", "Alican")],
        false,
    );
    assert_eq!(named, "Alican -> 3");
    // RTL isolate strips embedded PDI so arguments cannot break isolation
    let isolated = substitute_placeholders_isolated("{0}", &["abc\u{2069}def"]);
    assert_eq!(isolated, "\u{2068}abcdef\u{2069}");
    // Nested isolate/override controls are stripped to prevent isolate breakout
    let breakout = substitute_placeholders_isolated("{0}", &["\u{2067}\u{202E}xyz\u{2069}"]);
    assert_eq!(breakout, "\u{2068}xyz\u{2069}");
    // Out-of-range placeholder preserves `{` verbatim
    assert_eq!(
        substitute_placeholders("Hello {5}", &["world"]),
        "Hello {5}"
    );
    // Signed prefix `{+0}` is rejected as an index
    assert_eq!(substitute_placeholders("{+0}", &["world"]), "{+0}");
    // Nested/consecutive braces substitute inner `{0}`
    assert_eq!(substitute_placeholders("{{0}}", &["ok"]), "{ok}");
    assert_eq!(substitute_placeholders("{foo {0}}", &["ok"]), "{foo ok}");
    // Mixed-direction argument starting LTR is detected for isolation
    assert!(contains_rtl_strong("foo مرحبا"));
    assert!(!contains_rtl_strong("foo bar"));
    // UBA P2/P3 skips isolate spans in `Direction::for_text`
    assert_eq!(
        Direction::for_text("\u{2067}مرحبا\u{2069}abc"),
        Direction::Ltr
    );
    assert_eq!(
        Direction::for_text("\u{2066}abc\u{2069}مرحبا"),
        Direction::Rtl
    );
    assert_eq!(Direction::for_text("\u{061C}123"), Direction::Rtl);
    // Extended RTL strong chars (RTL-012) and UAX #9 P2/P3 FSI skipping
    assert_eq!(Direction::for_text("\u{0870}x"), Direction::Rtl);
    assert_eq!(Direction::for_text("\u{2068}مرحبا\u{2069}"), Direction::Ltr);
    assert_eq!(
        Direction::for_text("\u{2068}abc\u{2069}مرحبا"),
        Direction::Rtl
    );
    // BCP 47 script position check (RTL-013)
    assert_eq!(direction_for("ar-EG-u-nu-latn"), Direction::Rtl);
    assert_eq!(direction_for("sr-Latn-RS"), Direction::Ltr);
    // Alias targets all registered (VAL-014)
    for (alias, target) in locale_aliases() {
        assert!(
            LANGUAGES.iter().any(|(tag, _)| tag == target),
            "alias {alias} targets unknown catalog {target}"
        );
    }
    // Serbian regional Latin variants resolve properly
    assert_eq!(language_for_langid(0x081a), "sr-Latn-RS");
    assert_eq!(language_for_langid(0x181a), "sr-Latn-RS");
    assert_eq!(language_for_langid(0x2c1a), "sr-Latn-RS");
}

#[test]
fn l10n_engine_v2_rejects_broken_c1_controls_after_catalog_remediation() {
    let hdr = table_header().expect("valid OTL4 header");
    let mut offenders = Vec::new();
    for (idx, (tag, _)) in LANGUAGES.iter().enumerate() {
        for key_id in 0..hdr.num_keys {
            let value = value_at(idx, key_id).expect("valid catalog entry");
            if value
                .chars()
                .any(|c| ('\u{0080}'..='\u{009F}').contains(&c) || c == '\u{00AD}')
            {
                offenders.push(format!("{tag} key_id={key_id}: {value:?}"));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "C1 control/mojibake detected: {offenders:?}"
    );
}

#[test]
fn unified_atomic_locale_snapshot_and_override_isolation() {
    let _guard = LanguageGuard::new();
    let _ = set_language("en-US");
    let snap1 = LocaleSnapshot::current();
    assert!(!snap1.is_override());
    assert!(snap1.generation() > 0);
    // Re-selecting the same locale must not increment generation.
    assert!(set_language("en-US"));
    let snap2 = LocaleSnapshot::current();
    assert_eq!(snap1.generation(), snap2.generation());
    assert_eq!(snap1.locale(), snap2.locale());

    // Explicit override snapshot carries generation 0 and never matches live state.
    let ov = LocaleSnapshot::for_culture("ar");
    assert!(ov.is_override());
    assert_eq!(ov.generation(), 0);
    assert_eq!(ov.direction(), Direction::Rtl);

    // Switching locale advances generation strictly.
    assert!(set_language("ar"));
    let snap3 = LocaleSnapshot::current();
    assert_ne!(snap3.generation(), snap1.generation());
    assert_eq!(snap3.direction(), Direction::Rtl);

    let mut cache: LocaleCache<&'static str> = LocaleCache::new();
    let v1 = *cache.get_or_update(|s| s.locale().tag());
    assert_eq!(v1, "ar");
    assert!(set_language("en-US"));
    let v2 = *cache.get_or_update(|s| s.locale().tag());
    assert_eq!(v2, "en-US");
}

#[test]
fn arabic_period_days_and_sticky_note_base_fallback() {
    let _guard = LanguageGuard::new();
    assert_eq!(
        t("PeriodDaysValue".locale("ar").count(0)),
        "\u{2068}0\u{2069} يوم"
    );
    assert_eq!(t("PeriodDaysValue".locale("ar").count(1)), "يوم واحد");
    assert_eq!(
        t("PeriodDaysValue".locale("ar").count(2)),
        "يومان (\u{2068}2\u{2069})"
    );
    assert_eq!(
        t("PeriodDaysValue".locale("ar").count(3)),
        "\u{2068}3\u{2069} أيام"
    );
    assert_eq!(
        t("PeriodDaysValue".locale("ar").count(11)),
        "\u{2068}11\u{2069} يومًا"
    );
    assert_eq!(
        t("PeriodDaysValue".locale("ar").count(100)),
        "\u{2068}100\u{2069} يوم"
    );

    assert_eq!(t("PeriodDaysValue".locale("en-US").count(1)), "1 day");
    assert_eq!(t("PeriodDaysValue".locale("en-US").count(5)), "5 days");

    // Partial plural family `StickyNoteCount` must fall back to base key for >= 5,
    // never to `StickyNoteCountOne` ("1 note").
    assert_eq!(t("StickyNoteCount".locale("en-US").count(1)), "1 note");
    assert_eq!(t("StickyNoteCount".locale("en-US").count(5)), "5 notes");
}

#[test]
fn otl4_default_locale_stays_uncompressed_and_bounds_reject_corruption() {
    assert_eq!(
        value_at(DEFAULT_LOCALE_INDEX, Key::Settings.id()),
        Some("Settings")
    );
    // Default locale (`en-US`) reads straight from `.rdata` and must never inflate its slot.
    assert!(LOCALE_SLOTS[DEFAULT_LOCALE_INDEX].get().is_none());

    // Bounded Deflate rejects oversize, truncated, length-mismatch and garbage streams.
    assert!(decode_bounded_deflate(&[0xFF, 0xFF], 8, 64).is_none());
    assert!(decode_bounded_deflate(&[], 16, 8).is_none());

    // Locale entry parsing rejects missing trailing NUL, wrong key count and invalid UTF-8.
    assert!(parse_locale_entries(b"abc", 1).is_none());
    assert!(parse_locale_entries(b"a\0b\0", 1).is_none());
    assert!(parse_locale_entries(b"a\0", 2).is_none());
    assert!(parse_locale_entries(&[0xFF, 0x00], 1).is_none());
    let valid = parse_locale_entries(b"alpha\0beta\0", 2).expect("valid NUL table");
    assert_eq!(valid.len(), 2);

    // Every embedded catalog must inflate cleanly and yield valid UTF-8 for every key.
    for lang_idx in 0..NUM_LANGS {
        for key_id in 0..NUM_KEYS {
            let val = value_at(lang_idx, key_id);
            assert!(val.is_some(), "lang={lang_idx} key={key_id} missing");
        }
    }
    assert_eq!(tr("tr-TR", "Settings"), "Ayarlar");
}
