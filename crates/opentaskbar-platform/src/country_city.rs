//! Country/city catalogue and weather helpers (`CountryCityService.cs`, `CountryFlag.cs`,
//! `WeatherService.cs` parity).
//!
//! - `countries()` / `cities(country)`, full ISO 3166-1 offline catalogue (all countries) plus
//!   the countriesnow.space API, cached on disk, and all 81 Turkish provinces.
//! - `find_cached_country_for_city()`, reverse lookup over the offline catalogue.
//! - `fetch_cities()` / `fetch_countries()`, live countriesnow.space queries with on-disk
//!   caches under `%LOCALAPPDATA%\OpenTaskbar`. Flag images are bundled as embedded assets.
//! - Weather helpers: language normalisation, `dayCount` clamping (reference keeps 1..7),
//!   `describe()` icon keys for the forecast rows.
#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::assigning_clones,
    clippy::map_unwrap_or,
    clippy::semicolon_if_nothing_returned
)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
use windows::Foundation::TimeSpan;
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};

/// `(ISO 3166-1 alpha-2 code, display name)` for every country/territory.
///
/// This is the offline fallback for `countries()` and the source of truth for display names
/// (including the names used by the flag assets and persisted `"City, Country"` values).
/// Turkey stays first so an empty country hint still resolves to the previous default.
pub const COUNTRIES: &[(&str, &str)] = &[
    ("TR", "Turkey"),
    ("AF", "Afghanistan"),
    ("AX", "Åland Islands"),
    ("AL", "Albania"),
    ("DZ", "Algeria"),
    ("AS", "American Samoa"),
    ("AD", "Andorra"),
    ("AO", "Angola"),
    ("AI", "Anguilla"),
    ("AQ", "Antarctica"),
    ("AG", "Antigua and Barbuda"),
    ("AR", "Argentina"),
    ("AM", "Armenia"),
    ("AW", "Aruba"),
    ("AU", "Australia"),
    ("AT", "Austria"),
    ("AZ", "Azerbaijan"),
    ("BS", "Bahamas"),
    ("BH", "Bahrain"),
    ("BD", "Bangladesh"),
    ("BB", "Barbados"),
    ("BY", "Belarus"),
    ("BE", "Belgium"),
    ("BZ", "Belize"),
    ("BJ", "Benin"),
    ("BM", "Bermuda"),
    ("BT", "Bhutan"),
    ("BO", "Bolivia"),
    ("BQ", "Bonaire, Sint Eustatius and Saba"),
    ("BA", "Bosnia and Herzegovina"),
    ("BW", "Botswana"),
    ("BV", "Bouvet Island"),
    ("BR", "Brazil"),
    ("IO", "British Indian Ocean Territory"),
    ("BN", "Brunei Darussalam"),
    ("BG", "Bulgaria"),
    ("BF", "Burkina Faso"),
    ("BI", "Burundi"),
    ("CV", "Cabo Verde"),
    ("KH", "Cambodia"),
    ("CM", "Cameroon"),
    ("CA", "Canada"),
    ("KY", "Cayman Islands"),
    ("CF", "Central African Republic"),
    ("TD", "Chad"),
    ("CL", "Chile"),
    ("CN", "China"),
    ("CX", "Christmas Island"),
    ("CC", "Cocos (Keeling) Islands"),
    ("CO", "Colombia"),
    ("KM", "Comoros"),
    ("CG", "Congo"),
    ("CD", "Congo, Democratic Republic of the"),
    ("CK", "Cook Islands"),
    ("CR", "Costa Rica"),
    ("CI", "Côte d'Ivoire"),
    ("HR", "Croatia"),
    ("CU", "Cuba"),
    ("CW", "Curaçao"),
    ("CY", "Cyprus"),
    ("CZ", "Czechia"),
    ("DK", "Denmark"),
    ("DJ", "Djibouti"),
    ("DM", "Dominica"),
    ("DO", "Dominican Republic"),
    ("EC", "Ecuador"),
    ("EG", "Egypt"),
    ("SV", "El Salvador"),
    ("GQ", "Equatorial Guinea"),
    ("ER", "Eritrea"),
    ("EE", "Estonia"),
    ("SZ", "Eswatini"),
    ("ET", "Ethiopia"),
    ("FK", "Falkland Islands (Malvinas)"),
    ("FO", "Faroe Islands"),
    ("FJ", "Fiji"),
    ("FI", "Finland"),
    ("FR", "France"),
    ("GF", "French Guiana"),
    ("PF", "French Polynesia"),
    ("TF", "French Southern Territories"),
    ("GA", "Gabon"),
    ("GM", "Gambia"),
    ("GE", "Georgia"),
    ("DE", "Germany"),
    ("GH", "Ghana"),
    ("GI", "Gibraltar"),
    ("GR", "Greece"),
    ("GL", "Greenland"),
    ("GD", "Grenada"),
    ("GP", "Guadeloupe"),
    ("GU", "Guam"),
    ("GT", "Guatemala"),
    ("GG", "Guernsey"),
    ("GN", "Guinea"),
    ("GW", "Guinea-Bissau"),
    ("GY", "Guyana"),
    ("HT", "Haiti"),
    ("HM", "Heard Island and McDonald Islands"),
    ("VA", "Holy See"),
    ("HN", "Honduras"),
    ("HK", "Hong Kong"),
    ("HU", "Hungary"),
    ("IS", "Iceland"),
    ("IN", "India"),
    ("ID", "Indonesia"),
    ("IR", "Iran"),
    ("IQ", "Iraq"),
    ("IE", "Ireland"),
    ("IM", "Isle of Man"),
    ("IL", "Israel"),
    ("IT", "Italy"),
    ("JM", "Jamaica"),
    ("JP", "Japan"),
    ("JE", "Jersey"),
    ("JO", "Jordan"),
    ("KZ", "Kazakhstan"),
    ("KE", "Kenya"),
    ("KI", "Kiribati"),
    ("KP", "Korea (Democratic People's Republic of)"),
    ("KR", "South Korea"),
    ("KW", "Kuwait"),
    ("KG", "Kyrgyzstan"),
    ("LA", "Lao People's Democratic Republic"),
    ("LV", "Latvia"),
    ("LB", "Lebanon"),
    ("LS", "Lesotho"),
    ("LR", "Liberia"),
    ("LY", "Libya"),
    ("LI", "Liechtenstein"),
    ("LT", "Lithuania"),
    ("LU", "Luxembourg"),
    ("MO", "Macao"),
    ("MG", "Madagascar"),
    ("MW", "Malawi"),
    ("MY", "Malaysia"),
    ("MV", "Maldives"),
    ("ML", "Mali"),
    ("MT", "Malta"),
    ("MH", "Marshall Islands"),
    ("MQ", "Martinique"),
    ("MR", "Mauritania"),
    ("MU", "Mauritius"),
    ("YT", "Mayotte"),
    ("MX", "Mexico"),
    ("FM", "Micronesia"),
    ("MD", "Moldova"),
    ("MC", "Monaco"),
    ("MN", "Mongolia"),
    ("ME", "Montenegro"),
    ("MS", "Montserrat"),
    ("MA", "Morocco"),
    ("MZ", "Mozambique"),
    ("MM", "Myanmar"),
    ("NA", "Namibia"),
    ("NR", "Nauru"),
    ("NP", "Nepal"),
    ("NL", "Netherlands"),
    ("NC", "New Caledonia"),
    ("NZ", "New Zealand"),
    ("NI", "Nicaragua"),
    ("NE", "Niger"),
    ("NG", "Nigeria"),
    ("NU", "Niue"),
    ("NF", "Norfolk Island"),
    ("MK", "North Macedonia"),
    ("MP", "Northern Mariana Islands"),
    ("NO", "Norway"),
    ("OM", "Oman"),
    ("PK", "Pakistan"),
    ("PW", "Palau"),
    ("PS", "Palestine"),
    ("PA", "Panama"),
    ("PG", "Papua New Guinea"),
    ("PY", "Paraguay"),
    ("PE", "Peru"),
    ("PH", "Philippines"),
    ("PN", "Pitcairn"),
    ("PL", "Poland"),
    ("PT", "Portugal"),
    ("PR", "Puerto Rico"),
    ("QA", "Qatar"),
    ("RE", "Réunion"),
    ("RO", "Romania"),
    ("RU", "Russia"),
    ("RW", "Rwanda"),
    ("BL", "Saint Barthélemy"),
    ("SH", "Saint Helena, Ascension and Tristan da Cunha"),
    ("KN", "Saint Kitts and Nevis"),
    ("LC", "Saint Lucia"),
    ("MF", "Saint Martin (French part)"),
    ("PM", "Saint Pierre and Miquelon"),
    ("VC", "Saint Vincent and the Grenadines"),
    ("WS", "Samoa"),
    ("SM", "San Marino"),
    ("ST", "Sao Tome and Principe"),
    ("SA", "Saudi Arabia"),
    ("SN", "Senegal"),
    ("RS", "Serbia"),
    ("SC", "Seychelles"),
    ("SL", "Sierra Leone"),
    ("SG", "Singapore"),
    ("SX", "Sint Maarten (Dutch part)"),
    ("SK", "Slovakia"),
    ("SI", "Slovenia"),
    ("SB", "Solomon Islands"),
    ("SO", "Somalia"),
    ("ZA", "South Africa"),
    ("GS", "South Georgia and the South Sandwich Islands"),
    ("SS", "South Sudan"),
    ("ES", "Spain"),
    ("LK", "Sri Lanka"),
    ("SD", "Sudan"),
    ("SR", "Suriname"),
    ("SJ", "Svalbard and Jan Mayen"),
    ("SE", "Sweden"),
    ("CH", "Switzerland"),
    ("SY", "Syria"),
    ("TW", "Taiwan"),
    ("TJ", "Tajikistan"),
    ("TZ", "Tanzania"),
    ("TH", "Thailand"),
    ("TL", "Timor-Leste"),
    ("TG", "Togo"),
    ("TK", "Tokelau"),
    ("TO", "Tonga"),
    ("TT", "Trinidad and Tobago"),
    ("TN", "Tunisia"),
    ("TM", "Turkmenistan"),
    ("TC", "Turks and Caicos Islands"),
    ("TV", "Tuvalu"),
    ("UG", "Uganda"),
    ("UA", "Ukraine"),
    ("AE", "United Arab Emirates"),
    ("GB", "United Kingdom"),
    ("US", "United States"),
    ("UM", "United States Minor Outlying Islands"),
    ("UY", "Uruguay"),
    ("UZ", "Uzbekistan"),
    ("VU", "Vanuatu"),
    ("VE", "Venezuela"),
    ("VN", "Vietnam"),
    ("VG", "Virgin Islands (British)"),
    ("VI", "Virgin Islands (U.S.)"),
    ("WF", "Wallis and Futuna"),
    ("EH", "Western Sahara"),
    ("YE", "Yemen"),
    ("ZM", "Zambia"),
    ("ZW", "Zimbabwe"),
];

