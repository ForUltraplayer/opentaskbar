//! Chinese lunisolar date symbols for the clock's 1970–2100 month picker.
//! Dates are civil days. No time zone conversion or astronomical calculation
//! is needed when navigating a month or repainting a hovered day.

use crate::{civil_from_days, days_from_civil, i18n::LocaleId};

/// A localized date with the month name substituted for day one in a grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChineseLunarDate {
    month: &'static str,
    day_index: usize,
}

impl ChineseLunarDate {
    #[must_use]
    pub fn grid_label(self) -> &'static str {
        if self.day_index == 0 {
            self.month
        } else {
            DAYS[self.day_index]
        }
    }
}

impl std::fmt::Display for ChineseLunarDate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", self.month, DAYS[self.day_index])
    }
}

// Traditional day numerals (CLDR hanidays) and the short month forms used
// in a seven-column calendar. Month 11 uses the two-character winter form.
const DAYS: [&str; 30] = [
    "初一", "初二", "初三", "初四", "初五", "初六", "初七", "初八", "初九", "初十", "十一", "十二",
    "十三", "十四", "十五", "十六", "十七", "十八", "十九", "二十", "廿一", "廿二", "廿三", "廿四",
    "廿五", "廿六", "廿七", "廿八", "廿九", "三十",
];

const MONTHS: [&str; 12] = [
    "正月", "二月", "三月", "四月", "五月", "六月", "七月", "八月", "九月", "十月", "冬月", "腊月",
];
const LEAP_SIMPLIFIED: [&str; 12] = [
    "闰正月",
    "闰二月",
    "闰三月",
    "闰四月",
    "闰五月",
    "闰六月",
    "闰七月",
    "闰八月",
    "闰九月",
    "闰十月",
    "闰冬月",
    "闰腊月",
];
const LEAP_TRADITIONAL: [&str; 12] = [
    "閏正月",
    "閏二月",
    "閏三月",
    "閏四月",
    "閏五月",
    "閏六月",
    "閏七月",
    "閏八月",
    "閏九月",
    "閏十月",
    "閏冬月",
    "閏臘月",
];

/// Resolves a Gregorian date for the Chinese and Cantonese UI locales.
/// Other locales and dates outside the clock's supported range stay Gregorian.
#[must_use]
pub fn chinese_lunar_date(
    locale: LocaleId,
    year: i32,
    month: u32,
    day: u32,
) -> Option<ChineseLunarDate> {
    let traditional = match locale.tag() {
        "zh-CN" => false,
        "zh-TW" | "yue-Hant-HK" => true,
        _ => return None,
    };
    if !(1970..=2100).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let date = (i64::from(year), i64::from(month), i64::from(day));
    let epoch_day = days_from_civil(date.0, date.1, date.2);
    if civil_from_days(epoch_day) != date {
        return None;
    }
    // January and early February can still belong to the preceding lunar year.
    let index = (year - 1969) as usize;
    let (start, leap, long_months) = if epoch_day < i64::from(YEARS[index].0) {
        YEARS[index - 1]
    } else {
        YEARS[index]
    };
    let mut offset = epoch_day - i64::from(start);
    for slot in 1..=12 + u8::from(leap != 0) {
        let length = 29 + i64::from((long_months >> (slot - 1)) & 1);
        if offset < length {
            // A leap month repeats the preceding month number.
            let idx = usize::from(slot - 1 - u8::from(leap != 0 && slot >= leap));
            let month = match (slot == leap, traditional) {
                (true, true) => LEAP_TRADITIONAL[idx],
                (true, false) => LEAP_SIMPLIFIED[idx],
                (false, true) if idx == 11 => "臘月",
                _ => MONTHS[idx],
            };
            return Some(ChineseLunarDate {
                month,
                day_index: offset as usize,
            });
        }
        offset -= length;
    }
    None
}

