//! Prayer Times fixture suite: fake-clock boundaries, cache persistence, request math,
//! reminder windows and the refresh coordinator's claim/commit contract.
//! Integration tests intentionally use `unwrap`/`expect` for terse assertions.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped
)]

use super::*;
use opentaskbar_core::{civil_from_days, days_from_civil};

/// 2026-01-01 T00:00 UTC in minutes since the epoch.
const DAY0: i64 = 20454;
const DAY0_MIN: i64 = DAY0 * 1440;

/// Builds one day from six `(utc minute offset within the day, offset minutes)` pairs.
fn day(date: &str, times: [(i64, i16); 6]) -> PrayerDay {
    let base_days = days_from_civil(2026, 1, 1);
    let d = if date == "2026-01-01" {
        base_days
    } else {
        base_days + 1
    };
    let mut u = [0i64; 6];
    let mut o = [0i16; 6];
    for (idx, (local_min, off)) in times.into_iter().enumerate() {
        u[idx] = d * 1440 + local_min - i64::from(off);
        o[idx] = off;
    }
    PrayerDay {
        d: date.to_owned(),
        u,
        o,
    }
}

/// A realistic Ankara pair (+03, no DST) with strictly increasing events.
fn fixture_cache() -> PrayerCache {
    let times0: [(i64, i16); 6] = [
        (6 * 60 + 33, 180),
        (8 * 60 + 3, 180),
        (12 * 60 + 57, 180),
        (15 * 60 + 20, 180),
        (17 * 60 + 41, 180),
        (19 * 60 + 6, 180),
    ];
    let times1: [(i64, i16); 6] = [
        (6 * 60 + 33, 180),
        (8 * 60 + 3, 180),
        (12 * 60 + 57, 180),
        (15 * 60 + 21, 180),
        (17 * 60 + 42, 180),
        (19 * 60 + 7, 180),
    ];
    PrayerCache {
        v: PRAYER_CACHE_VERSION,
        cc: "TR".to_owned(),
        city: "Ankara".to_owned(),
        m: 13,
        tz: "Europe/Istanbul".to_owned(),
        days: [day("2026-01-01", times0), day("2026-01-02", times1)],
    }
}

/// A full Aladhan response body for `parse_prayer_day` tests.
fn aladhan_body(date_iso: &str, date_ddmm: &str, method: u8, tz: &str) -> String {
    let timing = |time: &str| format!("{date_iso}T{time}+03:00");
    serde_json::json!({
        "code": 200,
        "status": "OK",
        "data": {
            "timings": {
                "Fajr": timing("06:33:00"),
                "Sunrise": timing("08:03:00"),
                "Dhuhr": timing("12:57:00"),
                "Asr": timing("15:20:00"),
                "Maghrib": timing("17:41:00"),
                "Isha": timing("19:06:00"),
                "Imsak": timing("06:23:00")
            },
            "date": { "gregorian": { "date": date_ddmm } },
            "meta": { "timezone": tz, "method": { "id": method } }
        }
    })
    .to_string()
}

#[test]
fn method_resolution_and_auto_mapping() {
    assert_eq!(auto_prayer_method("TR"), 13);
    assert_eq!(auto_prayer_method("tr"), 13);
    assert_eq!(auto_prayer_method("SA"), 4);
    assert_eq!(auto_prayer_method("US"), 2);
    assert_eq!(auto_prayer_method("CA"), 2);
    assert_eq!(auto_prayer_method("EG"), 5);
    assert_eq!(auto_prayer_method("PK"), 1);
    assert_eq!(auto_prayer_method("SG"), 11);
    assert_eq!(auto_prayer_method("FR"), 12);
    assert_eq!(auto_prayer_method("RU"), 14);
    assert_eq!(auto_prayer_method("DE"), 3);
    // Manual override wins over the country default.
    assert_eq!(resolved_prayer_method("TR", Some(3)), 3);
    assert_eq!(resolved_prayer_method("TR", None), 13);
    assert_eq!(prayer_method_key(13), Some("PrayerMethodDiyanet"));
    assert_eq!(prayer_method_key(6), None);
}

