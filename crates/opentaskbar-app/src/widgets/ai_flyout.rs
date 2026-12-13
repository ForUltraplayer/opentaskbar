//! Full AI quota flyout — `AiUsageWidget.BuildFlyout` + `AiUsageService` parity.
//!
//! Adds the spend header, Usage breakdown, reset countdown, plan/status chips, severity dot and
//! a live refresh action on top of the existing window bars.
//!
//! The full provider payload is obtained through `widgets::telemetry::ai_fetch_full`, cached in
//! `WidgetRuntime::ai_full` and passed to [`build_ai_flyout`] on every render.
// Legacy lint debt in this module; new code must satisfy the workspace lints.
#![allow(clippy::bool_to_int_with_if, clippy::cast_lossless)]

use std::time::{SystemTime, UNIX_EPOCH};

use opentaskbar_core::i18n as loc;
use opentaskbar_core::settings::DockSettings;

use crate::design::{self, Rgb};
use crate::ui::flyout::{BarTone, FlyoutBlock, FlyoutSpec};

use super::telemetry::{AiUsageSnapshot, ai_provider_meta};
use crate::ui::flyout::FlyoutButton;

/// `AiUsageService.Severity` — drives the status dot color in the flyout header.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum AiSeverity {
    #[default]
    None,
    Info,
    Warning,
    Critical,
}

impl AiSeverity {
    pub fn color(self, pal: &design::Palette) -> Rgb {
        match self {
            Self::Critical => pal.danger,
            Self::Warning => pal.warning,
            _ => pal.widget_accent,
        }
    }
}

/// Rich provider detail assembled from the full fetch plus the cached chip snapshot.
#[derive(Clone, Debug, Default)]
pub struct AiFullDetail {
    pub plan: Option<String>,
    pub spend: Vec<(String, String)>,
    pub breakdown: Vec<(String, String)>,
    pub reset_countdown: Option<String>,
    pub unlimited_credits: bool,
    pub limit_reached: bool,
    pub severity: AiSeverity,
    pub retry_after_secs: Option<u64>,
}

/// Adapts the cached `telemetry::AiFullDetail` (the result of `ai_fetch_full`) into the flyout's
/// presentation model. The flyout must always show the fetched spend / breakdown / reset / plan /
/// limit / credit data instead of an empty `AiFullDetail::default()`.
pub fn from_telemetry(full: &super::telemetry::AiFullDetail) -> AiFullDetail {
    let now = now_epoch();
    let reset_countdown = full
        .reset_unix_ms
        .filter(|ms| *ms > 0)
        .and_then(|ms| super::telemetry::countdown_from_unix(ms / 1000, now))
        .or_else(|| {
            (!full.reset_text.is_empty() && full.reset_text != "—").then(|| full.reset_text.clone())
        });
    let peak = std::iter::once(full.used)
        .chain(full.breakdown.iter().map(|s| s.used))
        .fold(0.0f32, f32::max);
    let mut spend = Vec::new();
    if let Some(s) = &full.spend {
        let symbol = match s.currency.as_str() {
            "USD" => "$",
            "EUR" => "€",
            "TRY" | "TL" => "₺",
            _ => "",
        };
        let money = |v: f64| -> String {
            if symbol.is_empty() {
                format!("{v:.2} {}", s.currency)
            } else {
                format!("{symbol}{v:.2}")
            }
        };
        spend.push((loc::t("AiUsageExtra"), money(s.used)));
        if let Some(limit) = s.limit {
            spend.push((loc::t("AiUsageQuota"), money(limit)));
        }
    } else if let Some(credits) = full.credits {
        spend.push((loc::t("AiUsageRemainingCredits"), format!("{credits:.2}")));
    }
    spend.extend_from_slice(&full.balance_rows);
    AiFullDetail {
        plan: full.plan.clone(),
        spend,
        breakdown: full
            .breakdown
            .iter()
            .filter(|s| !s.name.is_empty())
            .map(|s| {
                (
                    s.name.clone(),
                    super::format_percent((s.used * 100.0).round() as u32),
                )
            })
            .collect(),
        reset_countdown,
        unlimited_credits: full.unlimited_credits,
        limit_reached: full.limit_reached,
        // A 429 retry-after is a hard limit in telemetry's full-detail model;
        // apply the same severity rule on this path.
        severity: severity_for_usage(peak, full.limit_reached || full.retry_after_secs.is_some()),
        retry_after_secs: full.retry_after_secs.map(u64::from),
    }
}

