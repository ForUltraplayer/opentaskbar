//! Prayer Times (`prayer` widget) data pipeline.
//!
//! Aladhan `timingsByCity` retrieval through the existing in-process WinHTTP helper (no API
//! key), a two-day minified disk cache under the shared app-data directory, six-period
//! selection math, reminder eligibility, and the Windows system `icu.dll` calendar used to
//! resolve the selected city's civil date (with a cached-offset fallback). Nothing here
//! runs before the widget is enabled; the runtime state is owned by `widgets::model`.

use crate::telemetry::*;

/// One of the six daily prayer timetable boundaries.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum PrayerPeriod {
    Fajr,
    Sunrise,
    Dhuhr,
    Asr,
    Maghrib,
    Isha,
}

impl PrayerPeriod {
    pub const ALL: [PrayerPeriod; 6] = [
        PrayerPeriod::Fajr,
        PrayerPeriod::Sunrise,
        PrayerPeriod::Dhuhr,
        PrayerPeriod::Asr,
        PrayerPeriod::Maghrib,
        PrayerPeriod::Isha,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// Locale catalog key of the period's display name (Turkish renders Fajr as İmsak).
    pub fn locale_key(self) -> &'static str {
        match self {
            PrayerPeriod::Fajr => "PrayerFajr",
            PrayerPeriod::Sunrise => "PrayerSunrise",
            PrayerPeriod::Dhuhr => "PrayerDhuhr",
            PrayerPeriod::Asr => "PrayerAsr",
            PrayerPeriod::Maghrib => "PrayerMaghrib",
            PrayerPeriod::Isha => "PrayerIsha",
        }
    }

    pub fn localized(self) -> String {
        loc::t(self.locale_key()).to_owned()
    }

    /// Aladhan `timings` JSON field of this boundary.
    pub fn api_field(self) -> &'static str {
        match self {
            PrayerPeriod::Fajr => "Fajr",
            PrayerPeriod::Sunrise => "Sunrise",
            PrayerPeriod::Dhuhr => "Dhuhr",
            PrayerPeriod::Asr => "Asr",
            PrayerPeriod::Maghrib => "Maghrib",
            PrayerPeriod::Isha => "Isha",
        }
    }
}

/// Aladhan calculation-method table: `(id, locale key)`. The nine methods the drawer offers.
pub const PRAYER_METHODS: [(u8, &str); 9] = [
    (3, "PrayerMethodMwl"),
    (2, "PrayerMethodIsna"),
    (5, "PrayerMethodEgypt"),
    (1, "PrayerMethodKarachi"),
    (4, "PrayerMethodUmmAlQura"),
    (11, "PrayerMethodMuis"),
    (12, "PrayerMethodUoif"),
    (13, "PrayerMethodDiyanet"),
    (14, "PrayerMethodRussia"),
];

/// Auto calculation method for a country: TR 13 Diyanet; SA 4 Umm al-Qura; US/CA 2 ISNA;
/// EG 5 Egyptian; PK 1 Karachi; SG 11 MUIS; FR 12 UOIF; RU 14 Russia; otherwise 3 MWL.
pub fn auto_prayer_method(country: &str) -> u8 {
    match country.trim().to_ascii_uppercase().as_str() {
        "TR" => 13,
        "SA" => 4,
        "US" | "CA" => 2,
        "EG" => 5,
        "PK" => 1,
        "SG" => 11,
        "FR" => 12,
        "RU" => 14,
        _ => 3,
    }
}

/// Locale key of a calculation method (`None` when the id is not one of the nine).
pub fn prayer_method_key(id: u8) -> Option<&'static str> {
    PRAYER_METHODS
        .iter()
        .find(|(mid, _)| *mid == id)
        .map(|(_, key)| *key)
}

/// Resolved Aladhan method for a settings pair (manual override or auto by country).
pub fn resolved_prayer_method(country: &str, manual: Option<u8>) -> u8 {
    manual.unwrap_or_else(|| auto_prayer_method(country))
}

// ---- Pure date/time helpers (proleptic Gregorian, days-from-civil algorithm) ----

/// Days since 1970-01-01 for a civil date (core owns the canonical algorithm).
fn civil_days(y: i64, m: u64, d: u64) -> i64 {
    opentaskbar_core::days_from_civil(y, m as i64, d as i64)
}

/// Civil date triple for days since 1970-01-01.
fn civil_triple(days: i64) -> (i64, u64, u64) {
    let (y, m, d) = opentaskbar_core::civil_from_days(days);
    (y, m as u64, d as u64)
}

/// `YYYY-MM-DD` for a `(year, month, day)` triple, or `None` when out of range.
pub fn civil_date_string(y: i64, m: u64, d: u64) -> Option<String> {
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d == 0 || d > civil_month_days(y, m) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Parses a `YYYY-MM-DD` civil date into its numeric triple.
pub fn parse_civil_date(date: &str) -> Option<(i64, u64, u64)> {
    let (y, rest) = date.split_once('-')?;
    let (m, d) = rest.split_once('-')?;
    let (y, m, d) = (
        y.parse::<i64>().ok()?,
        m.parse::<u64>().ok()?,
        d.parse::<u64>().ok()?,
    );
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d == 0 || d > civil_month_days(y, m) {
        return None;
    }
    Some((y, m, d))
}

/// Number of days in one civil month (leap-year aware).
fn civil_month_days(y: i64, m: u64) -> u64 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (civil_days(ny, nm, 1) - civil_days(y, m, 1)) as u64
}

/// The next civil date after `YYYY-MM-DD`.
pub fn next_civil_date(date: &str) -> Option<String> {
    let (y, m, d) = parse_civil_date(date)?;
    let (ny, nm, nd) = civil_triple(civil_days(y, m, d) + 1);
    civil_date_string(ny, nm, nd)
}

/// `DD-MM-YYYY` path segment Aladhan expects for a `YYYY-MM-DD` civil date.
pub fn aladhan_date_segment(date: &str) -> Option<String> {
    let (y, m, d) = parse_civil_date(date)?;
    Some(format!("{d:02}-{m:02}-{y:04}"))
}

/// UTC seconds now (`None` only when the wall clock is before the Unix epoch).
pub fn now_unix_sec() -> Option<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
}

// ---- Timetable parsing ----