#[test]
fn civil_date_math_covers_leap_day_and_date_line_extremes() {
    // Leap Day: 2028-02-28 -> 2028-02-29.
    assert_eq!(next_civil_date("2028-02-28").as_deref(), Some("2028-02-29"));
    // Non-leap century boundary.
    assert_eq!(next_civil_date("2100-02-28").as_deref(), Some("2100-03-01"));
    // Year boundary and epoch round-trip.
    assert_eq!(next_civil_date("2025-12-31").as_deref(), Some("2026-01-01"));
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    // UTC-12 (Baker Island) resolves to the previous civil date; UTC+14 (Kiritimati)
    // resolves to the next one at the same instant.
    let early = days_from_civil(2026, 1, 1) * 86_400 + 2 * 3600; // 2026-01-01 02:00 UTC
    let (y, m, d) = civil_date_from_utc_offset(early, -12 * 60);
    assert_eq!(civil_date_string(y, m, d).as_deref(), Some("2025-12-31"));
    let noon = days_from_civil(2026, 1, 1) * 86_400 + 12 * 3600; // 2026-01-01 12:00 UTC
    let (y, m, d) = civil_date_from_utc_offset(noon, 14 * 60);
    assert_eq!(civil_date_string(y, m, d).as_deref(), Some("2026-01-02"));
}

#[test]
fn timing_values_decode_iso_and_fallback_shapes() {
    let day = days_from_civil(2026, 1, 1);
    // Full ISO timestamp with offset.
    let (utc, off) = parse_timing_value("2026-01-01T06:33:00+03:00", day, None).unwrap();
    assert_eq!(off, 180);
    assert_eq!(utc, day * 1440 + 6 * 60 + 33 - 180);
    // Zulu form is UTC.
    let (utc_z, off_z) = parse_timing_value("2026-01-01T03:33:00Z", day, None).unwrap();
    assert_eq!(off_z, 0);
    assert_eq!(utc_z, day * 1440 + 3 * 60 + 33);
    assert_eq!(utc_z, utc);
    // Bare wall clock uses the provided city offset.
    let (utc_local, off_local) = parse_timing_value("06:33", day, Some(180)).unwrap();
    assert_eq!((utc_local, off_local), (utc, 180));
    // Parenthesised numeric offsets.
    let (utc_paren, off_paren) = parse_timing_value("06:33 (+03)", day, None).unwrap();
    assert_eq!((utc_paren, off_paren), (utc, 180));
    let (utc_paren4, off_paren4) = parse_timing_value("06:33 (+0300)", day, None).unwrap();
    assert_eq!((utc_paren4, off_paren4), (utc, 180));
    // Zone abbreviation without digits falls back to the provided offset.
    let (utc_named, off_named) = parse_timing_value("06:33 (EET)", day, Some(120)).unwrap();
    assert_eq!((utc_named, off_named), (utc + 60, 120));
    // Malformed values reject.
    assert!(parse_timing_value("25:99", day, None).is_none());
    assert!(parse_timing_value("", day, None).is_none());
    // Negative offsets (New York, UTC-5) decode with the correct sign.
    let (utc_ny, off_ny) = parse_timing_value("05:00 (-05)", day, None).unwrap();
    assert_eq!(off_ny, -300);
    assert_eq!(utc_ny, day * 1440 + 5 * 60 + 300);
}

#[test]
fn formatted_times_follow_the_clock_hour_preference() {
    // 06:33 local (+03) -> 03:33 UTC.
    let utc = days_from_civil(2026, 1, 1) * 1440 + 6 * 60 + 33 - 180;
    assert_eq!(format_prayer_time(utc, 180, true), "06:33");
    assert_eq!(format_prayer_time(utc, 180, false), "6:33 AM");
    // Afternoon times render PM with a 12-hour face.
    let pm = days_from_civil(2026, 1, 1) * 1440 + 15 * 60 + 20 - 180;
    assert_eq!(format_prayer_time(pm, 180, false), "3:20 PM");
    // Midnight and noon never render 0:xx.
    let midnight = days_from_civil(2026, 1, 1) * 1440 - 180;
    assert_eq!(format_prayer_time(midnight, 180, false), "12:00 AM");
}