/// All 81 Turkish provinces (`CountryCityService.TurkeyFallback`).
pub const TURKEY_CITIES: &[&str] = &[
    "Adana",
    "Adıyaman",
    "Afyonkarahisar",
    "Ağrı",
    "Amasya",
    "Ankara",
    "Antalya",
    "Ardahan",
    "Artvin",
    "Aydın",
    "Balıkesir",
    "Bartın",
    "Batman",
    "Bayburt",
    "Bilecik",
    "Bingöl",
    "Bitlis",
    "Bolu",
    "Burdur",
    "Bursa",
    "Çanakkale",
    "Çankırı",
    "Çorum",
    "Denizli",
    "Diyarbakır",
    "Düzce",
    "Edirne",
    "Elazığ",
    "Erzincan",
    "Erzurum",
    "Eskişehir",
    "Gaziantep",
    "Giresun",
    "Gümüşhane",
    "Hakkâri",
    "Hatay",
    "Iğdır",
    "Isparta",
    "İstanbul",
    "İzmir",
    "Kars",
    "Kastamonu",
    "Kayseri",
    "Kırklareli",
    "Kırıkkale",
    "Kırşehir",
    "Kilis",
    "Kocaeli",
    "Konya",
    "Kütahya",
    "Malatya",
    "Manisa",
    "Kahramanmaraş",
    "Mardin",
    "Mersin",
    "Muğla",
    "Muş",
    "Nevşehir",
    "Niğde",
    "Ordu",
    "Osmaniye",
    "Rize",
    "Sakarya",
    "Samsun",
    "Şanlıurfa",
    "Siirt",
    "Sinop",
    "Sivas",
    "Şırnak",
    "Tekirdağ",
    "Tokat",
    "Trabzon",
    "Tunceli",
    "Uşak",
    "Van",
    "Yalova",
    "Yozgat",
    "Zonguldak",
    "Aksaray",
    "Karaman",
    "Karabük",
];

