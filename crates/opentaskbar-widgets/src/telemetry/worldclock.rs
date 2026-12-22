//! 100% offline World Clock telemetry: 26 major world cities with Windows Dynamic Time Zone
//! DST resolution and pure UTC-offset math fallback. Zero network requests or API keys.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

use super::model::{
    days_in_month, format_month_day, format_short_date_with_weekday, weekday_of, weekday_short_name,
};

/// One offline city entry in the built-in World Clock catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldCity {
    pub id: &'static str,
    pub code: &'static str,
    pub name: &'static str,
    /// Fallback standard UTC offset in minutes (supports half-hour zones like Mumbai +330).
    pub standard_offset_minutes: i32,
    /// Windows Time Zone Registry key name under
    /// `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones`.
    pub windows_tz_id: &'static str,
}

/// Default pinned cities when `DockSettings::worldclock_cities` is empty.
pub const DEFAULT_WORLDCLOCK_CITIES: [&str; 4] = ["istanbul", "london", "new_york", "tokyo"];

/// Built-in catalog of 26 major world cities (100% offline).
pub const WORLD_CITIES: &[WorldCity] = &[
    WorldCity {
        id: "istanbul",
        code: "IST",
        name: "Istanbul",
        standard_offset_minutes: 180,
        windows_tz_id: "Turkey Standard Time",
    },
    WorldCity {
        id: "london",
        code: "LON",
        name: "London",
        standard_offset_minutes: 0,
        windows_tz_id: "GMT Standard Time",
    },
    WorldCity {
        id: "new_york",
        code: "NYC",
        name: "New York",
        standard_offset_minutes: -300,
        windows_tz_id: "Eastern Standard Time",
    },
    WorldCity {
        id: "tokyo",
        code: "TYO",
        name: "Tokyo",
        standard_offset_minutes: 540,
        windows_tz_id: "Tokyo Standard Time",
    },
    WorldCity {
        id: "paris",
        code: "PAR",
        name: "Paris",
        standard_offset_minutes: 60,
        windows_tz_id: "Romance Standard Time",
    },
    WorldCity {
        id: "berlin",
        code: "BER",
        name: "Berlin",
        standard_offset_minutes: 60,
        windows_tz_id: "W. Europe Standard Time",
    },
    WorldCity {
        id: "amsterdam",
        code: "AMS",
        name: "Amsterdam",
        standard_offset_minutes: 60,
        windows_tz_id: "W. Europe Standard Time",
    },
    WorldCity {
        id: "madrid",
        code: "MAD",
        name: "Madrid",
        standard_offset_minutes: 60,
        windows_tz_id: "Romance Standard Time",
    },
    WorldCity {
        id: "zurich",
        code: "ZRH",
        name: "Zurich",
        standard_offset_minutes: 60,
        windows_tz_id: "W. Europe Standard Time",
    },
    WorldCity {
        id: "cairo",
        code: "CAI",
        name: "Cairo",
        standard_offset_minutes: 120,
        windows_tz_id: "Egypt Standard Time",
    },
    WorldCity {
        id: "riyadh",
        code: "RUH",
        name: "Riyadh",
        standard_offset_minutes: 180,
        windows_tz_id: "Arab Standard Time",
    },
    WorldCity {
        id: "dubai",
        code: "DXB",
        name: "Dubai",
        standard_offset_minutes: 240,
        windows_tz_id: "Arabian Standard Time",
    },
    WorldCity {
        id: "mumbai",
        code: "BOM",
        name: "Mumbai",
        standard_offset_minutes: 330,
        windows_tz_id: "India Standard Time",
    },
    WorldCity {
        id: "bangkok",
        code: "BKK",
        name: "Bangkok",
        standard_offset_minutes: 420,
        windows_tz_id: "SE Asia Standard Time",
    },
    WorldCity {
        id: "singapore",
        code: "SIN",
        name: "Singapore",
        standard_offset_minutes: 480,
        windows_tz_id: "Singapore Standard Time",
    },
    WorldCity {
        id: "hong_kong",
        code: "HKG",
        name: "Hong Kong",
        standard_offset_minutes: 480,
        windows_tz_id: "China Standard Time",
    },
    WorldCity {
        id: "shanghai",
        code: "SHA",
        name: "Shanghai",
        standard_offset_minutes: 480,
        windows_tz_id: "China Standard Time",
    },
    WorldCity {
        id: "seoul",
        code: "SEL",
        name: "Seoul",
        standard_offset_minutes: 540,
        windows_tz_id: "Korea Standard Time",
    },
    WorldCity {
        id: "sydney",
        code: "SYD",
        name: "Sydney",
        standard_offset_minutes: 600,
        windows_tz_id: "AUS Eastern Standard Time",
    },
    WorldCity {
        id: "auckland",
        code: "AKL",
        name: "Auckland",
        standard_offset_minutes: 720,
        windows_tz_id: "New Zealand Standard Time",
    },
    WorldCity {
        id: "san_francisco",
        code: "SFO",
        name: "San Francisco",
        standard_offset_minutes: -480,
        windows_tz_id: "Pacific Standard Time",
    },
    WorldCity {
        id: "los_angeles",
        code: "LAX",
        name: "Los Angeles",
        standard_offset_minutes: -480,
        windows_tz_id: "Pacific Standard Time",
    },
    WorldCity {
        id: "chicago",
        code: "CHI",
        name: "Chicago",
        standard_offset_minutes: -360,
        windows_tz_id: "Central Standard Time",
    },
    WorldCity {
        id: "toronto",
        code: "YYZ",
        name: "Toronto",
        standard_offset_minutes: -300,
        windows_tz_id: "Eastern Standard Time",
    },
    WorldCity {
        id: "mexico_city",
        code: "MEX",
        name: "Mexico City",
        standard_offset_minutes: -360,
        windows_tz_id: "Central Standard Time (Mexico)",
    },
    WorldCity {
        id: "sao_paulo",
        code: "SAO",
        name: "São Paulo",
        standard_offset_minutes: -180,
        windows_tz_id: "E. South America Standard Time",
    },
];

