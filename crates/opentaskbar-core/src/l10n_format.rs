//! CLDR cardinal plural rules and locale-aware number, percentage, date, and
//! duration formatting shared across OpenTaskbar crates.
//!
//! Rules follow Unicode CLDR v45/46 cardinal plural definitions for all 25
//! shipped locales with zero additional runtime dependencies.

use crate::i18n;

mod chinese_lunar;
pub use chinese_lunar::{ChineseLunarDate, chinese_lunar_date};

/// CLDR cardinal plural category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl PluralCategory {
    /// Catalog key suffix tried first for this plural category.
    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Zero => "Zero",
            Self::One => "One",
            Self::Two => "Two",
            Self::Few => "Few",
            Self::Many => "Many",
            Self::Other => "Other",
        }
    }
}

fn primary_lang(locale: &str) -> &str {
    locale.trim().split(['-', '_']).next().unwrap_or(locale)
}

/// Cardinal plural category for an integer count under `locale` (CLDR v45/46).
pub fn plural_category(locale: &str, count: i64) -> PluralCategory {
    let n = count.unsigned_abs();
    plural_category_decimal(locale, n, 0, 0)
}

/// Cardinal plural category for a decimal number split into integer part,
/// visible fraction digit count `v`, and fraction integer value `f` (exponent `e = 0`).
pub fn plural_category_decimal(locale: &str, i: u64, v: u32, f: u64) -> PluralCategory {
    plural_category_full(locale, i, v, f, 0)
}