/// Legacy placeholder values: strip these from old on-disk caches.
const LEGACY_CITY_PLACEHOLDERS: &[&str] = &[
    "Capital City",
    "North District",
    "South District",
    "East District",
    "West District",
    "Central",
    "Coastal",
    "Highland",
];

/// Major Vietnamese cities, so the picker works without the countriesnow.space cache.
const VIETNAM_CITIES: &[&str] = &[
    "Hanoi",
    "Ho Chi Minh City",
    "Da Nang",
    "Hai Phong",
    "Can Tho",
    "Hue",
    "Nha Trang",
    "Da Lat",
];

/// Major Thai cities, so the picker works without the countriesnow.space cache.
const THAILAND_CITIES: &[&str] = &[
    "Bangkok",
    "Chiang Mai",
    "Phuket",
    "Pattaya",
    "Khon Kaen",
    "Hat Yai",
    "Udon Thani",
    "Surat Thani",
];

static CACHE: LazyLock<Mutex<HashMap<String, Vec<String>>>> =
    LazyLock::new(|| Mutex::new(load_city_cache()));

/// ISO code → exact country name expected by the cities endpoint.
static API_NAMES: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Full country list from countriesnow.space; loaded from the previous session's disk cache on
/// first access and replaced by `fetch_countries()` when the API answers.
static COUNTRY_CACHE: LazyLock<Mutex<Vec<(String, String)>>> =
    LazyLock::new(|| Mutex::new(load_countries_cache()));

