#![allow(
    clippy::assigning_clones,
    clippy::cast_lossless,
    clippy::map_unwrap_or,
    clippy::redundant_closure_for_method_calls
)]
use crate::telemetry::*;

// ============================================================================================
// additions: full AI detail, GPU meter, forecast helpers and media seek.
// ============================================================================================

// ============================================================================================
// Full AI detail (`AiUsageService.Parse` parity, used by The AI flyout).
// ============================================================================================

/// Pay-as-you-go spend block (`AiUsageSpend`).
#[derive(Clone, Debug, Default)]
pub struct AiSpend {
    pub used: f64,
    pub limit: Option<f64>,
    pub currency: String,
    pub used_01: Option<f32>,
}

/// One non-zero Claude weekly surface share (`AiUsageShare`).
#[derive(Clone, Debug, Default)]
pub struct AiUsageShare {
    pub name: String,
    pub used: f32,
}

/// Complete parsed usage for a single provider (`AiUsageReport` flattened for).
#[derive(Clone, Debug, Default)]
pub struct AiFullDetail {
    pub provider_id: String,
    pub plan: Option<String>,
    /// Primary window label (`5h`, `7d`, `30d`, `Monthly`, `Balance`, ...).
    pub label: String,
    /// Primary window utilisation in `[0,1]`.
    pub used: f32,
    pub reset_text: String,
    pub reset_unix_ms: Option<i64>,
    pub spend: Option<AiSpend>,
    pub breakdown: Vec<AiUsageShare>,
    pub limit_reached: bool,
    /// `Retry-After` from a 429 response, in seconds.
    pub retry_after_secs: Option<u32>,
    pub credits: Option<f64>,
    pub credit_ratio: Option<f32>,
    pub windows: Vec<AiWindowData>,
    pub balance_rows: Vec<(String, String)>,
    pub unlimited_credits: bool,
    pub error: Option<String>,
    /// Stable non-secret fingerprint of the credential this detail was fetched
    /// with (same `credential_id` semantics as `AiUsageSnapshot`). Empty when
    /// no credential was read, e.g. a payload produced by the pure parser.
    /// Completion handlers compare it against the credential current at
    /// completion time so a rotated account's slow fetch cannot resurrect
    /// under the new credential.
    pub credential_id: String,
}

pub fn full_obj<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    v.get(key).filter(|x| x.is_object())
}

pub fn full_arr<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a [serde_json::Value]> {
    v.get(key).and_then(|x| x.as_array()).map(|a| a.as_slice())
}

pub fn full_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn full_num(v: &serde_json::Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| {
        if let Some(n) = x.as_f64() {
            Some(n)
        } else {
            x.as_str()?.trim().parse::<f64>().ok()
        }
    })
}

pub fn full_bool(v: &serde_json::Value, key: &str) -> bool {
    v.get(key).and_then(|x| x.as_bool()).unwrap_or(false)
}

/// Accepts both `0..1` and `0..100` encodings; clamps to `[0,1]`.
pub fn full_pct(v: &serde_json::Value, keys: &[&str]) -> Option<f32> {
    for k in keys {
        if let Some(n) = full_num(v, k) {
            if !n.is_finite() {
                continue;
            }
            let ratio = if n > 1.0 { n / 100.0 } else { n };
            return Some((ratio as f32).clamp(0.0, 1.0));
        }
    }
    None
}

/// Like [`full_pct`] for APIs that always report whole percent (0–100).
pub fn full_pct_100(v: &serde_json::Value, keys: &[&str]) -> Option<f32> {
    keys.iter()
        .filter_map(|k| full_num(v, k))
        .find(|n| n.is_finite())
        .map(|n| ((n / 100.0) as f32).clamp(0.0, 1.0))
}

pub fn full_unix_ms(v: &serde_json::Value, keys: &[&str]) -> Option<i64> {
    const MAX_MS: i64 = 253_402_300_799_999;
    for k in keys {
        if let Some(n) = full_num(v, k) {
            let ms = if n > 1e12 { n } else { n * 1000.0 };
            if ms > 0.0 && ms <= MAX_MS as f64 {
                return Some(ms as i64);
            }
        }
    }
    None
}

fn first_reset_ms(obj: &serde_json::Value, keys: &[&str]) -> Option<i64> {
    keys.iter()
        .find_map(|key| parse_reset_ms(obj.get(*key)?.as_str()).filter(|&ms| ms > 0))
}