/// Signed offset minutes parsed from `+03`, `-0300`, `+03:30`-shaped digit tokens.
/// `digits` keeps only the digits; the sign is applied by the caller.
fn offset_from_digits(sign: i16, digits: &str) -> Option<i16> {
    let digits: String = digits.chars().filter(char::is_ascii_digit).collect();
    let off = match digits.len() {
        0 => 0,
        1 | 2 => digits.parse::<i16>().ok()? * 60,
        3 => {
            let (hh, mm) = digits.split_at(1);
            hh.parse::<i16>().ok()? * 60 + mm.parse::<i16>().ok()?
        }
        4 => {
            let (hh, mm) = digits.split_at(2);
            hh.parse::<i16>().ok()? * 60 + mm.parse::<i16>().ok()?
        }
        _ => return None,
    };
    Some(sign * off)
}

/// `(HH, MM)` from `HH:MM[:SS]`.
fn split_hm(time: &str) -> Option<(i64, i64)> {
    let mut parts = time.trim().split(':');
    let h = parts.next()?.parse::<i64>().ok()?;
    let m = parts.next().unwrap_or("0").parse::<i64>().ok()?;
    if !(0..=24).contains(&h) || !(0..=59).contains(&m) {
        return None;
    }
    Some((h, m))
}

/// Decodes one Aladhan timing value into `(utc minute, signed offset minutes)`.
///
/// Primary shape (with `iso8601=true`): a full ISO timestamp `2026-01-01T06:33:00+03:00`
/// (or `...Z`). Fallbacks: `HH:MM`, `HH:MM (EET)`, `HH:MM (+03)` and `HH:MM (+0300)`.
/// When the value carries no numeric offset, `fallback_offset` supplies the city offset.
pub fn parse_timing_value(
    text: &str,
    day_days: i64,
    fallback_offset: Option<i16>,
) -> Option<(i64, i16)> {
    let text = text.trim();
    // Full ISO 8601 timestamp: date + 'T' + time + explicit offset (or 'Z').
    if text.len() >= 10 && text.as_bytes().get(4) == Some(&b'-') && text.contains('T') {
        let (date, rest) = text.split_once('T')?;
        let offset_start = rest
            .find(['+', '-', 'Z'])
            .filter(|_| !rest.starts_with(['+', '-', 'Z']))
            .unwrap_or(rest.len());
        let time = &rest[..offset_start];
        let tail = rest[offset_start..].trim();
        let offset = match tail.chars().next() {
            Some('Z') => Some(0),
            Some('+') => offset_from_digits(1, &tail[1..]),
            Some('-') => offset_from_digits(-1, &tail[1..]),
            _ => None,
        };
        let (date_y, date_m, date_d) = parse_civil_date(date)?;
        let day = civil_days(date_y, date_m, date_d);
        let offset = offset.or(fallback_offset)?;
        let (h, m) = split_hm(time)?;
        let utc_min = day * 1440 + h * 60 + m - i64::from(offset);
        return Some((utc_min, offset));
    }
    // Local wall-clock shape, optionally with a parenthesised zone or numeric offset.
    let (time, tail) = text.split_once('(').map_or((text, None), |(t, rest)| {
        (t, Some(rest.trim_end_matches(')').trim()))
    });
    let paren_offset = tail.and_then(|token| match token.as_bytes().first() {
        Some(b'+') => offset_from_digits(1, &token[1..]),
        Some(b'-') => offset_from_digits(-1, &token[1..]),
        _ => None,
    });
    let offset = paren_offset.or(fallback_offset)?;
    let (h, m) = split_hm(time)?;
    let local_min = day_days * 1440 + h * 60 + m;
    Some((local_min - i64::from(offset), offset))
}

/// Formats an absolute UTC minute with its saved city offset for display, honouring the
/// Clock 12/24-hour preference on every surface.
pub fn format_prayer_time(utc_min: i64, offset_min: i16, use_24_hour: bool) -> String {
    let mins = (utc_min + i64::from(offset_min)).rem_euclid(1440);
    let (h, m) = (mins / 60, mins % 60);
    if use_24_hour {
        format!("{h:02}:{m:02}")
    } else {
        let am_pm = if h < 12 {
            loc::t(loc::Key::ClockAm)
        } else {
            loc::t(loc::Key::ClockPm)
        };
        let h12 = match h % 12 {
            0 => 12,
            other => other,
        };
        format!("{h12}:{m:02} {am_pm}")
    }
}

// ---- Cache model ----

pub const PRAYER_CACHE_VERSION: u8 = 1;
/// Hard upper bound for the two-day cache: the minified document stays well under 500 bytes.
pub const PRAYER_CACHE_MAX_BYTES: usize = 499;

/// One cached civil day: the selected city's `YYYY-MM-DD`, six UTC minutes since the Unix
/// epoch (enum order) and the signed UTC offsets in minutes at those instants.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct PrayerDay {
    pub d: String,
    pub u: [i64; 6],
    pub o: [i16; 6],
}

impl PrayerDay {
    /// `true` when all six instants are strictly increasing (polar/invalid results reject).
    pub fn is_valid(&self) -> bool {
        let Some((y, m, d)) = parse_civil_date(&self.d) else {
            return false;
        };
        let day = civil_days(y, m, d);
        self.u.iter().zip(self.o).all(|(&u, o)| {
            (-840..=840).contains(&o)
                && u.checked_add(i64::from(o))
                    .is_some_and(|local| local.div_euclid(1440) == day)
        }) && self.u.windows(2).all(|w| w[0] < w[1])
    }

    pub fn event(&self, period: PrayerPeriod) -> (i64, i16) {
        let i = period.index();
        (self.u[i], self.o[i])
    }

    /// Absolute UTC seconds of one event (minute resolution).
    pub fn event_utc_sec(&self, period: PrayerPeriod) -> i64 {
        self.u[period.index()] * 60
    }
}

/// The two-day prayer cache persisted as minified `prayer_cache.json`.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct PrayerCache {
    pub v: u8,
    pub cc: String,
    pub city: String,
    pub m: u8,
    pub tz: String,
    pub days: [PrayerDay; 2],
}

impl PrayerCache {
    /// Selection fingerprint: normalized country/city/method must match before use.
    pub fn fingerprint(cc: &str, city: &str, method: u8) -> String {
        format!(
            "{}|{}|{method}",
            cc.trim().to_ascii_uppercase(),
            city.trim()
        )
    }

    pub fn own_fingerprint(&self) -> String {
        Self::fingerprint(&self.cc, &self.city, self.m)
    }