fn cache_dir() -> PathBuf {
    opentaskbar_core::paths::shared_app_data_dir()
}

/// Serializes the read-merge-write of the two cache files: a country and a city
/// pick can land on different threads and must not lose one another.
static CACHE_FILE_LOCK: Mutex<()> = Mutex::new(());
static CACHE_TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Replaces `path` atomically with a unique sibling temp file and a rename, so
/// a crash mid-write can never leave a truncated JSON cache behind.
fn write_cache_atomically(path: &Path, bytes: &[u8]) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let sequence = CACHE_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_extension(format!("json.tmp-{}-{sequence}", std::process::id()));
    if std::fs::write(&temp, bytes).is_err() {
        let _ = std::fs::remove_file(&temp);
        return;
    }
    if std::fs::rename(&temp, path).is_err() {
        let _ = std::fs::remove_file(&temp);
    }
}

fn cache_file() -> PathBuf {
    cache_dir().join("country-city-cache.json")
}

fn countries_cache_file() -> PathBuf {
    cache_dir().join("countries-cache.json")
}

const MAX_CITY_CACHE_BYTES: usize = 2 * 1024 * 1024;
const MAX_COUNTRIES_CACHE_BYTES: usize = 512 * 1024;

fn read_bounded_utf8(path: &std::path::Path, max_bytes: usize) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > max_bytes {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn load_city_cache() -> HashMap<String, Vec<String>> {
    let Some(raw) = read_bounded_utf8(&cache_file(), MAX_CITY_CACHE_BYTES) else {
        return HashMap::new();
    };
    let mut cache: HashMap<String, Vec<String>> = serde_json::from_str(&raw).unwrap_or_default();
    for cities in cache.values_mut() {
        cities.retain(|city| !LEGACY_CITY_PLACEHOLDERS.contains(&city.as_str()));
    }
    cache.retain(|_, cities| !cities.is_empty());
    cache
}

fn load_countries_cache() -> Vec<(String, String)> {
    let Some(raw) = read_bounded_utf8(&countries_cache_file(), MAX_COUNTRIES_CACHE_BYTES) else {
        return Vec::new();
    };
    parse_countries_payload(&raw)
}

/// Countries for the picker: the API-backed list when available, otherwise the complete
/// offline ISO 3166-1 catalogue.
pub fn countries() -> Vec<(String, String)> {
    if let Ok(list) = COUNTRY_CACHE.lock()
        && !list.is_empty()
    {
        return list.clone();
    }
    COUNTRIES
        .iter()
        .map(|(c, n)| ((*c).to_owned(), (*n).to_owned()))
        .collect()
}

fn is_turkey(country: &str) -> bool {
    matches!(
        opentaskbar_core::text::fold_search_text(country.trim()).as_str(),
        "tr" | "tur" | "turkey" | "turkiye"
    )
}

/// Resolves a country name or ISO code (including API spellings) to its two-letter ISO code.
pub fn country_code_for(country: &str) -> Option<String> {
    let needle = opentaskbar_core::text::fold_search_text(country.trim());
    let matches = |code: &str, name: &str| {
        opentaskbar_core::text::fold_search_text(code) == needle
            || opentaskbar_core::text::fold_search_text(name) == needle
            || (is_turkey(name) && is_turkey(country))
    };
    if let Ok(list) = COUNTRY_CACHE.lock()
        && let Some((code, _)) = list.iter().find(|(code, name)| matches(code, name))
    {
        return Some(code.clone());
    }
    COUNTRIES
        .iter()
        .find(|(code, name)| matches(code, name))
        .map(|(code, _)| (*code).to_owned())
}

fn code_for(country: &str) -> Option<String> {
    country_code_for(country)
}

/// Cities for a country. Turkey always returns all 81 provinces; other countries use the
/// countriesnow.space cache (when populated) and a small deterministic fallback.
pub fn cities(country: &str) -> Vec<String> {
    let code = code_for(country).unwrap_or_else(|| country.trim().to_owned());
    if is_turkey(country) || code.eq_ignore_ascii_case("TR") {
        return TURKEY_CITIES.iter().map(|s| (*s).to_owned()).collect();
    }
    if let Ok(map) = CACHE.lock()
        && let Some(list) = map.get(&code.to_ascii_uppercase())
    {
        return list.clone();
    }
    match code.to_ascii_uppercase().as_str() {
        "VN" => return VIETNAM_CITIES.iter().map(|s| (*s).to_owned()).collect(),
        "TH" => return THAILAND_CITIES.iter().map(|s| (*s).to_owned()).collect(),
        _ => {}
    }
    Vec::new()
}

/// Returns `true` when `country` already has a complete city list locally (all
/// 81 Turkish provinces offline, or an API-populated cache entry) rather than an
/// empty list or the small 8-city static fallback (`VN` / `TH`).
pub fn has_full_city_list(country: &str) -> bool {
    let trimmed = country.trim();
    if trimmed.is_empty() {
        return false;
    }
    let code = code_for(trimmed).unwrap_or_else(|| trimmed.to_owned());
    if is_turkey(trimmed) || code.eq_ignore_ascii_case("TR") {
        return true;
    }
    CACHE.lock().is_ok_and(|map| {
        map.get(&code.to_ascii_uppercase())
            .is_some_and(|list| !list.is_empty())
    })
}

/// Reverse lookup used by the settings city picker (`FindCachedCountryForCity`).
pub fn find_cached_country_for_city(city: &str) -> Option<&'static str> {
    let needle = opentaskbar_core::text::fold_search_text(city.trim());
    if canonical_turkish_city(city.trim()).is_some() {
        return Some("TR");
    }
    let matches = |candidate: &str| opentaskbar_core::text::fold_search_text(candidate) == needle;
    if VIETNAM_CITIES.iter().any(|c| matches(c)) {
        return Some("VN");
    }
    if THAILAND_CITIES.iter().any(|c| matches(c)) {
        return Some("TH");
    }
    if let Ok(map) = CACHE.lock() {
        for (code, list) in map.iter() {
            if list.iter().any(|c| matches(c)) {
                return COUNTRIES.iter().find(|(c, _)| *c == code).map(|(c, _)| *c);
            }
        }
    }
    None
}