/// Cardinal plural category following CLDR v45/46 rules including compact
/// decimal exponent operand `e` (used by Romance `many` forms).
pub fn plural_category_full(locale: &str, i: u64, v: u32, f: u64, e: u32) -> PluralCategory {
    let trimmed = locale.trim();
    let lang = primary_lang(trimmed);
    let mod10 = i % 10;
    let mod100 = i % 100;

    if lang.eq_ignore_ascii_case("ar") {
        // Arabic: CLDR uses numeric `n` (so `f == 0` includes `0.0`, `1.0`, `2.0`, `3.0`, ...).
        if f == 0 && e == 0 {
            return match i {
                0 => PluralCategory::Zero,
                1 => PluralCategory::One,
                2 => PluralCategory::Two,
                _ if (3..=10).contains(&mod100) => PluralCategory::Few,
                _ if (11..=99).contains(&mod100) => PluralCategory::Many,
                _ => PluralCategory::Other,
            };
        }
        return PluralCategory::Other;
    }
    if lang.eq_ignore_ascii_case("ru") || lang.eq_ignore_ascii_case("uk") {
        // Russian & Ukrainian: one, few, many (integers), other (decimals).
        if v == 0 {
            return if mod10 == 1 && mod100 != 11 {
                PluralCategory::One
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                PluralCategory::Few
            } else {
                PluralCategory::Many
            };
        }
        return PluralCategory::Other;
    }
    if lang.eq_ignore_ascii_case("pl") {
        // Polish: one (1), few (2..4 except 12..14), many (int others), other (decimals).
        if v == 0 {
            return if i == 1 {
                PluralCategory::One
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                PluralCategory::Few
            } else {
                PluralCategory::Many
            };
        }
        return PluralCategory::Other;
    }
    if lang.eq_ignore_ascii_case("sr") {
        // Serbian (Cyrillic & Latin): one, few, other (CLDR handles both i and f).
        let f_mod10 = f % 10;
        let f_mod100 = f % 100;
        if (v == 0 && mod10 == 1 && mod100 != 11) || (f_mod10 == 1 && f_mod100 != 11) {
            return PluralCategory::One;
        }
        if (v == 0 && (2..=4).contains(&mod10) && !(12..=14).contains(&mod100))
            || ((2..=4).contains(&f_mod10) && !(12..=14).contains(&f_mod100))
        {
            return PluralCategory::Few;
        }
        return PluralCategory::Other;
    }
    if lang.eq_ignore_ascii_case("fr") {
        return if i == 0 || i == 1 {
            PluralCategory::One
        } else if (e == 0 && v == 0 && i != 0 && i.is_multiple_of(1_000_000)) || e >= 6 {
            PluralCategory::Many
        } else {
            PluralCategory::Other
        };
    }
    if lang.eq_ignore_ascii_case("pt") {
        let is_pt_pt = trimmed
            .split_once(['-', '_'])
            .is_some_and(|(_, region)| region.eq_ignore_ascii_case("pt"));
        let is_one = if is_pt_pt {
            i == 1 && v == 0
        } else {
            i == 0 || i == 1
        };
        return if is_one {
            PluralCategory::One
        } else if (e == 0 && v == 0 && i != 0 && i.is_multiple_of(1_000_000)) || e >= 6 {
            PluralCategory::Many
        } else {
            PluralCategory::Other
        };
    }
    if lang.eq_ignore_ascii_case("es") {
        return if i == 1 && f == 0 && e == 0 {
            PluralCategory::One
        } else if (e == 0 && v == 0 && i != 0 && i.is_multiple_of(1_000_000)) || e >= 6 {
            PluralCategory::Many
        } else {
            PluralCategory::Other
        };
    }
    if lang.eq_ignore_ascii_case("it") {
        return if i == 1 && v == 0 {
            PluralCategory::One
        } else if (e == 0 && v == 0 && i != 0 && i.is_multiple_of(1_000_000)) || e >= 6 {
            PluralCategory::Many
        } else {
            PluralCategory::Other
        };
    }
    if lang.eq_ignore_ascii_case("hi") {
        return if (i == 0 || (i == 1 && f == 0)) && e == 0 {
            PluralCategory::One
        } else {
            PluralCategory::Other
        };
    }
    if lang.eq_ignore_ascii_case("si") {
        return if ((i == 0 && (f == 0 || f == 1)) || (i == 1 && f == 0)) && e == 0 {
            PluralCategory::One
        } else {
            PluralCategory::Other
        };
    }
    if lang.eq_ignore_ascii_case("id")
        || lang.eq_ignore_ascii_case("ja")
        || lang.eq_ignore_ascii_case("ko")
        || lang.eq_ignore_ascii_case("zh")
        || lang.eq_ignore_ascii_case("yue")
    {
        return PluralCategory::Other;
    }
    if lang.eq_ignore_ascii_case("bg")
        || lang.eq_ignore_ascii_case("ta")
        || lang.eq_ignore_ascii_case("tr")
    {
        // Bulgarian, Tamil, Turkish: CLDR `one` uses `n = 1` (so `1.0` is `One` at `e == 0`).
        return if i == 1 && f == 0 && e == 0 {
            PluralCategory::One
        } else {
            PluralCategory::Other
        };
    }
    // Germanic (en, de, nl, sv): one (i=1, v=0), other.
    if i == 1 && v == 0 {
        PluralCategory::One
    } else {
        PluralCategory::Other
    }
}

/// Internal pluralized lookup helper used by `t(key.count(n))`.
pub(crate) fn t_plural_culture_in_snapshot_into(
    out: &mut String,
    snap: i18n::LocaleSnapshot,
    base_key: &str,
    count: i64,
) {
    let locale_tag = snap.locale().tag();
    let category = plural_category(locale_tag, count);
    // Probe bare `base_key` before `"One"` so partial families such as
    // `StickyNoteCount` (base + One/Two/Few) fall back cleanly for >= 5.
    let candidates = [category.suffix(), "Other", "Many", "", "One"];
    let mut resolved: Option<(usize, &'static str)> = None;
    let mut key_buf = [0u8; 160];
    for suffix in candidates {
        let needed = base_key.len() + suffix.len();
        if needed <= key_buf.len() {
            key_buf[..base_key.len()].copy_from_slice(base_key.as_bytes());
            key_buf[base_key.len()..needed].copy_from_slice(suffix.as_bytes());
            if let Ok(full) = std::str::from_utf8(&key_buf[..needed])
                && let Some(found) = i18n::lookup_static_id_in_snapshot(snap, full)
            {
                resolved = Some(found);
                break;
            }
        } else {
            let full = format!("{base_key}{suffix}");
            if let Some(found) = i18n::lookup_static_id_in_snapshot(snap, &full) {
                resolved = Some(found);
                break;
            }
        }
    }
    let mut num_buf = [0u8; 48];
    let count_str = format_integer_stack(locale_tag, count, &mut num_buf);
    let Some((key_id, tpl)) = resolved else {
        out.push_str(count_str);
        return;
    };
    let isolate = snap.direction().is_rtl();
    i18n::format_id_with_template_into(out, snap, key_id, tpl, &[count_str], isolate);
}

/// Number formatting separators for a locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberSymbols {
    pub decimal: char,
    pub group: char,
    /// When true, groups as `3,2,2,...` (Indian lakh/crore system: `12,34,567`).
    pub indian_grouping: bool,
}