    /// Structural validation: version, selection, consecutive civil dates and strictly
    /// increasing instants within and across both days.
    pub fn is_valid(&self) -> bool {
        self.v == PRAYER_CACHE_VERSION
            && self.cc.len() == 2
            && !self.city.trim().is_empty()
            && self.days[0].is_valid()
            && self.days[1].is_valid()
            && next_civil_date(&self.days[0].d).as_deref() == Some(self.days[1].d.as_str())
            && self.days[0].u[5] < self.days[1].u[0]
    }

    pub fn day_for_date(&self, date: &str) -> Option<&PrayerDay> {
        self.days.iter().find(|day| day.d == date)
    }

    /// Latest applicable offset (the newest valid day's Isha offset) for fallback dates.
    pub fn isha_offset(&self) -> Option<i16> {
        let idx = if self.days[1].is_valid() { 1 } else { 0 };
        self.days
            .get(idx)
            .filter(|day| day.is_valid())
            .map(|day| day.o[PrayerPeriod::Isha.index()])
    }

    pub fn minified(&self) -> Option<String> {
        let raw = serde_json::to_string(self).ok()?;
        (raw.len() <= PRAYER_CACHE_MAX_BYTES).then_some(raw)
    }
}

/// Parses and validates a cached document. Oversized or corrupt content is rejected.
pub fn parse_prayer_cache(raw: &str) -> Option<PrayerCache> {
    if raw.len() > PRAYER_CACHE_MAX_BYTES {
        return None;
    }
    let cache: PrayerCache = serde_json::from_str(raw).ok()?;
    cache.is_valid().then_some(cache)
}

/// Reads the two-day cache for the given selection fingerprint from disk.
pub fn load_prayer_cache(cc: &str, city: &str, method: u8) -> Option<PrayerCache> {
    let cache = load_json_cache(
        &prayer_cache_path(),
        PRAYER_CACHE_MAX_BYTES,
        parse_prayer_cache,
    )?;
    (cache.own_fingerprint() == PrayerCache::fingerprint(cc, city, method)).then_some(cache)
}

/// Minified single-file cache location in the shared per-user app-data directory.
pub fn prayer_cache_path() -> PathBuf {
    opentaskbar_core::paths::shared_app_data_dir().join("prayer_cache.json")
}

/// Deterministic per-location cache file name (FNV-1a hash of the fingerprint),
/// e.g. `prayer_cache_0123abcd4567ef89.json`.
pub fn prayer_cache_path_for_fingerprint(fingerprint: &str) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in fingerprint.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    opentaskbar_core::paths::shared_app_data_dir().join(format!("prayer_cache_{hash:016x}.json"))
}

/// Reads a per-location cache file first, falling back to the legacy single-file
/// cache when its fingerprint matches (back-compat for the primary location).
pub fn load_prayer_cache_for(cc: &str, city: &str, method: u8) -> Option<PrayerCache> {
    let fingerprint = PrayerCache::fingerprint(cc, city, method);
    let path = prayer_cache_path_for_fingerprint(&fingerprint);
    if let Some(cache) = load_json_cache(&path, PRAYER_CACHE_MAX_BYTES, parse_prayer_cache)
        && cache.own_fingerprint() == fingerprint
    {
        return Some(cache);
    }
    load_prayer_cache(cc, city, method)
}

/// Writes a per-location cache file (never clobbers the legacy single file).
pub fn store_prayer_cache_for(cache: &PrayerCache) -> bool {
    let Some(json) = cache.minified() else {
        return false;
    };
    atomic_write_file(
        &prayer_cache_path_for_fingerprint(&cache.own_fingerprint()),
        json.as_bytes(),
    )
}

/// Writes the minified cache atomically: temp sibling, flush, close, replace; the temp
/// sibling is removed after a failed replace.
pub fn store_prayer_cache(cache: &PrayerCache) -> bool {
    let Some(json) = cache.minified() else {
        return false;
    };
    atomic_write_file(&prayer_cache_path(), json.as_bytes())
}

// ---- Aladhan response parsing ----

/// Extracts `data.timings` + `data.meta.timezone` + `data.meta.method.id` and validates
/// the returned Gregorian date, building one [`PrayerDay`]. `fallback_offset` is used only
/// when the API carries no numeric offset inside the timing values. In Turkish the display
/// label for Fajr is İmsak; Aladhan's separate `Imsak` timing field is a different
/// (earlier) boundary and is deliberately not read.
pub fn parse_prayer_day(
    body: &str,
    expected_date_yyyymmdd: &str,
    expected_method: u8,
    fallback_offset: Option<i16>,
) -> Option<(PrayerDay, String)> {
    let root: serde_json::Value = serde_json::from_str(body).ok()?;
    if root.get("code")?.as_i64()? != 200 {
        return None;
    }
    let data = root.get("data")?;
    let method_id = data.get("meta")?.get("method")?.get("id")?.as_i64()?;
    if method_id != i64::from(expected_method) {
        return None;
    }
    let tz = data
        .get("meta")?
        .get("timezone")?
        .as_str()?
        .trim()
        .to_owned();
    let returned = data.get("date")?.get("gregorian")?.get("date")?.as_str()?;
    if parse_ddmmyyyy(returned)? != parse_civil_date(expected_date_yyyymmdd)? {
        return None;
    }
    let (y, m, d) = parse_civil_date(expected_date_yyyymmdd)?;
    let day_days = civil_days(y, m, d);
    let timings = data.get("timings")?;
    let mut u = [0i64; 6];
    let mut o = [0i16; 6];
    for (idx, period) in PrayerPeriod::ALL.into_iter().enumerate() {
        let raw = timings.get(period.api_field())?.as_str()?;
        let (utc_min, offset) = parse_timing_value(raw, day_days, fallback_offset)?;
        u[idx] = utc_min;
        o[idx] = offset;
    }
    let day = PrayerDay {
        d: expected_date_yyyymmdd.to_owned(),
        u,
        o,
    };
    day.is_valid().then_some((day, tz))
}

/// Parses Aladhan's `DD-MM-YYYY` Gregorian date response format.
fn parse_ddmmyyyy(text: &str) -> Option<(i64, u64, u64)> {
    let (d, rest) = text.trim().split_once('-')?;
    let (m, y) = rest.split_once('-')?;
    let (d, m, y) = (
        d.parse::<u64>().ok()?,
        m.parse::<u64>().ok()?,
        y.parse::<i64>().ok()?,
    );
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d == 0 || d > civil_month_days(y, m) {
        return None;
    }
    Some((y, m, d))
}