/// Pure parser for countriesnow.space `/countries/cities` payloads.
pub fn parse_cities_payload(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let value = v
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| v.as_array());
    let Some(items) = value else {
        return Vec::new();
    };
    let mut out: Vec<String> = items
        .iter()
        .filter_map(|x| {
            let s = x.as_str()?;
            let s = s.trim();
            (!s.is_empty()).then(|| s.to_owned())
        })
        .collect();
    out.sort_by_key(|s| s.to_ascii_lowercase());
    out.dedup_by_key(|s| s.to_ascii_lowercase());
    out
}

/// Pure parser for countriesnow.space `/countries/iso` payloads. Known ISO codes keep the offline
/// catalogue's display names so flags and persisted `"City, Country"` labels stay stable.
pub fn parse_countries_payload(json: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let items = v
        .get("data")
        .and_then(|d| d.as_array())
        .or_else(|| v.as_array());
    let Some(items) = items else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out: Vec<(String, String)> = items
        .iter()
        .filter_map(|item| {
            let code = item
                .get("Iso2")
                .or_else(|| item.get("iso2"))
                .or_else(|| item.get("isoCode"))
                .or_else(|| item.get("code"))
                .and_then(|c| c.as_str())
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase();
            if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
                return None;
            }
            let name = item
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or_default()
                .trim();
            if name.is_empty() || !seen.insert(code.clone()) {
                return None;
            }
            let display = COUNTRIES
                .iter()
                .find(|(c, _)| *c == code)
                .map(|(_, n)| (*n).to_owned())
                .unwrap_or_else(|| name.to_owned());
            Some((code, display))
        })
        .collect();
    out.sort_by_key(|a| a.1.to_lowercase());
    out
}