// Civil calendar facts generated with System.Globalization.ChineseLunisolarCalendar.
// For each lunar year, store (ToDateTime(year, 1, 1, 0, 0, 0, 0) in Unix days,
// GetLeapMonth(year) or zero, month lengths). Bit n is set when
// GetDaysInMonth(year, n + 1) is 30 instead of 29, counting the leap slot.
// Include 1969 for the days before the first selectable Lunar New Year.
const YEARS: [(i32, u8, u16); 132] = [
    (-318, 0, 0x056a),   // 1969
    (36, 0, 0x0b69),     // 1970
    (391, 6, 0x1752),    // 1971
    (775, 0, 0x0b52),    // 1972
    (1129, 0, 0x0b25),   // 1973
    (1483, 5, 0x164b),   // 1974
    (1867, 0, 0x0a4b),   // 1975
    (2221, 9, 0x14ab),   // 1976
    (2605, 0, 0x02ad),   // 1977
    (2959, 0, 0x056d),   // 1978
    (3314, 7, 0x0b69),   // 1979
    (3698, 0, 0x0da9),   // 1980
    (4053, 0, 0x0d92),   // 1981
    (4407, 5, 0x1d25),   // 1982
    (4791, 0, 0x0d25),   // 1983
    (5145, 11, 0x1a4d),  // 1984
    (5529, 0, 0x0a56),   // 1985
    (5883, 0, 0x02b6),   // 1986
    (6237, 7, 0x05b5),   // 1987
    (6621, 0, 0x06d5),   // 1988
    (6976, 0, 0x0ea9),   // 1989
    (7331, 6, 0x1e92),   // 1990
    (7715, 0, 0x0e92),   // 1991
    (8069, 0, 0x0d26),   // 1992
    (8423, 4, 0x0a56),   // 1993
    (8806, 0, 0x0a57),   // 1994
    (9161, 9, 0x14d6),   // 1995
    (9545, 0, 0x035a),   // 1996
    (9899, 0, 0x06d5),   // 1997
    (10254, 6, 0x16c9),  // 1998
    (10638, 0, 0x0749),  // 1999
    (10992, 0, 0x0693),  // 2000
    (11346, 5, 0x152b),  // 2001
    (11730, 0, 0x052b),  // 2002
    (12084, 0, 0x0a5b),  // 2003
    (12439, 3, 0x155a),  // 2004
    (12823, 0, 0x056a),  // 2005
    (13177, 8, 0x1b55),  // 2006
    (13562, 0, 0x0ba4),  // 2007
    (13916, 0, 0x0b49),  // 2008
    (14270, 6, 0x1a93),  // 2009
    (14654, 0, 0x0a95),  // 2010
    (15008, 0, 0x052d),  // 2011
    (15362, 5, 0x0aad),  // 2012
    (15746, 0, 0x0ab5),  // 2013
    (16101, 10, 0x15aa), // 2014
    (16485, 0, 0x05d2),  // 2015
    (16839, 0, 0x0da5),  // 2016
    (17194, 7, 0x1d4a),  // 2017
    (17578, 0, 0x0d4a),  // 2018
    (17932, 0, 0x0c95),  // 2019
    (18286, 5, 0x152e),  // 2020
    (18670, 0, 0x0556),  // 2021
    (19024, 0, 0x0ab5),  // 2022
    (19379, 3, 0x15b2),  // 2023
    (19763, 0, 0x06d2),  // 2024
    (20117, 7, 0x0ea5),  // 2025
    (20501, 0, 0x0725),  // 2026
    (20855, 0, 0x064b),  // 2027
    (21209, 6, 0x0c97),  // 2028
    (21593, 0, 0x0cab),  // 2029
    (21948, 0, 0x055a),  // 2030
    (22302, 4, 0x0ad6),  // 2031
    (22686, 0, 0x0b69),  // 2032
    (23041, 12, 0x1752), // 2033
    (23425, 0, 0x0b52),  // 2034
    (23779, 0, 0x0b25),  // 2035
    (24133, 7, 0x1a4b),  // 2036
    (24517, 0, 0x0a4b),  // 2037
    (24871, 0, 0x04ab),  // 2038
    (25225, 6, 0x055b),  // 2039
    (25609, 0, 0x05ad),  // 2040
    (25964, 0, 0x0b6a),  // 2041
    (26319, 3, 0x1b52),  // 2042
    (26703, 0, 0x0d92),  // 2043
    (27057, 8, 0x1d25),  // 2044
    (27441, 0, 0x0d25),  // 2045
    (27795, 0, 0x0a55),  // 2046
    (28149, 6, 0x14ad),  // 2047
    (28533, 0, 0x04b6),  // 2048
    (28887, 0, 0x05b5),  // 2049
    (29242, 4, 0x0daa),  // 2050
    (29626, 0, 0x0ec9),  // 2051
    (29981, 9, 0x1e92),  // 2052
    (30365, 0, 0x0e92),  // 2053
    (30719, 0, 0x0d26),  // 2054
    (31073, 7, 0x0a56),  // 2055
    (31456, 0, 0x0a57),  // 2056
    (31811, 0, 0x04d6),  // 2057
    (32165, 5, 0x06d5),  // 2058
    (32549, 0, 0x0755),  // 2059
    (32904, 0, 0x0749),  // 2060
    (33258, 4, 0x0e93),  // 2061
    (33642, 0, 0x0693),  // 2062
    (33996, 8, 0x152b),  // 2063
    (34380, 0, 0x052b),  // 2064
    (34734, 0, 0x0a5b),  // 2065
    (35089, 6, 0x155a),  // 2066
    (35473, 0, 0x056a),  // 2067
    (35827, 0, 0x0b65),  // 2068
    (36182, 5, 0x174a),  // 2069
    (36566, 0, 0x0b4a),  // 2070
    (36920, 9, 0x1a95),  // 2071
    (37304, 0, 0x0a95),  // 2072
    (37658, 0, 0x052d),  // 2073
    (38012, 7, 0x0aad),  // 2074
    (38396, 0, 0x0ab5),  // 2075
    (38751, 0, 0x05aa),  // 2076
    (39105, 5, 0x0ba5),  // 2077
    (39489, 0, 0x0da5),  // 2078
    (39844, 0, 0x0d4a),  // 2079
    (40198, 4, 0x1c95),  // 2080
    (40582, 0, 0x0c96),  // 2081
    (40936, 8, 0x194e),  // 2082
    (41320, 0, 0x0556),  // 2083
    (41674, 0, 0x0ab5),  // 2084
    (42029, 6, 0x15b2),  // 2085
    (42413, 0, 0x06d2),  // 2086
    (42767, 0, 0x0ea5),  // 2087
    (43122, 5, 0x0e4a),  // 2088
    (43505, 0, 0x068b),  // 2089
    (43859, 9, 0x0c97),  // 2090
    (44243, 0, 0x04ab),  // 2091
    (44597, 0, 0x055b),  // 2092
    (44952, 7, 0x0ad6),  // 2093
    (45336, 0, 0x0b6a),  // 2094
    (45691, 0, 0x0752),  // 2095
    (46045, 5, 0x1725),  // 2096
    (46429, 0, 0x0b45),  // 2097
    (46783, 0, 0x0a8b),  // 2098
    (47137, 3, 0x149b),  // 2099
    (47521, 0, 0x04ab),  // 2100
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::resolve_locale;

    #[test]
    fn month_starts_replace_the_day_only_in_the_grid() {
        let zh = resolve_locale("zh-CN").unwrap();
        for (y, m, d, full, cell) in [
            (1970, 1, 1, "冬月廿四", "廿四"),
            (2024, 2, 9, "腊月三十", "三十"),
            (2024, 2, 10, "正月初一", "正月"),
            (2024, 2, 29, "正月二十", "二十"),
            (2025, 6, 25, "六月初一", "六月"),
            (2025, 7, 24, "六月三十", "三十"),
            (2025, 7, 25, "闰六月初一", "闰六月"),
            (2025, 8, 23, "七月初一", "七月"),
            (2026, 9, 25, "八月十五", "十五"),
            (2026, 12, 25, "冬月十七", "十七"),
            (2027, 2, 5, "腊月廿九", "廿九"),
            (2027, 2, 6, "正月初一", "正月"),
            (2033, 12, 22, "闰冬月初一", "闰冬月"),
            (2100, 12, 31, "腊月初一", "腊月"),
        ] {
            let date = chinese_lunar_date(zh, y, m, d).unwrap();
            assert_eq!(date.to_string(), full, "{y}-{m}-{d}");
            assert_eq!(date.grid_label(), cell);
        }
    }

    #[test]
    fn traditional_symbols_and_gregorian_fallbacks() {
        for tag in ["zh-TW", "yue-Hant-HK"] {
            let locale = resolve_locale(tag).unwrap();
            assert_eq!(
                chinese_lunar_date(locale, 2025, 7, 25)
                    .unwrap()
                    .grid_label(),
                "閏六月"
            );
            assert_eq!(
                chinese_lunar_date(locale, 2027, 2, 5).unwrap().to_string(),
                "臘月廿九"
            );
        }
        for tag in ["en-US", "ja-JP", "ar"] {
            assert!(chinese_lunar_date(resolve_locale(tag).unwrap(), 2026, 2, 17).is_none());
        }
        let zh = resolve_locale("zh-CN").unwrap();
        for (y, m, d) in [
            (1969, 12, 31),
            (2101, 1, 1),
            (2026, 0, 1),
            (2026, 13, 1),
            (2026, 2, 0),
            (2026, 2, 29),
            (2100, 2, 29),
            (2026, 6, 31),
        ] {
            assert!(chinese_lunar_date(zh, y, m, d).is_none());
        }
    }

    #[test]
    fn each_lunar_year_ends_where_the_next_begins() {
        for pair in YEARS.windows(2) {
            let (start, leap, lengths) = pair[0];
            assert!(leap == 0 || (2..=13).contains(&leap));
            let slots = 12 + i32::from(leap != 0);
            assert_eq!(lengths >> slots, 0);
            assert_eq!(start + slots * 29 + lengths.count_ones() as i32, pair[1].0);
        }
    }
}
