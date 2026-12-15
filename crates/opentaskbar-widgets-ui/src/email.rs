use crate::*;
use opentaskbar_ui::flyout::FlyoutButton;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EmailActivityDisplay {
    pub total_unread: Option<u32>,
    pub accounts: Vec<telemetry::EmailAccountSnapshot>,
    pub state_key: &'static str,
    pub stale: bool,
}

pub fn email_activity_display_from_shared(
    cache: &std::sync::Arc<std::sync::Mutex<telemetry::EmailActivityCache>>,
) -> EmailActivityDisplay {
    let guard = match cache.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    let snapshot = guard.snapshot.as_ref();
    EmailActivityDisplay {
        total_unread: snapshot.and_then(telemetry::EmailActivitySnapshot::total_unread),
        accounts: snapshot.map_or_else(Vec::new, |value| value.accounts.clone()),
        state_key: email_activity_state_key(guard.state),
        stale: guard.state != telemetry::EmailActivityState::Available
            && snapshot.is_some_and(|value| value.accounts.iter().any(|account| account.stale)),
    }
}

/// Current connected-account count from the shared cache (dock expansion).
pub fn email_display_account_count(
    cache: &std::sync::Arc<std::sync::Mutex<telemetry::EmailActivityCache>>,
) -> usize {
    match cache.lock() {
        Ok(guard) => guard
            .snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.accounts.len()),
        Err(poisoned) => poisoned
            .into_inner()
            .snapshot
            .as_ref()
            .map_or(0, |snapshot| snapshot.accounts.len()),
    }
}

pub fn email_activity_state_key(state: telemetry::EmailActivityState) -> &'static str {
    match state {
        telemetry::EmailActivityState::Idle | telemetry::EmailActivityState::Loading => {
            "EmailLoading"
        }
        telemetry::EmailActivityState::ClientIdMissing => "EmailClientIdMissing",
        telemetry::EmailActivityState::ClientIdChanged => "EmailClientIdChanged",
        telemetry::EmailActivityState::NotConnected => "EmailNotConnected",
        telemetry::EmailActivityState::Available => "EmailAvailable",
        telemetry::EmailActivityState::Partial => "EmailPartial",
        telemetry::EmailActivityState::AuthenticationRequired => "EmailAuthenticationRequired",
        telemetry::EmailActivityState::PermissionDenied => "EmailPermissionDenied",
        telemetry::EmailActivityState::RateLimited => "EmailRateLimited",
        telemetry::EmailActivityState::Failed => "EmailFailed",
    }
}

pub fn email_account_state_key(state: telemetry::EmailAccountState) -> &'static str {
    match state {
        telemetry::EmailAccountState::Available => "EmailAvailable",
        telemetry::EmailAccountState::AuthenticationRequired => "EmailAuthenticationRequired",
        telemetry::EmailAccountState::PermissionDenied => "EmailPermissionDenied",
        telemetry::EmailAccountState::RateLimited => "EmailRateLimited",
        telemetry::EmailAccountState::Failed => "EmailFailed",
    }
}

pub fn email_account_value(account: &telemetry::EmailAccountSnapshot) -> String {
    account.unread_count.filter(|_| !account.stale).map_or_else(
        || loc::t(email_account_state_key(account.state)),
        |count| count.to_string(),
    )
}

/// Parses a virtual per-account email page ID (`"email:0"`, `"email:1"`, ...).
pub fn email_page_account_index(widget_id: &str) -> Option<usize> {
    let trimmed = widget_id.trim();
    let (prefix, idx) = trimmed.split_once(':')?;
    if !prefix.eq_ignore_ascii_case("email") {
        return None;
    }
    idx.parse::<usize>().ok()
}

/// Returns whether `widget_id` is the Email widget or one of its per-account pages (`"email:0"`).
pub fn is_email_widget_id(widget_id: &str) -> bool {
    let trimmed = widget_id.trim();
    trimmed.eq_ignore_ascii_case("email") || email_page_account_index(trimmed).is_some()
}