/// Keep the chip's preference for Unix timestamps, then bounded offsets.
/// Store an ISO fallback as an instant too, so cached countdowns keep ticking.
pub(super) fn codex_reset_ms(window: &serde_json::Value, now: i64) -> Option<i64> {
    const KEYS: &[&str] = &["reset_at", "resets_at", "resetTime"];
    const MAX_OFFSET_SECS: f64 = 10.0 * 365.0 * 86_400.0;
    full_unix_ms(window, KEYS)
        .or_else(|| {
            let seconds = full_num(window, "reset_after_seconds")?;
            if !seconds.is_finite() || !(0.0..=MAX_OFFSET_SECS).contains(&seconds) {
                return None;
            }
            now.checked_add((seconds * 1000.0) as i64)
        })
        .or_else(|| first_reset_ms(window, KEYS))
}

fn cursor_billing_ms(fields: &[(&serde_json::Value, &[&str])]) -> Option<i64> {
    // Preserve numeric timestamps across both objects before trying ISO dates.
    fields
        .iter()
        .find_map(|(obj, keys)| full_unix_ms(obj, keys))
        .or_else(|| {
            fields
                .iter()
                .find_map(|(obj, keys)| first_reset_ms(obj, keys))
        })
}

pub fn full_reset_from_ms(ms: Option<i64>) -> String {
    ms.map(|_| {
        // Keep a compact, locale-neutral string: the flyout only needs the date/time hint.
        let secs = ms.unwrap_or(0) / 1000;
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        let (month, day) = civil_from_days(days);
        let (h, m) = (rem / 3600, (rem % 3600) / 60);
        format!("{month:02}-{day:02} {h:02}:{m:02}")
    })
    .unwrap_or_else(|| "–".to_owned())
}

pub fn civil_from_days(z: i64) -> (i32, i32) {
    let (_, month, day) = opentaskbar_core::civil_from_days(z);
    (month as i32, day as i32)
}

pub fn full_spend(root: &serde_json::Value) -> Option<AiSpend> {
    let spend = full_obj(root, "spend");
    let enabled = spend
        .and_then(|s| full_obj(s, "enabled").or_else(|| full_obj(root, "extra_usage")))
        .is_some()
        || spend.is_some_and(|s| full_bool(s, "enabled"))
        || full_obj(root, "extra_usage").is_some_and(|e| full_bool(e, "is_enabled"));
    let spend = spend?;
    if !enabled {
        return None;
    }
    let money = |key: &str| -> Option<(f64, String)> {
        let m = full_obj(spend, key)?;
        let minor = full_num(m, "amount_minor")?;
        let exponent = full_num(m, "exponent").unwrap_or(2.0).clamp(0.0, 6.0) as i32;
        let currency = full_str(m, "currency")
            .filter(|c| c.len() == 3)
            .unwrap_or_else(|| "USD".to_owned());
        Some((minor / 10f64.powi(exponent), currency))
    };
    let (used, currency) = money("used")?;
    let (limit, _) = money("limit").unzip();
    Some(AiSpend {
        used,
        limit,
        currency,
        used_01: full_obj(spend, "percent")
            .and_then(|p| {
                full_num(p, "used")
                    .or_else(|| full_num(p, "value"))
                    .or_else(|| p.as_f64())
            })
            .map(|n| ((if n > 1.0 { n / 100.0 } else { n }) as f32).clamp(0.0, 1.0)),
    })
}