/// Relative calendar day compared to the machine's local date.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelativeDay {
    Yesterday,
    Today,
    Tomorrow,
}

impl RelativeDay {
    #[must_use]
    pub fn localized(self) -> String {
        match self {
            Self::Yesterday => loc::t(loc::Key::WorldClockYesterday),
            Self::Today => loc::t(loc::Key::Today),
            Self::Tomorrow => loc::t(loc::Key::WorldClockTomorrow),
        }
        .to_owned()
    }
}

/// Snapshot of a single city's live local date & time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldCityTime {
    pub city: WorldCity,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub weekday: u32,
    pub hour: u8,
    pub minute: u8,
    pub offset_minutes: i32,
    pub relative_day: RelativeDay,
    pub is_night: bool,
}

impl WorldCityTime {
    /// Formatted `HH:MM` (24-hour) or `h:MM AM/PM` (12-hour) string.
    #[must_use]
    pub fn formatted_time(&self, clock_24_hour: bool) -> String {
        format_world_time(self.hour, self.minute, clock_24_hour)
    }

    /// Compact `UTC+3`, `UTC-5`, `UTC+5:30` offset badge.
    #[must_use]
    pub fn utc_offset_label(&self) -> String {
        format_utc_offset(self.offset_minutes)
    }

    /// Localized short date like `"Sun 6 Dec"`.
    #[must_use]
    pub fn short_date(&self) -> String {
        let culture = loc::language();
        let wd = weekday_short_name(self.weekday);
        let date = format_month_day(culture, self.month, self.day, true);
        format_short_date_with_weekday(culture, &date, &wd)
    }
}

/// Finds a built-in city by its stable lowercase ID (or 3-letter code / display name).
#[must_use]
pub fn find_world_city(query: &str) -> Option<WorldCity> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    WORLD_CITIES
        .iter()
        .find(|c| {
            c.id.eq_ignore_ascii_case(q)
                || c.code.eq_ignore_ascii_case(q)
                || c.name.eq_ignore_ascii_case(q)
        })
        .copied()
}

/// Resolves the user's tracked watchlist from `DockSettings`, falling back to the
/// 4 default cities (`Istanbul`, `London`, `New York`, `Tokyo`) when unset or invalid.
#[must_use]
pub fn tracked_world_cities(settings: &DockSettings) -> Vec<WorldCity> {
    let mut out = Vec::new();
    let push_unique = |out: &mut Vec<WorldCity>, id: &str| {
        if let Some(city) = find_world_city(id)
            && !out
                .iter()
                .any(|existing: &WorldCity| existing.id == city.id)
        {
            out.push(city);
        }
    };
    if !settings.worldclock_cities.is_empty() {
        for id in &settings.worldclock_cities {
            push_unique(&mut out, id);
        }
    } else if let Some(arr) = settings
        .extra
        .get("worldclock_cities")
        .or_else(|| settings.extra.get("WorldclockCities"))
        .and_then(|v| v.as_array())
    {
        for id in arr.iter().filter_map(|v| v.as_str()) {
            push_unique(&mut out, id);
        }
    }
    if out.is_empty() {
        for id in DEFAULT_WORLDCLOCK_CITIES {
            push_unique(&mut out, id);
        }
    }
    out
}