/// Expands `"email"` into separate Dynamic Island pages (`"email:0"`, `"email:1"`, ...)
/// when multiple accounts are connected, preserving `"email"` for 0 or 1 account.
pub fn expand_email_island_pages(
    widget_ids: &[String],
    accounts: &[telemetry::EmailAccountSnapshot],
) -> Vec<String> {
    if accounts.len() <= 1 {
        return widget_ids.to_vec();
    }
    let mut out = Vec::with_capacity(widget_ids.len() + accounts.len().saturating_sub(1));
    for id in widget_ids {
        if id.trim().eq_ignore_ascii_case("email") {
            for idx in 0..accounts.len() {
                out.push(format!("email:{idx}"));
            }
        } else {
            out.push(id.clone());
        }
    }
    out
}

/// Resolves the specific account targeted by `"email"` or `"email:<idx>"`.
pub fn email_account_for_page<'a>(
    display: &'a EmailActivityDisplay,
    widget_id: &str,
) -> Option<&'a telemetry::EmailAccountSnapshot> {
    if let Some(idx) = email_page_account_index(widget_id) {
        display
            .accounts
            .get(idx)
            .or_else(|| display.accounts.first())
    } else {
        display.accounts.first()
    }
}

/// Unread line of the Email card: a confirmed count (`0` included), otherwise why it is unknown.
pub fn email_unread_text(account: &telemetry::EmailAccountSnapshot) -> String {
    match account.unread_count.filter(|_| !account.stale) {
        Some(count) => loc::t_fmt("EmailUnreadCount", &[&count.to_string()]),
        None if account.state == telemetry::EmailAccountState::Available => loc::t("EmailFailed"),
        None => loc::t(email_account_state_key(account.state)),
    }
}

/// True when the targeted email page is not signed in or requires re-authentication.
/// A connected account whose count is only unknown (rate limited, failed) is still signed in.
pub fn email_page_needs_auth(
    display: &EmailActivityDisplay,
    account: Option<&telemetry::EmailAccountSnapshot>,
) -> bool {
    (match account {
        None => true,
        Some(acct) => acct.state == telemetry::EmailAccountState::AuthenticationRequired,
    }) || matches!(
        display.state_key,
        "EmailClientIdMissing"
            | "EmailClientIdChanged"
            | "EmailNotConnected"
            | "EmailAuthenticationRequired"
    ) && account.is_none_or(|a| a.stale || a.unread_count.is_none())
}

/// Computes up to two uppercase initials for circular sender/account profile avatars.
pub fn email_avatar_initials(label: &str) -> String {
    let base = label.split('@').next().unwrap_or(label).trim();
    let mut parts = base
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty());
    let first = parts.next();
    let second = parts.next();
    match (first, second) {
        (Some(a), Some(b)) => {
            let mut out = String::new();
            if let Some(c) = a.chars().next() {
                out.extend(c.to_uppercase());
            }
            if let Some(c) = b.chars().next() {
                out.extend(c.to_uppercase());
            }
            out
        }
        (Some(a), None) => a.chars().take(2).flat_map(char::to_uppercase).collect(),
        _ => "?".to_owned(),
    }
}

/// Deterministic soft accent RGB for a sender/account circular avatar.
pub fn email_avatar_color(seed: &str) -> (u8, u8, u8) {
    const PALETTE: &[(u8, u8, u8)] = &[
        (0xd0, 0x56, 0x7a), // rose
        (0x7a, 0x62, 0xd8), // violet
        (0xe0, 0x78, 0x2e), // amber
        (0x26, 0x99, 0x8a), // teal
        (0x3a, 0x7f, 0xd0), // blue
        (0x2e, 0x9a, 0x62), // green
    ];
    let hash = seed.bytes().fold(0_usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(usize::from(b))
    });
    PALETTE[hash % PALETTE.len()]
}

pub fn email_chip_text(display: &EmailActivityDisplay) -> (String, String) {
    let top = display.total_unread.map_or_else(
        || loc::t("WidgetEmail"),
        |count| loc::t_fmt("EmailUnreadCount", &[&count.to_string()]),
    );
    let connected = display
        .accounts
        .iter()
        .filter(|account| account.unread_count.is_some())
        .count();
    let bottom = if display.stale || connected == 0 {
        loc::t(display.state_key)
    } else {
        loc::t_fmt(
            "EmailConnectedAccounts",
            &[&display.accounts.len().to_string()],
        )
    };
    (top, bottom)
}