/// Returns decimal and thousands-grouping separators for `locale`.
pub fn number_symbols(locale: &str) -> NumberSymbols {
    let trimmed = locale.trim();
    let primary = primary_lang(trimmed);
    let indian = trimmed.eq_ignore_ascii_case("hi")
        || trimmed.eq_ignore_ascii_case("hi-in")
        || trimmed.eq_ignore_ascii_case("en-in")
        || trimmed.eq_ignore_ascii_case("ta-in");
    if primary.eq_ignore_ascii_case("de")
        || primary.eq_ignore_ascii_case("tr")
        || primary.eq_ignore_ascii_case("it")
        || primary.eq_ignore_ascii_case("es")
        || primary.eq_ignore_ascii_case("nl")
        || primary.eq_ignore_ascii_case("pt")
        || primary.eq_ignore_ascii_case("sr")
        || primary.eq_ignore_ascii_case("id")
    {
        NumberSymbols {
            decimal: ',',
            group: '.',
            indian_grouping: false,
        }
    } else if primary.eq_ignore_ascii_case("fr")
        || primary.eq_ignore_ascii_case("ru")
        || primary.eq_ignore_ascii_case("uk")
        || primary.eq_ignore_ascii_case("pl")
        || primary.eq_ignore_ascii_case("sv")
        || primary.eq_ignore_ascii_case("bg")
    {
        NumberSymbols {
            decimal: ',',
            group: '\u{00A0}',
            indian_grouping: false,
        }
    } else {
        NumberSymbols {
            decimal: '.',
            group: ',',
            indian_grouping: indian,
        }
    }
}

fn format_grouped_digits(digits: &str, group: char, indian: bool) -> String {
    let bytes = digits.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return digits.to_owned();
    }
    let mut out = String::with_capacity(len + len / 2);
    if indian {
        let prefix_len = len - 3;
        let rem = prefix_len % 2;
        if rem > 0 {
            out.push_str(&digits[..rem]);
            out.push(group);
        }
        let mut idx = rem;
        while idx < prefix_len {
            out.push_str(&digits[idx..idx + 2]);
            out.push(group);
            idx += 2;
        }
        out.push_str(&digits[prefix_len..]);
    } else {
        let rem = len % 3;
        if rem > 0 {
            out.push_str(&digits[..rem]);
            out.push(group);
        }
        let mut idx = rem;
        while idx < len {
            out.push_str(&digits[idx..idx + 3]);
            if idx + 3 < len {
                out.push(group);
            }
            idx += 3;
        }
    }
    out
}