fn winhttp_request(host: &str, path: &str, method: &str, body: &[u8]) -> Option<String> {
    let mut cfg = crate::http::HttpCfg::new("OpenTaskbar/1.0");
    cfg.timeouts = [2_000, 2_000, 3_000, 4_000];
    cfg.max_response_bytes = Some(256 * 1024);
    if !body.is_empty() {
        cfg.headers
            .push(("Content-Type".to_owned(), "application/json".to_owned()));
        cfg.body = body.to_vec();
    }
    let mut bytes = Vec::new();
    let status = crate::http::request(&cfg, host, path, method, |chunk| {
        bytes.extend_from_slice(chunk)
    })?;
    // The API answers errors with a JSON body; never feed those to the parsers.
    if !(200..300).contains(&status) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn winhttp_get(host: &str, path: &str) -> Option<String> {
    winhttp_request(host, path, "GET", &[])
}

/// Live countriesnow.space lookup for the full country list. Memory/disk cached; a partial or
/// malformed response is ignored so it cannot replace the complete offline catalogue.
pub fn fetch_countries() -> Vec<(String, String)> {
    let fetched = winhttp_get("countriesnow.space", "/api/v0.1/countries/iso").and_then(|body| {
        // Keep the API's own spellings for city lookups (`Czechia` → `Czech Republic`).
        let api_names: HashMap<String, String> = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("data").and_then(|d| d.as_array()).cloned())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| {
                        let code = item.get("Iso2")?.as_str()?.trim().to_ascii_uppercase();
                        let name = item.get("name")?.as_str()?.trim().to_owned();
                        (!name.is_empty()).then_some((code, name))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let list = parse_countries_payload(&body);
        (list.len() >= COUNTRIES.len() / 2).then_some((list, api_names))
    });
    if let Some((api, api_names)) = fetched {
        if let Ok(mut names) = API_NAMES.lock() {
            *names = api_names;
        }
        // Merge instead of replacing: the offline catalogue has more entries than the API,
        // and unknown API codes are still offered in the picker.
        let mut merged: HashMap<String, String> = COUNTRIES
            .iter()
            .map(|(code, name)| ((*code).to_owned(), (*name).to_owned()))
            .collect();
        for (code, name) in api {
            merged.entry(code).or_insert(name);
        }
        let mut list: Vec<(String, String)> = merged.into_iter().collect();
        list.sort_by_key(|a| a.1.to_lowercase());
        if let Ok(mut cache) = COUNTRY_CACHE.lock() {
            *cache = list.clone();
        }
        let path = countries_cache_file();
        let entries: Vec<serde_json::Value> = list
            .iter()
            .map(|(code, name)| serde_json::json!({ "Iso2": code, "name": name }))
            .collect();
        let json = serde_json::to_string(&entries).unwrap_or_default();
        let _guard = CACHE_FILE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        write_cache_atomically(&path, json.as_bytes());
    }
    countries()
}

/// The API transliterates Turkish names (`Istanbul`, `Diyarbakir`); restore the canonical
/// province spelling when the folded names match so saved locations stay readable.
fn canonical_turkish_city(name: &str) -> Option<&'static str> {
    let needle = opentaskbar_core::text::fold_search_text(name);
    TURKEY_CITIES
        .iter()
        .copied()
        .find(|province| opentaskbar_core::text::fold_search_text(province) == needle)
}