#[test]
fn moment_walks_all_twelve_boundaries_across_two_days() {
    let cache = fixture_cache();
    // UTC minute offsets after 2026-01-01T00:00 UTC (local times are UTC+03).
    // (utc offset, expected current, expected next, boundary is an event instant)
    let boundaries: [(i64, PrayerPeriod, PrayerPeriod, bool); 12] = [
        (213, PrayerPeriod::Fajr, PrayerPeriod::Sunrise, true),
        (303, PrayerPeriod::Sunrise, PrayerPeriod::Dhuhr, true),
        (597, PrayerPeriod::Dhuhr, PrayerPeriod::Asr, true),
        (740, PrayerPeriod::Asr, PrayerPeriod::Maghrib, true),
        (881, PrayerPeriod::Maghrib, PrayerPeriod::Isha, true),
        (966, PrayerPeriod::Isha, PrayerPeriod::Fajr, true),
        (1200, PrayerPeriod::Isha, PrayerPeriod::Fajr, false), // 23:00 local, still Isha
        (1440, PrayerPeriod::Isha, PrayerPeriod::Fajr, false), // UTC midnight rollover
        (1653, PrayerPeriod::Fajr, PrayerPeriod::Sunrise, true), // tomorrow's Fajr
        (2181, PrayerPeriod::Asr, PrayerPeriod::Maghrib, true),
        (2322, PrayerPeriod::Maghrib, PrayerPeriod::Isha, true),
        (2407, PrayerPeriod::Isha, PrayerPeriod::Isha, true), // cache exhausted
    ];
    for (offset_min, expected_current, expected_next, is_event) in boundaries {
        // Exact-timestamp events: one second before the boundary the upcoming event is
        // still "next"; exactly at it the new period takes over instantly.
        let at = DAY0_MIN + offset_min;
        let before = compute_prayer_moment(&cache, at * 60 - 1, None);
        let at_moment = compute_prayer_moment(&cache, at * 60, None);
        if expected_current == PrayerPeriod::Isha && expected_next == PrayerPeriod::Isha {
            // Cache exhaustion after tomorrow's Isha: unavailable, never borrowed.
            assert!(at_moment.is_none());
            let b = before.expect("moment before exhaustion");
            assert_eq!(b.next, PrayerPeriod::Isha);
            continue;
        }
        let m = at_moment.expect("moment at boundary");
        assert_eq!(m.period, expected_current, "current at +{offset_min}");
        assert_eq!(m.next, expected_next, "next at +{offset_min}");
        if is_event {
            // One second before an event instant the upcoming event is still "next".
            let b = before.expect("moment before boundary");
            assert_eq!(b.next, expected_current, "boundary switches instantly");
        }
    }
}

#[test]
fn exact_isha_moment_switches_at_the_second() {
    let cache = fixture_cache();
    let isha = cache.days[0].u[PrayerPeriod::Isha.index()] * 60;
    let before = compute_prayer_moment(&cache, isha - 1, None).unwrap();
    assert_eq!(before.period, PrayerPeriod::Maghrib);
    assert_eq!(before.next, PrayerPeriod::Isha);
    assert_eq!(before.remaining_min, 1);
    let at = compute_prayer_moment(&cache, isha, None).unwrap();
    assert_eq!(at.period, PrayerPeriod::Isha);
    assert_eq!(at.next, PrayerPeriod::Fajr);
    assert_eq!(at.next_day_index, 1);
    // After Isha the timetable shows tomorrow with the Fajr row marked, and the new
    // period's track starts near zero (Isha -> tomorrow's Fajr).
    let progress = at.progress.expect("track starts at Isha");
    assert!((0.0..0.2).contains(&progress));
}

#[test]
fn midnight_rollover_keeps_isha_period_and_marks_tomorrow() {
    let cache = fixture_cache();
    // 2026-01-02 00:10 local (2026-01-01 21:10 UTC) - after Isha, before Fajr.
    let local_midnight_utc = DAY0_MIN + 21 * 60 + 10;
    let m = compute_prayer_moment(&cache, local_midnight_utc * 60, None).unwrap();
    assert_eq!(m.period, PrayerPeriod::Isha);
    assert_eq!(m.next, PrayerPeriod::Fajr);
    assert_eq!(m.next_day_index, 1);
    // The current row belongs to yesterday, so the displayed day marks no current tick.
    assert_eq!(m.current_row_index, None);
}