/// Formats a signed integer into a caller-provided stack buffer with zero heap allocation.
///
/// Buffer capacity (48 bytes) covers `-i64::MIN` (20 bytes) plus up to 9 Indian/Western
/// grouping separators (at most 18 bytes when using 2-byte NBSP `\u{00A0}`).
fn format_integer_stack<'a>(locale: &str, value: i64, out_buf: &'a mut [u8; 48]) -> &'a str {
    let symbols = number_symbols(locale);
    let mut sep_buf = [0u8; 4];
    let sep_bytes = symbols.group.encode_utf8(&mut sep_buf).as_bytes();

    let mut raw = [0u8; 20];
    let mut n = value.unsigned_abs();
    let mut raw_pos = raw.len();
    loop {
        raw_pos -= 1;
        raw[raw_pos] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    let digits = &raw[raw_pos..];
    let mut out_pos = 0usize;
    if value < 0 {
        out_buf[out_pos] = b'-';
        out_pos += 1;
    }
    let len = digits.len();
    if len <= 3 {
        out_buf[out_pos..out_pos + len].copy_from_slice(digits);
        out_pos += len;
    } else if symbols.indian_grouping {
        let prefix_len = len - 3;
        let rem = prefix_len % 2;
        if rem > 0 {
            out_buf[out_pos..out_pos + rem].copy_from_slice(&digits[..rem]);
            out_pos += rem;
            out_buf[out_pos..out_pos + sep_bytes.len()].copy_from_slice(sep_bytes);
            out_pos += sep_bytes.len();
        }
        let mut idx = rem;
        while idx < prefix_len {
            out_buf[out_pos..out_pos + 2].copy_from_slice(&digits[idx..idx + 2]);
            out_pos += 2;
            out_buf[out_pos..out_pos + sep_bytes.len()].copy_from_slice(sep_bytes);
            out_pos += sep_bytes.len();
            idx += 2;
        }
        out_buf[out_pos..out_pos + 3].copy_from_slice(&digits[prefix_len..]);
        out_pos += 3;
    } else {
        let rem = len % 3;
        if rem > 0 {
            out_buf[out_pos..out_pos + rem].copy_from_slice(&digits[..rem]);
            out_pos += rem;
            out_buf[out_pos..out_pos + sep_bytes.len()].copy_from_slice(sep_bytes);
            out_pos += sep_bytes.len();
        }
        let mut idx = rem;
        while idx < len {
            out_buf[out_pos..out_pos + 3].copy_from_slice(&digits[idx..idx + 3]);
            out_pos += 3;
            if idx + 3 < len {
                out_buf[out_pos..out_pos + sep_bytes.len()].copy_from_slice(sep_bytes);
                out_pos += sep_bytes.len();
            }
            idx += 3;
        }
    }
    std::str::from_utf8(&out_buf[..out_pos]).unwrap_or("0")
}

/// Formats a signed integer using locale-appropriate grouping separators.
pub fn format_integer(locale: &str, value: i64) -> String {
    let mut buf = [0u8; 48];
    format_integer_stack(locale, value, &mut buf).to_owned()
}

/// Formats a floating-point number with `decimals` fractional digits and
/// locale-appropriate decimal/grouping separators.
pub fn format_number(locale: &str, value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let symbols = number_symbols(locale);
    let sign = if value.is_sign_negative() && value != 0.0 {
        "-"
    } else {
        ""
    };
    let raw = format!("{:.*}", decimals, value.abs());
    if let Some((int_part, frac_part)) = raw.split_once('.') {
        let grouped = format_grouped_digits(int_part, symbols.group, symbols.indian_grouping);
        format!("{sign}{grouped}{}{frac_part}", symbols.decimal)
    } else {
        let grouped = format_grouped_digits(&raw, symbols.group, symbols.indian_grouping);
        format!("{sign}{grouped}")
    }
}

/// Formats a percentage value following CLDR `standard-percent` placement rules
/// (`tr-TR`: `%50`, `fr-FR`/`de-DE`/`sv-SE`/`ru-RU`/`uk-UA`: `50 %`, others incl. `pl`/`bg`: `50%`).
pub fn format_percent(locale: &str, value: f64, decimals: usize) -> String {
    let num = format_number(locale, value, decimals);
    let primary = primary_lang(locale);
    if primary.eq_ignore_ascii_case("tr") {
        format!("%{num}")
    } else if matches!(
        primary.to_ascii_lowercase().as_str(),
        "fr" | "de" | "sv" | "ru" | "uk"
    ) {
        format!("{num}\u{00A0}%")
    } else {
        format!("{num}%")
    }
}