/// Returns whether a local hour (`0..24`) is considered nighttime (`< 6` or `>= 19`).
#[must_use]
pub const fn world_clock_is_night(hour: u8) -> bool {
    hour < 6 || hour >= 19
}

/// Formats `hour:minute` in 24-hour or localized 12-hour format.
#[must_use]
pub fn format_world_time(hour: u8, minute: u8, clock_24_hour: bool) -> String {
    let h = hour % 24;
    let m = minute % 60;
    if clock_24_hour {
        format!("{h:02}:{m:02}")
    } else {
        let h12 = match h % 12 {
            0 => 12,
            v => v,
        };
        let suffix = if h < 12 {
            loc::t(loc::Key::ClockAm)
        } else {
            loc::t(loc::Key::ClockPm)
        };
        format!("{h12}:{m:02} {suffix}")
    }
}

/// Formats a UTC offset in minutes as `UTC+0`, `UTC+3`, `UTC-5`, `UTC+5:30`, etc.
#[must_use]
pub fn format_utc_offset(offset_minutes: i32) -> String {
    let sign = if offset_minutes < 0 { "-" } else { "+" };
    let abs = offset_minutes.abs();
    let hours = abs / 60;
    let mins = abs % 60;
    if mins == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{mins:02}")
    }
}

/// Howard Hinnant's proleptic Gregorian `civil_from_days` (days since 1970-01-01).
#[must_use]
pub fn civil_from_unix_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m as u32, d as u32)
}

/// Inverse of [`civil_from_unix_days`]: days since 1970-01-01.
#[must_use]
pub fn unix_days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Pure, deterministic world-city time calculation for an arbitrary UTC timestamp.
#[must_use]
pub fn city_time_at_utc(
    city: WorldCity,
    utc_unix_secs: i64,
    local_offset_minutes: i32,
    city_offset_minutes: i32,
) -> WorldCityTime {
    let city_local_secs = utc_unix_secs + i64::from(city_offset_minutes) * 60;
    let city_days = city_local_secs.div_euclid(86_400);
    let secs_in_day = city_local_secs.rem_euclid(86_400);
    let hour = (secs_in_day / 3600) as u8;
    let minute = ((secs_in_day % 3600) / 60) as u8;
    let (year, month, day) = civil_from_unix_days(city_days);
    let weekday = (city_days + 4).rem_euclid(7) as u32;

    let machine_local_days =
        (utc_unix_secs + i64::from(local_offset_minutes) * 60).div_euclid(86_400);
    let relative_day = match (city_days - machine_local_days).cmp(&0) {
        std::cmp::Ordering::Less => RelativeDay::Yesterday,
        std::cmp::Ordering::Equal => RelativeDay::Today,
        std::cmp::Ordering::Greater => RelativeDay::Tomorrow,
    };

    WorldCityTime {
        city,
        year,
        month,
        day,
        weekday,
        hour,
        minute,
        offset_minutes: city_offset_minutes,
        relative_day,
        is_night: world_clock_is_night(hour),
    }
}

/// Current UTC Unix timestamp in seconds.
#[must_use]
pub fn current_utc_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Computes the signed UTC offset in minutes from a `(local, utc)` `SYSTEMTIME` pair,
/// using the full civil date so offsets above UTC+12 (e.g. NZDT +13:00, Chatham +12:45,
/// Kiritimati +14:00) never wrap around to negative offsets.
#[must_use]
pub fn utc_offset_minutes_from_system_times(local: SYSTEMTIME, utc: SYSTEMTIME) -> i32 {
    let local_days = unix_days_from_civil(
        i32::from(local.wYear),
        u32::from(local.wMonth),
        u32::from(local.wDay),
    );
    let utc_days = unix_days_from_civil(
        i32::from(utc.wYear),
        u32::from(utc.wMonth),
        u32::from(utc.wDay),
    );
    let local_mins = i64::from(local.wHour) * 60 + i64::from(local.wMinute);
    let utc_mins = i64::from(utc.wHour) * 60 + i64::from(utc.wMinute);
    let raw_diff = ((local_days - utc_days) * 1440 + (local_mins - utc_mins)).clamp(-900, 900);
    // Every real Windows/IANA timezone offset is a 15-minute multiple; rounding absorbs a
    // rare 1-minute tick boundary skew between consecutive `GetLocalTime` / `GetSystemTime` calls.
    let rounded = if raw_diff >= 0 {
        ((raw_diff + 7) / 15) * 15
    } else {
        ((raw_diff - 7) / 15) * 15
    };
    rounded as i32
}

