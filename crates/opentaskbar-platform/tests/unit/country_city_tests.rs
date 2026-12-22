use super::*;

#[test]
fn city_cache_is_in_the_shared_appdata_folder() {
    assert_eq!(cache_dir(), opentaskbar_core::paths::shared_app_data_dir());
    assert_eq!(cache_file().file_name().unwrap(), "country-city-cache.json");
    assert_eq!(cache_file().parent(), Some(cache_dir().as_path()));
    // There is no "." fallback: LOCALAPPDATA missing still resolves to the
    // central paths contract instead of littering the working directory.
    assert_ne!(cache_dir(), PathBuf::from("."));
}

#[test]
fn catalogue_has_all_countries_and_81_provinces() {
    assert!(COUNTRIES.len() >= 240, "full ISO catalogue must be bundled");
    assert_eq!(
        COUNTRIES.len(),
        COUNTRIES
            .iter()
            .map(|(c, _)| *c)
            .collect::<HashSet<_>>()
            .len()
    );
    for code in ["TR", "US", "DE", "SG", "ZA", "NZ", "AR", "ID"] {
        assert!(COUNTRIES.iter().any(|(c, _)| *c == code), "missing {code}");
    }
    assert_eq!(country_code_for("Singapore").as_deref(), Some("SG"));
    assert_eq!(country_code_for("ZA").as_deref(), Some("ZA"));
    assert_eq!(country_code_for("Türkiye").as_deref(), Some("TR"));
    assert_eq!(country_code_for("turkiye").as_deref(), Some("TR"));
    assert_eq!(country_code_for("Åland Islands").as_deref(), Some("AX"));
    assert_eq!(country_code_for("aland islands").as_deref(), Some("AX"));
    assert_eq!(TURKEY_CITIES.len(), 81);
    assert_eq!(cities("TR").len(), 81);
    assert_eq!(cities("turkiye").len(), 81);
    assert!(!cities("DE").iter().any(|city| city == "Capital City"));
    assert!(cities("VN").contains(&"Hanoi".to_owned()));
    assert!(cities("Thailand").contains(&"Bangkok".to_owned()));
    assert_eq!(find_cached_country_for_city("Da Nang"), Some("VN"));
    assert_eq!(find_cached_country_for_city("phuket"), Some("TH"));
}

#[test]
fn reverse_city_lookup() {
    assert_eq!(find_cached_country_for_city("İstanbul"), Some("TR"));
    assert_eq!(find_cached_country_for_city("Istanbul"), Some("TR"));
    assert_eq!(find_cached_country_for_city("  ankara  "), Some("TR"));
    assert_eq!(find_cached_country_for_city("İzmir"), Some("TR"));
    assert_eq!(find_cached_country_for_city("izmir"), Some("TR"));
    assert_eq!(find_cached_country_for_city("IZMIR"), Some("TR"));
    assert_eq!(find_cached_country_for_city("Atlantis"), None);
}

#[test]
fn countriesnow_payload_parser() {
    let payload = r#"{"data":["Izmir","Ankara","Izmir","","Antalya"]}"#;
    let parsed = parse_cities_payload(payload);
    assert_eq!(parsed, vec!["Ankara", "Antalya", "Izmir"]);
    assert_eq!(
        parse_cities_payload("not json"),
        [] as [std::string::String; 0]
    );
}

#[test]
fn countriesnow_countries_parser() {
    let payload = r#"{
        "data": [
            {"name": "Korea, Republic of", "Iso2": "KR", "Iso3": "KOR"},
            {"name": "Türkiye", "Iso2": "TR", "Iso3": "TUR"},
            {"name": "Singapore", "Iso2": "SG"},
            {"name": "Singapore", "code": "SG"},
            {"name": "Unknown", "Iso2": "XXX"},
            {"name": "", "Iso2": "NO"}
        ]
    }"#;
    let parsed = parse_countries_payload(payload);
    // Known codes keep the catalogue spelling; unknown ones keep the API name.
    assert!(parsed.contains(&("KR".to_owned(), "South Korea".to_owned())));
    assert!(parsed.contains(&("TR".to_owned(), "Turkey".to_owned())));
    assert!(parsed.contains(&("SG".to_owned(), "Singapore".to_owned())));
    assert_eq!(
        parsed.len(),
        3,
        "duplicates and invalid codes must be dropped"
    );
    assert_eq!(
        parse_countries_payload("not json"),
        [] as [(std::string::String, std::string::String); 0]
    );
    assert!(countries().len() >= 240);
}

