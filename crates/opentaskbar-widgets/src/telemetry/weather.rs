// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(
    clippy::assigning_clones,
    clippy::format_push_string,
    clippy::redundant_closure_for_method_calls
)]
use crate::telemetry::*;

// --- Weather (exact `WeatherService.cs` Open-Meteo API) ---

/// Five semantic weather categories shared by chip badges, flyout headers, and forecast rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WeatherKind {
    #[default]
    Clear,
    Cloudy,
    Rain,
    Snow,
    Storm,
}

pub fn weather_kind_from_wmo(code: i64) -> WeatherKind {
    match code {
        0 => WeatherKind::Clear,
        1..=3 | 45 | 48 => WeatherKind::Cloudy,
        71..=77 | 85 | 86 => WeatherKind::Snow,
        95..=99 => WeatherKind::Storm,
        51..=82 => WeatherKind::Rain,
        _ => WeatherKind::Cloudy,
    }
}

/// One upcoming hour of the hourly forecast strip in the Weather flyout.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherHourlyPoint {
    /// Local hour label such as `"15:00"`.
    pub hour_label: String,
    /// Temperature in degrees Celsius.
    pub temp_c: f64,
    /// Semantic WMO weather category for the hour.
    pub kind: WeatherKind,
    /// Precipitation probability percentage (`0..=100`) when supplied.
    pub precip_prob: Option<u8>,
}