#[test]
fn cold_start_before_fajr_keeps_isha_label_and_hides_progress() {
    let cache = fixture_cache();
    // 2026-01-01 02:00 UTC: before the cached pair's first Fajr, no prior Isha in memory.
    let m = compute_prayer_moment(&cache, (DAY0_MIN + 2 * 60) * 60, None).unwrap();
    assert_eq!(m.period, PrayerPeriod::Isha);
    assert_eq!(m.next, PrayerPeriod::Fajr);
    assert_eq!(m.progress, None, "cold start hides the track");
    // With yesterday's Isha known, the progress track is restored.
    let prior = DAY0_MIN - 5 * 60;
    let m = compute_prayer_moment(&cache, (DAY0_MIN + 2 * 60) * 60, Some(prior)).unwrap();
    assert!(m.progress.is_some());
    // A restart that keeps prior Isha in memory shows a partial track.
    assert!((0.0..1.0).contains(&m.progress.unwrap()));
}

#[test]
fn dst_skipped_and_repeated_hours_are_pure_offset_preserving() {
    // Day 0 is +02:00 (before the switch), day 1 is +03:00 (after): the instants stay
    // strictly increasing in UTC even though the local wall clock jumps.
    let mut cache = fixture_cache();
    for i in 0..6 {
        cache.days[0].o[i] = 120;
        cache.days[0].u[i] += 60; // same local wall clock, one hour earlier in UTC
    }
    assert!(cache.is_valid());
    let m = compute_prayer_moment(&cache, (cache.days[0].u[0] + 30) * 60, None).unwrap();
    assert_eq!(m.period, PrayerPeriod::Fajr);
    // Display time uses each event's own saved offset.
    assert_eq!(format_prayer_time(cache.days[0].u[2], 120, true), "12:57");
    assert_eq!(format_prayer_time(cache.days[1].u[2], 180, true), "12:57");
}

#[test]
fn cache_rejects_malformed_oversized_and_mismatched_documents() {
    let good = fixture_cache();
    let raw = good.minified().unwrap();
    assert!(raw.len() < 500, "minified cache must stay tiny");
    assert_eq!(parse_prayer_cache(&raw).unwrap(), good);
    // Oversized content is rejected outright.
    let oversized = format!("{}{}", raw, "x".repeat(PRAYER_CACHE_MAX_BYTES));
    assert!(parse_prayer_cache(&oversized).is_none());
    // Malformed JSON.
    assert!(parse_prayer_cache("{oops").is_none());
    // Missing field (no timezone).
    let no_tz = raw.replace("\"tz\":\"Europe/Istanbul\",", "");
    assert!(parse_prayer_cache(&no_tz).is_none());
    // Wrong version.
    let bad_version = raw.replace("\"v\":1", "\"v\":9");
    assert!(parse_prayer_cache(&bad_version).is_none());
    // Non-consecutive dates.
    let mut skipped = good.clone();
    skipped.days[1].d = "2026-01-03".to_owned();
    assert!(!skipped.is_valid());
    // Non-increasing instants (polar garbage).
    let mut polar = good.clone();
    polar.days[0].u = [10, 9, 8, 7, 6, 5];
    assert!(!polar.days[0].is_valid());
    assert!(parse_prayer_cache(&polar.minified().unwrap()).is_none());
    // Selection fingerprint mismatch: another city's schedule is never borrowed.
    let mut other_city = good.clone();
    other_city.city = "Izmir".to_owned();
    assert_ne!(other_city.own_fingerprint(), good.own_fingerprint());
    let mut other_method = good.clone();
    other_method.m = 3;
    assert!(parse_prayer_cache(&other_method.minified().unwrap()).is_some());
    assert_ne!(other_method.own_fingerprint(), good.own_fingerprint());
}

#[test]
fn response_parser_validates_code_date_and_method() {
    let body = aladhan_body("2026-01-01", "01-01-2026", 13, "Europe/Istanbul");
    let (day, tz) = parse_prayer_day(&body, "2026-01-01", 13, None).unwrap();
    assert_eq!(tz, "Europe/Istanbul");
    assert_eq!(day.d, "2026-01-01");
    assert!(day.is_valid());
    assert_eq!(day.o[0], 180);
    // HTTP-level error code rejects.
    let err = body.replace("\"code\":200", "\"code\":500");
    assert!(parse_prayer_day(&err, "2026-01-01", 13, None).is_none());
    // Date mismatch rejects (city date resolved to a different day than requested).
    assert!(parse_prayer_day(&body, "2026-01-02", 13, None).is_none());
    // Mismatched calculation method rejects.
    assert!(parse_prayer_day(&body, "2026-01-01", 3, None).is_none());
    // Missing Fajr field rejects.
    let no_fajr = body.replace("\"Fajr\":\"2026-01-01T06:33:00+03:00\",", "");
    assert!(parse_prayer_day(&no_fajr, "2026-01-01", 13, None).is_none());
    // Invalid date string rejects.
    assert!(parse_prayer_day(&body, "2026-13-40", 13, None).is_none());
}