pub fn full_plan_label(plan: Option<String>) -> Option<String> {
    let plan = plan?;
    let words: Vec<&str> = plan.split('_').filter(|w| !w.is_empty()).collect();
    if words.len() > 2 && words[0] == "default" && words[1] == "claude" {
        let tail = &words[2..];
        let title = tail
            .iter()
            .map(|w| {
                let mut c = w.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        Some(title)
    } else {
        Some(plan)
    }
}

/// Pure JSON -> `AiFullDetail` parser shared by live fetches and tests.
///
/// Covers all supported providers, including Claude spend/breakdown, Codex credits and Cursor plan
/// labels. Returns `None` for malformed or empty payloads.
pub fn parse_full_detail(json: &str, provider_id: &str) -> Option<AiFullDetail> {
    let root: serde_json::Value = serde_json::from_str(json).ok()?;
    if !root.is_object() {
        return None;
    }
    let provider = provider_id.to_ascii_lowercase();
    let mut out = AiFullDetail {
        provider_id: provider_id.to_owned(),
        ..Default::default()
    };

    match provider.as_str() {
        "aiusage_claude" | "claude" => {
            let mut best: Option<(f32, String, Option<i64>)> = None;
            for key in ["five_hour", "seven_day"] {
                if let Some(w) = full_obj(&root, key)
                    && let Some(used) = full_pct_100(w, &["utilization", "used_percent", "used"])
                {
                    let ms = parse_reset_ms(full_str(w, "resets_at").as_deref());
                    let candidate = (used, key.to_owned(), ms);
                    if best.as_ref().is_none_or(|b| candidate.0 >= b.0) {
                        best = Some(candidate);
                    }
                }
            }
            if best.is_none()
                && let Some(used) = full_pct_100(&root, &["utilization", "used_percent", "used"])
            {
                best = Some((used, "five_hour".to_owned(), None));
            }
            let (used, label, ms) = best?;
            out.used = used;
            out.label = if label == "five_hour" {
                "5h".to_owned()
            } else {
                "7d".to_owned()
            };
            out.reset_unix_ms = ms;
            out.reset_text = full_reset_from_ms(ms);
            out.plan = full_plan_label(
                full_str(&root, "plan")
                    .or_else(|| full_str(&root, "subscriptionType"))
                    .or_else(|| full_str(&root, "rateLimitTier")),
            );
            out.spend = full_spend(&root);
            if let Some(rows) =
                full_obj(&root, "seven_day_breakdown").and_then(|b| full_arr(b, "rows"))
            {
                for row in rows {
                    if let (Some(name), Some(used)) = (
                        full_str(row, "display_name"),
                        full_pct(row, &["percent_of_limit", "used"]),
                    ) && (used * 100.0).round() >= 1.0
                    {
                        out.breakdown.push(AiUsageShare { name, used });
                    }
                }
            }
            out.limit_reached = used >= 1.0 || full_bool(&root, "limit_reached");
            out.credits = full_num(&root, "credits");
        }
        "aiusage_codex" | "codex" => {
            let rl = full_obj(&root, "rate_limit").unwrap_or(&root);
            let now = now_unix_ms();
            let mut best: Option<(f32, String, Option<i64>)> = None;
            for (key, label) in [("primary_window", "5h"), ("secondary_window", "7d")] {
                if let Some(w) = full_obj(rl, key)
                    && let Some(used) = full_pct_100(w, &["used_percent", "utilization", "used"])
                {
                    let ms = codex_reset_ms(w, now);
                    let candidate = (used, label.to_owned(), ms);
                    if best.as_ref().is_none_or(|b| candidate.0 >= b.0) {
                        best = Some(candidate);
                    }
                }
            }
            let (used, label, ms) = best?;
            out.used = used;
            out.label = label;
            out.reset_unix_ms = ms;
            out.reset_text = full_reset_from_ms(ms);
            out.plan = full_plan_label(
                full_str(&root, "plan_type")
                    .or_else(|| full_str(&root, "plan"))
                    .or_else(|| full_str(&root, "tier")),
            );
            out.limit_reached = full_bool(rl, "limit_reached")
                || rl.get("allowed").and_then(|v| v.as_bool()) == Some(false)
                || used >= 1.0;
            if let Some(credits) = full_obj(&root, "credits") {
                out.unlimited_credits = full_bool(credits, "unlimited");
                if !out.unlimited_credits {
                    out.credits = full_num(credits, "balance");
                }
            }
        }
        "aiusage_opencode" | "opencode" => {
            let windows: Vec<_> = super::ai::opencode_windows(&root).collect();
            let best = windows
                .iter()
                .max_by(|a, b| a.used.total_cmp(&b.used))
                .cloned()?;
            out.used = best.used;
            out.label = best.label;
            out.reset_unix_ms = best.reset_unix_ms;
            out.reset_text = best.reset_text;
            out.windows = windows;
            out.plan = full_plan_label(
                full_str(&root, "plan")
                    .or_else(|| full_str(&root, "plan_type"))
                    .or_else(|| full_str(&root, "tier")),
            );
            out.limit_reached = full_bool(&root, "limit_reached")
                || full_bool(&root, "limitReached")
                || out.used >= 1.0;
        }
        "aiusage_copilot" | "copilot" => {
            let premium = full_obj(&root, "quota_snapshots")
                .and_then(|q| full_obj(q, "premium_interactions"));
            let used = premium
                .and_then(|p| full_num(p, "percent_remaining"))
                .map(|rem| ((100.0 - rem) / 100.0).clamp(0.0, 1.0) as f32)?;
            out.used = used;
            out.label = loc::t(loc::Key::AiUsageMonthly).to_owned();
            let ms = super::ai::copilot_reset_ms(&root);
            out.reset_unix_ms = ms;
            out.reset_text = full_reset_from_ms(ms);
            out.plan = full_plan_label(full_str(&root, "copilot_plan"));
            out.limit_reached = used >= 1.0;
        }
        "aiusage_kimi" | "kimi" => {
            if root["status"] == false || full_num(&root, "code").is_some_and(|code| code != 0.0) {
                return None;
            }
            let data = full_obj(&root, "data")?;
            let balance = full_num(data, "available_balance")?;
            out.credits = Some(balance);
            out.label = loc::t(loc::Key::AiUsageBalance).to_owned();
            out.plan = Some(format!("${balance:.2}"));
            out.limit_reached = balance <= 0.0;
            out.used = f32::from(out.limit_reached);
            for (key, label) in [
                ("cash_balance", "AiUsageCash"),
                ("voucher_balance", "AiUsageVoucher"),
            ] {
                if let Some(value) = full_num(data, key) {
                    out.balance_rows
                        .push((loc::t(label).to_owned(), format!("${value:.2}")));
                }
            }
        }
        "aiusage_ollama" | "ollama" => {
            let included = &root["included"];
            let purchased = full_num(&root["purchased"], "balance_usd");
            if let Some(value) = purchased {
                out.balance_rows.push((
                    loc::t(loc::Key::AiUsagePurchased).to_owned(),
                    format!("${value:.2}"),
                ));
            }
            if let Some(balance) = full_num(included, "balance_usd") {
                out.credits = Some(balance);
                out.label = loc::t(loc::Key::AiUsageBalance).to_owned();
                out.plan = Some(format!("${balance:.2}"));
                out.credit_ratio = full_num(included, "allowance_usd")
                    .filter(|v| *v > 0.0)
                    .map(|v| (balance / v).clamp(0.0, 1.0) as f32);
                out.used = out.credit_ratio.map_or(0.0, |v| 1.0 - v);
                out.reset_unix_ms = [included, &root].into_iter().find_map(|obj| {
                    first_reset_ms(obj, &["reset_at", "renews_at"])
                        .or_else(|| first_reset_ms(&obj["period"], &["until"]))
                });
                out.reset_text = full_reset_from_ms(out.reset_unix_ms);
                out.limit_reached = balance <= 0.0 && purchased.unwrap_or_default() <= 0.0;
            } else {
                for (key, label) in [("session", "5h"), ("weekly", "7d")] {
                    let window = included.get(key).unwrap_or(&root[key]);
                    if let Some(percent) = [
                        "remaining_percent",
                        "remaining_percentage",
                        "percent_remaining",
                        "remaining",
                    ]
                    .iter()
                    .find_map(|key| full_num(window, key))
                    {
                        let used = (1.0 - percent / 100.0).clamp(0.0, 1.0) as f32;
                        let ms = first_reset_ms(window, &["reset_at", "resets_at"]);
                        if out.windows.is_empty() || used > out.used {
                            out.label = label.to_owned();
                            out.used = used;
                            out.reset_unix_ms = ms;
                            out.reset_text = full_reset_from_ms(ms);
                        }
                        out.windows.push(AiWindowData {
                            label: label.to_owned(),
                            used,
                            reset_unix_ms: ms,
                            reset_text: full_reset_from_ms(ms),
                        });
                    }
                }
                if out.windows.is_empty() {
                    return None;
                }
                out.limit_reached = out.used >= 1.0;
            }
        }
        "aiusage_deepseek" | "deepseek" => {
            let infos = full_arr(&root, "balance_infos")?;
            let info = infos.first()?;
            let balance = full_num(info, "total_balance")
                .or_else(|| full_str(info, "total_balance")?.parse::<f64>().ok())?;
            let currency = full_str(info, "currency").unwrap_or_else(|| "USD".to_owned());
            out.used = if balance <= 0.0 { 1.0 } else { 0.0 };
            out.label = loc::t(loc::Key::AiUsageBalance).to_owned();
            out.credits = Some(balance);
            out.plan = Some(format!("{balance:.2} {currency}"));
            out.reset_text = "–".to_owned();
            out.limit_reached = !full_bool(&root, "is_available") || balance <= 0.0;
        }
        "aiusage_openrouter" | "openrouter" => {
            let data = full_obj(&root, "data")?;
            let total = full_num(data, "total_credits")?;
            let used_credits = full_num(data, "total_usage").unwrap_or(0.0);
            let remaining = (total - used_credits).max(0.0);
            out.used = if total > 0.0 {
                (used_credits / total).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            out.label = loc::t(loc::Key::AiUsageCreditsLabel).to_owned();
            out.credits = Some(remaining);
            out.plan = Some(format!("${remaining:.2}"));
            out.reset_text = "–".to_owned();
            out.limit_reached = total > 0.0 && remaining <= 0.0;
        }
        "aiusage_cursor" | "cursor" => {
            let usage = full_obj(&root, "planUsage").unwrap_or(&root);
            let total = full_pct_100(usage, &["totalPercentUsed"])
                .or_else(|| full_pct(usage, &["used_percent", "used"]))?;
            out.used = total;
            out.label = "30d".to_owned();
            let starts = &["billingCycleStart", "billing_cycle_start"];
            let ends = &["billingCycleEnd", "billing_cycle_end"];
            let resets = &["resetAt", "reset_at"];
            let start = cursor_billing_ms(&[(&root, starts), (usage, starts)]);
            let end = cursor_billing_ms(&[(&root, ends), (usage, ends), (usage, resets)])
                .or_else(|| cursor_billing_ms(&[(&root, resets)]));
            out.reset_unix_ms = end;
            out.reset_text = full_reset_from_ms(end);
            let seconds = match (start, end) {
                (Some(s), Some(e)) if e > s => Some((e - s) / 1000),
                _ => None,
            };
            let period_hint = full_str(&root, "includedUsagePeriod").or_else(|| {
                full_obj(&root, "planInfo").and_then(|p| full_str(p, "includedUsagePeriod"))
            });
            let weekly = period_hint.as_deref() == Some("INCLUDED_USAGE_PERIOD_WEEKLY")
                || (period_hint.as_deref() != Some("INCLUDED_USAGE_PERIOD_MONTHLY")
                    && seconds.is_some_and(|s| (5 * 86_400..=9 * 86_400).contains(&s)));
            if weekly {
                out.label = loc::t(loc::Key::AiUsageWeeklyShort).to_owned().clone();
            }
            let auto = full_num(usage, "autoPercentUsed");
            let api = full_num(usage, "apiPercentUsed");
            if api.is_some_and(|v| v > 0.05)
                || auto.is_some_and(|a| (a - (total as f64 * 100.0)).abs() >= 0.5)
            {
                if let Some(a) = auto {
                    out.breakdown.push(AiUsageShare {
                        name: loc::t(loc::Key::Automatic).to_owned().clone(),
                        used: (a / 100.0).clamp(0.0, 1.0) as f32,
                    });
                }
                if let Some(a) = api {
                    out.breakdown.push(AiUsageShare {
                        name: "API".to_owned(),
                        used: (a / 100.0).clamp(0.0, 1.0) as f32,
                    });
                }
            }
            out.plan = full_plan_label(full_str(&root, "planName"));
            out.limit_reached = total >= 1.0 || full_bool(&root, "limitReached");
        }
        _ => {
            let used = full_pct(
                &root,
                &["used", "usedPercent", "utilization", "used_percent"],
            )?;
            out.used = used;
            out.label = loc::t(loc::Key::AiUsageSessionShort).to_owned().clone();
            out.limit_reached = used >= 1.0 || full_bool(&root, "limit_reached");
        }
    }
    Some(out)
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn parse_reset_ms(text: Option<&str>) -> Option<i64> {
    let text = text?;
    if let Ok(ms) = text.trim().parse::<i64>() {
        return full_unix_ms(&serde_json::json!({ "v": ms }), &["v"]);
    }
    // Normalize minute-precision timestamps without discarding the UTC offset.
    let text = text.trim();
    if text.as_bytes().get(13) == Some(&b':')
        && matches!(
            text.as_bytes().get(16),
            None | Some(b'Z' | b'z' | b'+' | b'-')
        )
    {
        let (minute, zone) = text.split_at_checked(16)?;
        return parse_iso8601_unix_secs(&format!("{minute}:00{zone}"))?.checked_mul(1000);
    }
    parse_iso8601_unix_secs(text)?.checked_mul(1000)
}