/// GET path of one Aladhan `timingsByCity` request (city percent-encoded, no API key).
pub fn prayer_request_path(
    city: &str,
    country: &str,
    method: u8,
    date_yyyymmdd: &str,
) -> Option<String> {
    let date = aladhan_date_segment(date_yyyymmdd)?;
    Some(format!(
        "/v1/timingsByCity/{date}?city={}&country={}&method={method}&iso8601=true",
        urlencode_query(city.trim()),
        urlencode_query(country.trim())
    ))
}

/// Fetches and parses one day from `api.aladhan.com` through the shared WinHTTP helper.
pub fn fetch_prayer_day(
    city: &str,
    country: &str,
    method: u8,
    date_yyyymmdd: &str,
    fallback_offset: Option<i16>,
) -> Option<(PrayerDay, String)> {
    let path = prayer_request_path(city, country, method, date_yyyymmdd)?;
    let (status, body) = winhttp_get("api.aladhan.com", &path, &[])?;
    if status != 200 {
        return None;
    }
    parse_prayer_day(&body, date_yyyymmdd, method, fallback_offset)
}

/// Settings key: write the time left until the next prayer in hours and minutes.
pub const PRAYER_COUNTDOWN_HOURS_SETTING: &str = "PrayerCountdownHours";

/// Time-left caption for the next prayer: whole minutes by default ("251 min"),
/// hours and minutes when [`PRAYER_COUNTDOWN_HOURS_SETTING`] is on ("4h 11m left").
pub fn prayer_remaining_text(settings: &DockSettings, remaining_min: u16) -> String {
    let show_hours = settings
        .extra
        .get(PRAYER_COUNTDOWN_HOURS_SETTING)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    if !show_hours {
        return loc::t(loc::Key::PrayerRemaining.args(&[&remaining_min.to_string()]));
    }
    let (hours, minutes) = (remaining_min / 60, remaining_min % 60);
    if hours == 0 {
        loc::t(loc::Key::PrayerRemainingMinutesLeft.args(&[&minutes.to_string()]))
    } else {
        loc::t(loc::Key::PrayerRemainingHoursLeft.args(&[&hours.to_string(), &minutes.to_string()]))
    }
}

// ---- Period selection ----

/// Everything every Prayer surface needs about "now": the period already underway and the
/// next event. `progress` is `None` during a cold start before the first Fajr (the Isha
/// sky shows with the Isha label alone and the track stays hidden).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrayerMoment {
    pub period: PrayerPeriod,
    pub next: PrayerPeriod,
    pub next_utc_min: i64,
    pub remaining_min: u16,
    pub progress: Option<f32>,
    /// Day index (`0`/`1` within the cache) whose civil date contains the next event; the
    /// timetable shows that day, marking the next row.
    pub next_day_index: usize,
    /// Current period's row inside the displayed day, when it falls on that date too.
    pub current_row_index: Option<usize>,
}

/// Resolves the active moment from the two-day cache. `now_unix_sec` is the wall clock;
/// `prior_isha_utc_min` is yesterday's Isha kept only in enabled memory. `None` means
/// unavailable: unconfigured, cache miss, or an exhausted cache (never borrowed from
/// another day).
pub fn compute_prayer_moment(
    cache: &PrayerCache,
    now_unix_sec: i64,
    prior_isha_utc_min: Option<i64>,
) -> Option<PrayerMoment> {
    if !cache.is_valid() {
        return None;
    }
    let now_min = now_unix_sec.div_euclid(60);
    let mut next: Option<(PrayerPeriod, i64, usize)> = None;
    let mut current: Option<(PrayerPeriod, i64, usize)> = None;
    'outer: for (day_idx, day) in cache.days.iter().enumerate() {
        for period in PrayerPeriod::ALL {
            let utc = day.u[period.index()];
            if utc > now_min {
                next = Some((period, utc, day_idx));
                break 'outer;
            }
            current = Some((period, utc, day_idx));
        }
    }
    let (next_period, next_utc, next_day_index) = next?;
    let remaining = (((next_utc * 60 - now_unix_sec) + 59) / 60).max(0) as u16;
    let (period, start_utc, current_day_index) = current.unwrap_or((
        PrayerPeriod::Isha,
        prior_isha_utc_min.unwrap_or(i64::MIN),
        0,
    ));
    let progress = if start_utc == i64::MIN {
        // Cold start before the first Fajr of the cached pair: keep the Isha sky and the
        // next-Fajr countdown, hide the track and percentage.
        None
    } else if next_utc <= start_utc {
        Some(1.0)
    } else {
        let span = (next_utc - start_utc) as f32;
        Some(((now_min - start_utc) as f32 / span).clamp(0.0, 1.0))
    };
    let current_row_index =
        (current.is_some() && current_day_index == next_day_index).then_some(period.index());
    Some(PrayerMoment {
        period,
        next: next_period,
        next_utc_min: next_utc,
        remaining_min: remaining,
        progress,
        next_day_index,
        current_row_index,
    })
}

/// Reminder accepted by the tick coordinator and awaiting island delivery. The dock
/// builds the localized pill from these plain values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PendingPrayerReminder {
    pub period: PrayerPeriod,
    pub event_utc_sec: i64,
    /// The event's own city UTC offset, used for the local time in the reminder body.
    pub offset_min: i16,
    /// Lead the window was anchored with (0 = at prayer time).
    pub lead_minutes: u8,
}

/// Reminder eligibility, evaluated per event across both cached days (a lead of zero must
/// still fire exactly at the event, so this never reuses the next-only UI calculation).
/// The half-open 60-second delivery window is anchored at `event - lead`. Returns the
/// earliest due event that has not been consumed yet.
pub fn prayer_reminder_due(
    cache: &PrayerCache,
    now_unix_sec: i64,
    lead_minutes: u8,
    consumed: Option<(i64, PrayerPeriod)>,
) -> Option<(PrayerPeriod, i64)> {
    if !cache.is_valid() {
        return None;
    }
    let lead = i64::from(lead_minutes) * 60;
    let mut due: Option<(PrayerPeriod, i64)> = None;
    for day in &cache.days {
        for period in PrayerPeriod::ALL {
            // Sunrise is a timetable boundary marking the end of Fajr; send prayer
            // reminders for the five prayers only.
            if period == PrayerPeriod::Sunrise {
                continue;
            }
            let event_sec = day.event_utc_sec(period);
            let target = event_sec - lead;
            if now_unix_sec >= target && now_unix_sec < target + 60 {
                let consumed = consumed.is_some_and(|(sec, p)| sec == event_sec && p == period);
                if !consumed && due.is_none_or(|(_, sec)| event_sec < sec) {
                    due = Some((period, event_sec));
                }
            }
        }
    }
    due
}