#[cfg(test)]
/// Parses an ISO-8601 reset timestamp into a concise local countdown relative to `now_epoch`.
/// Returns `None` for absent/unparseable values so callers can fall back to chip data.
pub fn parse_reset_countdown(iso: &str, now_epoch: u64) -> Option<String> {
    // `2026-11-26T16:30:00Z` / `2026-11-26T16:30:00+03:00`
    let date = iso.get(0..10)?;
    let mut parts = date.split('-');
    let (Ok(y), Ok(m), Ok(d)) = (
        parts.next()?.parse::<i64>(),
        parts.next()?.parse::<u32>(),
        parts.next()?.parse::<u32>(),
    ) else {
        return None;
    };
    let time = iso.get(11..19).unwrap_or("00:00:00");
    let mut tp = time.split(':');
    let h = tp.next()?.parse::<i64>().ok()?;
    let mi = tp.next()?.parse::<i64>().ok()?;
    let se = tp
        .next()
        .and_then(|s| s.get(0..2))
        .unwrap_or("00")
        .parse::<i64>()
        .ok()?;

    // Days from civil date (Howard Hinnant's algorithm) → epoch seconds.
    let y_adj = y - if m <= 2 { 1 } else { 0 };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp as i64 + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let mut ts = days * 86_400 + h * 3600 + mi * 60 + se;
    if let (Some(suffix), Some(sign_pos)) = (
        iso.get(19..),
        iso.get(19..).and_then(|s| s.find(['+', '-'])),
    ) {
        let sign = suffix.as_bytes()[sign_pos];
        let off = &suffix[sign_pos + 1..];
        let mut op = off.split(':');
        let oh = op.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        let om = op.next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        let delta = oh * 3600 + om * 60;
        ts = if sign == b'-' { ts + delta } else { ts - delta };
    }
    // Countdown formatting has a single source: telemetry::countdown_from_unix.
    super::telemetry::countdown_from_unix(ts, now_epoch)
}

pub fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Derives severity from a peak utilization value (`AiUsageService.SeverityFor`).
pub fn severity_for_usage(peak: f32, limit_reached: bool) -> AiSeverity {
    if limit_reached || peak >= 0.98 {
        AiSeverity::Critical
    } else if peak >= 0.85 {
        AiSeverity::Warning
    } else if peak > 0.0 {
        AiSeverity::Info
    } else {
        AiSeverity::None
    }
}

/// Calls the C4 full-fetch API for a provider. Fire-and-forget: WS-G owns the payload shape and
/// updates the shared `AiUsageCache`; the flyout re-reads the cache through `build_ai_flyout`.
pub fn refresh_full(provider_id: &'static str) {
    super::telemetry::ai_fetch_full(provider_id);
}

