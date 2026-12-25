//! Region-specific, whole-year holiday schedules. Only fixed HTTPS endpoints
//! are contacted. A missing year never invalidates a published schedule.
use super::{
    days_in_month, local_clock_info,
    model::{load_json_cache, store_json_cache},
};
use opentaskbar_core::settings::{CalendarSettings, HolidayRegion as Region};
use opentaskbar_platform::http::{HttpCfg, request_with_meta};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const REGIONS: &[(Region, &str)] = &[
    (Region::MainlandChina, "CN"),
    (Region::HongKong, "HK"),
    (Region::Japan, "JP"),
    (Region::SouthKorea, "KR"),
    (Region::Singapore, "SG"),
    (Region::UnitedStates, "US"),
    (Region::France, "FR"),
    (Region::Germany, "DE"),
];

pub fn resolve(region: Region) -> Region {
    if region != Region::System {
        return region;
    }
    #[cfg(windows)]
    {
        let mut code = [0u16; 4];
        // SAFETY: code has four writable UTF-16 units including the terminator.
        if unsafe { windows_sys::Win32::Globalization::GetUserDefaultGeoName(code.as_mut_ptr(), 4) }
            == 3
        {
            let iso = String::from_utf16_lossy(&code[..2]);
            if let Some(&(r, _)) = REGIONS.iter().find(|(_, id)| *id == iso) {
                return r;
            }
        }
    }
    Region::System
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Schedule {
    Off,
    Work,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Day {
    pub status: Schedule,
    pub name: String,
}
type Year = BTreeMap<u32, Day>;
type Date = (i32, u32, u32);

#[derive(Default, Serialize, Deserialize, Debug)]
pub struct Data {
    years: BTreeMap<i32, Year>,
    checked: Option<Date>,
}
impl Data {
    pub fn covers(&self, year: i32) -> bool {
        self.years.contains_key(&year)
    }
    pub fn day(&self, (y, m, d): Date) -> Option<&Day> {
        self.years.get(&y)?.get(&(m * 100 + d))
    }
    fn due(&self, (year, month, day): Date) -> bool {
        let Some((y, m, d)) = self.checked else {
            return true;
        };
        let ordinal = |m, d| (1..m).map(|i| days_in_month(year, i)).sum::<u32>() + d;
        year != y
            || (month, day) < (m, d)
            || ordinal(month, day) - ordinal(m, d) >= if month >= 11 { 1 } else { 7 }
    }
}

fn valid((y, m, d): Date) -> bool {
    (1970..=2100).contains(&y) && (1..=12).contains(&m) && (1..=days_in_month(y, m)).contains(&d)
}
fn date(raw: &str) -> Option<Date> {
    let s = raw.as_bytes();
    if !(s.len() == 8 || (s.len() == 10 && s[4] == b'-' && s[7] == b'-')) {
        return None;
    }
    let digits = raw.replace('-', "");
    if digits.len() != 8 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let v = digits.parse::<u32>().ok()?;
    let result = ((v / 10000) as i32, v / 100 % 100, v % 100);
    valid(result).then_some(result)
}
fn complete(code: &str, y: i32, days: &Year) -> bool {
    let min = match code {
        "HK" => 17,
        "CN" => 20,
        _ => 5,
    };
    (min..=65).contains(&days.len())
        && days.iter().all(|(&k, day)| {
            valid((y, k / 100, k % 100))
                && (code == "CN" || day.status == Schedule::Off)
                && day.name.len() <= 256
                && !day.name.chars().any(char::is_control)
        })
        && (code != "CN"
            || [101, 501, 1001]
                .iter()
                .all(|k| days.get(k).is_some_and(|v| v.status == Schedule::Off)))
}

fn parse(code: &str, year: i32, json: &Value) -> Option<Year> {
    let records = match code {
        "CN" => {
            if json["year"].as_i64() != Some(i64::from(year))
                || !json["papers"].as_array()?.iter().any(|p| {
                    p.as_str()
                        .is_some_and(|s| s.starts_with("https://www.gov.cn/"))
                })
            {
                return None;
            }
            json["days"].as_array()?
        }
        "HK" => json["vcalendar"][0]["vevent"].as_array()?,
        _ => json.as_array()?,
    };
    let mut days = Year::new();
    for row in records {
        let (y, m, d) = date(if code == "HK" {
            row["dtstart"][0].as_str()?
        } else {
            row["date"].as_str()?
        })?;
        if y != year {
            if code == "HK" {
                continue;
            }
            return None;
        }
        let mut status = Schedule::Off;
        let name = match code {
            "CN" => {
                if !row["isOffDay"].as_bool()? {
                    status = Schedule::Work;
                }
                ""
            }
            "HK" => row["summary"].as_str()?,
            _ => {
                if row["countryCode"].as_str()? != code {
                    return None;
                }
                if !row["global"].as_bool()?
                    || !row["types"].as_array()?.iter().any(|t| t == "Public")
                {
                    continue;
                }
                row["localName"].as_str()?
            }
        };
        if (code != "CN" && name.trim().is_empty())
            || days
                .insert(
                    m * 100 + d,
                    Day {
                        status,
                        name: name.to_owned(),
                    },
                )
                .is_some()
                && matches!(code, "HK" | "CN")
        {
            return None;
        }
    }
    Some(days)
}

fn get(host: &str, path: &str) -> Option<Value> {
    let mut cfg = HttpCfg::download();
    cfg.follow_redirects = false;
    cfg.timeouts = [12000; 4];
    cfg.max_response_bytes = Some(128 * 1024);
    let mut raw = Vec::new();
    let (status, _) = request_with_meta(&cfg, host, path, "GET", false, |chunk| {
        raw.extend_from_slice(chunk);
        true
    })?;

    match status {
        404 if host == "raw.githubusercontent.com" => Some(Value::Null),
        200 => serde_json::from_slice(raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw))
            .ok()
            .filter(|v: &Value| !v.is_null()),
        _ => None,
    }
}

fn fetch(code: &str, y: i32) -> Option<BTreeMap<i32, Year>> {
    fetch_with(code, y, get)
}

fn fetch_with(
    code: &str,
    y: i32,
    mut get: impl FnMut(&str, &str) -> Option<Value>,
) -> Option<BTreeMap<i32, Year>> {
    let mut result = BTreeMap::new();
    let hk = if code == "HK" {
        Some(get("www.1823.gov.hk", "/common/ical/en.json")?)
    } else {
        None
    };
    for year in y..=(y + 1).min(2100) {
        let json;
        let feed = if let Some(ref v) = hk {
            v
        } else {
            json = if code == "CN" {
                get(
                    "raw.githubusercontent.com",
                    &format!("/NateScarlet/holiday-cn/master/{year}.json"),
                )?
            } else {
                get(
                    "date.nager.at",
                    &format!("/api/v3/PublicHolidays/{year}/{code}"),
                )?
            };
            &json
        };
        if year > y
            && code == "CN"
            && (feed.is_null() || feed["days"].as_array().is_some_and(Vec::is_empty))
        {
            continue;
        }
        let days = parse(code, year, feed)?;
        if year > y && code == "HK" && days.is_empty() {
            continue;
        }

        if !complete(code, year, &days) {
            return None;
        }
        result.insert(year, days);
    }
    Some(result)
}

fn path(code: &str) -> PathBuf {
    opentaskbar_core::paths::shared_app_data_dir().join(format!("holidays-{code}.json"))
}
fn load(code: &str) -> Data {
    load_from(code, &path(code))
}
fn load_from(code: &str, file: &std::path::Path) -> Data {
    load_json_cache(file, 512 * 1024, |raw| {
        let data: Data = serde_json::from_str(raw).ok()?;
        (data.checked.is_some_and(valid) && data.years.iter().all(|(&y, v)| complete(code, y, v)))
            .then_some(data)
    })
    .unwrap_or_default()
}
fn refresh(code: &str, manual: bool) -> Option<Data> {
    let info = local_clock_info();
    let today = (info.year, info.month, info.day);
    if !valid(today) {
        return None;
    }
    refresh_at(code, manual, today, &path(code), fetch)
}

fn refresh_at(
    code: &str,
    manual: bool,
    today: Date,
    file: &std::path::Path,
    fetch: impl FnOnce(&str, i32) -> Option<BTreeMap<i32, Year>>,
) -> Option<Data> {
    std::fs::create_dir_all(file.parent()?).ok()?;
    let lock = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file.with_extension("lock"))
        .ok()?;
    lock.try_lock().ok()?;
    let mut data = load_from(code, file);
    if manual || data.due(today) {
        data.years.extend(fetch(code, today.0)?);
        data.checked = Some(today);
        if !store_json_cache(file, &data) {
            return None;
        }
    }
    Some(data)
}