// ---- Windows ICU city-date resolution ----

const ICU_UCAL_YEAR: i32 = 1;
const ICU_UCAL_MONTH: i32 = 2;
const ICU_UCAL_DATE: i32 = 5;
const ICU_CAL_GREGORIAN: i32 = 1;

/// Process-wide handle of the OS-provided `icu.dll`, loaded lazily only from the enabled
/// Prayer path. The library is intentionally held for the process lifetime (ucal calendars
/// borrow it); `None` selects the cached-offset fallback.
fn icu_module() -> Option<usize> {
    static MODULE: OnceLock<Option<usize>> = OnceLock::new();
    *MODULE.get_or_init(|| {
        let name: Vec<u16> = "icu.dll\0".encode_utf16().collect();
        // SAFETY: `LoadLibraryExW` with the system32 search flag loads only the OS-provided
        // ICU; a null handle means this Windows build ships no ICU and the caller falls back.
        let module = unsafe {
            LoadLibraryExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return None;
        }
        let exports = [
            "ucal_open",
            "ucal_setMillis",
            "ucal_get",
            "ucal_close",
            "ucal_getCanonicalTimeZoneID",
        ];
        let all = exports
            .iter()
            .all(|name| icu_proc(module as usize, name).is_some());
        if all {
            Some(module as usize)
        } else {
            // SAFETY: `module` was returned by `LoadLibraryExW` above and is not published.
            unsafe {
                let _ = windows_sys::Win32::Foundation::FreeLibrary(module);
            }
            None
        }
    })
}

/// Resolves one unmangled C export as a plain address (`None` when missing).
fn icu_proc(module: usize, name: &str) -> Option<*mut c_void> {
    let mut proc = name.as_bytes().to_vec();
    proc.push(0);
    // SAFETY: the module handle was produced by `LoadLibraryExW` and stays loaded.
    unsafe { GetProcAddress(module as HMODULE, proc.as_ptr()) }
        .map(|func| func as usize as *mut c_void)
}

/// Validates the IANA zone through `ucal_getCanonicalTimeZoneID` (ICU silently maps unknown
/// ids to GMT, so a non-system zone must be rejected) and resolves the city's civil date
/// from UTC epoch milliseconds. The status is checked on every fallible call.
pub fn icu_city_date(tz: &str, now_unix_ms: i64) -> Option<(i64, u64, u64)> {
    let tz = tz.trim();
    if tz.is_empty() || tz.len() > 64 {
        return None;
    }
    type CanonicalFn =
        unsafe extern "C" fn(*const u16, i32, *mut u16, i32, *mut i8, *mut i32) -> i32;
    type OpenFn = unsafe extern "C" fn(*const u16, i32, *const u8, i32, *mut i32) -> *mut c_void;
    type SetMillisFn = unsafe extern "C" fn(*mut c_void, f64, *mut i32);
    type GetFn = unsafe extern "C" fn(*mut c_void, i32, *mut i32) -> i32;
    type CloseFn = unsafe extern "C" fn(*mut c_void);
    let module = icu_module()?;
    // SAFETY: the exports were verified at load time; the addresses come straight from
    // `GetProcAddress` on the OS-provided ICU.
    let canonical: CanonicalFn =
        unsafe { std::mem::transmute(icu_proc(module, "ucal_getCanonicalTimeZoneID")?) };
    let open: OpenFn = unsafe { std::mem::transmute(icu_proc(module, "ucal_open")?) };
    let set_millis: SetMillisFn =
        unsafe { std::mem::transmute(icu_proc(module, "ucal_setMillis")?) };
    let get: GetFn = unsafe { std::mem::transmute(icu_proc(module, "ucal_get")?) };
    let close: CloseFn = unsafe { std::mem::transmute(icu_proc(module, "ucal_close")?) };

    let zone: Vec<u16> = tz.encode_utf16().collect();
    let mut canonical_id = [0u16; 96];
    let mut is_system: i8 = 0;
    let mut status: i32 = 0;
    // SAFETY: `canonical` only reads its inputs and writes the bounded output buffer.
    unsafe {
        canonical(
            zone.as_ptr(),
            zone.len() as i32,
            canonical_id.as_mut_ptr(),
            canonical_id.len() as i32,
            &raw mut is_system,
            &raw mut status,
        );
    }
    if status != 0 || is_system == 0 {
        return None;
    }
    status = 0;
    // SAFETY: `open` returns a calendar handle owned by the guard below, closed exactly once.
    let cal = unsafe {
        open(
            zone.as_ptr(),
            zone.len() as i32,
            c"en_US".as_ptr().cast(),
            ICU_CAL_GREGORIAN,
            &raw mut status,
        )
    };
    if status != 0 || cal.is_null() {
        return None;
    }
    struct CalGuard(*mut c_void, Option<CloseFn>);
    impl Drop for CalGuard {
        fn drop(&mut self) {
            if let Some(close) = self.1.take() {
                // SAFETY: the guarded calendar handle is still valid.
                unsafe { close(self.0) };
            }
        }
    }
    let _guard = CalGuard(cal, Some(close));
    // SAFETY: the calendar is valid; the status is checked after the call.
    unsafe { set_millis(cal, now_unix_ms as f64, &raw mut status) };
    if status != 0 {
        return None;
    }
    let read = |field: i32| -> Option<i64> {
        let mut field_status = 0;
        // SAFETY: valid calendar + in-range field; status checked per call.
        let value = unsafe { get(cal, field, &raw mut field_status) };
        (field_status == 0).then_some(i64::from(value))
    };
    let year = read(ICU_UCAL_YEAR)?;
    let month = read(ICU_UCAL_MONTH)?; // zero-based
    let date = read(ICU_UCAL_DATE)?;
    Some((year, (month + 1).max(1) as u64, date.max(1) as u64))
}

/// Fallback city civil date from UTC now plus a signed offset in minutes east of UTC.
pub fn civil_date_from_utc_offset(now_unix_sec: i64, offset_min: i16) -> (i64, u64, u64) {
    let local_sec = now_unix_sec + i64::from(offset_min) * 60;
    civil_triple(local_sec.div_euclid(86_400))
}