/// Live countriesnow.space lookup, cached in memory and on disk.
pub fn fetch_cities(country: &str) -> Vec<String> {
    let code = code_for(country).unwrap_or_else(|| country.trim().to_owned());
    let key = code.to_ascii_uppercase();
    if let Ok(map) = CACHE.lock()
        && let Some(list) = map.get(&key)
    {
        return list.clone();
    }
    // The canonical endpoint is POST /countries/cities with a JSON body; the GET `?q=` form
    // answers 404 (and `winhttp_request` rejects non-2xx bodies).
    let api_name = API_NAMES
        .lock()
        .ok()
        .and_then(|names| names.get(&key).cloned())
        .unwrap_or_else(|| country.to_owned());
    let body =
        serde_json::to_string(&serde_json::json!({ "country": api_name })).unwrap_or_default();
    let list = winhttp_request(
        "countriesnow.space",
        "/api/v0.1/countries/cities",
        "POST",
        body.as_bytes(),
    )
    .map(|response| parse_cities_payload(&response))
    .map(|cities| {
        if key == "TR" {
            cities
                .into_iter()
                .map(|city| {
                    canonical_turkish_city(&city)
                        .map(str::to_owned)
                        .unwrap_or(city)
                })
                .collect()
        } else {
            cities
        }
    })
    .filter(|v| !v.is_empty())
    .unwrap_or_else(|| cities(country));
    // Failed requests must not persist an empty result or block a later retry.
    if list.is_empty() {
        return list;
    }
    if let Ok(mut map) = CACHE.lock() {
        map.insert(key.clone(), list.clone());
    }
    let path = cache_file();
    // Read-merge-write under one lock: two picks in a row must not lose one.
    let _guard = CACHE_FILE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(existing) = read_bounded_utf8(&path, MAX_CITY_CACHE_BYTES) {
        let mut merged: serde_json::Value =
            serde_json::from_str(&existing).unwrap_or_else(|_| serde_json::json!({}));
        if let Some(obj) = merged.as_object_mut() {
            obj.insert(key, serde_json::to_value(&list).unwrap_or_default());
        }
        let json = serde_json::to_string(&merged).unwrap_or_default();
        write_cache_atomically(&path, json.as_bytes());
    } else {
        let mut root = serde_json::Map::new();
        root.insert(key, serde_json::to_value(&list).unwrap_or_default());
        let json = serde_json::to_string(&root).unwrap_or_default();
        write_cache_atomically(&path, json.as_bytes());
    }
    list
}