#[test]
fn request_path_percent_encodes_and_pins_the_method() {
    let path = prayer_request_path("São Paulo", "br", 8, "2026-01-01").unwrap();
    assert!(path.starts_with("/v1/timingsByCity/01-01-2026?"));
    assert!(path.contains("city=S%C3%A3o%20Paulo"));
    assert!(path.contains("country=br"));
    assert!(path.contains("method=8"));
    assert!(path.contains("iso8601=true"));
    // An invalid date never builds a request.
    assert!(prayer_request_path("X", "TR", 13, "2026-02-30").is_none());
}

#[test]
fn missing_dates_compute_only_the_gaps() {
    let key = PrayerRefreshKey::new("TR", "Ankara", Some(13));
    let cache = fixture_cache();
    // Force reload always fetches both dates.
    let dates = missing_prayer_dates(Some(&cache), &key, "2026-01-01", true).unwrap();
    assert_eq!(dates, ["2026-01-01", "2026-01-02"]);
    // A valid pair skips automatic work entirely.
    let dates = missing_prayer_dates(Some(&cache), &key, "2026-01-01", false).unwrap();
    assert!(
        dates.is_empty(),
        "valid pair needs no automatic transaction"
    );
    // City-midnight rollover: only the missing following day is fetched.
    let dates = missing_prayer_dates(Some(&cache), &key, "2026-01-02", false).unwrap();
    assert_eq!(dates, ["2026-01-03"]);
    // Unconfigured/cold cache fetches the pair.
    let dates = missing_prayer_dates(None, &key, "2026-01-01", false).unwrap();
    assert_eq!(dates.len(), 2);
    // A stale cache from another selection fetches both days.
    let mut other = fixture_cache();
    other.city = "Izmir".to_owned();
    let dates = missing_prayer_dates(Some(&other), &key, "2026-01-01", false).unwrap();
    assert_eq!(dates.len(), 2);
}

#[test]
fn merge_keeps_exactly_two_slots_across_repeated_rotations() {
    let key = PrayerRefreshKey::new("TR", "Ankara", Some(13));
    let mut cache = fixture_cache();
    // Simulate three consecutive midnights; each rotation retains one day and fetches
    // the next, always committing exactly two day slots.
    let mut today = "2026-01-02".to_owned();
    for _ in 0..3 {
        let retained = cache.days[1].clone();
        let fetched = PrayerDay {
            d: next_civil_date(&today).unwrap(),
            u: retained.u.map(|v| v + 1440),
            o: retained.o,
        };
        cache = merge_prayer_days(&key, &cache.tz, vec![fetched], vec![retained], &today).unwrap();
        assert_eq!(cache.days.len(), 2);
        assert!(cache.is_valid());
        today = cache.days[1].d.clone();
    }
    assert_eq!(cache.days[0].d, "2026-01-04");
    assert_eq!(cache.days[1].d, "2026-01-05");
}