/// Resolves the selected city's civil `YYYY-MM-DD` "today": through Windows ICU with the
/// provider zone, else the cached Isha offset. `None` keeps the date unknown (bootstrap).
pub fn prayer_city_today(
    tz: Option<&str>,
    now_unix_sec: i64,
    fallback_offset: Option<i16>,
) -> Option<String> {
    let date = tz
        .and_then(|tz| icu_city_date(tz, now_unix_sec.checked_mul(1000)?))
        .or_else(|| fallback_offset.map(|off| civil_date_from_utc_offset(now_unix_sec, off)))?;
    let (y, m, d) = date;
    civil_date_string(y, m, d)
}

// ---- Retrieval coordinator ----

/// Manual-refresh cooldown shared by every entry point (chip, flyout, island card).
pub const PRAYER_MANUAL_COOLDOWN_SECS: u64 = 45;
/// Automatic fetch retry window for one normalized selection/city-date attempt.
pub const PRAYER_AUTO_RETRY_WINDOW_SECS: u64 = 86_400;

/// Bounded daily request metadata persisted next to the schedule, separate from the
/// two-day cache: normalized selection + city date -> unix seconds of the last dispatched
/// automatic attempt. Prevents automatic retry storms across restarts.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct PrayerMeta {
    pub v: u8,
    pub attempts: HashMap<String, u64>,
}

impl PrayerMeta {
    pub const MAX_ATTEMPT_ENTRIES: usize = 16;

    pub fn attempt_key(cc: &str, city: &str, method: u8, date: &str) -> String {
        format!(
            "{}|{}|{method}|{date}",
            cc.trim().to_ascii_uppercase(),
            city.trim()
        )
    }

    /// Records an automatic attempt stamp (called before dispatch), keeping only the
    /// newest `MAX_ATTEMPT_ENTRIES` stamps.
    pub fn record_attempt(&mut self, key: String, unix_sec: u64) {
        if self.v == 0 {
            self.v = 1;
        }
        self.attempts.insert(key, unix_sec);
        while self.attempts.len() > Self::MAX_ATTEMPT_ENTRIES {
            let oldest = self
                .attempts
                .iter()
                .min_by_key(|(_, ts)| **ts)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    self.attempts.remove(&k);
                }
                None => break,
            }
        }
    }

    /// `true` when an automatic attempt for this key happened inside the retry window.
    pub fn attempted_within(&self, key: &str, unix_sec: u64, window_secs: u64) -> bool {
        self.attempts
            .get(key)
            .is_some_and(|ts| unix_sec.saturating_sub(*ts) < window_secs)
    }
}

pub fn prayer_meta_path() -> PathBuf {
    opentaskbar_core::paths::shared_app_data_dir().join("prayer_meta.json")
}

const MAX_PRAYER_META_BYTES: usize = 2048;

pub fn load_prayer_meta() -> PrayerMeta {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(prayer_meta_path()) else {
        return PrayerMeta::default();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_PRAYER_META_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_PRAYER_META_BYTES
    {
        return PrayerMeta::default();
    }
    String::from_utf8(bytes)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn store_prayer_meta(meta: &PrayerMeta) -> bool {
    let Ok(json) = serde_json::to_string(meta) else {
        return false;
    };
    atomic_write_file(&prayer_meta_path(), json.as_bytes())
}

/// One retrieval request: normalized selection plus the resolved method.
#[derive(Clone, Debug, PartialEq)]
pub struct PrayerRefreshKey {
    pub country: String,
    pub city: String,
    pub method: u8,
}

impl PrayerRefreshKey {
    pub fn new(country: &str, city: &str, manual_method: Option<u8>) -> Self {
        Self {
            country: country.trim().to_ascii_uppercase(),
            city: city.trim().to_owned(),
            method: resolved_prayer_method(country, manual_method),
        }
    }

    pub fn fingerprint(&self) -> String {
        PrayerCache::fingerprint(&self.country, &self.city, self.method)
    }
}

/// Whether an in-flight prayer transaction is an automatic missing-day fetch or a full manual refresh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrayerFlightKind {
    #[default]
    Auto,
    Manual,
}

/// Enabled-widget runtime state owned by `WidgetRuntime` behind one mutex. The worker
/// thread never holds this mutex across a network call.
#[derive(Debug, Default)]
pub struct PrayerRuntime {
    pub cache: Option<PrayerCache>,
    /// Generation snapshot: results tagged with an older generation are dropped, so a
    /// disable/re-enable race can never commit a stale selection (ABA-safe).
    pub generation: u64,
    pub in_flight: bool,
    /// Kind of the currently active transaction (`Auto` missing-day vs `Manual` full reload).
    pub flight_kind: PrayerFlightKind,
    /// A manual request arriving while an automatic missing-day transaction runs schedules
    /// one full reload after that transaction completes.
    pub queued_manual: bool,
    pub last_attempt_day: Option<String>,
    pub cooldown_until: Option<Instant>,
    pub prior_isha_utc_min: Option<i64>,
    pub last_display_minute: Option<i64>,
    pub last_reminder: Option<(i64, PrayerPeriod)>,
    /// The first observation only initializes the crossing baseline; a reminder is
    /// delivered on a subsequent crossing (no duplicate delivery on restart).
    pub reminder_baseline: bool,
    pub reminder_lead: Option<u8>,
    pub error: Option<PrayerFetchError>,
    /// Extra-location runtimes persist to a per-location file instead of the
    /// legacy single `prayer_cache.json` (which stays the primary's file).
    pub store: PrayerStore,
}

/// Where a [`PrayerRuntime`] persists its cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrayerStore {
    /// Legacy single `prayer_cache.json` (the primary location).
    #[default]
    Legacy,
    /// Per-location `prayer_cache_<hash>.json` (extra locations).
    PerLocation,
}

impl PrayerRuntime {
    /// Reads the matching two-day pair from disk without touching a runtime, so a
    /// caller can do the file I/O before taking the runtime lock.
    #[must_use]
    pub fn read_disk_cache(store: PrayerStore, key: &PrayerRefreshKey) -> Option<PrayerCache> {
        match store {
            PrayerStore::PerLocation => load_prayer_cache_for(&key.country, &key.city, key.method),
            PrayerStore::Legacy => load_prayer_cache(&key.country, &key.city, key.method),
        }
    }

    /// Publishes a cache read by [`Self::read_disk_cache`], dropping any prior error.
    pub fn apply_disk_cache(&mut self, cache: Option<PrayerCache>) {
        self.cache = cache;
        self.error = None;
    }

    /// Loads the matching two-day pair from disk for a selection (startup consumption).
    pub fn load_from_disk(&mut self, key: &PrayerRefreshKey) {
        self.apply_disk_cache(Self::read_disk_cache(self.store, key));
    }