/// Locale-aware compact number formatting (unifies widget telemetry formatters).
pub fn format_compact_number(locale: &str, value: f64) -> String {
    if !value.is_finite() {
        return "—".to_owned();
    }
    let abs = value.abs();
    let sign = if value < 0.0 { "-" } else { "" };
    let primary = primary_lang(locale).to_ascii_lowercase();
    if matches!(primary.as_str(), "ja" | "ko" | "zh" | "yue") {
        let is_simplified_ten_thousand = primary == "ja"
            || (primary == "zh" && {
                let norm = locale.trim().to_ascii_lowercase().replace('_', "-");
                norm == "zh-cn" || norm == "zh-sg" || norm.starts_with("zh-hans")
            });
        if abs >= 100_000_000.0 {
            let suffix = if primary == "ko" {
                "억"
            } else if is_simplified_ten_thousand && primary != "ja" {
                "亿"
            } else {
                "億"
            };
            return format!(
                "{sign}{}{suffix}",
                format_number(locale, abs / 100_000_000.0, 1)
            );
        }
        if abs >= 10_000.0 {
            let suffix = if primary == "ko" {
                "만"
            } else if is_simplified_ten_thousand {
                "万"
            } else {
                "萬"
            };
            return format!("{sign}{}{suffix}", format_number(locale, abs / 10_000.0, 1));
        }
        return format!("{sign}{}", format_integer(locale, abs.round() as i64));
    }
    if primary == "hi" || locale.eq_ignore_ascii_case("en-IN") {
        if abs >= 10_000_000.0 {
            return format!("{sign}{} Cr", format_number(locale, abs / 10_000_000.0, 1));
        }
        if abs >= 100_000.0 {
            return format!("{sign}{} L", format_number(locale, abs / 100_000.0, 1));
        }
        if abs >= 1_000.0 {
            return format!("{sign}{}K", format_number(locale, abs / 1_000.0, 1));
        }
        return format!("{sign}{}", format_integer(locale, abs.round() as i64));
    }
    if abs >= 1_000_000_000.0 {
        format!("{sign}{}B", format_number(locale, abs / 1_000_000_000.0, 1))
    } else if abs >= 1_000_000.0 {
        format!("{sign}{}M", format_number(locale, abs / 1_000_000.0, 1))
    } else if abs >= 1_000.0 {
        format!("{sign}{}K", format_number(locale, abs / 1_000.0, 1))
    } else {
        format!("{sign}{}", format_integer(locale, abs.round() as i64))
    }
}

/// Locale-aware numeric short date pattern (`System` date format fix for LA-003,
/// including Swedish `yyyy-mm-dd`).
pub fn format_date_numeric(locale: &str, year: i32, month: u32, day: u32) -> String {
    let tag = locale.trim().to_ascii_lowercase();
    let primary = primary_lang(locale).to_ascii_lowercase();
    if tag.starts_with("en-us") {
        format!("{month:02}/{day:02}/{year:04}")
    } else if matches!(primary.as_str(), "ja" | "ko" | "zh" | "yue" | "sv") {
        format!("{year:04}-{month:02}-{day:02}")
    } else if matches!(
        primary.as_str(),
        "tr" | "de" | "ru" | "uk" | "pl" | "bg" | "sr"
    ) {
        format!("{day:02}.{month:02}.{year:04}")
    } else {
        format!("{day:02}/{month:02}/{year:04}")
    }
}

/// Locale-aware short duration formatter (e.g. `1h 05m`, `45s`).
pub fn format_duration_short(locale: &str, total_seconds: u64) -> String {
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        let h = format_integer(locale, hours as i64);
        let m = format!("{minutes:02}");
        if primary_lang(locale).eq_ignore_ascii_case("tr") {
            format!("{h} sa {m} dk")
        } else {
            format!("{h}h {m}m")
        }
    } else if minutes > 0 {
        let m = format_integer(locale, minutes as i64);
        if primary_lang(locale).eq_ignore_ascii_case("tr") {
            format!("{m} dk")
        } else {
            format!("{m}m")
        }
    } else if primary_lang(locale).eq_ignore_ascii_case("tr") {
        format!("{seconds} sn")
    } else {
        format!("{seconds}s")
    }
}