/// Machine's current UTC offset in minutes derived from `GetLocalTime` vs `GetSystemTime`.
#[must_use]
pub fn local_utc_offset_minutes() -> i32 {
    let mut lt = SYSTEMTIME::default();
    let mut ut = SYSTEMTIME::default();
    // SAFETY: both SYSTEMTIME structs are valid stack allocations.
    unsafe {
        GetLocalTime(&raw mut lt);
        GetSystemTime(&raw mut ut);
    }
    utc_offset_minutes_from_system_times(lt, ut)
}

/// Binary layout of Windows `REG_TZI_FORMAT` (44 bytes).
#[derive(Clone, Copy)]
struct RegTzi {
    bias: i32,
    standard_bias: i32,
    daylight_bias: i32,
    standard_date: SYSTEMTIME,
    daylight_date: SYSTEMTIME,
}

impl RegTzi {
    fn from_bytes(buf: &[u8]) -> Option<Self> {
        if buf.len() < 44 {
            return None;
        }
        let read_i32 = |at: usize| -> Option<i32> {
            Some(i32::from_le_bytes(buf[at..at + 4].try_into().ok()?))
        };
        let read_u16 = |at: usize| -> Option<u16> {
            Some(u16::from_le_bytes(buf[at..at + 2].try_into().ok()?))
        };
        let read_st = |at: usize| -> Option<SYSTEMTIME> {
            Some(SYSTEMTIME {
                wYear: read_u16(at)?,
                wMonth: read_u16(at + 2)?,
                wDayOfWeek: read_u16(at + 4)?,
                wDay: read_u16(at + 6)?,
                wHour: read_u16(at + 8)?,
                wMinute: read_u16(at + 10)?,
                wSecond: read_u16(at + 12)?,
                wMilliseconds: read_u16(at + 14)?,
            })
        };
        Some(Self {
            bias: read_i32(0)?,
            standard_bias: read_i32(4)?,
            daylight_bias: read_i32(8)?,
            standard_date: read_st(12)?,
            daylight_date: read_st(28)?,
        })
    }

    /// Evaluates the exact UTC offset in minutes for `utc_unix_secs` under this Windows rule.
    fn offset_minutes_at(&self, utc_unix_secs: i64, year: i32) -> i32 {
        let std_offset = -(self.bias + self.standard_bias);
        if self.standard_date.wMonth == 0 || self.daylight_date.wMonth == 0 {
            return std_offset;
        }
        let dst_offset = -(self.bias + self.daylight_bias);
        let Some(dst_start_local) = transition_unix_secs(year, self.daylight_date) else {
            return std_offset;
        };
        let Some(std_start_local) = transition_unix_secs(year, self.standard_date) else {
            return std_offset;
        };
        // `daylight_date` is given in local standard time; `standard_date` in local daylight time.
        let dst_start_utc = dst_start_local - i64::from(std_offset) * 60;
        let std_start_utc = std_start_local - i64::from(dst_offset) * 60;
        let in_dst = if dst_start_utc < std_start_utc {
            utc_unix_secs >= dst_start_utc && utc_unix_secs < std_start_utc
        } else {
            utc_unix_secs >= dst_start_utc || utc_unix_secs < std_start_utc
        };
        if in_dst { dst_offset } else { std_offset }
    }
}

/// Converts a Windows `SYSTEMTIME` DST transition rule for `year` into local Unix seconds.
fn transition_unix_secs(year: i32, st: SYSTEMTIME) -> Option<i64> {
    let month = u32::from(st.wMonth);
    if !(1..=12).contains(&month) {
        return None;
    }
    let y = if st.wYear != 0 {
        i32::from(st.wYear)
    } else {
        year
    };
    let day = if st.wYear != 0 {
        u32::from(st.wDay)
    } else {
        let nth = u32::from(st.wDay);
        let target_dow = u32::from(st.wDayOfWeek) % 7;
        let first_dow = weekday_of(y, month, 1);
        let offset = (target_dow + 7 - first_dow) % 7;
        let max_day = days_in_month(y, month);
        if nth >= 5 {
            // Last occurrence of `target_dow` in the month.
            let mut d = 1 + offset;
            while d + 7 <= max_day {
                d += 7;
            }
            d
        } else {
            (1 + offset + 7 * nth.saturating_sub(1)).min(max_day)
        }
    };
    let days = unix_days_from_civil(y, month, day);
    Some(
        days * 86_400
            + i64::from(st.wHour) * 3600
            + i64::from(st.wMinute) * 60
            + i64::from(st.wSecond),
    )
}