    /// `true` when a manual refresh request is accepted: cooldown elapsed and not already
    /// running or queued as a manual refresh. If an automatic missing-day transaction is
    /// currently in flight, queues one full reload after it completes. Starts the shared
    /// 45-second cooldown on acceptance.
    pub fn accept_manual_refresh(&mut self, generation: u64) -> bool {
        if self.generation != generation {
            self.generation = generation;
            self.queued_manual = false;
        }
        if self.cooldown_until.is_some_and(|at| Instant::now() < at) {
            return false;
        }
        if self.in_flight {
            if self.flight_kind == PrayerFlightKind::Manual || self.queued_manual {
                return false;
            }
            self.queued_manual = true;
            self.cooldown_until =
                Some(Instant::now() + Duration::from_secs(PRAYER_MANUAL_COOLDOWN_SECS));
            return true;
        }
        self.cooldown_until =
            Some(Instant::now() + Duration::from_secs(PRAYER_MANUAL_COOLDOWN_SECS));
        true
    }

    /// Whether the minute key changed since the last observed display minute (60 s tick).
    pub fn display_minute_due(&mut self, now_unix_sec: i64) -> bool {
        let minute = now_unix_sec.div_euclid(60);
        if self.last_display_minute == Some(minute) {
            false
        } else {
            if self
                .last_display_minute
                .is_some_and(|prev| minute != prev + 1)
            {
                self.reset_reminder_baseline();
            }
            self.last_display_minute = Some(minute);
            true
        }
    }

    /// Marks the reminder crossing baseline as initialized; `false` on the first
    /// observation after (re)initialization, which must not deliver anything.
    pub fn consume_reminder_baseline(&mut self) -> bool {
        if self.reminder_baseline {
            true
        } else {
            self.reminder_baseline = true;
            false
        }
    }

    /// Reinitializes the reminder crossing baseline (sleep wake, backward clock jump,
    /// location/method/lead change, or re-enable).
    pub fn reset_reminder_baseline(&mut self) {
        self.reminder_baseline = false;
        self.last_reminder = None;
    }

    /// Drops the optional runtime state: the cache snapshot, retained Isha instant,
    /// reminder memory and cooldown. Called when the widget is disabled.
    pub fn release(&mut self) {
        self.in_flight = false;
        self.flight_kind = PrayerFlightKind::Auto;
        self.cache = None;
        self.prior_isha_utc_min = None;
        self.last_attempt_day = None;
        self.last_display_minute = None;
        self.last_reminder = None;
        self.reminder_baseline = false;
        self.error = None;
        self.cooldown_until = None;
        self.queued_manual = false;
    }
}

/// Computes the city dates a transaction must fetch: the pair `[today, tomorrow]` minus
/// the days already present in a valid matching cache (both of them when `force`).
pub fn missing_prayer_dates(
    cache: Option<&PrayerCache>,
    key: &PrayerRefreshKey,
    today: &str,
    force: bool,
) -> Option<Vec<String>> {
    let tomorrow = next_civil_date(today)?;
    let mut dates = vec![today.to_owned(), tomorrow];
    if force {
        return Some(dates);
    }
    if let Some(cache) = cache
        && cache.is_valid()
        && cache.own_fingerprint() == key.fingerprint()
    {
        dates.retain(|date| cache.day_for_date(date).is_none());
    }
    Some(dates)
}

/// Builds the next two-day cache from fetched days plus valid retained days, or `None`
/// when the pair is incomplete or inconsistent.
pub fn merge_prayer_days(
    key: &PrayerRefreshKey,
    tz: &str,
    fetched: Vec<PrayerDay>,
    retained: Vec<PrayerDay>,
    today: &str,
) -> Option<PrayerCache> {
    let tomorrow = next_civil_date(today)?;
    let mut days: Vec<PrayerDay> = fetched;
    days.extend(retained);
    let find = |date: &str, days: &[PrayerDay]| {
        days.iter()
            .find(|day| day.d == date && day.is_valid())
            .cloned()
    };
    let day0 = find(today, &days)?;
    let day1 = find(&tomorrow, &days)?;
    let cache = PrayerCache {
        v: PRAYER_CACHE_VERSION,
        cc: key.country.trim().to_ascii_uppercase(),
        city: key.city.trim().to_owned(),
        m: key.method,
        tz: tz.trim().to_owned(),
        days: [day0, day1],
    };
    cache.is_valid().then_some(cache)
}

/// Reason a transaction failed (surfaced as a localized status by the callers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrayerFetchError {
    /// The city date could not be resolved (no zone, no offset, no probe).
    UnknownDate,
    Network,
    InvalidResponse,
}

impl PrayerFetchError {
    /// Locale key of the status line shown while a transaction failed.
    pub fn status_key(self) -> &'static str {
        match self {
            PrayerFetchError::UnknownDate
            | PrayerFetchError::Network
            | PrayerFetchError::InvalidResponse => "PrayerUnavailable",
        }
    }
}

/// Claims the single transaction slot. A manual request arriving while a transaction
/// runs schedules one full reload after that transaction completes (coalescing); any
/// repeated click just coalesces. Returns `None` when the slot was already taken.
///
/// On success the generation is captured under the same lock as the claim:
/// reading it afterwards in a second lock would let a selection change bump
/// the generation in between, and the worker would then run the old city's
/// transaction while believing it belongs to the new selection.
pub fn claim_prayer_refresh(state: &Arc<Mutex<PrayerRuntime>>, manual: bool) -> Option<u64> {
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.in_flight {
        if manual && guard.flight_kind != PrayerFlightKind::Manual {
            guard.queued_manual = true;
        }
        return None;
    }
    guard.in_flight = true;
    guard.flight_kind = if manual {
        PrayerFlightKind::Manual
    } else {
        PrayerFlightKind::Auto
    };
    Some(guard.generation)
}

/// Validates a completed transaction against the runtime generation, then commits the
/// snapshot (the caller persists the file next to it). A result tagged with an older
/// generation - disable/re-enable or a selection change mid-flight - is dropped.
pub fn commit_prayer_result(
    guard: &mut PrayerRuntime,
    generation: u64,
    result: Result<PrayerCache, PrayerFetchError>,
) -> bool {
    if guard.generation != generation {
        return false;
    }
    match result {
        Ok(cache) => {
            guard.cache = Some(cache);
            guard.error = None;
        }
        Err(reason) => {
            guard.error = Some(reason);
        }
    }
    true
}