/// Base click ID for expandable inbox account rows in the Email flyout (`100..`).
pub const EMAIL_ROW_ID_BASE: u32 = 100;

impl WidgetRuntime {
    pub fn email_activity_spec(
        &self,
        widget_id: &str,
        display: &EmailActivityDisplay,
        settings: &DockSettings,
        is_dark: bool,
    ) -> FlyoutSpec {
        self.email_activity_spec_with_expanded(widget_id, display, settings, is_dark, None)
    }

    pub fn email_activity_spec_with_expanded(
        &self,
        widget_id: &str,
        display: &EmailActivityDisplay,
        settings: &DockSettings,
        is_dark: bool,
        expanded_index: Option<usize>,
    ) -> FlyoutSpec {
        // A per-account chip (`email:<n>`) opens on its own account; the plain
        // `email` chip keeps the aggregate view unchanged.
        let specific = email_page_account_index(widget_id)
            .and_then(|_| email_account_for_page(display, widget_id));
        let account_count = display.accounts.len();
        let subtitle = if account_count == 0 {
            loc::t(display.state_key)
        } else if specific.is_some() && account_count > 1 {
            specific.map_or_else(|| loc::t(display.state_key), |a| a.address.clone())
        } else {
            loc::t_fmt("EmailConnectedAccounts", &[&account_count.to_string()])
        };
        let mut blocks = vec![
            FlyoutBlock::GalleryHeader {
                glyph: 0xe715,
                glyph_color: opentaskbar_design::palette(is_dark).widget_accent,
                title: loc::t("WidgetEmail"),
                right_caption: Some(match specific {
                    Some(account) if account_count > 1 => email_unread_text(account),
                    _ => display.total_unread.map_or_else(
                        || "—".to_owned(),
                        |count| loc::t_fmt("EmailUnreadCount", &[&count.to_string()]),
                    ),
                }),
            },
            // Keep the localized account summary on a full-width wrapped line so it
            // never ellipsizes beside the unread count in the header.
            FlyoutBlock::Note(subtitle),
        ];
        let shown_accounts: Vec<&telemetry::EmailAccountSnapshot> =
            match specific.filter(|_| account_count > 1) {
                Some(account) => vec![account],
                None => display.accounts.iter().collect(),
            };
        for (idx, account) in shown_accounts.iter().enumerate() {
            let status_detail = format!(
                "{} · {}",
                account.provider.brand_name(),
                loc::t(email_account_state_key(account.state))
            );
            let expanded = expanded_index == Some(idx);
            blocks.push(FlyoutBlock::DisclosureRow {
                id: EMAIL_ROW_ID_BASE + idx as u32,
                title: account.provider.brand_name().to_owned(),
                meta: Some(email_account_value(account)),
                subtitle: account.address.clone(),
                body: Some(format!("{}: {status_detail}", loc::t("EmailInboxDetails"))),
                expanded,
                avatar_initials: Some(email_avatar_initials(&account.address)),
                avatar_rgb: Some(email_avatar_color(&account.address)),
            });
        }
        if display.accounts.is_empty() {
            let kind = match display.state_key {
                "EmailClientIdMissing" | "EmailClientIdChanged" | "EmailNotConnected" => {
                    flyout::FlyoutStateKind::Unconfigured
                }
                "EmailLoading" => flyout::FlyoutStateKind::Loading,
                _ => flyout::FlyoutStateKind::Error,
            };
            let (action_id, action_label) = match kind {
                flyout::FlyoutStateKind::Unconfigured => (Some(1), Some(loc::t("Settings"))),
                flyout::FlyoutStateKind::Error => (Some(2), Some(loc::t("FlyoutRetry"))),
                _ => (None, None),
            };
            blocks.push(FlyoutBlock::StateBanner {
                kind,
                title: loc::t(display.state_key),
                detail: None,
                action_id,
                action_label,
            });
        } else if display.stale {
            blocks.push(FlyoutBlock::StateBanner {
                kind: flyout::FlyoutStateKind::Stale,
                title: loc::t("FlyoutDelayedData"),
                detail: Some(loc::t(display.state_key)),
                action_id: Some(2),
                action_label: Some(loc::t("FlyoutRetry")),
            });
        }
        let _ = settings;
        FlyoutSpec {
            atmosphere: None,
            title: String::new(),
            subtitle: None,
            width_dips: 348.0,
            blocks,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chip_keeps_zero_unread_for_a_current_account() {
        let available = EmailActivityDisplay {
            total_unread: Some(0),
            accounts: vec![telemetry::EmailAccountSnapshot {
                address: "account@example.com".to_owned(),
                provider: telemetry::EmailProvider::Outlook,
                unread_count: Some(0),
                state: telemetry::EmailAccountState::Available,
                stale: false,
            }],
            state_key: "EmailAvailable",
            stale: false,
        };
        let (top, bottom) = email_chip_text(&available);
        assert_eq!(top, loc::t_fmt("EmailUnreadCount", &["0"]));
        assert_eq!(bottom, loc::t_fmt("EmailConnectedAccounts", &["1"]));
    }

    #[test]
    fn chip_hides_stale_unread_counts_and_shows_the_account_error() {
        let cache = std::sync::Arc::new(std::sync::Mutex::new(
            telemetry::EmailActivityCache::default(),
        ));
        {
            let mut guard = cache.lock().expect("test cache lock");
            guard.state = telemetry::EmailActivityState::AuthenticationRequired;
            guard.snapshot = Some(telemetry::EmailActivitySnapshot {
                accounts: vec![telemetry::EmailAccountSnapshot {
                    address: "account@example.com".to_owned(),
                    provider: telemetry::EmailProvider::Outlook,
                    unread_count: Some(8),
                    state: telemetry::EmailAccountState::AuthenticationRequired,
                    stale: true,
                }],
                retrieved_at_unix: 0,
            });
        }
        let display = email_activity_display_from_shared(&cache);
        let (top, bottom) = email_chip_text(&display);
        assert_eq!(top, loc::t("WidgetEmail"));
        assert_eq!(bottom, loc::t("EmailAuthenticationRequired"));
    }

    #[test]
    fn unread_text_separates_confirmed_zero_from_unknown_and_stale() {
        let account = |unread_count, state, stale| telemetry::EmailAccountSnapshot {
            address: "account@example.com".to_owned(),
            provider: telemetry::EmailProvider::Outlook,
            unread_count,
            state,
            stale,
        };
        let zero = loc::t_fmt("EmailUnreadCount", &["0"]);
        let available = telemetry::EmailAccountState::Available;
        assert_eq!(email_unread_text(&account(Some(0), available, false)), zero);
        for unknown in [
            account(None, available, false),
            account(Some(0), available, true),
            account(None, telemetry::EmailAccountState::RateLimited, false),
        ] {
            assert_ne!(email_unread_text(&unknown), zero, "{unknown:?}");
            // An unknown count is not a sign-out.
            let display = EmailActivityDisplay {
                total_unread: None,
                accounts: vec![unknown.clone()],
                state_key: "EmailFailed",
                stale: false,
            };
            assert!(!email_page_needs_auth(&display, Some(&unknown)));
        }
    }

    #[test]
    fn account_value_preserves_current_zero_and_hides_stale_count() {
        let current = telemetry::EmailAccountSnapshot {
            address: "account@example.com".to_owned(),
            provider: telemetry::EmailProvider::Outlook,
            unread_count: Some(0),
            state: telemetry::EmailAccountState::Available,
            stale: false,
        };
        assert_eq!(email_account_value(&current), "0");

        let stale = telemetry::EmailAccountSnapshot {
            address: "account@example.com".to_owned(),
            provider: telemetry::EmailProvider::Outlook,
            unread_count: Some(8),
            state: telemetry::EmailAccountState::AuthenticationRequired,
            stale: true,
        };
        assert_eq!(
            email_account_value(&stale),
            loc::t("EmailAuthenticationRequired")
        );
    }
}