/// Locale-aware battery readout (`85%` / `%85` / `85 %`).
pub fn format_battery_percent(locale: &str, percent: u8) -> String {
    format_percent(locale, f64::from(percent.min(100)), 0)
}

// ---------------------------------------------------------------------------
// Native Windows NLS formatting (`Win32_Globalization`, explicit app locale)
// ---------------------------------------------------------------------------

#[cfg(windows)]
fn locale_to_utf16_stack(locale: &str, buf: &mut [u16; 86]) -> Option<*const u16> {
    let trimmed = locale.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut len = 0usize;
    for unit in trimmed.encode_utf16() {
        if len + 1 >= buf.len() {
            return None;
        }
        buf[len] = unit;
        len += 1;
    }
    buf[len] = 0;
    Some(buf.as_ptr())
}

/// Queries a Windows NLS string property for the explicit app `locale` via
/// `GetLocaleInfoEx` (never conflating it with the OS user locale).
#[cfg(windows)]
pub fn locale_info_native(locale: &str, lctype: u32) -> Option<String> {
    use windows_sys::Win32::Globalization::GetLocaleInfoEx;
    let mut name_buf = [0u16; 86];
    let locale_ptr = locale_to_utf16_stack(locale, &mut name_buf)?;
    let mut out_buf = [0u16; 128];
    // SAFETY: `locale_ptr` is NUL-terminated and lives for this call; `out_buf`
    // has length `out_buf.len()` UTF-16 code units.
    let written = unsafe {
        GetLocaleInfoEx(
            locale_ptr,
            lctype,
            out_buf.as_mut_ptr(),
            out_buf.len() as i32,
        )
    };
    if written > 1 {
        Some(String::from_utf16_lossy(&out_buf[..(written as usize - 1)]))
    } else {
        None
    }
}

/// Formats a calendar date using Windows `GetDateFormatEx` for the explicit app
/// `locale` (returns `None` on non-Windows or invalid locale/date).
#[cfg(windows)]
pub fn format_date_native(
    locale: &str,
    year: u16,
    month: u16,
    day: u16,
    long_format: bool,
) -> Option<String> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::Globalization::{DATE_LONGDATE, DATE_SHORTDATE, GetDateFormatEx};
    let mut name_buf = [0u16; 86];
    let locale_ptr = locale_to_utf16_stack(locale, &mut name_buf)?;
    let st = SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDayOfWeek: 0,
        wDay: day,
        wHour: 0,
        wMinute: 0,
        wSecond: 0,
        wMilliseconds: 0,
    };
    let flags = if long_format {
        DATE_LONGDATE
    } else {
        DATE_SHORTDATE
    };
    let mut out_buf = [0u16; 128];
    // SAFETY: all pointers are valid and NUL-terminated/bounded for this call.
    let written = unsafe {
        GetDateFormatEx(
            locale_ptr,
            flags,
            &raw const st,
            std::ptr::null(),
            out_buf.as_mut_ptr(),
            out_buf.len() as i32,
            std::ptr::null(),
        )
    };
    if written > 1 {
        Some(String::from_utf16_lossy(&out_buf[..(written as usize - 1)]))
    } else {
        None
    }
}

/// Formats a wall-clock time using Windows `GetTimeFormatEx` for the explicit
/// app `locale`.
#[cfg(windows)]
pub fn format_time_native(
    locale: &str,
    hour: u16,
    minute: u16,
    second: u16,
    include_seconds: bool,
) -> Option<String> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
    let mut name_buf = [0u16; 86];
    let locale_ptr = locale_to_utf16_stack(locale, &mut name_buf)?;
    let st = SYSTEMTIME {
        wYear: 2026,
        wMonth: 1,
        wDayOfWeek: 0,
        wDay: 1,
        wHour: hour,
        wMinute: minute,
        wSecond: second,
        wMilliseconds: 0,
    };
    let flags = if include_seconds { 0 } else { TIME_NOSECONDS };
    let mut out_buf = [0u16; 128];
    // SAFETY: all pointers are valid and bounded for the duration of the call.
    let written = unsafe {
        GetTimeFormatEx(
            locale_ptr,
            flags,
            &raw const st,
            std::ptr::null(),
            out_buf.as_mut_ptr(),
            out_buf.len() as i32,
        )
    };
    if written > 1 {
        Some(String::from_utf16_lossy(&out_buf[..(written as usize - 1)]))
    } else {
        None
    }
}