/// Spawns the single background transaction. The shared cooldown is checked by the
/// caller through [`PrayerRuntime::accept_manual_refresh`]. `on_notify` is called
/// when the refresh finishes (or fails to spawn) so an open live flyout can repaint.
/// Releases the claimed transaction slot when the worker leaves without a
/// commit, so a panic between claim and commit keeps the widget refreshable.
/// The drop only touches a slot this generation still owns: after a selection
/// change a newer transaction lives under a different generation.
struct PrayerFlightGuard {
    state: Arc<Mutex<PrayerRuntime>>,
    generation: u64,
}

impl Drop for PrayerFlightGuard {
    fn drop(&mut self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.generation == self.generation && guard.in_flight {
            guard.in_flight = false;
            guard.flight_kind = PrayerFlightKind::Auto;
        }
    }
}

pub fn request_prayer_refresh_with<F>(
    state: &Arc<Mutex<PrayerRuntime>>,
    key: PrayerRefreshKey,
    manual: bool,
    on_notify: F,
) where
    F: Fn() + Send + Sync + 'static,
{
    let Some(generation) = claim_prayer_refresh(state, manual) else {
        return;
    };
    let on_notify = Arc::new(on_notify);
    let spawned = spawn_named(
        "opentaskbar-prayer".to_owned(),
        Box::new({
            let state = Arc::clone(state);
            let on_notify = Arc::clone(&on_notify);
            move || {
                let _flight = PrayerFlightGuard {
                    state: Arc::clone(&state),
                    generation,
                };
                let mut force = manual;
                loop {
                    let snapshot = {
                        let guard = state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if guard.generation != generation {
                            return;
                        }
                        guard.cache.clone()
                    };
                    let result = run_prayer_transaction(&key, snapshot.as_ref(), force);
                    let queued = {
                        let mut guard = state
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if guard.generation != generation {
                            return;
                        }
                        if let Ok(cache) = &result {
                            if guard.store == PrayerStore::PerLocation {
                                store_prayer_cache_for(cache);
                            } else {
                                store_prayer_cache(cache);
                            }
                        }
                        let committed = commit_prayer_result(&mut guard, generation, result);
                        let queued = committed && guard.queued_manual;
                        if queued {
                            guard.queued_manual = false;
                        }
                        guard.in_flight = queued;
                        guard.flight_kind = if queued {
                            PrayerFlightKind::Manual
                        } else {
                            PrayerFlightKind::Auto
                        };
                        queued
                    };
                    if queued {
                        force = true;
                        continue;
                    }
                    on_notify();
                    return;
                }
            }
        }),
    )
    .is_ok();
    if !spawned {
        release_prayer_claim(state);
        on_notify();
    }
}

fn release_prayer_claim(state: &Arc<Mutex<PrayerRuntime>>) {
    let mut guard = state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.in_flight = false;
    guard.flight_kind = PrayerFlightKind::Auto;
    guard.queued_manual = false;
}

/// The network half of the transaction. Returns the committed cache or the failure
/// reason; a bootstrap probe reuses its day when the city date matches the UTC date.
fn run_prayer_transaction(
    key: &PrayerRefreshKey,
    snapshot: Option<&PrayerCache>,
    force: bool,
) -> Result<PrayerCache, PrayerFetchError> {
    let Some(now_sec) = now_unix_sec() else {
        return Err(PrayerFetchError::UnknownDate);
    };
    let matching =
        snapshot.filter(|cache| cache.is_valid() && cache.own_fingerprint() == key.fingerprint());
    let tz = matching
        .map(|cache| cache.tz.trim().to_owned())
        .filter(|t| !t.is_empty());
    let fallback_offset = matching.and_then(PrayerCache::isha_offset);

    let known_date = prayer_city_today(tz.as_deref(), now_sec, fallback_offset);
    if !force
        && let Some(today) = known_date.as_deref()
        && let Some(existing) = matching
        && missing_prayer_dates(Some(existing), key, today, false).is_some_and(|d| d.is_empty())
    {
        return Ok(existing.clone());
    }
    let (y, m, d) = civil_triple(now_sec.div_euclid(86400));
    let utc_date = civil_date_string(y, m, d).ok_or(PrayerFetchError::UnknownDate)?;
    let budget_date = known_date.as_deref().unwrap_or(&utc_date);
    let mut meta = if force {
        PrayerMeta::default()
    } else {
        let attempt = PrayerMeta::attempt_key(&key.country, &key.city, key.method, budget_date);
        let mut meta = load_prayer_meta();
        if meta.attempts.contains_key(&attempt) {
            return Err(PrayerFetchError::Network);
        }
        meta.record_attempt(attempt, now_sec.unsigned_abs());
        if !store_prayer_meta(&meta) {
            return Err(PrayerFetchError::Network);
        }
        meta
    };
    let (today, mut learned_tz, mut probe) = if let Some(today) = known_date {
        (today, tz.unwrap_or_default(), None)
    } else {
        let (day, zone) = fetch_prayer_day(&key.city, &key.country, key.method, &utc_date, None)
            .ok_or(PrayerFetchError::Network)?;
        let today = prayer_city_today(Some(&zone), now_sec, Some(day.o[5]))
            .ok_or(PrayerFetchError::UnknownDate)?;
        if !force && today != utc_date {
            meta.record_attempt(
                PrayerMeta::attempt_key(&key.country, &key.city, key.method, &today),
                now_sec.unsigned_abs(),
            );
            let _ = store_prayer_meta(&meta);
        }
        (today, zone, Some(day))
    };
    let dates =
        missing_prayer_dates(matching, key, &today, force).ok_or(PrayerFetchError::UnknownDate)?;
    let mut fetched = Vec::new();
    let mut offset = fallback_offset;
    for date in dates {
        let day = if probe.as_ref().is_some_and(|p| p.d == date) {
            probe.take().ok_or(PrayerFetchError::InvalidResponse)?
        } else {
            let (day, zone) = fetch_prayer_day(&key.city, &key.country, key.method, &date, offset)
                .ok_or(PrayerFetchError::Network)?;
            learned_tz = zone;
            day
        };
        offset = Some(day.o[5]);
        fetched.push(day);
    }
    let retained: Vec<PrayerDay> = matching
        .map(|cache| {
            cache
                .days
                .iter()
                .filter(|day| day.is_valid())
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    merge_prayer_days(key, &learned_tz, fetched, retained, &today)
        .ok_or(PrayerFetchError::InvalidResponse)
}

#[cfg(test)]
#[path = "../../tests/unit/prayer_tests.rs"]
mod tests;