#[test]
fn api_turkish_city_names_are_canonicalised() {
    assert_eq!(canonical_turkish_city("Istanbul"), Some("İstanbul"));
    assert_eq!(canonical_turkish_city("Diyarbakir"), Some("Diyarbakır"));
    assert_eq!(canonical_turkish_city("Adiyaman"), Some("Adıyaman"));
    assert_eq!(canonical_turkish_city("İzmir"), Some("İzmir"));
    assert_eq!(canonical_turkish_city("izmir"), Some("İzmir"));
    assert_eq!(canonical_turkish_city("IZMIR"), Some("İzmir"));
    assert!(canonical_turkish_city("Atlantis").is_none());
}

#[test]
fn geolocation_prefers_civic_address_and_resolves_catalog_hints() {
    let sample = GeolocationSample {
        city: "İstanbul".to_owned(),
        country: "TR".to_owned(),
        latitude: 41.008,
        longitude: 28.978,
    };
    assert_eq!(
        sample.resolve_with(|_, _, _| panic!("civic address needs no network lookup")),
        Some(("Turkey".to_owned(), "İstanbul".to_owned()))
    );
    assert_eq!(
        resolve_location("", "Ankara"),
        Some(("Turkey".to_owned(), "Ankara".to_owned()))
    );
    assert_eq!(country_display_name("TR"), "Turkey");
    assert_eq!(country_display_name("Türkiye"), "Turkey");
    assert_eq!(country_display_name("turkiye"), "Turkey");
    // The catalogue keeps its display spelling; folding is comparison-only.
    assert_eq!(country_display_name("aland islands"), "Åland Islands");
    assert_eq!(resolve_location("TR", ""), None);
}

#[test]
fn geolocation_only_reverse_geocodes_valid_coordinates() {
    let mut sample = GeolocationSample {
        city: String::new(),
        country: String::new(),
        latitude: 41.008,
        longitude: 28.978,
    };
    assert_eq!(
        sample.resolve_with(|lat, lon, lang| {
            assert_eq!((lat, lon, lang), (41.008, 28.978, "en"));
            Some(("TR".to_owned(), "İstanbul".to_owned()))
        }),
        Some(("Turkey".to_owned(), "İstanbul".to_owned()))
    );
    for (lat, lon) in [(f64::NAN, 0.0), (90.01, 0.0), (0.0, -180.01)] {
        sample.latitude = lat;
        sample.longitude = lon;
        assert_eq!(
            sample.resolve_with(|_, _, _| panic!("invalid coordinates must stay local")),
            None
        );
    }
}

#[test]
fn weather_helpers() {
    assert_eq!(weather_language("tr-TR"), "tr");
    assert_eq!(weather_language("xx-XX"), "en");
    assert_eq!(clamp_day_count(0), 1);
    assert_eq!(clamp_day_count(99), 7);
    assert_eq!(weather_icon_key(95), "Thunderstorm");
    assert_eq!(weather_icon_key(3), "Cloudy");
    let path = forecast_path(41.0, 29.0, "tr", 3);
    assert!(path.contains("forecast_days=3"));
    assert!(path.contains("language=tr"));
}

#[test]
fn has_full_city_list_distinguishes_complete_offline_turkey_from_partial_fallbacks() {
    assert!(has_full_city_list("TR"));
    assert!(has_full_city_list("Turkey"));
    assert!(!has_full_city_list(""));
    // Uncached fallback/remote countries stay false until the API populates CACHE.
    assert!(!has_full_city_list("ZZ"));
    // Vietnam/Thailand ship only an 8-city fallback offline so the UI upgrades them via API.
    if !CACHE.lock().is_ok_and(|m| m.contains_key("VN")) {
        assert!(!has_full_city_list("VN"));
    }
    if !CACHE.lock().is_ok_and(|m| m.contains_key("TH")) {
        assert!(!has_full_city_list("TH"));
    }
}

#[test]
fn cache_writes_are_atomic_and_leave_no_temp_files() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ot-cc-atomic-{}-{unique}", std::process::id()));
    let path = dir.join("country-city-cache.json");
    write_cache_atomically(&path, b"{\"TR\":[\"Ankara\"]}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{\"TR\":[\"Ankara\"]}"
    );
    // A second write replaces the first in one rename.
    write_cache_atomically(&path, b"{\"TR\":[\"Ankara\"],\"VN\":[\"Hanoi\"]}");
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("Hanoi"), "{saved}");
    let leftovers = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp"))
        .count();
    assert_eq!(leftovers, 0, "temp files must never survive a write");
    let _ = std::fs::remove_dir_all(&dir);
}