#[test]
fn reminder_window_fires_once_per_event_and_honours_lead() {
    let cache = fixture_cache();
    let asr = cache.days[0].event_utc_sec(PrayerPeriod::Asr);
    // Lead zero: the half-open 60-second window at the event itself.
    assert_eq!(
        prayer_reminder_due(&cache, asr, 0, None),
        Some((PrayerPeriod::Asr, asr))
    );
    assert_eq!(prayer_reminder_due(&cache, asr + 60, 0, None), None);
    // Consumed events never fire twice.
    assert_eq!(
        prayer_reminder_due(&cache, asr, 0, Some((asr, PrayerPeriod::Asr))),
        None
    );
    // Lead 5: the window starts five minutes earlier; the lead-0 window stays silent.
    let target = asr - 5 * 60;
    assert_eq!(
        prayer_reminder_due(&cache, target, 5, None),
        Some((PrayerPeriod::Asr, asr))
    );
    assert_eq!(prayer_reminder_due(&cache, target, 0, None), None);
    // A consumed event never fires again in its own window.
    assert_eq!(
        prayer_reminder_due(&cache, target, 5, Some((asr, PrayerPeriod::Asr))),
        None
    );
    // Sunrise is a timetable boundary (end of Fajr), not one of the five prayers, so
    // reminders never fire for Sunrise. A long lead on Isha (85 min after Maghrib) fires
    // Isha right at Maghrib while Maghrib's own lead-85 window already closed earlier.
    let fajr = cache.days[0].event_utc_sec(PrayerPeriod::Fajr);
    assert_eq!(prayer_reminder_due(&cache, fajr, 90, None), None);
    let maghrib = cache.days[0].event_utc_sec(PrayerPeriod::Maghrib);
    let isha = cache.days[0].event_utc_sec(PrayerPeriod::Isha);
    assert_eq!(
        prayer_reminder_due(&cache, maghrib, 85, None),
        Some((PrayerPeriod::Isha, isha))
    );
    // One second before a window opens nothing fires yet.
    let target = asr - 5 * 60;
    assert_eq!(prayer_reminder_due(&cache, target - 1, 5, None), None);
}

#[test]
fn coordinator_claim_coalesces_and_commit_drops_stale_generations() {
    let state = Arc::new(Mutex::new(PrayerRuntime::default()));
    // First claim takes the slot; a second (manual) request coalesces into a queued
    // full reload instead of spawning a competing worker.
    // The claim captures the generation atomically: the returned value is the
    // generation the worker must commit against. A later bump (selection
    // change) must not be observable by this claim.
    assert_eq!(claim_prayer_refresh(&state, false), Some(0));
    assert_eq!(claim_prayer_refresh(&state, true), None);
    {
        let guard = state.lock().unwrap();
        let (in_flight, queued_manual) = (guard.in_flight, guard.queued_manual);
        drop(guard);
        assert!(in_flight);
        assert!(queued_manual);
    }
    // A second auto request neither queues nor takes the slot.
    assert_eq!(claim_prayer_refresh(&state, false), None);
    {
        let guard = state.lock().unwrap();
        let queued_manual = guard.queued_manual;
        drop(guard);
        assert!(queued_manual, "only manual requests queue a reload");
    }

    // Stale completion: the widget was disabled and re-enabled mid-flight, so the
    // generation advanced and the old result must be dropped (ABA-safe).
    let cache = fixture_cache();
    let mut guard = state.lock().unwrap();
    guard.generation = 7;
    drop(guard);
    assert!(!commit_prayer_result(
        &mut state.lock().unwrap(),
        6,
        Ok(cache.clone())
    ));
    let guard = state.lock().unwrap();
    assert!(guard.cache.is_none());
    assert!(
        guard.in_flight,
        "stale completion must preserve the active claim"
    );
    assert!(guard.queued_manual);
    drop(guard);

    // A matching generation commits the snapshot and clears any error.
    let mut guard = state.lock().unwrap();
    guard.generation = 7;
    guard.in_flight = true;
    guard.error = Some(PrayerFetchError::Network);
    drop(guard);
    assert!(commit_prayer_result(
        &mut state.lock().unwrap(),
        7,
        Ok(cache)
    ));
    let guard = state.lock().unwrap();
    let city = guard.cache.as_ref().unwrap().city.clone();
    let has_error = guard.error.is_some();
    let in_flight = guard.in_flight;
    drop(guard);
    assert_eq!(city, "Ankara");
    assert!(!has_error);
    assert!(in_flight, "commit does not release the slot itself");
}

#[test]
fn claim_captures_the_generation_it_claimed_under() {
    // Regression (W-03): the generation must be captured in the same lock
    // acquisition as the claim. Simulate the selection-change race by
    // bumping the generation after the claim: the captured value still
    // names the pre-bump generation, so the worker's completion checks
    // fail instead of committing the old city's cache under the new one.
    let state = Arc::new(Mutex::new(PrayerRuntime {
        generation: 5,
        ..Default::default()
    }));
    assert_eq!(claim_prayer_refresh(&state, false), Some(5));
    {
        let mut guard = state.lock().unwrap();
        guard.generation = 6;
    }
    let mut guard = state.lock().unwrap();
    assert!(!commit_prayer_result(&mut guard, 5, Ok(fixture_cache())));
    assert!(guard.cache.is_none());
    drop(guard);
}