#[derive(Default)]
struct Slot {
    data: Option<Arc<Data>>,
    retry: Option<Instant>,
    busy: bool,
}
static SLOTS: [Mutex<Slot>; REGIONS.len()] = [const {
    Mutex::new(Slot {
        data: None,
        retry: None,
        busy: false,
    })
}; REGIONS.len()];
fn index(region: Region) -> Option<usize> {
    REGIONS.iter().position(|&(r, _)| r == region)
}
fn slot(i: usize) -> std::sync::MutexGuard<'static, Slot> {
    SLOTS[i]
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
pub fn snapshot(region: Region) -> Option<Arc<Data>> {
    slot(index(region)?).data.clone()
}

// Share one transaction across docks. Reopening also picks up changes made
// by the separate Settings process, even with automatic updates disabled.
pub fn poll(settings: CalendarSettings, opening: bool, online: impl FnOnce() -> bool) {
    if !settings.schedule && !settings.festivals {
        return;
    }
    let Some(i) = index(resolve(settings.region)) else {
        return;
    };
    let code = REGIONS[i].1;
    let mut state = slot(i);
    if state.busy {
        return;
    }
    let due = settings.auto_update
        && (settings.schedule || !matches!(code, "CN" | "HK"))
        && state.retry.is_none_or(|t| Instant::now() >= t)
        && online();
    if !opening && !due && state.data.is_some() {
        return;
    }
    state.busy = true;
    drop(state);
    if opentaskbar_core::threads::spawn_shared(move || {
        let cached = load(code);
        slot(i).data = Some(Arc::new(cached));
        if due {
            let _scope = opentaskbar_platform::connectivity::background_scope(true);
            let result = refresh(code, false);
            let mut state = slot(i);
            state.retry = Some(
                Instant::now() + Duration::from_secs(if result.is_some() { 3600 } else { 900 }),
            );
            if let Some(data) = result {
                state.data = Some(Arc::new(data));
            }
        }
        slot(i).busy = false;
    })
    .is_err()
    {
        slot(i).busy = false;
    }
}