fn read_registry_tzi(tz_id: &str, year: i32) -> Option<RegTzi> {
    let read_val = |subkey: &str, value_name: &str| -> Option<RegTzi> {
        let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let value_w: Vec<u16> = value_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut hkey = std::ptr::null_mut();
        // SAFETY: `subkey_w` is NUL-terminated UTF-16 and `hkey` receives an open handle closed below.
        let opened = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                subkey_w.as_ptr(),
                0,
                KEY_READ,
                &raw mut hkey,
            )
        };
        if opened != 0 {
            return None;
        }
        let mut reg_type = 0u32;
        let mut buf = [0u8; 64];
        let mut len = buf.len() as u32;
        // SAFETY: `hkey` is open, `value_w` is NUL-terminated, and `buf` is `len` bytes long.
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                value_w.as_ptr(),
                std::ptr::null(),
                &raw mut reg_type,
                buf.as_mut_ptr(),
                &raw mut len,
            )
        };
        // SAFETY: `hkey` was opened by `RegOpenKeyExW` above.
        unsafe {
            RegCloseKey(hkey);
        }
        if status == 0 && reg_type == REG_BINARY {
            RegTzi::from_bytes(&buf[..len as usize])
        } else {
            None
        }
    };
    let dyn_subkey =
        format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones\{tz_id}\Dynamic DST");
    if let Some(tzi) = read_val(&dyn_subkey, &year.to_string()) {
        return Some(tzi);
    }
    let base_subkey = format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Time Zones\{tz_id}");
    read_val(&base_subkey, "TZI")
}

/// Resolves a city's current UTC offset in minutes, respecting Windows Dynamic DST rules
/// with a bounded per-year cache and falling back to `city.standard_offset_minutes`.
#[must_use]
pub fn resolve_city_offset_minutes(city: WorldCity, utc_unix_secs: i64) -> i32 {
    type TziCacheMap = HashMap<(&'static str, i32), Option<RegTzi>>;
    static TZI_CACHE: OnceLock<Mutex<TziCacheMap>> = OnceLock::new();
    let (year, _, _) = civil_from_unix_days(utc_unix_secs.div_euclid(86_400));
    let tzi = {
        let cache = TZI_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let mut guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.len() > 128 {
            guard.clear();
        }
        *guard
            .entry((city.windows_tz_id, year))
            .or_insert_with(|| read_registry_tzi(city.windows_tz_id, year))
    };
    tzi.map_or(city.standard_offset_minutes, |rule| {
        rule.offset_minutes_at(utc_unix_secs, year)
    })
}

/// One wall-clock reading shared by every clock-derived chip in a refresh: the
/// `GetLocalTime`/`GetSystemTime` pair is queried once instead of per widget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockSample {
    pub utc_unix_secs: i64,
    pub local_offset_minutes: i32,
}

impl ClockSample {
    #[must_use]
    pub fn now() -> Self {
        Self {
            utc_unix_secs: current_utc_unix_secs(),
            local_offset_minutes: local_utc_offset_minutes(),
        }
    }

    /// City-local time for this reading; the time-zone registry read is cached per year.
    #[must_use]
    pub fn city_time(self, city: WorldCity) -> WorldCityTime {
        let city_offset = resolve_city_offset_minutes(city, self.utc_unix_secs);
        city_time_at_utc(
            city,
            self.utc_unix_secs,
            self.local_offset_minutes,
            city_offset,
        )
    }
}

/// Computes the live local date/time for `city` right now (100% offline).
#[must_use]
pub fn live_city_time(city: WorldCity) -> WorldCityTime {
    ClockSample::now().city_time(city)
}

/// Computes live local times for every tracked city in `settings` using one shared timestamp.
#[must_use]
pub fn live_tracked_city_times(settings: &DockSettings) -> Vec<WorldCityTime> {
    let sample = ClockSample::now();
    tracked_world_cities(settings)
        .into_iter()
        .map(|city| sample.city_time(city))
        .collect()
}