#[test]
fn manual_cooldown_blocks_repeated_clicks_across_entry_points() {
    let mut runtime = PrayerRuntime::default();
    // First accepted request starts the shared 45-second cooldown.
    assert!(runtime.accept_manual_refresh(1));
    assert!(runtime.cooldown_until.is_some());
    // Repeated clicks never queue another job while cooling down.
    assert!(!runtime.accept_manual_refresh(1));
    assert!(!runtime.accept_manual_refresh(1));
    // An in-flight manual transaction also blocks another manual start.
    runtime.cooldown_until = None;
    runtime.in_flight = true;
    runtime.flight_kind = PrayerFlightKind::Manual;
    assert!(!runtime.accept_manual_refresh(1));
    // A generation change (re-enable) resets the queue state.
    runtime.in_flight = false;
    assert!(runtime.accept_manual_refresh(2));
}

#[test]
fn minute_key_ticks_once_per_minute() {
    let mut runtime = PrayerRuntime::default();
    let t = days_from_civil(2026, 1, 1) * 86_400;
    assert!(runtime.display_minute_due(t));
    assert!(!runtime.display_minute_due(t + 30), "same minute: no tick");
    assert!(runtime.display_minute_due(t + 60));
    assert!(
        runtime.display_minute_due(t - 60),
        "clock jump back re-evaluates"
    );
}

#[test]
fn reminder_baseline_consumes_the_first_observation() {
    let mut runtime = PrayerRuntime::default();
    // The first observation only initializes the crossing baseline: no delivery on restart.
    assert!(!runtime.consume_reminder_baseline());
    assert!(runtime.consume_reminder_baseline());
    assert!(runtime.consume_reminder_baseline());
    // Reinitialization (sleep wake, backward jump, settings change) arms it again.
    runtime.reset_reminder_baseline();
    assert!(!runtime.consume_reminder_baseline());
}

#[test]
fn attempt_stamps_bound_the_daily_automatic_budget() {
    let mut meta = PrayerMeta::default();
    let key = PrayerMeta::attempt_key("TR", "Ankara", 13, "2026-01-01");
    assert!(!meta.attempted_within(&key, 1000, PRAYER_AUTO_RETRY_WINDOW_SECS));
    meta.record_attempt(key.clone(), 1000);
    assert!(meta.attempted_within(&key, 1100, PRAYER_AUTO_RETRY_WINDOW_SECS));
    assert!(!meta.attempted_within(
        &key,
        1000 + PRAYER_AUTO_RETRY_WINDOW_SECS,
        PRAYER_AUTO_RETRY_WINDOW_SECS
    ));
    // The stamp map stays bounded to the newest entries.
    for i in 0..(PrayerMeta::MAX_ATTEMPT_ENTRIES + 8) {
        meta.record_attempt(format!("k{i}"), 100 + i as u64);
    }
    assert!(meta.attempts.len() <= PrayerMeta::MAX_ATTEMPT_ENTRIES);
}

#[test]
fn release_drops_every_retained_prayer_artifact() {
    let mut runtime = PrayerRuntime {
        cache: Some(fixture_cache()),
        prior_isha_utc_min: Some(1234),
        last_reminder: Some((1234, PrayerPeriod::Asr)),
        reminder_baseline: true,
        cooldown_until: Some(Instant::now() + Duration::from_secs(10)),
        error: Some(PrayerFetchError::Network),
        ..Default::default()
    };
    runtime.release();
    assert!(runtime.cache.is_none());
    assert!(runtime.prior_isha_utc_min.is_none());
    assert!(runtime.last_reminder.is_none());
    assert!(!runtime.reminder_baseline);
    assert!(runtime.cooldown_until.is_none());
    assert!(runtime.error.is_none());
}