/// A one-time Windows location fix. A civic address is available on some providers.
#[derive(Clone, Debug, PartialEq)]
pub struct GeolocationSample {
    pub city: String,
    pub country: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl GeolocationSample {
    /// Uses the civic address when available, otherwise reverse geocodes valid coordinates.
    pub fn resolve_with(
        &self,
        reverse_geocode: impl FnOnce(f64, f64, &str) -> Option<(String, String)>,
    ) -> Option<(String, String)> {
        if let Some(pair) = resolve_location(&self.country, &self.city) {
            return Some(pair);
        }
        if !(-90.0..=90.0).contains(&self.latitude) || !(-180.0..=180.0).contains(&self.longitude) {
            return None;
        }
        let (country, city) = reverse_geocode(self.latitude, self.longitude, "en")?;
        resolve_location(&country, &city)
    }
}

#[derive(Debug)]
pub enum GeolocationError {
    AccessDenied,
    AccessUnspecified,
    Windows(windows::core::Error),
}

impl From<windows::core::Error> for GeolocationError {
    fn from(error: windows::core::Error) -> Self {
        Self::Windows(error)
    }
}

/// Converts a country hint (ISO code, English or Turkish name) to the catalogue display name.
/// Unknown or empty hints fall back to the offline catalogue's first country.
pub fn country_display_name(hint: &str) -> String {
    let hint = hint.trim();
    if hint.is_empty() {
        return COUNTRIES[0].1.to_owned();
    }
    let needle = opentaskbar_core::text::fold_search_text(hint);
    if let Some((_, name)) = COUNTRIES.iter().find(|(code, name)| {
        opentaskbar_core::text::fold_search_text(code) == needle
            || opentaskbar_core::text::fold_search_text(name) == needle
            || (is_turkey(name) && is_turkey(hint))
    }) {
        return (*name).to_owned();
    }
    hint.to_owned()
}

/// Resolves a city/country hint pair through the offline catalogue. A missing country hint is
/// inferred from the cached city list before falling back to the catalogue default.
pub fn resolve_location(country_hint: &str, city_hint: &str) -> Option<(String, String)> {
    let city = city_hint.trim();
    if city.is_empty() {
        return None;
    }
    let country = if country_hint.trim().is_empty() {
        find_cached_country_for_city(city)
            .map(country_display_name)
            .unwrap_or_else(|| country_display_name(""))
    } else {
        country_display_name(country_hint)
    };
    Some((country, city.to_owned()))
}

/// Reads a one-time position on the foreground UI thread. Awaiting the WinRT operations
/// keeps the apartment pumping messages while Windows displays its consent prompt.
pub async fn geolocation_sample() -> Result<GeolocationSample, GeolocationError> {
    // Keep the apartment alive across both awaits and the future on its original thread.
    struct WinrtSta(std::marker::PhantomData<*mut ()>);
    impl Drop for WinrtSta {
        fn drop(&mut self) {
            // SAFETY: balances a successful RoInitialize on this same thread.
            unsafe { RoUninitialize() };
        }
    }

    // SAFETY: this uses the same apartment model as GPUI's foreground OLE initialization.
    unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
    let _apartment = WinrtSta(std::marker::PhantomData);

    match Geolocator::RequestAccessAsync()?.await? {
        GeolocationAccessStatus::Allowed => {}
        GeolocationAccessStatus::Denied => return Err(GeolocationError::AccessDenied),
        _ => return Err(GeolocationError::AccessUnspecified),
    }

    let locator = Geolocator::new()?;
    let position = locator
        .GetGeopositionAsyncWithAgeAndTimeout(
            TimeSpan { Duration: 0 },
            TimeSpan {
                Duration: 120_000_000,
            }, // 12 seconds in 100-nanosecond ticks.
        )?
        .await?;
    let coordinates = position.Coordinate()?.Point()?.Position()?;
    let address = position.CivicAddress().ok();
    Ok(GeolocationSample {
        city: address
            .as_ref()
            .and_then(|address| address.City().ok())
            .map_or_else(String::new, |text| text.to_string_lossy()),
        country: address
            .and_then(|address| address.Country().ok())
            .map_or_else(String::new, |text| text.to_string_lossy()),
        latitude: coordinates.Latitude,
        longitude: coordinates.Longitude,
    })
}

/// Normalises the UI language to an Open-Meteo `language` query value.
pub fn weather_language(lang: &str) -> &'static str {
    let l = lang.trim().to_ascii_lowercase();
    if l.starts_with("tr") {
        "tr"
    } else if l.starts_with("de") {
        "de"
    } else if l.starts_with("fr") {
        "fr"
    } else if l.starts_with("es") {
        "es"
    } else if l.starts_with("it") {
        "it"
    } else if l.starts_with("ja") {
        "ja"
    } else if l.starts_with("ko") {
        "ko"
    } else if l.starts_with("ru") {
        "ru"
    } else if l.starts_with("pl") {
        "pl"
    } else if l.starts_with("nl") {
        "nl"
    } else if l.starts_with("zh") {
        "zh"
    } else if l.starts_with("uk") {
        "uk"
    } else if l.starts_with("pt") {
        "pt"
    } else {
        "en"
    }
}

/// `WeatherService` protects `dayCount` by clamping to 1..=7.
pub fn clamp_day_count(n: i32) -> u8 {
    n.clamp(1, 7) as u8
}

/// `Describe()` icon key for a WMO weather code (used by the forecast icon glyph switch).
pub fn weather_icon_key(code: i64) -> &'static str {
    match code {
        0 => "Clear",
        1 | 2 => "PartlyCloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51..=57 => "Drizzle",
        61..=67 => "Rain",
        71..=77 => "Snow",
        80..=82 => "Showers",
        85 | 86 => "SnowShowers",
        95..=99 => "Thunderstorm",
        _ => "Cloudy",
    }
}

/// Builds the Open-Meteo forecast path with a language and sanitised day count.
pub fn forecast_path(lat: f64, lon: f64, language: &str, day_count: i32) -> String {
    format!(
        "/v1/forecast?latitude={lat:.3}&longitude={lon:.3}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=weather_code,temperature_2m_max,temperature_2m_min&forecast_days={}&timezone=auto&language={}",
        clamp_day_count(day_count),
        weather_language(language)
    )
}

#[cfg(test)]
#[path = "../tests/unit/country_city_tests.rs"]
mod tests;