/// Pure parser for Open-Meteo `hourly` arrays. Starts from the current hour
/// when `current.time` is present (ISO-8601 local timestamps sort
/// chronologically), skips hours without a finite temperature, and keeps at
/// most [`HOURLY_POINTS_MAX`] upcoming hours.
pub fn parse_weather_hourly(root: &serde_json::Value) -> Vec<WeatherHourlyPoint> {
    /// Maximum upcoming hourly points kept for the flyout strip.
    const HOURLY_POINTS_MAX: usize = 8;

    let Some(hourly) = root.get("hourly") else {
        return Vec::new();
    };
    let times = hourly.get("time").and_then(|v| v.as_array());
    let temps = hourly.get("temperature_2m").and_then(|v| v.as_array());
    let codes = hourly.get("weather_code").and_then(|v| v.as_array());
    let precs = hourly
        .get("precipitation_probability")
        .and_then(|v| v.as_array());
    let Some(times) = times else {
        return Vec::new();
    };
    let Some(temps) = temps else {
        return Vec::new();
    };
    let n = times.len().min(temps.len());
    let current_time = root
        .get("current")
        .and_then(|cur| cur.get("time"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let mut points: Vec<WeatherHourlyPoint> = Vec::new();
    for i in 0..n {
        let raw_time = times[i].as_str().unwrap_or("");
        if let Some(current) = current_time.as_deref()
            && raw_time < current
        {
            continue;
        }
        let Some(temp) = temps[i].as_f64().filter(|t| t.is_finite()) else {
            continue;
        };
        let hour_label = raw_time
            .split('T')
            .nth(1)
            .map(|h| h.get(..5).unwrap_or(h.trim()))
            .unwrap_or_else(|| raw_time.trim())
            .to_owned();
        let kind = weather_kind_from_wmo(
            codes
                .and_then(|c| c.get(i))
                .and_then(|v| v.as_i64())
                .unwrap_or(0),
        );
        let precip_prob = precs
            .and_then(|p| p.get(i))
            .and_then(|v| v.as_f64())
            .filter(|p| p.is_finite())
            .map(|p| p.round().clamp(0.0, 100.0) as u8);
        points.push(WeatherHourlyPoint {
            hour_label,
            temp_c: temp,
            kind,
            precip_prob,
        });
        if points.len() >= HOURLY_POINTS_MAX {
            break;
        }
    }
    points
}

/// Coordinates resolved from a city name, kept across refreshes of the same request so a
/// repeated poll does not geocode the same city again.
#[derive(Clone, Debug, PartialEq)]
pub struct GeocodedPlace {
    request_key: String,
    language: String,
    place_name: String,
    latitude: f64,
    longitude: f64,
}

impl GeocodedPlace {
    /// Whether this entry still answers the given request key in the given language.
    fn matches(&self, request_key: &str, language: &str) -> bool {
        self.request_key.eq_ignore_ascii_case(request_key) && self.language == language
    }
}

#[derive(Clone, Default)]
pub struct WeatherCache {
    /// Display name resolved by the API; kept separate from the user's requested city so a
    /// spelling difference does not force a refetch on every tick.
    pub requested_city: String,
    pub city: String,
    pub temp_c: String,
    pub temp_c_val: Option<f64>,
    pub condition: String,
    pub is_rain: bool,
    pub kind: WeatherKind,
    pub feels_like: String,
    pub feels_like_c_val: Option<f64>,
    pub humidity: String,
    pub wind: String,
    pub wind_kmh_val: Option<f64>,
    pub today_range: String,
    pub today_hi_c: Option<f64>,
    pub today_lo_c: Option<f64>,
    /// 3-day forecast `(day_label, condition, high_low)`.
    pub forecast_days: Vec<(String, String, String)>,
    /// Numeric forecast extremes paired with `forecast_days` for °C / °F re-formatting.
    pub forecast_hi_lo_c: Vec<(Option<f64>, Option<f64>)>,
    /// WMO-derived categories paired with forecast rows.
    pub forecast_kinds: Vec<WeatherKind>,
    /// Upcoming hourly points for the flyout strip.
    pub hourly: Vec<WeatherHourlyPoint>,
    /// UTC offset of the place, whose local time the hour labels use.
    pub utc_offset_secs: Option<i32>,
    /// Whether the last fetch failed; cached readings may still be shown as stale.
    pub fetch_failed: bool,
    /// Raw WMO code of the current conditions, for detailed condition art.
    pub wmo_code: Option<i64>,
    pub last_fetch: Option<Instant>,
    pub loading: bool,
    /// Coordinates resolved for `requested_city` in the current language, reused by later
    /// refreshes instead of geocoding the same name again.
    pub geocoded_place: Option<GeocodedPlace>,
}

pub fn format_temperature(
    celsius: f64,
    unit: opentaskbar_core::settings::TemperatureUnit,
) -> String {
    match unit {
        opentaskbar_core::settings::TemperatureUnit::Celsius
        | opentaskbar_core::settings::TemperatureUnit::Unknown => {
            format!("{}°C", celsius.round() as i32)
        }
        opentaskbar_core::settings::TemperatureUnit::Fahrenheit => {
            let f = celsius * 9.0 / 5.0 + 32.0;
            format!("{}°F", f.round() as i32)
        }
    }
}

/// Wind speed in km/h with the unit written as the UI language does (Turkish
/// "km/sa", Russian "км/ч", ...).
pub fn format_wind_kmh(kmh: f64) -> String {
    let lang = loc::language();
    let unit = match lang.get(..2).unwrap_or_default() {
        "tr" => "km/sa",
        "ru" => "км/ч",
        "uk" => "км/год",
        _ => "km/h",
    };
    format!("{} {unit}", kmh.round() as i32)
}

/// Formats a temperature compactly for the Weather flyout (`7°` in Celsius,
/// preserving `°F` in Fahrenheit).
pub fn format_temperature_compact(
    c: f64,
    unit: opentaskbar_core::settings::TemperatureUnit,
) -> String {
    match unit {
        opentaskbar_core::settings::TemperatureUnit::Fahrenheit => {
            format!("{}°F", (c * 9.0 / 5.0 + 32.0).round() as i32)
        }
        opentaskbar_core::settings::TemperatureUnit::Celsius
        | opentaskbar_core::settings::TemperatureUnit::Unknown => {
            format!("{}°", c.round() as i32)
        }
    }
}

impl WeatherCache {
    /// Wind speed in the active unit: mph for °F, km/h for °C (`WeatherUnit` parity).
    pub fn formatted_wind(&self, unit: opentaskbar_core::settings::TemperatureUnit) -> String {
        if let Some(kmh) = self.wind_kmh_val {
            match unit {
                opentaskbar_core::settings::TemperatureUnit::Celsius
                | opentaskbar_core::settings::TemperatureUnit::Unknown => format_wind_kmh(kmh),
                opentaskbar_core::settings::TemperatureUnit::Fahrenheit => {
                    format!("{} mph", (kmh * 0.621_371).round() as i32)
                }
            }
        } else {
            self.wind.clone()
        }
    }
}

pub fn describe_wmo(code: i64) -> (String, bool) {
    let key = match code {
        0 => "WeatherClear",
        1 | 2 => "WeatherPartlyCloudy",
        3 => "WeatherCloudy",
        45 | 48 => "WeatherFog",
        71..=77 | 85 | 86 => "WeatherSnow",
        51..=82 => "WeatherRain",
        95..=99 => "WeatherStorm",
        _ => "WeatherCloudy",
    };
    let rain = matches!(code, 51..=99);
    (loc::t(key).to_owned(), rain)
}

pub fn urlencode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// One result of the Weather settings place search.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct PlaceSuggestion {
    pub name: String,
    /// Larger areas the place belongs to, e.g. `Kadıköy, İstanbul`; may be empty.
    pub area: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl PlaceSuggestion {
    /// Picker label: `Moda: Kadıköy, İstanbul`, or just the name.
    #[must_use]
    pub fn label(&self) -> String {
        if self.area.is_empty() {
            self.name.clone()
        } else {
            format!("{}: {}", self.name, self.area)
        }
    }

    /// Picker label when `city` is already picked above the picker: the
    /// city segment of the area is dropped (`Kadıköy`, `Moda: Kadıköy`
    /// instead of `Kadıköy: İstanbul`, `Moda: Kadıköy, İstanbul`), since
    /// the province next to every row adds nothing.
    #[must_use]
    pub fn label_for_city(&self, city: &str) -> String {
        let folded_city = opentaskbar_core::text::fold_search_text(city.trim());
        if folded_city.is_empty() {
            return self.label();
        }
        let areas: Vec<&str> = self
            .area
            .split(',')
            .map(str::trim)
            .filter(|part| {
                !part.is_empty() && opentaskbar_core::text::fold_search_text(part) != folded_city
            })
            .collect();
        if areas.is_empty() {
            self.name.clone()
        } else {
            format!("{}: {}", self.name, areas.join(", "))
        }
    }

    #[must_use]
    pub fn to_place(&self) -> opentaskbar_core::settings::WeatherPlace {
        opentaskbar_core::settings::WeatherPlace {
            name: self.name.clone(),
            latitude: self.latitude,
            longitude: self.longitude,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeoLocationMatch {
    pub name: String,
    pub admin1: String,
    pub country: String,
    pub country_code: String,
    pub latitude: f64,
    pub longitude: f64,
}

impl GeoLocationMatch {
    pub fn setting_value(&self) -> String {
        if self.country.is_empty() {
            self.name.clone()
        } else {
            format!("{}, {}", self.name, self.country)
        }
    }
}

/// Pure parser for BigDataCloud reverse-geocode payloads. City falls back through locality
/// and principal subdivision so a coordinate fix still yields a usable picker label.
pub fn parse_reverse_geocode(
    body: &str,
    latitude: f64,
    longitude: f64,
) -> Option<GeoLocationMatch> {
    let root: serde_json::Value = serde_json::from_str(body).ok()?;
    let text = |key: &str| {
        root.get(key)
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let name = text("city")
        .or_else(|| text("locality"))
        .or_else(|| text("principalSubdivision"))?;
    Some(GeoLocationMatch {
        name,
        admin1: text("principalSubdivision").unwrap_or_default(),
        country: text("countryName").unwrap_or_default(),
        country_code: text("countryCode").unwrap_or_default(),
        latitude,
        longitude,
    })
}

/// Resolves Windows Geolocation coordinates into a city/country pair (no API key required).
/// Used by the settings location auto-fill when `CivicAddress` is empty, which is common on
/// desktop Windows.
pub fn reverse_geocode(latitude: f64, longitude: f64, language: &str) -> Option<GeoLocationMatch> {
    if !latitude.is_finite()
        || !longitude.is_finite()
        || latitude.abs() > 90.0
        || longitude.abs() > 180.0
    {
        return None;
    }
    let lang = language
        .split(['-', '_'])
        .next()
        .filter(|part| part.len() == 2)
        .unwrap_or("en");
    let path = format!(
        "/data/reverse-geocode-client?latitude={latitude:.5}&longitude={longitude:.5}&localityLanguage={lang}"
    );
    let (status, body) = winhttp_get("api.bigdatacloud.net", &path, &[])?;
    if status != 200 {
        return None;
    }
    parse_reverse_geocode(&body, latitude, longitude)
}

/// Splits `"City, Country"` (or `"City, Region, Country"`) into `(city_query, country_hint)`
/// because Open-Meteo's `/v1/search` returns empty results when a comma-qualified string is
/// passed verbatim in `name=`.
pub fn parse_weather_query(raw: &str) -> (&str, Option<&str>) {
    let trimmed = raw.trim();
    let Some((city, rest)) = trimmed.split_once(',') else {
        return (trimmed, None);
    };
    let city = city.trim();
    let country = rest
        .rsplit(',')
        .map(str::trim)
        .find(|part| !part.is_empty());
    if city.is_empty() {
        (trimmed, None)
    } else {
        (city, country)
    }
}

pub fn build_weather_geocode_path(raw_city: &str, lang_prefix: &str) -> (String, Option<String>) {
    let (city_query, country_hint) = parse_weather_query(raw_city);
    let iso_code = country_hint.and_then(|hint| {
        opentaskbar_platform::country_city::country_code_for(hint).or_else(|| {
            (hint.len() == 2 && hint.chars().all(|c| c.is_ascii_alphabetic()))
                .then(|| hint.to_ascii_uppercase())
        })
    });
    let count = if country_hint.is_some() && iso_code.is_none() {
        10
    } else {
        1
    };
    let mut path = format!(
        "/v1/search?count={count}&format=json&language={lang_prefix}&name={}",
        urlencode_query(city_query)
    );
    if let Some(code) = iso_code {
        path.push_str("&countryCode=");
        path.push_str(&code);
    }
    (path, country_hint.map(str::to_owned))
}

pub fn select_geocode_result(
    body: &str,
    fallback_name: &str,
    country_hint: Option<&str>,
) -> Option<(String, f64, f64)> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let results = v.get("results")?.as_array()?;
    let chosen = country_hint
        .and_then(|hint| {
            let h = hint.trim().to_ascii_lowercase();
            results.iter().find(|entry| {
                entry
                    .get("country_code")
                    .and_then(|s| s.as_str())
                    .is_some_and(|cc| cc.eq_ignore_ascii_case(&h))
                    || entry
                        .get("country")
                        .and_then(|s| s.as_str())
                        .is_some_and(|c| c.to_ascii_lowercase().contains(&h))
                    || entry
                        .get("admin1")
                        .and_then(|s| s.as_str())
                        .is_some_and(|a| a.to_ascii_lowercase().contains(&h))
            })
        })
        .or_else(|| results.first())?;
    let name = chosen
        .get("name")
        .and_then(|s| s.as_str())
        .unwrap_or(fallback_name)
        .to_owned();
    let lat = chosen.get("latitude")?.as_f64()?;
    let lon = chosen.get("longitude")?.as_f64()?;
    Some((name, lat, lon))
}

pub(super) fn set_requested_city(cache: &mut WeatherCache, city: &str) -> bool {
    if cache.requested_city.eq_ignore_ascii_case(city) {
        return false;
    }

    cache.requested_city = city.to_owned();
    cache.city.clear();
    cache.temp_c.clear();
    cache.temp_c_val = None;
    cache.feels_like.clear();
    cache.feels_like_c_val = None;
    cache.condition.clear();
    cache.humidity.clear();
    cache.wind.clear();
    cache.wind_kmh_val = None;
    cache.today_range.clear();
    cache.today_hi_c = None;
    cache.today_lo_c = None;
    cache.forecast_days.clear();
    cache.forecast_hi_lo_c.clear();
    cache.forecast_kinds.clear();
    cache.hourly.clear();
    cache.utc_offset_secs = None;
    cache.fetch_failed = false;
    cache.wmo_code = None;
    cache.kind = WeatherKind::default();
    cache.is_rain = false;
    cache.last_fetch = None;
    cache.geocoded_place = None;
    true
}

/// Coordinates cached for this exact request key and language, if any.
fn reusable_geocode(
    cache: &WeatherCache,
    request_key: &str,
    language: &str,
) -> Option<(String, f64, f64)> {
    cache
        .geocoded_place
        .as_ref()
        .filter(|geo| geo.matches(request_key, language))
        .map(|geo| (geo.place_name.clone(), geo.latitude, geo.longitude))
}

/// Whether a finished request still answers the current location. A newer
/// location owns `loading` (its own request is in flight), so a stale reply
/// leaves it alone.
pub(super) fn is_current_weather_request(cache: &mut WeatherCache, city: &str) -> bool {
    cache.requested_city.eq_ignore_ascii_case(city)
}

/// Districts and neighbourhoods offered by the Weather settings place search.
pub const PLACE_SEARCH_LIMIT: usize = 10;
/// Places requested from Open-Meteo before ranking: its own order puts small
/// villages ahead of a big city's district of the same name (Kadıköy is 26th).
const PLACE_SEARCH_FETCH: usize = 100;

/// Open-Meteo search for places named like `query`, optionally limited to one
/// country (ISO alpha-2), in the UI language.
#[must_use]
pub fn build_place_search_path(query: &str, country_code: Option<&str>, lang: &str) -> String {
    let mut path = format!(
        "/v1/search?count={PLACE_SEARCH_FETCH}&format=json&language={lang}&name={}",
        urlencode_query(query.trim())
    );
    if let Some(code) = country_code.filter(|code| code.len() == 2) {
        path.push_str("&countryCode=");
        path.push_str(&code.to_ascii_uppercase());
    }
    path
}

/// Sort key of a place search result: outside the city, not a district seat,
/// then the larger population first.
type PlaceRank = (bool, bool, std::cmp::Reverse<u64>);

/// Populated places from an Open-Meteo search payload, each with the larger
/// areas it belongs to (`Moda` → `Kadıköy, İstanbul`) so equal names stay
/// apart. When the payload has places inside `city`, places outside it are
/// dropped (a district of another province is never a useful pick here);
/// when nothing matches the city, its name may not equal any admin area,
/// e.g. Los Angeles vs. California, every place is kept. Within the kept
/// set, district seats (a place named like its district) come before
/// villages, then by population; the best [`PLACE_SEARCH_LIMIT`] are kept.
#[must_use]
pub fn parse_place_suggestions(body: &str, city: &str) -> Vec<PlaceSuggestion> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(results) = root.get("results").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let city = opentaskbar_core::text::fold_search_text(city.trim());
    let mut ranked: Vec<(PlaceRank, PlaceSuggestion)> = results
        .iter()
        .filter(|entry| {
            // Capes, hills and other features are no place to read a forecast for.
            entry
                .get("feature_code")
                .and_then(|v| v.as_str())
                .is_none_or(|code| code.starts_with("PPL") || code.starts_with("ADM"))
        })
        .filter_map(|entry| {
            let text = |key: &str| {
                entry
                    .get(key)
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
            };
            let name = text("name")?;
            let latitude = entry.get("latitude")?.as_f64()?;
            let longitude = entry.get("longitude")?.as_f64()?;
            let mut areas: Vec<&str> = Vec::new();
            for key in ["admin2", "admin1"] {
                if let Some(area) = text(key)
                    && !area.eq_ignore_ascii_case(name)
                    && !areas.iter().any(|a| a.eq_ignore_ascii_case(area))
                {
                    areas.push(area);
                }
            }
            let folded = |key: &str| text(key).map(opentaskbar_core::text::fold_search_text);
            // Exact admin match, or the city followed by a suffix word
            // (`Los Angeles County` for the city `Los Angeles`).
            let in_city = !city.is_empty()
                && [folded("admin1"), folded("admin2")]
                    .into_iter()
                    .flatten()
                    .any(|area| {
                        area == city
                            || area
                                .strip_prefix(&city)
                                .is_some_and(|rest| rest.starts_with(' '))
                    });
            let seat = text("admin2").is_some_and(|area| area.eq_ignore_ascii_case(name));
            let population = entry
                .get("population")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let rank = (!in_city, !seat, std::cmp::Reverse(population));
            Some((
                rank,
                PlaceSuggestion {
                    name: name.to_owned(),
                    area: areas.join(", "),
                    latitude,
                    longitude,
                },
            ))
        })
        .collect();
    // The user's city is already picked above the district picker, so a
    // same-named district of another province is never what they mean: when
    // the payload has any in-city place, drop the rest instead of merely
    // ranking them lower.
    if ranked.iter().any(|(rank, _)| !rank.0) {
        ranked.retain(|(rank, _)| !rank.0);
    }
    // A district seat (the place named like its district, e.g. Kadıköy the
    // district) hides same-named villages elsewhere in the city (a village
    // also called Kadıköy inside Silivri): in a district picker the seat is
    // the place the user means, and two identical names only confuse.
    let seat_names: Vec<String> = ranked
        .iter()
        .filter(|(rank, _)| !rank.1)
        .map(|(_, place)| opentaskbar_core::text::fold_search_text(&place.name))
        .collect();
    if !seat_names.is_empty() {
        ranked.retain(|(rank, place)| {
            !rank.1 || !seat_names.contains(&opentaskbar_core::text::fold_search_text(&place.name))
        });
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked
        .into_iter()
        .map(|(_, place)| place)
        .take(PLACE_SEARCH_LIMIT)
        .collect()
}

/// Searches Open-Meteo for places named like `query` (blocking; call off the UI thread).
#[must_use]
pub fn search_places(
    query: &str,
    country_code: Option<&str>,
    city: &str,
    lang: &str,
) -> Vec<PlaceSuggestion> {
    if query.trim().chars().count() < 3 {
        // Open-Meteo prefix search needs at least three characters; shorter
        // queries only filter the already-fetched district list locally.
        return Vec::new();
    }
    let path = build_place_search_path(query, country_code, lang);
    winhttp_get("geocoding-api.open-meteo.com", &path, &[])
        .filter(|(status, _)| *status == 200)
        .map(|(_, body)| parse_place_suggestions(&body, city))
        .unwrap_or_default()
}

/// One XML attribute value from a single tag's text, e.g. `ref="123"`.
fn xml_attribute<'a>(tag: &'a str, attribute: &str) -> Option<&'a str> {
    let needle = format!("{attribute}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Refs of a relation's `subarea` members (its direct administrative
/// subdivisions), falling back to every relation member when none are tagged
/// `subarea`, de-duplicated in first-seen order. Pure parser for OSM API
/// relation payloads.
#[must_use]
pub fn parse_subarea_relation_refs(xml: &str) -> Vec<i64> {
    let mut subareas: Vec<i64> = Vec::new();
    let mut relations: Vec<i64> = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<member ") {
        let tag_and_rest = &rest[start..];
        let Some(end) = tag_and_rest.find('>') else {
            break;
        };
        let tag = &tag_and_rest[..end];
        if xml_attribute(tag, "type") == Some("relation")
            && let Some(reference) = xml_attribute(tag, "ref").and_then(|value| value.parse().ok())
        {
            relations.push(reference);
            if xml_attribute(tag, "role") == Some("subarea") {
                subareas.push(reference);
            }
        }
        rest = &tag_and_rest[end..];
    }
    let chosen = if subareas.is_empty() {
        relations
    } else {
        subareas
    };
    let mut refs: Vec<i64> = Vec::new();
    for reference in chosen {
        if !refs.contains(&reference) {
            refs.push(reference);
        }
    }
    refs
}

/// The city boundary relation id from a Nominatim boundary search payload:
/// the relation named like the city, else the first relation found.
#[must_use]
pub fn parse_city_relation_id(body: &str, city: &str) -> Option<i64> {
    let root = serde_json::from_str::<serde_json::Value>(body).ok()?;
    let entries = root.as_array()?;
    let folded_city = opentaskbar_core::text::fold_search_text(city.trim());
    let mut first_relation: Option<i64> = None;
    for entry in entries {
        if entry.get("osm_type").and_then(|value| value.as_str()) != Some("relation") {
            continue;
        }
        let Some(id) = entry
            .get("osm_id")
            .and_then(|value| value.as_i64().or_else(|| value.as_str()?.parse().ok()))
        else {
            continue;
        };
        if first_relation.is_none() {
            first_relation = Some(id);
        }
        let name = entry
            .get("name")
            .and_then(|value| value.as_str())
            .unwrap_or_default();
        if !folded_city.is_empty() && opentaskbar_core::text::fold_search_text(name) == folded_city
        {
            return Some(id);
        }
    }
    first_relation
}

/// Trimmed non-empty string field of a Nominatim entry, if present.
fn nominatim_text<'a>(entry: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    entry
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// Districts from a Nominatim lookup payload (one entry per subarea
/// relation), de-duplicated and sorted by folded name, labelled with the
/// city they belong to.
#[must_use]
pub fn parse_nominatim_districts(body: &str, city: &str) -> Vec<PlaceSuggestion> {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let Some(entries) = root.as_array() else {
        return Vec::new();
    };
    let coordinate = |entry: &serde_json::Value, key: &str| -> Option<f64> {
        match entry.get(key) {
            Some(serde_json::Value::Number(number)) => number.as_f64(),
            Some(serde_json::Value::String(text)) => text.trim().parse().ok(),
            _ => None,
        }
    };
    let mut places: Vec<PlaceSuggestion> = Vec::new();
    for entry in entries {
        // Boundary lookups carry type=administrative; skip any other feature
        // type when present, but keep entries that carry no type at all.
        if let Some(kind) = entry.get("type").and_then(|value| value.as_str())
            && kind != "administrative"
        {
            continue;
        }
        let name = nominatim_text(entry, "name").or_else(|| {
            entry
                .get("display_name")
                .and_then(|value| value.as_str())
                .map(|display| display.split(',').next().unwrap_or(display).trim())
                .filter(|value| !value.is_empty())
        });
        let (Some(name), Some(latitude), Some(longitude)) =
            (name, coordinate(entry, "lat"), coordinate(entry, "lon"))
        else {
            continue;
        };
        if !latitude.is_finite()
            || !longitude.is_finite()
            || !(-90.0..=90.0).contains(&latitude)
            || !(-180.0..=180.0).contains(&longitude)
        {
            continue;
        }
        let folded = opentaskbar_core::text::fold_search_text(name);
        if places
            .iter()
            .any(|place| opentaskbar_core::text::fold_search_text(&place.name) == folded)
        {
            continue;
        }
        places.push(PlaceSuggestion {
            name: name.to_owned(),
            area: city.trim().to_owned(),
            latitude,
            longitude,
        });
    }
    places.sort_by_cached_key(|place| opentaskbar_core::text::fold_search_text(&place.name));
    places
}

/// Every direct subdivision (district) of `city` with its centre coordinates,
/// fetched without typing anything: Nominatim finds the city boundary
/// relation, the OSM API lists its subarea members, and Nominatim resolves
/// each member's name and centre. Blocking; call off the UI thread. Returns
/// an empty list when any step fails (the typed search still works then).
#[must_use]
pub fn fetch_city_districts(city: &str, country_code: Option<&str>) -> Vec<PlaceSuggestion> {
    let city = city.trim();
    if city.is_empty() {
        return Vec::new();
    }
    let mut search_path = format!(
        "/search?q={}&class=boundary&type=administrative&format=jsonv2&limit=5",
        urlencode_query(city)
    );
    if let Some(code) = country_code.filter(|code| code.len() == 2) {
        search_path.push_str(&format!("&countrycodes={}", code.to_ascii_lowercase()));
    }
    let Some(relation_id) = winhttp_get("nominatim.openstreetmap.org", &search_path, &[])
        .filter(|(status, _)| *status == 200)
        .and_then(|(_, body)| parse_city_relation_id(&body, city))
    else {
        return Vec::new();
    };
    let Some((_, osm_xml)) = winhttp_get(
        "api.openstreetmap.org",
        &format!("/api/0.6/relation/{relation_id}"),
        &[],
    )
    .filter(|(status, _)| *status == 200) else {
        return Vec::new();
    };
    let mut refs = parse_subarea_relation_refs(&osm_xml);
    refs.truncate(200);
    let mut places: Vec<PlaceSuggestion> = Vec::new();
    for chunk in refs.chunks(50) {
        let ids = chunk
            .iter()
            .map(|reference| format!("R{reference}"))
            .collect::<Vec<_>>()
            .join(",");
        let path = format!("/lookup?osm_ids={ids}&format=jsonv2");
        if let Some((200, body)) = winhttp_get("nominatim.openstreetmap.org", &path, &[]) {
            places.extend(parse_nominatim_districts(&body, city));
        }
    }
    // Chunks can repeat a place; keep the first of each folded name.
    let mut seen: Vec<String> = Vec::new();
    places.retain(|place| {
        let folded = opentaskbar_core::text::fold_search_text(&place.name);
        if seen.contains(&folded) {
            false
        } else {
            seen.push(folded);
            true
        }
    });
    places.sort_by_cached_key(|place| opentaskbar_core::text::fold_search_text(&place.name));
    places.truncate(200);
    places
}

/// Upper bound of cities kept in the on-disk district cache.
const DISTRICT_CACHE_MAX_CITIES: usize = 32;
/// Hard byte ceiling for the on-disk district cache before reading/parsing.
const DISTRICT_CACHE_MAX_BYTES: usize = 1024 * 1024;

/// `country-code|city` key shared by the in-memory and on-disk district caches.
#[must_use]
pub fn districts_cache_key(city: &str, country_code: Option<&str>) -> String {
    format!(
        "{}|{}",
        country_code.unwrap_or_default().to_ascii_lowercase(),
        city.trim().to_lowercase()
    )
}

fn districts_cache_path() -> Option<std::path::PathBuf> {
    Some(opentaskbar_core::settings::app_data_dir().join("weather-districts.json"))
}

fn load_districts_cache() -> std::collections::HashMap<String, Vec<PlaceSuggestion>> {
    let Some(path) = districts_cache_path() else {
        return std::collections::HashMap::new();
    };
    load_json_cache(&path, DISTRICT_CACHE_MAX_BYTES, |raw| {
        let mut cache: std::collections::HashMap<String, Vec<PlaceSuggestion>> =
            serde_json::from_str(raw).ok()?;
        for places in cache.values_mut() {
            places.retain(|place| {
                !place.name.trim().is_empty()
                    && place.latitude.is_finite()
                    && place.longitude.is_finite()
                    && (-90.0..=90.0).contains(&place.latitude)
                    && (-180.0..=180.0).contains(&place.longitude)
            });
        }
        cache.retain(|_, places| !places.is_empty());
        if cache.len() > DISTRICT_CACHE_MAX_CITIES {
            let mut keys: Vec<String> = cache.keys().cloned().collect();
            keys.sort();
            for key in keys.into_iter().skip(DISTRICT_CACHE_MAX_CITIES) {
                cache.remove(&key);
            }
        }
        Some(cache)
    })
    .unwrap_or_default()
}

fn store_districts_cache(cache: &std::collections::HashMap<String, Vec<PlaceSuggestion>>) {
    let Some(path) = districts_cache_path() else {
        return;
    };
    let _ = store_json_cache(&path, cache);
}

/// [`fetch_city_districts`] with an on-disk cache: the first visit to a city
/// fetches its districts over the network, later visits (including after an
/// app restart) read them locally. Blocking; call off the UI thread.
#[must_use]
pub fn fetch_city_districts_cached(city: &str, country_code: Option<&str>) -> Vec<PlaceSuggestion> {
    let key = districts_cache_key(city, country_code);
    let mut cache = load_districts_cache();
    if let Some(hit) = cache.get(&key) {
        return hit.clone();
    }
    let places = fetch_city_districts(city, country_code);
    if !places.is_empty() {
        if cache.len() >= DISTRICT_CACHE_MAX_CITIES {
            cache.clear();
        }
        cache.insert(key, places.clone());
        store_districts_cache(&cache);
    }
    places
}

/// Cache key of a weather request: the city label, plus the coordinates of a
/// precise place so picking another district of the same city refetches.
#[must_use]
pub fn weather_request_key(
    city: &str,
    place: Option<&opentaskbar_core::settings::WeatherPlace>,
) -> String {
    let city = city.trim();
    match place {
        Some(place) if !city.is_empty() => {
            format!("{city} @{:.4},{:.4}", place.latitude, place.longitude)
        }
        _ => city.to_owned(),
    }
}

pub fn refresh_weather(
    cache: &Arc<Mutex<WeatherCache>>,
    city: &str,
    place: Option<&opentaskbar_core::settings::WeatherPlace>,
    force: bool,
) {
    refresh_weather_with_spawner(cache, city, place, force, spawn_named);
}

/// Clears the weather `loading` flag when the worker exits without reaching
/// its completion bookkeeping, including panic unwind, but only while this
/// request is still the current one: a newer city's in-flight request owns
/// the flag and must not be cleared by the stale worker's exit.
pub(crate) struct WeatherLoadingGuard {
    cache: Arc<Mutex<WeatherCache>>,
    request_key: String,
}

impl WeatherLoadingGuard {
    pub(crate) fn new(cache: Arc<Mutex<WeatherCache>>, request_key: String) -> Self {
        Self { cache, request_key }
    }
}

impl Drop for WeatherLoadingGuard {
    fn drop(&mut self) {
        // Recover a poisoned lock so a panic that happened while holding the
        // cache lock still cannot wedge `loading` forever.
        let mut guard = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if is_current_weather_request(&mut guard, &self.request_key) {
            guard.loading = false;
        }
    }
}

/// Age at which a weather reading is fetched again.
const WEATHER_REFRESH_INTERVAL: Duration = Duration::from_mins(30);

/// Whether a cached reading is due. Freshness lives in the cache, so whichever
/// dock ticks first fetches and the others reuse the answer.
fn cache_refresh_due(last: Option<Instant>, now: Instant, interval: Duration) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= interval)
}

pub(crate) fn refresh_weather_with_spawner<S>(
    cache: &Arc<Mutex<WeatherCache>>,
    city: &str,
    place: Option<&opentaskbar_core::settings::WeatherPlace>,
    force: bool,
    spawn: S,
) where
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let city = city.trim();
    if city.is_empty() {
        if let Ok(mut g) = cache.lock() {
            *g = WeatherCache::default();
        }
        return;
    }
    // The worker checks its answer against this same key, so a reply for the
    // city centre never lands on a district request (or the other way round).
    let request_key = weather_request_key(city, place);
    let lang_prefix = loc::language()
        .split(['-', '_'])
        .next()
        .filter(|s| s.len() == 2)
        .unwrap_or("en")
        .to_ascii_lowercase();
    let (should, cached_geo) = if let Ok(mut g) = cache.lock() {
        let changed = set_requested_city(&mut g, &request_key);
        let stale = cache_refresh_due(g.last_fetch, Instant::now(), WEATHER_REFRESH_INTERVAL);
        // Coordinates resolved for this exact city and language are reused instead of
        // geocoding the same name on every refresh.
        let cached_geo = reusable_geocode(&g, &request_key, &lang_prefix);
        // A new location always fetches, even while an older request is in
        // flight: that reply no longer matches the key and is dropped.
        if changed || (!g.loading && (force || stale)) {
            g.loading = true;
            (true, cached_geo)
        } else {
            (false, cached_geo)
        }
    } else {
        return;
    };
    if !should {
        return;
    }
    let worker_cache = Arc::clone(cache);
    let city_owned = city.to_owned();
    // A district or detected position skips geocoding the city name.
    let place = place.filter(|place| place.is_valid()).map(|place| {
        (
            place.name.trim().to_owned(),
            place.latitude,
            place.longitude,
        )
    });
    let spawned = spawn(
        "opentaskbar-weather".into(),
        Box::new(move || {
            let _loading_guard =
                WeatherLoadingGuard::new(Arc::clone(&worker_cache), request_key.clone());
            let geo = place.or(cached_geo).or_else(|| {
                let (geo_path, country_hint) =
                    build_weather_geocode_path(&city_owned, &lang_prefix);
                winhttp_get("geocoding-api.open-meteo.com", &geo_path, &[])
                    .filter(|(st, _)| *st == 200)
                    .and_then(|(_, body)| {
                        select_geocode_result(&body, &city_owned, country_hint.as_deref())
                    })
            });
            // Remember resolved coordinates so the next refresh of this city skips geocoding.
            if let Some((place_name, lat, lon)) = geo.as_ref()
                && let Ok(mut g) = worker_cache.lock()
                && is_current_weather_request(&mut g, &request_key)
            {
                g.geocoded_place = Some(GeocodedPlace {
                    request_key: request_key.clone(),
                    language: lang_prefix.clone(),
                    place_name: place_name.clone(),
                    latitude: *lat,
                    longitude: *lon,
                });
            }

            let parsed = geo.and_then(|(place_name, lat, lon)| {
                let (st, body) = winhttp_get(
                    "api.open-meteo.com",
                    &weather_forecast_path(&[(lat, lon)]),
                    &[],
                )?;
                if st != 200 {
                    return None;
                }
                let root: serde_json::Value = serde_json::from_str(&body).ok()?;
                parse_weather_reading(&root, place_name)
            });

            finish_weather_fetch(&worker_cache, &request_key, parsed);
        }),
    )
    .is_ok();
    if !spawned && let Ok(mut g) = cache.lock() {
        g.loading = false;
    }
}

/// One parsed Open-Meteo forecast payload, ready to be written into a cache.
struct WeatherReading {
    place: String,
    temp: String,
    temp_val: f64,
    condition: String,
    is_rain: bool,
    kind: WeatherKind,
    feels: String,
    feels_val: f64,
    humidity: String,
    wind: String,
    wind_val: f64,
    today_range: String,
    today_hi_c: Option<f64>,
    today_lo_c: Option<f64>,
    forecast: Vec<(String, String, String)>,
    forecast_hi_lo: Vec<(Option<f64>, Option<f64>)>,
    forecast_kinds: Vec<WeatherKind>,
    hourly: Vec<WeatherHourlyPoint>,
    utc_offset_secs: Option<i32>,
    wmo_code: i64,
}

impl WeatherReading {
    /// Writes the reading into `cache`. Only a successful payload updates
    /// `last_fetch`; a failed one keeps the previous reading for a stale banner.
    fn apply(self, cache: &mut WeatherCache) {
        cache.last_fetch = Some(Instant::now());
        cache.city = self.place;
        cache.temp_c = self.temp;
        cache.temp_c_val = Some(self.temp_val);
        cache.condition = self.condition;
        cache.is_rain = self.is_rain;
        cache.kind = self.kind;
        cache.feels_like = self.feels;
        cache.feels_like_c_val = Some(self.feels_val);
        cache.humidity = self.humidity;
        cache.wind = self.wind;
        cache.wind_kmh_val = Some(self.wind_val);
        cache.today_range = self.today_range;
        cache.today_hi_c = self.today_hi_c;
        cache.today_lo_c = self.today_lo_c;
        cache.forecast_days = self.forecast;
        cache.forecast_hi_lo_c = self.forecast_hi_lo;
        cache.forecast_kinds = self.forecast_kinds;
        cache.hourly = self.hourly;
        cache.utc_offset_secs = self.utc_offset_secs;
        cache.wmo_code = Some(self.wmo_code);
        cache.fetch_failed = false;
    }
}

/// Parses one forecast payload. `place_name` is the display name resolved by
/// geocoding (or the configured place name).
fn parse_weather_reading(root: &serde_json::Value, place_name: String) -> Option<WeatherReading> {
    let cur = root.get("current")?;
    let temp = cur.get("temperature_2m")?.as_f64()?;
    let feels = cur
        .get("apparent_temperature")
        .and_then(|v| v.as_f64())
        .unwrap_or(temp);
    let hum = cur
        .get("relative_humidity_2m")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let wind = cur
        .get("wind_speed_10m")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let code = cur
        .get("weather_code")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let (cond, is_rain) = describe_wmo(code);
    let kind = weather_kind_from_wmo(code);

    let daily = root.get("daily");
    let times = daily.and_then(|d| d.get("time")).and_then(|v| v.as_array());
    let maxs = daily
        .and_then(|d| d.get("temperature_2m_max"))
        .and_then(|v| v.as_array());
    let mins = daily
        .and_then(|d| d.get("temperature_2m_min"))
        .and_then(|v| v.as_array());
    let codes = daily
        .and_then(|d| d.get("weather_code"))
        .and_then(|v| v.as_array());

    let today_hi_c = maxs.and_then(|a| a.first()).and_then(|v| v.as_f64());
    let today_lo_c = mins.and_then(|a| a.first()).and_then(|v| v.as_f64());
    let today_range = match (today_hi_c, today_lo_c) {
        (Some(hi), Some(lo)) => format!("{}° / {}°", hi.round() as i32, lo.round() as i32),
        _ => String::new(),
    };

    let mut forecast = Vec::new();
    let mut forecast_hi_lo = Vec::new();
    let mut forecast_kinds = Vec::new();
    if let (Some(ts), Some(mxs), Some(mns), Some(cds)) = (times, maxs, mins, codes) {
        let n = ts.len().min(mxs.len()).min(mns.len()).min(cds.len());
        for i in 1..n.min(6) {
            let date_str = ts[i].as_str().unwrap_or("");
            let day_lbl = if i == 1 {
                loc::t("WeatherTomorrow").to_owned()
            } else if let Some((y, rest)) = date_str.split_once('-')
                && let Some((m, d)) = rest.split_once('-')
                && let (Ok(yi), Ok(mi), Ok(di)) =
                    (y.parse::<i32>(), m.parse::<u32>(), d.parse::<u32>())
            {
                let wd = weekday_of(yi, mi, di);
                weekday_short_name(wd)
            } else {
                date_str.to_owned()
            };
            let code = cds[i].as_i64().unwrap_or(-1);
            let (dc, _) = describe_wmo(code);
            forecast_kinds.push(weather_kind_from_wmo(code));
            let hi = mxs[i].as_f64().unwrap_or(0.0).round() as i32;
            let lo = mns[i].as_f64().unwrap_or(0.0).round() as i32;
            forecast.push((day_lbl, dc, format!("{hi}° / {lo}°")));
            forecast_hi_lo.push((mxs[i].as_f64(), mns[i].as_f64()));
        }
    }

    let hourly = parse_weather_hourly(root);
    let utc_offset_secs = root
        .get("utc_offset_seconds")
        .and_then(serde_json::Value::as_i64)
        .and_then(|secs| i32::try_from(secs).ok())
        .filter(|secs| secs.abs() <= 14 * 3600);

    Some(WeatherReading {
        place: place_name,
        temp: format!("{}°", temp.round() as i32),
        temp_val: temp,
        condition: cond,
        is_rain,
        kind,
        feels: format!("{}°", feels.round() as i32),
        feels_val: feels,
        humidity: format!("{}%", hum.round() as i32),
        wind: format_wind_kmh(wind),
        wind_val: wind,
        today_range,
        today_hi_c,
        today_lo_c,
        forecast,
        forecast_hi_lo,
        forecast_kinds,
        hourly,
        utc_offset_secs,
        wmo_code: code,
    })
}

/// Open-Meteo forecast path for one or more coordinates. A comma-separated
/// list is answered by one request whose JSON is an array of per-coordinate
/// objects in request order, which lets every extra city share a call.
fn weather_forecast_path(coords: &[(f64, f64)]) -> String {
    let latitude = coords
        .iter()
        .map(|(lat, _)| format!("{lat:.3}"))
        .collect::<Vec<_>>()
        .join(",");
    let longitude = coords
        .iter()
        .map(|(_, lon)| format!("{lon:.3}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "/v1/forecast?latitude={latitude}&longitude={longitude}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&hourly=temperature_2m,weather_code,precipitation_probability&daily=weather_code,temperature_2m_max,temperature_2m_min&forecast_days=6&forecast_hours=12&timezone=auto"
    )
}

/// Finishes one weather request: clears `loading`, applies a parsed reading, or
/// flags the failure while keeping the previous reading. A reply for a city
/// that is no longer requested is dropped without touching the cache.
fn finish_weather_fetch(
    cache: &Arc<Mutex<WeatherCache>>,
    request_key: &str,
    reading: Option<WeatherReading>,
) {
    let Ok(mut g) = cache.lock() else {
        return;
    };
    if !is_current_weather_request(&mut g, request_key) {
        return;
    }
    g.loading = false;
    match reading {
        Some(reading) => reading.apply(&mut g),
        // Keep any previously cached reading so the flyout can show it next to
        // a stale/delayed banner; a failed fetch must stay retryable.
        None => g.fetch_failed = true,
    }
}

/// Refreshes several extra-city caches with one forecast request. Geocoding
/// stays per city (the search API resolves one name per call), but every
/// resolved coordinate shares the forecast call. Each cache keeps its own
/// request key, loading flag and failure state, so one city's failure never
/// overwrites another city's data.
pub fn refresh_weather_extra_batch(entries: &[(String, Arc<Mutex<WeatherCache>>)]) {
    refresh_weather_extra_batch_with_spawner(entries, spawn_named);
}

/// Clears the loading flags a batch set when the worker leaves without
/// finishing every city, so a panic cannot strand caches in `loading=true`
/// and stop later refreshes from scheduling.
pub(super) struct WeatherBatchLoadingGuard(pub(super) Vec<(Arc<Mutex<WeatherCache>>, String)>);

impl Drop for WeatherBatchLoadingGuard {
    fn drop(&mut self) {
        for (cache, request_key) in &self.0 {
            if let Ok(mut g) = cache.lock()
                && is_current_weather_request(&mut g, request_key)
            {
                g.loading = false;
            }
        }
    }
}

pub(crate) fn refresh_weather_extra_batch_with_spawner<S>(
    entries: &[(String, Arc<Mutex<WeatherCache>>)],
    spawn: S,
) where
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let mut due: Vec<(String, Arc<Mutex<WeatherCache>>, String)> = Vec::new();
    for (city, cache) in entries {
        let city = city.trim();
        if city.is_empty() {
            continue;
        }
        let request_key = weather_request_key(city, None);
        let should = if let Ok(mut g) = cache.lock() {
            let changed = set_requested_city(&mut g, &request_key);
            let stale = cache_refresh_due(g.last_fetch, Instant::now(), WEATHER_REFRESH_INTERVAL);
            if changed || (!g.loading && stale) {
                g.loading = true;
                true
            } else {
                false
            }
        } else {
            false
        };
        if should {
            due.push((city.to_owned(), Arc::clone(cache), request_key));
        }
    }
    if due.is_empty() {
        return;
    }
    // Kept for the spawn-failure path below: once the worker owns `due`, only
    // these clones remain to clear the loading flags.
    let fallback: Vec<Arc<Mutex<WeatherCache>>> =
        due.iter().map(|(_, cache, _)| Arc::clone(cache)).collect();
    let lang_prefix = loc::language()
        .split(['-', '_'])
        .next()
        .filter(|s| s.len() == 2)
        .unwrap_or("en")
        .to_ascii_lowercase();
    let spawned = spawn(
        "opentaskbar-weather".into(),
        Box::new(move || {
            // Lives inside the worker: a panic there must clear the loading
            // flags, and a normal finish keeps them until every city is done.
            let _loading_guard = WeatherBatchLoadingGuard(
                due.iter()
                    .map(|(_, cache, request_key)| (Arc::clone(cache), request_key.clone()))
                    .collect(),
            );
            let mut resolved = Vec::new();
            for (city, cache, request_key) in due {
                let (geo_path, country_hint) = build_weather_geocode_path(&city, &lang_prefix);
                let geo = winhttp_get("geocoding-api.open-meteo.com", &geo_path, &[])
                    .filter(|(st, _)| *st == 200)
                    .and_then(|(_, body)| {
                        select_geocode_result(&body, &city, country_hint.as_deref())
                    });
                match geo {
                    Some((place_name, lat, lon)) => {
                        resolved.push((cache, request_key, place_name, lat, lon));
                    }
                    None => finish_weather_fetch(&cache, &request_key, None),
                }
            }
            if resolved.is_empty() {
                return;
            }
            let coords: Vec<(f64, f64)> = resolved
                .iter()
                .map(|(_, _, _, lat, lon)| (*lat, *lon))
                .collect();
            let payload = winhttp_get("api.open-meteo.com", &weather_forecast_path(&coords), &[])
                .filter(|(st, _)| *st == 200)
                .and_then(|(_, body)| serde_json::from_str::<serde_json::Value>(&body).ok());
            let mut items = match payload {
                Some(serde_json::Value::Array(items)) => items,
                Some(item) if resolved.len() == 1 => vec![item],
                _ => Vec::new(),
            };
            for (index, (cache, request_key, place_name, _, _)) in resolved.into_iter().enumerate()
            {
                let reading = items
                    .get_mut(index)
                    .and_then(|root| parse_weather_reading(root, place_name));
                finish_weather_fetch(&cache, &request_key, reading);
            }
        }),
    )
    .is_ok();
    if !spawned {
        // The worker never started, so nothing will clear the flags.
        for cache in fallback {
            if let Ok(mut g) = cache.lock() {
                g.loading = false;
            }
        }
    }
}
// --- AI Provider Usage & Balance (exact `AiSecretStore.cs` DPAPI + `AiUsageService.cs`) ---

/// One forecast day: `(day label, condition, high/low)`, matches `WeatherCache::forecast_days`.
pub type WeatherDay = (String, String, String);

/// Parses Open-Meteo `daily` arrays into `(weekday, condition, "Hi° / Lo°")` rows.
pub fn parse_weather_forecast(root: &serde_json::Value) -> Vec<WeatherDay> {
    let mut rows = Vec::new();
    let Some(daily) = root.get("daily") else {
        return rows;
    };
    let times = daily.get("time").and_then(|v| v.as_array());
    let maxs = daily.get("temperature_2m_max").and_then(|v| v.as_array());
    let mins = daily.get("temperature_2m_min").and_then(|v| v.as_array());
    let codes = daily.get("weather_code").and_then(|v| v.as_array());
    if let (Some(ts), Some(mxs), Some(mns), Some(cds)) = (times, maxs, mins, codes) {
        let n = ts.len().min(mxs.len()).min(mns.len()).min(cds.len());
        for i in 1..n.min(4) {
            let date_str = ts[i].as_str().unwrap_or("");
            let label = if i == 1 {
                loc::t(loc::Key::WeatherTomorrow).to_owned()
            } else if let Some((y, rest)) = date_str.split_once('-')
                && let Some((m, d)) = rest.split_once('-')
                && let (Ok(yi), Ok(mi), Ok(di)) =
                    (y.parse::<i32>(), m.parse::<u32>(), d.parse::<u32>())
            {
                const SHORT_DAY_KEYS: [&str; 7] = [
                    "WidgetWeekdayShortSun",
                    "WidgetWeekdayShortMon",
                    "WidgetWeekdayShortTue",
                    "WidgetWeekdayShortWed",
                    "WidgetWeekdayShortThu",
                    "WidgetWeekdayShortFri",
                    "WidgetWeekdayShortSat",
                ];
                let wd = weekday_of(yi, mi, di) as usize;
                SHORT_DAY_KEYS
                    .get(wd)
                    .map_or_else(|| date_str.to_owned(), |key| loc::t(*key).to_owned())
            } else {
                date_str.to_owned()
            };
            let (cond, _) = describe_wmo(cds[i].as_i64().unwrap_or(0));
            let hi = mxs[i].as_f64().unwrap_or(0.0).round() as i32;
            let lo = mns[i].as_f64().unwrap_or(0.0).round() as i32;
            rows.push((label, cond, format!("{hi}° / {lo}°")));
        }
    }
    rows.truncate(3);
    rows
}

#[cfg(test)]
mod loading_guard_tests {
    use super::*;

    #[test]
    fn guard_drop_clears_loading_for_the_current_request() {
        let cache = Arc::new(Mutex::new(WeatherCache {
            requested_city: "Ankara".to_owned(),
            loading: true,
            ..Default::default()
        }));
        let guard = WeatherLoadingGuard::new(Arc::clone(&cache), "Ankara".to_owned());
        drop(guard);
        assert!(!cache.lock().unwrap().loading);
    }

    #[test]
    fn guard_drop_leaves_a_newer_request_loading_alone() {
        // The worker for city A exits (panic) after the user moved to city B,
        // whose request is still in flight and owns `loading`.
        let cache = Arc::new(Mutex::new(WeatherCache {
            requested_city: "Izmir".to_owned(),
            loading: true,
            ..Default::default()
        }));
        let guard = WeatherLoadingGuard::new(Arc::clone(&cache), "Ankara".to_owned());
        drop(guard);
        assert!(cache.lock().unwrap().loading);
    }
}

#[cfg(test)]
mod shared_cache_tests {
    use super::*;

    #[test]
    fn second_dock_tick_does_not_refetch_fresh_cache() {
        let now = Instant::now();
        let interval = WEATHER_REFRESH_INTERVAL;
        assert!(cache_refresh_due(None, now, interval));
        assert!(!cache_refresh_due(Some(now), now, interval));
        assert!(cache_refresh_due(Some(now), now + interval, interval));

        let cache = Arc::new(Mutex::new(WeatherCache::default()));
        let fetches = std::cell::Cell::new(0);
        let tick = || {
            refresh_weather_with_spawner(&cache, "Ankara", None, false, |_, _| {
                fetches.set(fetches.get() + 1);
                Ok(())
            });
        };
        tick();
        {
            let mut guard = cache.lock().expect("cache");
            guard.loading = false;
            guard.last_fetch = Some(Instant::now());
        }
        tick();
        assert_eq!(fetches.get(), 1);
    }

    #[test]
    fn resolved_geocode_is_reused_only_for_the_same_city_and_language() {
        let mut cache = WeatherCache {
            geocoded_place: Some(GeocodedPlace {
                request_key: "Ankara".to_owned(),
                language: "tr".to_owned(),
                place_name: "Ankara".to_owned(),
                latitude: 39.93,
                longitude: 32.86,
            }),
            ..WeatherCache::default()
        };
        assert_eq!(
            reusable_geocode(&cache, "ankara", "tr"),
            Some(("Ankara".to_owned(), 39.93, 32.86))
        );
        // Another language or city never reuses the coordinates.
        assert_eq!(reusable_geocode(&cache, "Ankara", "en"), None);
        assert_eq!(reusable_geocode(&cache, "Izmir", "tr"), None);
        // Changing the requested city drops the cached coordinates.
        assert!(set_requested_city(&mut cache, "Izmir"));
        assert_eq!(reusable_geocode(&cache, "Ankara", "tr"), None);
    }
}

#[cfg(test)]
mod extra_batch_tests {
    use super::*;

    #[test]
    fn one_worker_serves_every_due_extra_city() {
        let a = Arc::new(Mutex::new(WeatherCache::default()));
        let b = Arc::new(Mutex::new(WeatherCache::default()));
        let entries = [
            ("Ankara".to_owned(), Arc::clone(&a)),
            ("Izmir".to_owned(), Arc::clone(&b)),
        ];
        let mut spawned = 0;
        refresh_weather_extra_batch_with_spawner(&entries, |name, _work| {
            assert_eq!(name, "opentaskbar-weather");
            spawned += 1;
            Ok(())
        });
        assert_eq!(spawned, 1, "one request worker for both cities");
        assert!(a.lock().unwrap().loading);
        assert!(b.lock().unwrap().loading);
        assert_eq!(a.lock().unwrap().requested_city, "Ankara");
        assert_eq!(b.lock().unwrap().requested_city, "Izmir");

        // While the batch is in flight, the next tick is coalesced.
        refresh_weather_extra_batch_with_spawner(&entries, |_, _| {
            spawned += 1;
            Ok(())
        });
        assert_eq!(spawned, 1);
    }

    #[test]
    fn spawn_failure_clears_loading_for_every_batched_city() {
        let a = Arc::new(Mutex::new(WeatherCache::default()));
        let b = Arc::new(Mutex::new(WeatherCache::default()));
        let entries = [
            ("Ankara".to_owned(), Arc::clone(&a)),
            ("Izmir".to_owned(), Arc::clone(&b)),
        ];
        refresh_weather_extra_batch_with_spawner(&entries, |_, _| {
            Err(std::io::Error::other("simulated thread spawn failure"))
        });
        assert!(!a.lock().unwrap().loading);
        assert!(!b.lock().unwrap().loading);
    }

    #[test]
    fn forecast_path_carries_every_coordinate_in_one_request() {
        let path = weather_forecast_path(&[(52.52, 13.41), (48.8566, 2.3522)]);
        assert!(path.contains("latitude=52.520,48.857"));
        assert!(path.contains("longitude=13.410,2.352"));
        assert_eq!(path.matches("/v1/forecast?").count(), 1);
    }

    #[test]
    fn a_forecast_payload_maps_into_the_cache_reading() {
        let root = serde_json::json!({
            "current": {
                "temperature_2m": 7.4,
                "apparent_temperature": 5.0,
                "relative_humidity_2m": 80,
                "weather_code": 3,
                "wind_speed_10m": 12.0
            },
            "daily": {
                "time": ["2026-12-20", "2026-12-21"],
                "temperature_2m_max": [9.0, 10.0],
                "temperature_2m_min": [1.0, 2.0],
                "weather_code": [3, 2]
            }
        });
        let reading = parse_weather_reading(&root, "Ankara".to_owned()).expect("payload parses");
        let mut cache = WeatherCache::default();
        reading.apply(&mut cache);
        assert_eq!(cache.city, "Ankara");
        assert_eq!(cache.temp_c, "7°");
        assert_eq!(cache.temp_c_val, Some(7.4));
        assert_eq!(cache.humidity, "80%");
        assert_eq!(cache.forecast_days.len(), 1);
        assert!(cache.last_fetch.is_some());
        assert!(!cache.fetch_failed);

        // A payload without current conditions is rejected, so its cache keeps
        // the previous reading and only flags the failure.
        assert!(parse_weather_reading(&serde_json::json!({}), "Ankara".to_owned()).is_none());
    }

    #[test]
    fn a_finished_batch_reply_leaves_another_city_request_alone() {
        let a = Arc::new(Mutex::new(WeatherCache {
            requested_city: "Ankara".to_owned(),
            loading: true,
            ..Default::default()
        }));
        let b = Arc::new(Mutex::new(WeatherCache {
            requested_city: "Izmir".to_owned(),
            loading: true,
            ..Default::default()
        }));
        finish_weather_fetch(&a, "Ankara", None);
        let g = a.lock().unwrap();
        assert!(!g.loading);
        assert!(g.fetch_failed);
        drop(g);
        // Ankara's failed reply must not end (or fail) Izmir's request.
        finish_weather_fetch(&b, "Ankara", None);
        let g = b.lock().unwrap();
        assert!(g.loading);
        assert!(!g.fetch_failed);
        drop(g);
    }
}

#[cfg(test)]
mod hourly_and_failure_tests {
    use super::*;

    fn hourly_root() -> serde_json::Value {
        serde_json::json!({
            "current": { "time": "2026-12-15T15:00" },
            "hourly": {
                "time": [
                    "2026-12-15T13:00", "2026-12-15T14:00", "2026-12-15T15:00",
                    "2026-12-15T16:00", "2026-12-15T17:00", "2026-12-15T18:00",
                    "2026-12-15T19:00", "2026-12-15T20:00", "2026-12-15T21:00",
                    "2026-12-15T22:00", "2026-12-15T23:00", "2026-12-16T00:00",
                    "2026-12-16T01:00"
                ],
                "temperature_2m": [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0],
                "weather_code": [0, 1, 2, 61, 71, 95, 0, 1, 2, 3, 45, 51, 80],
                "precipitation_probability": [0, 10, 20, 101, -5, null, 50, 60, 70, 80, 90, 100, 0]
            }
        })
    }

    #[test]
    fn hourly_skips_past_hours_and_builds_points() {
        let points = parse_weather_hourly(&hourly_root());
        assert_eq!(points.len(), 8);
        assert_eq!(points[0].hour_label, "15:00");
        assert_eq!(points[0].temp_c, 3.0);
        assert_eq!(points[0].kind, WeatherKind::Cloudy);
        assert_eq!(points[0].precip_prob, Some(20));
        // Clamping: 101 -> 100, -5 -> 0, null -> None.
        assert_eq!(points[1].precip_prob, Some(100));
        assert_eq!(points[2].precip_prob, Some(0));
        assert_eq!(points[3].precip_prob, None);
        // WMO mapping.
        assert_eq!(points[1].kind, WeatherKind::Rain);
        assert_eq!(points[2].kind, WeatherKind::Snow);
        assert_eq!(points[3].kind, WeatherKind::Storm);
        // Hour labels stay "HH:MM".
        assert_eq!(points[7].hour_label, "22:00");
    }

    #[test]
    fn hourly_caps_at_eight_points() {
        let root = serde_json::json!({
            "hourly": {
                "time": (0..24).map(|h| format!("2026-12-15T{h:02}:00")).collect::<Vec<_>>(),
                "temperature_2m": vec![10.0; 24],
                "weather_code": vec![0; 24]
            }
        });
        let points = parse_weather_hourly(&root);
        assert_eq!(points.len(), 8);
        assert_eq!(points[0].hour_label, "00:00");
    }

    #[test]
    fn hourly_falls_back_to_index_zero_without_current_time() {
        let mut root = hourly_root();
        root["current"] = serde_json::Value::Null;
        let points = parse_weather_hourly(&root);
        assert_eq!(points[0].hour_label, "13:00");
    }

    #[test]
    fn hourly_label_falls_back_to_trimmed_raw_string() {
        let root = serde_json::json!({
            "hourly": {
                "time": ["1500 raw"],
                "temperature_2m": [4.5],
                "weather_code": [0]
            }
        });
        let points = parse_weather_hourly(&root);
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].hour_label, "1500 raw");
    }

    #[test]
    fn hourly_skips_non_finite_and_missing_temps() {
        let root = serde_json::json!({
            "hourly": {
                "time": ["2026-12-15T10:00", "2026-12-15T11:00", "2026-12-15T12:00"],
                "temperature_2m": ["not-a-number", null, 7.5],
                "weather_code": [0, 0, 0]
            }
        });
        let points = parse_weather_hourly(&root);
        assert_eq!(points.len(), 1);
        assert_eq!(points[0].temp_c, 7.5);
    }

    #[test]
    fn hourly_returns_empty_when_missing_or_malformed() {
        assert_eq!(parse_weather_hourly(&serde_json::json!({})).len(), 0);
        assert_eq!(
            parse_weather_hourly(&serde_json::json!({ "hourly": "nope" })).len(),
            0
        );
        assert_eq!(
            parse_weather_hourly(&serde_json::json!({ "hourly": { "time": "nope" } })).len(),
            0
        );
        assert_eq!(
            parse_weather_hourly(&serde_json::json!({
                "hourly": { "time": ["2026-12-15T10:00"] }
            }))
            .len(),
            0
        );
    }

    #[test]
    fn set_requested_city_resets_hourly_failure_and_wmo_code() {
        let mut cache = WeatherCache {
            requested_city: "Ankara".to_owned(),
            ..Default::default()
        };
        cache.hourly = vec![WeatherHourlyPoint {
            hour_label: "15:00".to_owned(),
            temp_c: 3.0,
            kind: WeatherKind::Clear,
            precip_prob: Some(10),
        }];
        cache.fetch_failed = true;
        cache.wmo_code = Some(61);
        assert!(set_requested_city(&mut cache, "Izmir"));
        assert_eq!(cache.hourly.len(), 0);
        assert!(!cache.fetch_failed);
        assert!(cache.wmo_code.is_none());
    }
}