#[test]
fn applying_a_disk_cache_read_publishes_it_and_clears_the_error() {
    let cache = fixture_cache();
    let mut runtime = PrayerRuntime {
        error: Some(PrayerFetchError::Network),
        ..Default::default()
    };
    // The read itself runs outside the runtime lock; publishing it under the
    // lock replaces the stale pair and drops the previous error.
    runtime.apply_disk_cache(Some(cache.clone()));
    assert_eq!(runtime.cache, Some(cache));
    assert!(runtime.error.is_none());
    runtime.apply_disk_cache(None);
    assert!(runtime.cache.is_none());
}

#[test]
fn interrupted_atomic_replace_never_leaves_a_partial_schedule() {
    // A malformed temp sibling (interrupted write) never parses as a valid cache, and the
    // atomic replace contract removes it on the next successful write.
    let good = fixture_cache();
    let raw = good.minified().unwrap();
    let truncated = &raw[..raw.len() / 2];
    assert!(parse_prayer_cache(truncated).is_none());
    let path = std::env::temp_dir().join(format!(
        "opentaskbar-prayer-test-{}.json",
        std::process::id()
    ));
    std::fs::write(&path, truncated).unwrap();
    assert!(atomic_write_file(&path, raw.as_bytes()));
    let loaded = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(loaded.len() < 500);
    assert_eq!(parse_prayer_cache(&loaded), Some(good));
}

#[test]
fn settings_helpers_validate_and_normalize_imported_values() {
    let mut settings = DockSettings::default();
    assert!(settings.prayer_location().is_none());
    settings.prayer_country = "tr".to_owned();
    settings.prayer_city = "  Ankara  ".to_owned();
    settings.prayer_method = Some(99);
    settings.prayer_reminder_lead_minutes = 7;
    settings.normalize_prayer_fields();
    assert_eq!(settings.prayer_country, "TR");
    assert_eq!(settings.prayer_city, "Ankara");
    assert_eq!(
        settings.prayer_method, None,
        "invalid method resets to auto"
    );
    assert_eq!(
        settings.prayer_reminder_lead_minutes, 0,
        "invalid lead resets"
    );
    let (country, city) = settings.prayer_location().unwrap();
    assert_eq!((country, city), ("TR", "Ankara"));
    // PascalCase serde round trip keeps the prayer fields (imported reference files).
    let json = serde_json::to_value(&settings).unwrap();
    assert!(json.get("PrayerCity").is_some());
    let mut imported: DockSettings = serde_json::from_value(json).unwrap();
    assert_eq!(imported.prayer_city, "Ankara");
    imported.normalize_prayer_fields();
    assert_eq!(imported.prayer_country, "TR");
    assert_eq!(imported.prayer_method_id(), None);
    assert!(
        imported
            .validate()
            .iter()
            .all(|error| !error.starts_with("Prayer"))
    );
}

#[test]
fn sunrise_never_triggers_a_prayer_reminder() {
    let cache = fixture_cache();
    let sunrise_sec = cache.days[0].event_utc_sec(PrayerPeriod::Sunrise);
    for lead in [0u8, 5, 10, 15] {
        let target = sunrise_sec - i64::from(lead) * 60;
        assert_eq!(
            prayer_reminder_due(&cache, target, lead, None),
            None,
            "Sunrise is a timetable boundary and must not fire a reminder (lead={lead})"
        );
    }
    // Confirm the five prayers still trigger cleanly at lead=0.
    for period in [
        PrayerPeriod::Fajr,
        PrayerPeriod::Dhuhr,
        PrayerPeriod::Asr,
        PrayerPeriod::Maghrib,
        PrayerPeriod::Isha,
    ] {
        let sec = cache.days[0].event_utc_sec(period);
        assert_eq!(
            prayer_reminder_due(&cache, sec, 0, None),
            Some((period, sec)),
            "prayer {period:?} must fire at exact instant"
        );
    }
}

#[test]
fn manual_refresh_during_auto_transaction_queues_one_full_reload() {
    let mut rt = PrayerRuntime {
        in_flight: true,
        flight_kind: PrayerFlightKind::Auto,
        ..Default::default()
    };
    assert!(
        rt.accept_manual_refresh(0),
        "manual refresh during auto missing-day fetch must queue a full reload"
    );
    assert!(rt.queued_manual);
    assert!(rt.cooldown_until.is_some());
    // A second immediate click is rejected by cooldown / already-queued guard.
    assert!(!rt.accept_manual_refresh(0));
}