pub struct Report {
    pub years: String,
    pub last: String,
    pub failed: bool,
}
pub fn reports(request: Option<Region>) -> Vec<(Region, Report)> {
    REGIONS
        .iter()
        .map(|&(region, code)| (region, report(code, request == Some(region))))
        .collect()
}
fn report(code: &str, manual: bool) -> Report {
    let result = manual.then(|| refresh(code, true)).flatten();
    let failed = manual && result.is_none();
    let data = result.unwrap_or_else(|| load(code));
    let mut years: std::collections::BTreeSet<_> = data.years.keys().copied().collect();
    if matches!(code, "CN" | "HK") {
        years.extend([2026, 2027]);
    }
    let years = years
        .into_iter()
        .map(|y| y.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let last = data
        .checked
        .map_or_else(|| "—".to_owned(), |(y, m, d)| format!("{y}-{m:02}-{d:02}"));
    Report {
        years: if years.is_empty() {
            "—".to_owned()
        } else {
            years
        },
        last,
        failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrections_replace_whole_years_and_failures_preserve_cache() {
        let file = std::env::temp_dir().join(format!(
            "opentaskbar-holidays-test-{}.json",
            std::process::id()
        ));
        let update = |work: u32| {
            refresh_at("CN", true, (2028, 1, 1), &file, |code, y| {
                fetch_with(code, y, |_, url| {
                    if url.ends_with("2029.json") {
                        return Some(Value::Null);
                    }
                    let mut days:Vec<_>=(1..=20).map(|d|serde_json::json!({"date":format!("2028-01-{d:02}"),"isOffDay":true})).collect();
                    days.push(serde_json::json!({"date":"2028-05-01","isOffDay":true}));
                    days.push(serde_json::json!({"date":"2028-10-01","isOffDay":true}));
                    days.push(
                        serde_json::json!({"date":format!("2028-02-{work:02}"),"isOffDay":false}),
                    );
                    Some(
                        serde_json::json!({"year":2028,"papers":["https://www.gov.cn/example"],"days":days}),
                    )
                })
            })
        };
        assert!(update(1).unwrap().day((2028, 2, 1)).is_some());
        let revised = update(2).unwrap();
        assert!(revised.day((2028, 2, 1)).is_none());
        assert!(!revised.covers(2029));
        assert!(update(31).is_none());
        assert!(refresh_at("CN", true, (2028, 1, 2), &file, |_, _| None).is_none());
        let cached = load_from("CN", &file);
        assert_eq!(cached.day((2028, 2, 2)).unwrap().status, Schedule::Work);
        assert_eq!(cached.checked, Some((2028, 1, 1)));
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_file(file.with_extension("lock")).unwrap();
    }

    #[test]
    fn refresh_cadence() {
        let mut data = Data::default();
        assert!(data.due((2027, 1, 1)));
        data.checked = Some((2027, 1, 29));
        assert!(!data.due((2027, 2, 4)));
        assert!(data.due((2027, 2, 5)));
        data.checked = Some((2027, 10, 31));
        assert!(data.due((2027, 11, 1)));
        data.checked = Some((2027, 12, 31));
        assert!(!data.due((2027, 12, 31)));
        assert!(data.due((2028, 1, 1)));
    }
    #[test]
    fn reject_bad_dates_and_partial_years() {
        assert_eq!(date("20280229"), Some((2028, 2, 29)));
        assert!(date("2027-02-29").is_none());
        assert!(date("2028-13-01").is_none());
        let json = serde_json::json!([{"date":"2028-01-01","countryCode":"US","global":false,"types":["Public"],"localName":"State only"}]);
        assert!(parse("JP", 2028, &json).is_none());
        assert!(parse("US", 2027, &json).is_none());
        let days = parse("US", 2028, &json).unwrap();
        assert!(days.is_empty());
        assert!(!complete("US", 2028, &days));
    }
    #[test]
    #[ignore = "contacts the public holiday providers"]
    fn live_holiday_feeds() {
        for &(_, code) in REGIONS {
            let years = fetch(code, 2026).unwrap_or_else(|| panic!("{code}"));
            assert_eq!(years.len(), 2, "{code}");
        }
    }
}