/// Builds the rich flyout blocks for one AI provider (`AiUsageWidget.BuildFlyout`).
pub fn build_ai_flyout(
    id: &str,
    snap: &AiUsageSnapshot,
    detail: &AiFullDetail,
    settings: &DockSettings,
    is_dark: bool,
) -> FlyoutSpec {
    let pal = design::palette(is_dark);
    let ai = ai_provider_meta(id);
    let name = ai.map_or(id, |m| m.name).to_owned();
    let has_data = snap.balance_text.is_some() || !snap.windows.is_empty();
    let ring = super::resolved_ai_usage_ring(settings, id);
    let ordered_windows = super::order_ai_windows(&snap.windows, ring);

    let mut blocks = Vec::new();
    // Status dot + plan chip in a single `SectionHeader`-style row.
    let status_label = if let Some(ref plan) = detail.plan {
        plan.clone()
    } else if let Some(ref plan) = snap.plan {
        plan.clone()
    } else if has_data {
        loc::t("AiUsageAccountConnected")
    } else if snap.has_cred {
        loc::t("AiUsageConfigured")
    } else {
        loc::t("AiUsageStatusSignIn")
    };
    blocks.push(FlyoutBlock::StatusHeader {
        title: name.clone(),
        status_label,
        status_color: detail.severity.color(&pal),
        action_id: Some(1),
        action_label: Some(loc::t("Open")),
    });

    if detail.unlimited_credits {
        blocks.push(FlyoutBlock::Note(loc::t("AiUsageCreditsUnlimited")));
    }

    // Spend header.
    if let Some(bal) = &snap.balance_text {
        blocks.push(FlyoutBlock::Hero {
            value: bal.clone(),
            caption: Some(if id.eq_ignore_ascii_case("aiusage_openrouter") {
                loc::t("AiUsageRemainingCredits")
            } else {
                loc::t("AiUsageAvailableBalance")
            }),
            centered: false,
            large: false,
            right_meta: None,
        });
    }
    for (label, value) in &detail.spend {
        blocks.push(FlyoutBlock::StatRow {
            label: label.clone(),
            value: value.clone(),
        });
    }

    // Reset countdown chip.
    if let Some(ref countdown) = detail.reset_countdown {
        blocks.push(FlyoutBlock::StatRow {
            label: loc::t("AiUsageResetsInLabel"),
            value: countdown.clone(),
        });
    }
    if let Some(retry) = detail.retry_after_secs {
        blocks.push(FlyoutBlock::Note(loc::t_fmt(
            "AiUsageRetryAfter",
            &[&retry.to_string()],
        )));
    }

    // Usage window bars from the cached chip snapshot, ordered by the active AiUsageRing setting.
    if !ordered_windows.is_empty() {
        let ring_label = match ring {
            opentaskbar_core::settings::AiUsageRing::Highest
            | opentaskbar_core::settings::AiUsageRing::Unknown => loc::t("AiUsageRingHighest"),
            opentaskbar_core::settings::AiUsageRing::Session => loc::t("AiUsageRingSession"),
            opentaskbar_core::settings::AiUsageRing::Weekly => loc::t("AiUsageRingWeekly"),
        };
        blocks.push(FlyoutBlock::StatRow {
            label: loc::t("AiUsageRingLabel"),
            value: format!("{ring_label} · {}", ordered_windows[0].label),
        });
    }
    for (idx, w) in ordered_windows.iter().enumerate() {
        let remaining = crate::design::remaining_quota_ratio(w.used);
        let pct_val = (remaining * 100.0).round() as u32;
        let pct_str = super::format_percent(pct_val);
        let reset_trimmed = w.reset_text.trim();
        let reset_is_dup = reset_trimmed.is_empty()
            || reset_trimmed == "—"
            || reset_trimmed == pct_str
            || reset_trimmed == format!("{pct_val}%");
        let value_text = if reset_is_dup {
            pct_str
        } else {
            format!("{pct_str} · {reset_trimmed}")
        };
        let label = if idx == 0 && ordered_windows.len() > 1 {
            format!("{} ★", w.label)
        } else {
            w.label.clone()
        };
        blocks.push(FlyoutBlock::ProgressBar {
            label,
            value_text,
            ratio: remaining,
            tone: BarTone::Level,
        });
    }

    // Spend breakdown table.
    if !detail.breakdown.is_empty() {
        blocks.push(FlyoutBlock::Separator);
        blocks.push(FlyoutBlock::StatRow {
            label: loc::t("AiUsageBreakdown"),
            value: String::new(),
        });
        for (label, value) in &detail.breakdown {
            blocks.push(FlyoutBlock::StatRow {
                label: label.clone(),
                value: value.clone(),
            });
        }
    }

    if detail.limit_reached {
        blocks.push(FlyoutBlock::Note(loc::t("AiUsageLimitReached")));
    }
    if !has_data {
        let note = if id.eq_ignore_ascii_case("aiusage_cursor") {
            loc::t("ErrorAiUsageCursorSignIn")
        } else {
            let fallback = loc::t("AiUsageProviderCliFallback");
            let hint = ai.map_or(fallback.as_str(), |m| m.signin_hint);
            loc::t_fmt("AiUsageSignInHint", &[hint])
        };
        blocks.push(FlyoutBlock::Note(note));
    }
    blocks.push(FlyoutBlock::Separator);
    blocks.push(FlyoutBlock::ButtonBar(vec![
        FlyoutButton::new(2, loc::t("AiUsageRefresh"), false).with_glyph(0xE72C),
        FlyoutButton::new(3, loc::t("AiUsageFullRefresh"), false),
    ]));
    blocks.push(FlyoutBlock::ButtonBar(vec![
        FlyoutButton::new(1, loc::t("AiUsageOpenDashboard"), true).with_glyph(0xE8A7),
    ]));
    FlyoutSpec {
        atmosphere: None,
        title: String::new(),
        subtitle: None,
        width_dips: 312.0,
        blocks,
    }
}

#[cfg(test)]
mod tests;