/// Formats an ASCII decimal number string (e.g. `"1234567.89"`) using Windows
/// `GetNumberFormatEx` for the explicit app `locale`.
#[cfg(windows)]
pub fn format_number_native(locale: &str, raw_ascii_number: &str) -> Option<String> {
    use windows_sys::Win32::Globalization::GetNumberFormatEx;
    let mut name_buf = [0u16; 86];
    let locale_ptr = locale_to_utf16_stack(locale, &mut name_buf)?;
    let mut num_buf = [0u16; 64];
    let mut len = 0usize;
    for b in raw_ascii_number.bytes() {
        if !matches!(b, b'0'..=b'9' | b'.' | b'-') || len + 1 >= num_buf.len() {
            return None;
        }
        num_buf[len] = u16::from(b);
        len += 1;
    }
    num_buf[len] = 0;
    let mut out_buf = [0u16; 128];
    // SAFETY: both input pointers are NUL-terminated and out_buf has explicit capacity.
    let written = unsafe {
        GetNumberFormatEx(
            locale_ptr,
            0,
            num_buf.as_ptr(),
            std::ptr::null(),
            out_buf.as_mut_ptr(),
            out_buf.len() as i32,
        )
    };
    if written > 1 {
        Some(String::from_utf16_lossy(&out_buf[..(written as usize - 1)]))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cldr_plural_categories_cover_complex_scripts() {
        // Arabic 6 forms
        assert_eq!(plural_category("ar", 0), PluralCategory::Zero);
        assert_eq!(plural_category("ar", 1), PluralCategory::One);
        assert_eq!(plural_category("ar", 2), PluralCategory::Two);
        assert_eq!(plural_category("ar", 3), PluralCategory::Few);
        assert_eq!(plural_category("ar", 10), PluralCategory::Few);
        assert_eq!(plural_category("ar", 11), PluralCategory::Many);
        assert_eq!(plural_category("ar", 99), PluralCategory::Many);
        assert_eq!(plural_category("ar", 100), PluralCategory::Other);
        assert_eq!(plural_category("ar", 103), PluralCategory::Few);
        // Russian & Ukrainian
        assert_eq!(plural_category("ru-RU", 1), PluralCategory::One);
        assert_eq!(plural_category("ru-RU", 2), PluralCategory::Few);
        assert_eq!(plural_category("ru-RU", 4), PluralCategory::Few);
        assert_eq!(plural_category("ru-RU", 5), PluralCategory::Many);
        assert_eq!(plural_category("ru-RU", 11), PluralCategory::Many);
        assert_eq!(plural_category("ru-RU", 21), PluralCategory::One);
        assert_eq!(plural_category("ru-RU", 22), PluralCategory::Few);
        assert_eq!(plural_category("uk-UA", 3), PluralCategory::Few);
        assert_eq!(plural_category("uk-UA", 14), PluralCategory::Many);
        // Polish
        assert_eq!(plural_category("pl-PL", 1), PluralCategory::One);
        assert_eq!(plural_category("pl-PL", 2), PluralCategory::Few);
        assert_eq!(plural_category("pl-PL", 5), PluralCategory::Many);
        assert_eq!(plural_category("pl-PL", 12), PluralCategory::Many);
        assert_eq!(plural_category("pl-PL", 22), PluralCategory::Few);
        // Serbian
        assert_eq!(plural_category("sr-Cyrl-RS", 1), PluralCategory::One);
        assert_eq!(plural_category("sr-Cyrl-RS", 3), PluralCategory::Few);
        assert_eq!(plural_category("sr-Latn-RS", 5), PluralCategory::Other);
        // Decimal rule
        assert_eq!(
            plural_category_decimal("ru-RU", 1, 1, 5),
            PluralCategory::Other
        );
        // CLDR v45/46 `n = 1` decimals (`1.0` -> One) for ar, bg, ta, tr, es
        assert_eq!(plural_category_decimal("ar", 0, 1, 0), PluralCategory::Zero);
        assert_eq!(plural_category_decimal("ar", 1, 1, 0), PluralCategory::One);
        assert_eq!(plural_category_decimal("ar", 2, 1, 0), PluralCategory::Two);
        assert_eq!(plural_category_decimal("ar", 3, 1, 0), PluralCategory::Few);
        assert_eq!(
            plural_category_decimal("ar", 11, 1, 0),
            PluralCategory::Many
        );
        assert_eq!(
            plural_category_decimal("ar", 1, 1, 5),
            PluralCategory::Other
        );
        assert_eq!(
            plural_category_decimal("tr-TR", 1, 1, 0),
            PluralCategory::One
        );
        assert_eq!(
            plural_category_decimal("bg-BG", 1, 1, 0),
            PluralCategory::One
        );
        assert_eq!(
            plural_category_decimal("ta-LK", 1, 1, 0),
            PluralCategory::One
        );
        assert_eq!(
            plural_category_decimal("es-ES", 1, 1, 0),
            PluralCategory::One
        );
        // pt-PT vs pt-BR distinction (including underscore normalization)
        assert_eq!(plural_category("pt-BR", 0), PluralCategory::One);
        assert_eq!(plural_category("pt-PT", 0), PluralCategory::Other);
        assert_eq!(plural_category("pt_PT", 0), PluralCategory::Other);
        // Compact exponent e>=6 for Romance `many`
        assert_eq!(
            plural_category_full("fr-FR", 2, 0, 0, 6),
            PluralCategory::Many
        );
        assert_eq!(
            plural_category_full("es-ES", 2, 0, 0, 7),
            PluralCategory::Many
        );
        assert_eq!(
            plural_category_full("pt-PT", 2, 0, 0, 8),
            PluralCategory::Many
        );
        assert_eq!(
            plural_category_full("it-IT", 2, 0, 0, 7),
            PluralCategory::Many
        );
        assert_eq!(plural_category_decimal("ar", 1, 0, 0), PluralCategory::One);
        assert_eq!(
            plural_category_full("ar", 1, 0, 0, 6),
            PluralCategory::Other
        );
        // CJK / Indonesian
        assert_eq!(plural_category("ja-JP", 1), PluralCategory::Other);
        assert_eq!(plural_category("id-ID", 1), PluralCategory::Other);
    }

    #[test]
    fn number_percent_and_date_formatting_respect_locale() {
        assert_eq!(format_integer("hi-IN", 1_234_567), "12,34,567");
        assert_eq!(format_integer("en-US", 1_234_567), "1,234,567");
        assert_eq!(format_integer("de-DE", 1_234_567), "1.234.567");
        assert_eq!(format_percent("tr-TR", 50.0, 0), "%50");
        assert_eq!(format_percent("fr-FR", 50.0, 0), "50\u{00A0}%");
        assert_eq!(format_percent("pl-PL", 50.0, 0), "50%");
        assert_eq!(format_percent("bg-BG", 50.0, 0), "50%");
        assert_eq!(format_percent("en-US", 50.0, 0), "50%");
        assert_eq!(format_date_numeric("sv-SE", 2026, 12, 21), "2026-12-21");
        assert_eq!(format_date_numeric("en-US", 2026, 12, 21), "12/21/2026");
        assert_eq!(format_date_numeric("de-DE", 2026, 12, 21), "21.12.2026");
        assert_eq!(format_compact_number("hi-IN", 250_000.0), "2.5 L");
        assert_eq!(format_compact_number("ja-JP", 25_000.0), "2.5万");
        assert_eq!(format_compact_number("zh-TW", 25_000.0), "2.5萬");
    }
}
