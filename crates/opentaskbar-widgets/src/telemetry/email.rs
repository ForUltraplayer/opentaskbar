use crate::telemetry::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const OUTLOOK_CREDENTIALS_SECRET: &str = "email:outlook-accounts";
const GMAIL_CREDENTIALS_SECRET: &str = "email:gmail-accounts";
const GRAPH_HOST: &str = "graph.microsoft.com";
const GMAIL_HOST: &str = "gmail.googleapis.com";
const MAX_EMAIL_ACCOUNTS: usize = 10;
const MAX_CREDENTIALS_BYTES: usize = 60 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmailActivityState {
    #[default]
    Idle,
    ClientIdMissing,
    ClientIdChanged,
    NotConnected,
    Loading,
    Available,
    Partial,
    AuthenticationRequired,
    PermissionDenied,
    RateLimited,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmailAccountState {
    #[default]
    Available,
    AuthenticationRequired,
    PermissionDenied,
    RateLimited,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EmailProvider {
    Gmail,
    Outlook,
    #[default]
    Generic,
}

impl EmailProvider {
    #[must_use]
    pub const fn brand_name(self) -> &'static str {
        match self {
            Self::Gmail => "Gmail",
            Self::Outlook => "Outlook",
            Self::Generic => "Email",
        }
    }
}

/// Outlook on the web for `address`.
///
/// Every account is connected through Microsoft Graph, so the inbox is always the Microsoft
/// one, whatever the address domain looks like. `login_hint` picks the account when several
/// are signed in to the browser.
#[must_use]
pub fn email_inbox_url(address: &str) -> String {
    let address = address.trim();
    let domain = match address.rsplit_once('@') {
        Some((user, domain)) if !user.is_empty() && !domain.is_empty() => {
            domain.to_ascii_lowercase()
        }
        _ => return "https://outlook.office.com/mail/".to_owned(),
    };
    // Consumer mailboxes live on Outlook.com; a Gmail address can only be connected as a
    // personal Microsoft account.
    let personal = matches!(domain.as_str(), "gmail.com" | "googlemail.com" | "msn.com")
        || ["outlook.", "hotmail.", "live."]
            .iter()
            .any(|prefix| domain.starts_with(prefix));
    let host = if personal {
        "outlook.live.com"
    } else {
        "outlook.office.com"
    };
    format!(
        "https://{host}/mail/?login_hint={}",
        super::percent_encode_query_value(address)
    )
}

/// Inbox URL for a connected account: Gmail accounts open the Gmail web UI
/// (account segment = position among the Gmail accounts), everything else the
/// Microsoft inbox for its address.
#[must_use]
pub fn email_inbox_url_for_account(
    provider: EmailProvider,
    address: &str,
    gmail_account_index: usize,
) -> String {
    if provider == EmailProvider::Gmail {
        format!("https://mail.google.com/mail/u/{gmail_account_index}/#inbox")
    } else {
        email_inbox_url(address)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailAccountSnapshot {
    pub address: String,
    pub provider: EmailProvider,
    pub unread_count: Option<u32>,
    pub state: EmailAccountState,
    pub stale: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailActivitySnapshot {
    pub accounts: Vec<EmailAccountSnapshot>,
    pub retrieved_at_unix: u64,
}

impl EmailActivitySnapshot {
    pub fn total_unread(&self) -> Option<u32> {
        let mut has_current_count = false;
        let total = self
            .accounts
            .iter()
            .filter(|account| !account.stale)
            .try_fold(0_u32, |total, account| {
                let unread_count = account.unread_count?;
                has_current_count = true;
                total.checked_add(unread_count)
            })?;
        has_current_count.then_some(total)
    }
}

#[derive(Clone, Debug)]
pub struct EmailActivityCache {
    pub client_id: String,
    pub google_client_id: String,
    pub credential_revision: u32,
    pub refresh_minutes: u32,
    pub snapshot: Option<EmailActivitySnapshot>,
    pub state: EmailActivityState,
    pub loading: bool,
    last_success: Option<Instant>,
    retry_at: Option<Instant>,
    failures: u8,
    generation: u64,
}

impl Default for EmailActivityCache {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            google_client_id: String::new(),
            credential_revision: 0,
            refresh_minutes: 5,
            snapshot: None,
            state: EmailActivityState::Idle,
            loading: false,
            last_success: None,
            retry_at: None,
            failures: 0,
            generation: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct EmailCredentialVault {
    client_id: String,
    accounts: Vec<EmailAccountCredential>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct EmailAccountCredential {
    id: String,
    address: String,
    access_token: String,
    refresh_token: String,
    expires_at_unix: u64,
}

/// Gmail credentials live in their own DPAPI secret. Only the refresh token is
/// stored; access tokens are held in a process-wide memory cache, so no
/// short-lived token idles in the vault. `address` may be empty until the first
/// successful profile fetch backfills it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct GmailCredentialVault {
    accounts: Vec<GmailAccountCredential>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct GmailAccountCredential {
    #[serde(default)]
    address: String,
    refresh_token: String,
    client_id: String,
}

/// Process-wide cache of minted Gmail access tokens, keyed by client id and refresh
/// token. The vault deliberately stores only the refresh token; keeping the
/// short-lived access token in memory avoids one token POST per poll without putting
/// it on disk. Entries within a minute of expiry are re-minted, like the Outlook path.
#[derive(Default)]
struct GmailTokenCache {
    entries: Mutex<HashMap<(String, String), CachedGmailToken>>,
}

struct CachedGmailToken {
    access_token: String,
    expires_at_unix: u64,
}

impl GmailTokenCache {
    fn access_token(
        &self,
        client_id: &str,
        refresh_token: &str,
        now_unix: u64,
        refresh: impl FnOnce(
            &str,
            &str,
        ) -> Result<
            opentaskbar_platform::google_auth::GoogleTokens,
            opentaskbar_platform::google_auth::GoogleAuthError,
        >,
    ) -> Result<
        opentaskbar_platform::google_auth::GoogleTokens,
        opentaskbar_platform::google_auth::GoogleAuthError,
    > {
        let key = (client_id.to_owned(), refresh_token.to_owned());
        if let Some(token) = self.cached(&key, now_unix) {
            return Ok(token);
        }
        let tokens = refresh(client_id, refresh_token)?;
        if tokens.expires_at_unix > now_unix.saturating_add(60)
            && let Ok(mut entries) = self.entries.lock()
        {
            entries.retain(|_, entry| entry.expires_at_unix > now_unix);
            entries.insert(
                (client_id.to_owned(), tokens.refresh_token.clone()),
                CachedGmailToken {
                    access_token: tokens.access_token.clone(),
                    expires_at_unix: tokens.expires_at_unix,
                },
            );
        }
        Ok(tokens)
    }

    fn cached(
        &self,
        key: &(String, String),
        now_unix: u64,
    ) -> Option<opentaskbar_platform::google_auth::GoogleTokens> {
        let entries = self.entries.lock().ok()?;
        let entry = entries.get(key)?;
        if entry.expires_at_unix <= now_unix.saturating_add(60) {
            return None;
        }
        let access_token = entry.access_token.clone();
        let expires_at_unix = entry.expires_at_unix;
        drop(entries);
        Some(opentaskbar_platform::google_auth::GoogleTokens {
            access_token,
            refresh_token: key.1.clone(),
            expires_at_unix,
        })
    }

    fn invalidate(&self, client_id: &str, refresh_token: &str) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(&(client_id.to_owned(), refresh_token.to_owned()));
        }
    }
}

fn gmail_token_cache() -> &'static GmailTokenCache {
    static CACHE: OnceLock<GmailTokenCache> = OnceLock::new();
    CACHE.get_or_init(GmailTokenCache::default)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmailConnectedAccount {
    pub id: String,
    pub address: String,
    pub provider: EmailProvider,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmailFetchError {
    ClientIdChanged,
    NotConnected,
    Failed,
}

struct EmailRefreshRequest<'a> {
    client_id: &'a str,
    google_client_id: &'a str,
    credential_revision: u32,
    refresh_minutes: u32,
    force: bool,
}

/// Starts one bounded provider refresh on a named worker; rendering never performs network I/O.
pub fn refresh_email_activity(
    cache: &Arc<Mutex<EmailActivityCache>>,
    client_id: &str,
    google_client_id: &str,
    credential_revision: u32,
    refresh_minutes: u32,
    force: bool,
) {
    refresh_email_activity_with(
        cache,
        EmailRefreshRequest {
            client_id,
            google_client_id,
            credential_revision,
            refresh_minutes,
            force,
        },
        fetch_email_snapshot,
        spawn_named,
    );
}

fn refresh_email_activity_with<F, S>(
    cache: &Arc<Mutex<EmailActivityCache>>,
    request: EmailRefreshRequest<'_>,
    fetch: F,
    spawn: S,
) where
    F: FnOnce(
            String,
            String,
            Option<EmailActivitySnapshot>,
        ) -> Result<EmailActivitySnapshot, EmailFetchError>
        + Send
        + 'static,
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let client_id = opentaskbar_core::settings::normalized_microsoft_client_id(request.client_id)
        .unwrap_or_default();
    let google_client_id =
        opentaskbar_core::settings::normalized_google_client_id(request.google_client_id)
            .unwrap_or_default();
    // With neither provider id configured there is nothing to poll — unless a
    // Gmail vault exists, in which case its per-account client ids still apply
    // (an Outlook-only user keeps the exact previous ClientIdMissing state).
    if client_id.is_empty() && google_client_id.is_empty() && !gmail_credentials_present() {
        if let Ok(mut guard) = cache.lock() {
            clear_email_activity_cache(&mut guard);
            guard.state = EmailActivityState::ClientIdMissing;
        }
        return;
    }
    let now = Instant::now();
    let (generation, previous_snapshot) = {
        let Ok(mut guard) = cache.lock() else {
            return;
        };
        let refresh_minutes = request.refresh_minutes.clamp(5, 60);
        if guard.client_id != client_id
            || guard.google_client_id != google_client_id
            || guard.credential_revision != request.credential_revision
            || guard.refresh_minutes != refresh_minutes
        {
            clear_email_activity_cache(&mut guard);
            guard.client_id.clone_from(&client_id);
            guard.google_client_id.clone_from(&google_client_id);
            guard.credential_revision = request.credential_revision;
            guard.refresh_minutes = refresh_minutes;
        }
        let retry_due = guard.retry_at.is_some_and(|retry_at| now >= retry_at);
        let retry_blocked = guard.retry_at.is_some_and(|retry_at| now < retry_at);
        let refresh_due = guard.retry_at.is_none()
            && guard.last_success.is_none_or(|last| {
                now.duration_since(last) >= Duration::from_secs(u64::from(refresh_minutes) * 60)
            });
        if guard.loading || retry_blocked || (!request.force && !retry_due && !refresh_due) {
            return;
        }
        guard.loading = true;
        if guard.snapshot.is_none() {
            guard.state = EmailActivityState::Loading;
        }
        (guard.generation, guard.snapshot.clone())
    };

    let worker_cache = Arc::clone(cache);
    let work_client_id = client_id.clone();
    let work_google_client_id = google_client_id.clone();
    let work = Box::new(move || {
        let result = fetch(
            work_client_id.clone(),
            work_google_client_id.clone(),
            previous_snapshot,
        );
        complete_email_activity_refresh(
            &worker_cache,
            generation,
            &work_client_id,
            &work_google_client_id,
            result,
            Instant::now(),
        );
    });
    if spawn("opentaskbar-email-activity".to_owned(), work).is_err()
        && let Ok(mut guard) = cache.lock()
        && guard.generation == generation
    {
        guard.loading = false;
        guard.state = EmailActivityState::Failed;
        guard.retry_at = Some(now + Duration::from_mins(1));
        guard.failures = guard.failures.saturating_add(1);
    }
}

fn complete_email_activity_refresh(
    cache: &Arc<Mutex<EmailActivityCache>>,
    generation: u64,
    client_id: &str,
    google_client_id: &str,
    result: Result<EmailActivitySnapshot, EmailFetchError>,
    now: Instant,
) {
    let Ok(mut guard) = cache.lock() else {
        return;
    };
    if guard.generation != generation
        || guard.client_id != client_id
        || guard.google_client_id != google_client_id
    {
        return;
    }
    guard.loading = false;
    match result {
        Ok(snapshot) => {
            guard.state = aggregate_email_state(&snapshot);
            guard.snapshot = Some(snapshot);
            guard.last_success = Some(now);
            guard.retry_at = if guard.state == EmailActivityState::Available {
                None
            } else {
                Some(now + email_retry_delay(guard.state, guard.failures))
            };
            if guard.state == EmailActivityState::Available {
                guard.failures = 0;
            } else {
                guard.failures = guard.failures.saturating_add(1);
            }
        }
        Err(error) => {
            guard.state = match error {
                EmailFetchError::ClientIdChanged => EmailActivityState::ClientIdChanged,
                EmailFetchError::NotConnected => EmailActivityState::NotConnected,
                EmailFetchError::Failed => EmailActivityState::Failed,
            };
            guard.failures = guard.failures.saturating_add(1);
            guard.retry_at = Some(now + email_retry_delay(guard.state, guard.failures));
        }
    }
}

fn email_retry_delay(state: EmailActivityState, failures: u8) -> Duration {
    if matches!(
        state,
        EmailActivityState::ClientIdChanged
            | EmailActivityState::NotConnected
            | EmailActivityState::AuthenticationRequired
            | EmailActivityState::PermissionDenied
            | EmailActivityState::RateLimited
    ) {
        return Duration::from_mins(15);
    }
    Duration::from_secs(
        30_u64
            .saturating_mul(2_u64.pow(u32::from(failures.min(5))))
            .min(900),
    )
}

fn aggregate_email_state(snapshot: &EmailActivitySnapshot) -> EmailActivityState {
    let successful = snapshot
        .accounts
        .iter()
        .filter(|account| account.state == EmailAccountState::Available)
        .count();
    if successful == snapshot.accounts.len() {
        return EmailActivityState::Available;
    }
    if successful > 0 {
        return EmailActivityState::Partial;
    }
    if snapshot
        .accounts
        .iter()
        .any(|account| account.state == EmailAccountState::AuthenticationRequired)
    {
        EmailActivityState::AuthenticationRequired
    } else if snapshot
        .accounts
        .iter()
        .any(|account| account.state == EmailAccountState::PermissionDenied)
    {
        EmailActivityState::PermissionDenied
    } else if snapshot
        .accounts
        .iter()
        .any(|account| account.state == EmailAccountState::RateLimited)
    {
        EmailActivityState::RateLimited
    } else {
        EmailActivityState::Failed
    }
}

pub fn clear_email_activity_cache(cache: &mut EmailActivityCache) {
    cache.generation = cache.generation.wrapping_add(1);
    cache.snapshot = None;
    cache.state = EmailActivityState::Idle;
    cache.loading = false;
    cache.last_success = None;
    cache.retry_at = None;
    cache.failures = 0;
}

/// Connects an account in the system browser, then stores only OAuth credentials and the
/// account label in a single DPAPI-encrypted user secret.
pub fn connect_outlook_account(
    client_id: &str,
) -> Result<EmailConnectedAccount, EmailActivityState> {
    let client_id = opentaskbar_core::settings::normalized_microsoft_client_id(client_id)
        .ok_or(EmailActivityState::ClientIdMissing)?;
    let mut vault = match read_email_vault()? {
        Some(vault) if vault.client_id == client_id => vault,
        Some(_) => return Err(EmailActivityState::ClientIdChanged),
        None => EmailCredentialVault {
            client_id: client_id.clone(),
            accounts: Vec::new(),
        },
    };
    let tokens = opentaskbar_platform::outlook_auth::authorize(&client_id)
        .map_err(map_outlook_auth_error)?;
    let profile = request_graph_json(
        "/v1.0/me?$select=id,mail,userPrincipalName",
        &tokens.access_token,
    )
    .map_err(map_connect_graph_error)?;
    let (id, address) = parse_email_profile(&profile).ok_or(EmailActivityState::Failed)?;
    let credential = EmailAccountCredential {
        id: id.clone(),
        address: address.clone(),
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        expires_at_unix: tokens.expires_at_unix,
    };
    if let Some(existing) = vault.accounts.iter_mut().find(|account| account.id == id) {
        *existing = credential;
    } else {
        if vault.accounts.len() >= MAX_EMAIL_ACCOUNTS {
            return Err(EmailActivityState::Failed);
        }
        vault.accounts.push(credential);
    }
    write_email_vault(&vault).map_err(|()| EmailActivityState::Failed)?;
    Ok(EmailConnectedAccount {
        id,
        address,
        provider: EmailProvider::Outlook,
    })
}

pub fn outlook_connected_accounts(
    client_id: &str,
) -> Result<Vec<EmailConnectedAccount>, EmailActivityState> {
    let client_id = opentaskbar_core::settings::normalized_microsoft_client_id(client_id)
        .ok_or(EmailActivityState::ClientIdMissing)?;
    let Some(vault) = read_email_vault()? else {
        return Ok(Vec::new());
    };
    if vault.client_id != client_id {
        return Err(EmailActivityState::ClientIdChanged);
    }
    Ok(vault
        .accounts
        .into_iter()
        .map(|account| EmailConnectedAccount {
            id: account.id,
            address: account.address,
            provider: EmailProvider::Outlook,
        })
        .collect())
}

pub fn outlook_credentials_present() -> bool {
    has_dpapi_secret(OUTLOOK_CREDENTIALS_SECRET)
}

pub fn gmail_credentials_present() -> bool {
    has_dpapi_secret(GMAIL_CREDENTIALS_SECRET)
}

pub fn disconnect_outlook_accounts() -> bool {
    clear_dpapi_secret(OUTLOOK_CREDENTIALS_SECRET)
}

pub fn disconnect_gmail_accounts() -> bool {
    clear_dpapi_secret(GMAIL_CREDENTIALS_SECRET)
}

/// Connects a Gmail account in the system browser (Google OAuth, metadata scope
/// only), then stores its refresh token in the Gmail DPAPI vault. The account
/// label comes from the Gmail profile endpoint; a profile failure falls back to
/// an empty label that the first poll backfills.
pub fn connect_gmail_account(client_id: &str) -> Result<EmailConnectedAccount, EmailActivityState> {
    let client_id = opentaskbar_core::settings::normalized_google_client_id(client_id)
        .ok_or(EmailActivityState::ClientIdMissing)?;
    let mut vault = read_gmail_vault()?.unwrap_or(GmailCredentialVault {
        accounts: Vec::new(),
    });
    let tokens =
        opentaskbar_platform::google_auth::authorize(&client_id).map_err(map_google_auth_error)?;
    let address = request_gmail_json("/gmail/v1/users/me/profile", &tokens.access_token)
        .ok()
        .and_then(|profile| parse_gmail_profile(&profile))
        .unwrap_or_default();
    let credential = GmailAccountCredential {
        address: address.clone(),
        refresh_token: tokens.refresh_token,
        client_id: client_id.clone(),
    };
    // Reconnecting replaces the credential for the same address/client pair.
    if let Some(existing) = vault.accounts.iter_mut().find(|account| {
        account.client_id == credential.client_id
            && !credential.address.is_empty()
            && account.address.eq_ignore_ascii_case(&credential.address)
    }) {
        *existing = credential;
    } else {
        if vault.accounts.len() >= MAX_EMAIL_ACCOUNTS {
            return Err(EmailActivityState::Failed);
        }
        vault.accounts.push(credential);
    }
    write_gmail_vault(&vault).map_err(|()| EmailActivityState::Failed)?;
    Ok(EmailConnectedAccount {
        id: address.clone(),
        provider: EmailProvider::Gmail,
        address,
    })
}

pub fn gmail_connected_accounts(
    client_id: &str,
) -> Result<Vec<EmailConnectedAccount>, EmailActivityState> {
    let client_id = opentaskbar_core::settings::normalized_google_client_id(client_id)
        .ok_or(EmailActivityState::ClientIdMissing)?;
    let Some(vault) = read_gmail_vault()? else {
        return Ok(Vec::new());
    };
    if !vault.accounts.is_empty()
        && !vault
            .accounts
            .iter()
            .any(|account| account.client_id == client_id)
    {
        return Err(EmailActivityState::ClientIdChanged);
    }
    Ok(vault
        .accounts
        .into_iter()
        .filter(|account| account.client_id == client_id)
        .map(|account| EmailConnectedAccount {
            id: account.address.clone(),
            address: account.address,
            provider: EmailProvider::Gmail,
        })
        .collect())
}

/// All connected accounts in display order: Outlook accounts first, then Gmail
/// (the order snapshots/pages use). A vault stored under a different client id
/// than the configured one reports `ClientIdChanged`, as before.
pub fn connected_email_accounts(
    client_id: &str,
    google_client_id: &str,
) -> Result<Vec<EmailConnectedAccount>, EmailActivityState> {
    let mut accounts = Vec::new();
    if !client_id.trim().is_empty() {
        accounts.extend(outlook_connected_accounts(client_id)?);
    } else if outlook_credentials_present() {
        return Err(EmailActivityState::ClientIdMissing);
    }
    if !google_client_id.trim().is_empty() {
        accounts.extend(gmail_connected_accounts(google_client_id)?);
    } else if gmail_credentials_present() {
        match read_gmail_vault()? {
            Some(vault) if !vault.accounts.is_empty() => {
                return Err(EmailActivityState::ClientIdChanged);
            }
            _ => {}
        }
    }
    Ok(accounts)
}

/// Disconnects the account at a combined display index (Outlook accounts first,
/// then Gmail — the snapshot order behind `email:<idx>` pages). Returns false
/// when no account exists at that index. Used by dock edit-mode removal so
/// dropping one per-account chip never disables the whole Email widget.
pub fn disconnect_email_account_at_index(
    index: usize,
    client_id: &str,
    google_client_id: &str,
) -> bool {
    let outlook_count = read_email_vault()
        .ok()
        .flatten()
        .filter(|vault| {
            opentaskbar_core::settings::normalized_microsoft_client_id(&vault.client_id)
                .is_some_and(|id| id == client_id.trim())
        })
        .map_or(0, |vault| vault.accounts.len());
    if index < outlook_count {
        let Ok(Some(mut vault)) = read_email_vault() else {
            return false;
        };
        if index >= vault.accounts.len() {
            return false;
        }
        vault.accounts.remove(index);
        return if vault.accounts.is_empty() {
            clear_dpapi_secret(OUTLOOK_CREDENTIALS_SECRET)
        } else {
            write_email_vault(&vault).is_ok()
        };
    }
    let gmail_index = index - outlook_count;
    let Ok(Some(mut vault)) = read_gmail_vault() else {
        return false;
    };
    let matching: Vec<usize> = vault
        .accounts
        .iter()
        .enumerate()
        .filter(|(_, account)| account.client_id == google_client_id.trim())
        .map(|(position, _)| position)
        .collect();
    let Some(&position) = matching.get(gmail_index) else {
        return false;
    };
    vault.accounts.remove(position);
    if vault.accounts.is_empty() {
        clear_dpapi_secret(GMAIL_CREDENTIALS_SECRET)
    } else {
        write_gmail_vault(&vault).is_ok()
    }
}

fn fetch_email_snapshot(
    client_id: String,
    google_client_id: String,
    previous: Option<EmailActivitySnapshot>,
) -> Result<EmailActivitySnapshot, EmailFetchError> {
    let now_unix = unix_now_secs();
    let mut accounts: Vec<EmailAccountSnapshot> = Vec::new();
    let mut client_changed = false;
    let gmail_vault_peek = read_gmail_vault().map_err(|_| EmailFetchError::Failed)?;
    let has_gmail_accounts = gmail_vault_peek
        .as_ref()
        .is_some_and(|vault| !vault.accounts.is_empty());
    // Outlook accounts first (unchanged behaviour when no Gmail is connected).
    if let Some(mut vault) = read_email_vault().map_err(|_| EmailFetchError::Failed)? {
        if vault.client_id != client_id {
            if !has_gmail_accounts {
                return Err(EmailFetchError::ClientIdChanged);
            }
            client_changed = true;
            for credential in &vault.accounts {
                let previous_count = previous_count_for(previous.as_ref(), &credential.address);
                accounts.push(EmailAccountSnapshot {
                    address: credential.address.clone(),
                    provider: EmailProvider::Outlook,
                    unread_count: previous_count,
                    state: EmailAccountState::AuthenticationRequired,
                    stale: previous_count.is_some(),
                });
            }
        } else if !vault.accounts.is_empty() && vault.accounts.len() <= MAX_EMAIL_ACCOUNTS {
            let outlook_start = accounts.len();
            let mut credentials_changed = false;
            for credential in &mut vault.accounts {
                let previous_count = previous
                    .as_ref()
                    .and_then(|snapshot| {
                        snapshot
                            .accounts
                            .iter()
                            .find(|account| account.address == credential.address)
                    })
                    .and_then(|account| account.unread_count);
                match fetch_account_unread(&client_id, credential, now_unix) {
                    Ok((count, refreshed)) => {
                        credentials_changed |= refreshed;
                        accounts.push(EmailAccountSnapshot {
                            address: credential.address.clone(),
                            provider: EmailProvider::Outlook,
                            unread_count: Some(count),
                            state: EmailAccountState::Available,
                            stale: false,
                        });
                    }
                    Err(error) => accounts.push(EmailAccountSnapshot {
                        address: credential.address.clone(),
                        provider: EmailProvider::Outlook,
                        unread_count: previous_count,
                        state: error,
                        stale: previous_count.is_some(),
                    }),
                }
            }
            if credentials_changed && write_email_vault(&vault).is_err() {
                for account in &mut accounts[outlook_start..] {
                    if account.state == EmailAccountState::Available {
                        account.state = EmailAccountState::Failed;
                        account.stale = true;
                        account.unread_count = None;
                    }
                }
            }
        }
    }
    // Gmail accounts follow Outlook in display order.
    if let Some(mut vault) = gmail_vault_peek {
        let mut gmail_changed = false;
        for credential in &mut vault.accounts {
            if google_client_id.is_empty() || credential.client_id != google_client_id {
                client_changed = true;
                let previous_count = previous_count_for(previous.as_ref(), &credential.address);
                accounts.push(EmailAccountSnapshot {
                    address: credential.address.clone(),
                    provider: EmailProvider::Gmail,
                    unread_count: previous_count,
                    state: EmailAccountState::AuthenticationRequired,
                    stale: previous_count.is_some(),
                });
                continue;
            }
            match fetch_gmail_account_unread(credential) {
                Ok((count, changed)) => {
                    gmail_changed |= changed;
                    accounts.push(EmailAccountSnapshot {
                        address: credential.address.clone(),
                        provider: EmailProvider::Gmail,
                        unread_count: Some(count),
                        state: EmailAccountState::Available,
                        stale: false,
                    });
                }
                Err(error) => {
                    let previous_count = previous_count_for(previous.as_ref(), &credential.address);
                    accounts.push(EmailAccountSnapshot {
                        address: credential.address.clone(),
                        provider: EmailProvider::Gmail,
                        unread_count: previous_count,
                        state: error,
                        stale: previous_count.is_some(),
                    });
                }
            }
        }
        if gmail_changed && write_gmail_vault(&vault).is_err() {
            for account in &mut accounts {
                if account.provider == EmailProvider::Gmail
                    && account.state == EmailAccountState::Available
                {
                    account.state = EmailAccountState::Failed;
                    account.stale = true;
                    account.unread_count = None;
                }
            }
        }
    }
    if accounts.is_empty() {
        return Err(if client_changed {
            EmailFetchError::ClientIdChanged
        } else {
            EmailFetchError::NotConnected
        });
    }
    Ok(EmailActivitySnapshot {
        accounts,
        retrieved_at_unix: now_unix,
    })
}

fn previous_count_for(previous: Option<&EmailActivitySnapshot>, address: &str) -> Option<u32> {
    previous
        .and_then(|snapshot| {
            snapshot
                .accounts
                .iter()
                .find(|account| account.address == address)
        })
        .and_then(|account| account.unread_count)
}

fn fetch_gmail_account_unread(
    credential: &mut GmailAccountCredential,
) -> Result<(u32, bool), EmailAccountState> {
    let now_unix = unix_now_secs();
    let mut changed = false;
    let mut access_token = gmail_access_token(credential, now_unix, &mut changed)?;
    let value = match request_gmail_json("/gmail/v1/users/me/labels/INBOX", &access_token) {
        Ok(value) => value,
        // A cached token can be revoked or expire early; drop it and mint once more.
        Err(EmailAccountState::AuthenticationRequired) => {
            gmail_token_cache().invalidate(&credential.client_id, &credential.refresh_token);
            access_token = gmail_access_token(credential, now_unix, &mut changed)?;
            request_gmail_json("/gmail/v1/users/me/labels/INBOX", &access_token)?
        }
        Err(error) => return Err(error),
    };
    let count = parse_gmail_unread_count(&value).ok_or(EmailAccountState::Failed)?;
    if credential.address.is_empty()
        && let Ok(profile) = request_gmail_json("/gmail/v1/users/me/profile", &access_token)
        && let Some(address) = parse_gmail_profile(&profile)
    {
        credential.address = address;
        changed = true;
    }
    Ok((count, changed))
}

fn gmail_access_token(
    credential: &mut GmailAccountCredential,
    now_unix: u64,
    changed: &mut bool,
) -> Result<String, EmailAccountState> {
    let tokens = gmail_token_cache()
        .access_token(
            &credential.client_id,
            &credential.refresh_token,
            now_unix,
            opentaskbar_platform::google_auth::refresh,
        )
        .map_err(|error| match error {
            opentaskbar_platform::google_auth::GoogleAuthError::ProviderRejected
            | opentaskbar_platform::google_auth::GoogleAuthError::InvalidClientId => {
                EmailAccountState::AuthenticationRequired
            }
            _ => EmailAccountState::Failed,
        })?;
    if tokens.refresh_token != credential.refresh_token {
        credential.refresh_token.clone_from(&tokens.refresh_token);
        *changed = true;
    }
    Ok(tokens.access_token)
}

fn fetch_account_unread(
    client_id: &str,
    credential: &mut EmailAccountCredential,
    now_unix: u64,
) -> Result<(u32, bool), EmailAccountState> {
    let mut refreshed = false;
    if credential.expires_at_unix <= now_unix.saturating_add(60) {
        apply_refreshed_tokens(client_id, credential, now_unix)?;
        refreshed = true;
    }
    match request_graph_json(
        "/v1.0/me/mailFolders/inbox?$select=unreadItemCount",
        &credential.access_token,
    ) {
        Ok(value) => parse_unread_count(&value)
            .map(|count| (count, refreshed))
            .ok_or(EmailAccountState::Failed),
        Err(EmailGraphError::Unauthorized) => {
            apply_refreshed_tokens(client_id, credential, now_unix)?;
            let value = request_graph_json(
                "/v1.0/me/mailFolders/inbox?$select=unreadItemCount",
                &credential.access_token,
            )
            .map_err(map_graph_error)?;
            let count = parse_unread_count(&value).ok_or(EmailAccountState::Failed)?;
            Ok((count, true))
        }
        Err(error) => Err(map_graph_error(error)),
    }
}

fn apply_refreshed_tokens(
    client_id: &str,
    credential: &mut EmailAccountCredential,
    now_unix: u64,
) -> Result<(), EmailAccountState> {
    let tokens = opentaskbar_platform::outlook_auth::refresh(client_id, &credential.refresh_token)
        .map_err(|_| EmailAccountState::AuthenticationRequired)?;
    if tokens.expires_at_unix <= now_unix {
        return Err(EmailAccountState::AuthenticationRequired);
    }
    credential.access_token = tokens.access_token;
    credential.refresh_token = tokens.refresh_token;
    credential.expires_at_unix = tokens.expires_at_unix;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmailGraphError {
    Unauthorized,
    PermissionDenied,
    RateLimited,
    Failed,
}

fn request_graph_json(path: &str, token: &str) -> Result<Value, EmailGraphError> {
    request_bearer_json(GRAPH_HOST, path, token)
}

fn request_bearer_json(host: &str, path: &str, token: &str) -> Result<Value, EmailGraphError> {
    let authorization = format!("Bearer {token}");
    let (status, body) = super::http::winhttp_auth_get(
        host,
        path,
        &[
            ("Authorization", authorization.as_str()),
            ("Accept", "application/json"),
        ],
    )
    .ok_or(EmailGraphError::Failed)?;
    if body.len() > MAX_EMAIL_RESPONSE_BYTES {
        return Err(EmailGraphError::Failed);
    }
    match status {
        200..=299 => serde_json::from_str(&body).map_err(|_| EmailGraphError::Failed),
        401 => Err(EmailGraphError::Unauthorized),
        403 => Err(EmailGraphError::PermissionDenied),
        429 => Err(EmailGraphError::RateLimited),
        _ => Err(EmailGraphError::Failed),
    }
}

const MAX_EMAIL_RESPONSE_BYTES: usize = 1024 * 1024;

fn parse_email_profile(value: &Value) -> Option<(String, String)> {
    let id = value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty() && id.len() <= 128)?
        .to_owned();
    let address = value
        .get("mail")
        .and_then(Value::as_str)
        .filter(|mail| !mail.trim().is_empty())
        .or_else(|| value.get("userPrincipalName").and_then(Value::as_str))
        .filter(|address| !address.trim().is_empty() && address.len() <= 320)?
        .to_owned();
    Some((id, address))
}

fn parse_unread_count(value: &Value) -> Option<u32> {
    value
        .get("unreadItemCount")
        .and_then(Value::as_u64)
        .and_then(|count| u32::try_from(count).ok())
}

fn request_gmail_json(path: &str, token: &str) -> Result<Value, EmailAccountState> {
    request_bearer_json(GMAIL_HOST, path, token).map_err(map_graph_error)
}

fn parse_gmail_unread_count(value: &Value) -> Option<u32> {
    value
        .get("messagesUnread")
        .and_then(Value::as_u64)
        .and_then(|count| u32::try_from(count).ok())
}

fn parse_gmail_profile(value: &Value) -> Option<String> {
    value
        .get("emailAddress")
        .and_then(Value::as_str)
        .filter(|address| !address.trim().is_empty() && address.len() <= 320)
        .map(ToOwned::to_owned)
}

fn map_graph_error(error: EmailGraphError) -> EmailAccountState {
    match error {
        EmailGraphError::Unauthorized => EmailAccountState::AuthenticationRequired,
        EmailGraphError::PermissionDenied => EmailAccountState::PermissionDenied,
        EmailGraphError::RateLimited => EmailAccountState::RateLimited,
        EmailGraphError::Failed => EmailAccountState::Failed,
    }
}

fn map_connect_graph_error(error: EmailGraphError) -> EmailActivityState {
    match error {
        EmailGraphError::Unauthorized => EmailActivityState::AuthenticationRequired,
        EmailGraphError::PermissionDenied => EmailActivityState::PermissionDenied,
        EmailGraphError::RateLimited => EmailActivityState::RateLimited,
        EmailGraphError::Failed => EmailActivityState::Failed,
    }
}

fn map_outlook_auth_error(
    error: opentaskbar_platform::outlook_auth::OutlookAuthError,
) -> EmailActivityState {
    use opentaskbar_platform::outlook_auth::OutlookAuthError;
    match error {
        OutlookAuthError::InvalidClientId => EmailActivityState::ClientIdMissing,
        OutlookAuthError::ProviderRejected => EmailActivityState::AuthenticationRequired,
        OutlookAuthError::RandomUnavailable
        | OutlookAuthError::ListenerUnavailable
        | OutlookAuthError::CallbackTimeout
        | OutlookAuthError::CallbackInvalid
        | OutlookAuthError::RequestFailed
        | OutlookAuthError::InvalidTokenResponse => EmailActivityState::Failed,
    }
}

fn map_google_auth_error(
    error: opentaskbar_platform::google_auth::GoogleAuthError,
) -> EmailActivityState {
    use opentaskbar_platform::google_auth::GoogleAuthError;
    match error {
        GoogleAuthError::InvalidClientId => EmailActivityState::ClientIdMissing,
        GoogleAuthError::ProviderRejected => EmailActivityState::AuthenticationRequired,
        GoogleAuthError::RandomUnavailable
        | GoogleAuthError::ListenerUnavailable
        | GoogleAuthError::CallbackTimeout
        | GoogleAuthError::CallbackInvalid
        | GoogleAuthError::RequestFailed
        | GoogleAuthError::InvalidTokenResponse => EmailActivityState::Failed,
    }
}

fn read_email_vault() -> Result<Option<EmailCredentialVault>, EmailActivityState> {
    let Some(serialized) = read_dpapi_secret(OUTLOOK_CREDENTIALS_SECRET) else {
        return if has_dpapi_secret(OUTLOOK_CREDENTIALS_SECRET) {
            Err(EmailActivityState::Failed)
        } else {
            Ok(None)
        };
    };
    if serialized.len() > MAX_CREDENTIALS_BYTES {
        return Err(EmailActivityState::Failed);
    }
    let vault: EmailCredentialVault =
        serde_json::from_str(&serialized).map_err(|_| EmailActivityState::Failed)?;
    if opentaskbar_core::settings::normalized_microsoft_client_id(&vault.client_id).as_deref()
        != Some(vault.client_id.as_str())
        || vault.accounts.len() > MAX_EMAIL_ACCOUNTS
        || vault.accounts.iter().any(|account| {
            account.id.is_empty()
                || account.id.len() > 128
                || account.address.is_empty()
                || account.address.len() > 320
                || account.access_token.len() > 16 * 1024
                || account.refresh_token.is_empty()
                || account.refresh_token.len() > 16 * 1024
        })
    {
        return Err(EmailActivityState::Failed);
    }
    Ok(Some(vault))
}

fn write_email_vault(vault: &EmailCredentialVault) -> Result<(), ()> {
    let serialized = serde_json::to_string(vault).map_err(|_| ())?;
    if serialized.len() > MAX_CREDENTIALS_BYTES
        || !save_dpapi_secret(OUTLOOK_CREDENTIALS_SECRET, &serialized)
    {
        return Err(());
    }
    Ok(())
}

fn read_gmail_vault() -> Result<Option<GmailCredentialVault>, EmailActivityState> {
    let Some(serialized) = read_dpapi_secret(GMAIL_CREDENTIALS_SECRET) else {
        return if has_dpapi_secret(GMAIL_CREDENTIALS_SECRET) {
            Err(EmailActivityState::Failed)
        } else {
            Ok(None)
        };
    };
    if serialized.len() > MAX_CREDENTIALS_BYTES {
        return Err(EmailActivityState::Failed);
    }
    let vault: GmailCredentialVault =
        serde_json::from_str(&serialized).map_err(|_| EmailActivityState::Failed)?;
    if vault.accounts.len() > MAX_EMAIL_ACCOUNTS
        || vault.accounts.iter().any(|account| {
            account.address.len() > 320
                || account.refresh_token.is_empty()
                || account.refresh_token.len() > 16 * 1024
                || opentaskbar_core::settings::normalized_google_client_id(&account.client_id)
                    .as_deref()
                    != Some(account.client_id.as_str())
        })
    {
        return Err(EmailActivityState::Failed);
    }
    Ok(Some(vault))
}

fn write_gmail_vault(vault: &GmailCredentialVault) -> Result<(), ()> {
    let serialized = serde_json::to_string(vault).map_err(|_| ())?;
    if serialized.len() > MAX_CREDENTIALS_BYTES
        || !save_dpapi_secret(GMAIL_CREDENTIALS_SECRET, &serialized)
    {
        return Err(());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_response_requires_a_valid_unread_count_and_keeps_zero() {
        assert_eq!(
            parse_unread_count(&serde_json::json!({ "unreadItemCount": 0 })),
            Some(0)
        );
        assert_eq!(
            parse_unread_count(&serde_json::json!({ "unreadItemCount": 14 })),
            Some(14)
        );
        assert_eq!(
            parse_unread_count(&serde_json::json!({ "unreadItemCount": -1 })),
            None
        );
        assert_eq!(parse_unread_count(&serde_json::json!({})), None);
    }

    #[test]
    fn inbox_url_keeps_the_account_and_its_microsoft_service() {
        for (address, expected) in [
            (
                "user@contoso.com",
                "https://outlook.office.com/mail/?login_hint=user%40contoso.com",
            ),
            (
                "User+x@Outlook.com",
                "https://outlook.live.com/mail/?login_hint=User%2Bx%40Outlook.com",
            ),
            (
                "user@gmail.com",
                "https://outlook.live.com/mail/?login_hint=user%40gmail.com",
            ),
            ("", "https://outlook.office.com/mail/"),
            ("not-an-address", "https://outlook.office.com/mail/"),
        ] {
            let url = email_inbox_url(address);
            assert_eq!(url, expected);
            assert!(!url.contains("/u/0/"));
        }
    }

    #[test]
    fn account_identity_uses_only_the_minimal_profile_fields() {
        let value = serde_json::json!({
            "id": "account-id",
            "mail": "user@example.com",
            "userPrincipalName": "user@tenant.example",
            "displayName": "Ignored display name"
        });
        assert_eq!(
            parse_email_profile(&value),
            Some(("account-id".to_owned(), "user@example.com".to_owned()))
        );
        let fallback =
            serde_json::json!({ "id": "account-id", "userPrincipalName": "user@tenant.example" });
        assert_eq!(
            parse_email_profile(&fallback),
            Some(("account-id".to_owned(), "user@tenant.example".to_owned()))
        );
    }

    #[test]
    fn gmail_label_and_profile_parsing_are_bounded() {
        assert_eq!(
            parse_gmail_unread_count(&serde_json::json!({ "messagesUnread": 0 })),
            Some(0)
        );
        assert_eq!(
            parse_gmail_unread_count(&serde_json::json!({ "messagesUnread": 7 })),
            Some(7)
        );
        assert_eq!(
            parse_gmail_unread_count(&serde_json::json!({ "messagesTotal": 7 })),
            None
        );
        assert_eq!(
            parse_gmail_profile(&serde_json::json!({ "emailAddress": "user@gmail.com" })),
            Some("user@gmail.com".to_owned())
        );
        assert_eq!(parse_gmail_profile(&serde_json::json!({})), None);
    }

    #[test]
    fn gmail_vault_round_trips_and_reads_legacy_without_address() {
        let vault = GmailCredentialVault {
            accounts: vec![GmailAccountCredential {
                address: "user@gmail.com".to_owned(),
                refresh_token: "refresh".to_owned(),
                client_id: "123-abc.apps.googleusercontent.com".to_owned(),
            }],
        };
        let serialized = serde_json::to_string(&vault).expect("serialize gmail vault");
        let parsed: GmailCredentialVault =
            serde_json::from_str(&serialized).expect("round-trip gmail vault");
        assert_eq!(parsed.accounts.len(), 1);
        assert_eq!(parsed.accounts[0].address, "user@gmail.com");
        assert_eq!(parsed.accounts[0].refresh_token, "refresh");
        // Back-compat: a credential written before addresses were backfilled
        // (no `address` field) still loads, with an empty label.
        let legacy: GmailCredentialVault = serde_json::from_str(
            r#"{"accounts":[{"refresh_token":"r","client_id":"123-abc.apps.googleusercontent.com"}]}"#,
        )
        .expect("legacy gmail vault loads");
        assert_eq!(legacy.accounts[0].address, "");
    }

    #[test]
    fn aggregate_state_distinguishes_full_partial_and_permission_failures() {
        let account = |state| EmailAccountSnapshot {
            address: "account@example.com".to_owned(),
            provider: EmailProvider::Outlook,
            unread_count: Some(0),
            state,
            stale: false,
        };
        let snapshot = |accounts| EmailActivitySnapshot {
            accounts,
            retrieved_at_unix: 0,
        };
        assert_eq!(
            aggregate_email_state(&snapshot(vec![account(EmailAccountState::Available)])),
            EmailActivityState::Available
        );
        assert_eq!(
            aggregate_email_state(&snapshot(vec![
                account(EmailAccountState::Available),
                account(EmailAccountState::PermissionDenied)
            ])),
            EmailActivityState::Partial
        );
        assert_eq!(
            aggregate_email_state(&snapshot(vec![account(
                EmailAccountState::PermissionDenied
            )])),
            EmailActivityState::PermissionDenied
        );
    }

    #[test]
    fn total_unread_is_checked_and_preserves_valid_zero() {
        let snapshot = EmailActivitySnapshot {
            accounts: vec![
                EmailAccountSnapshot {
                    address: "one@example.com".to_owned(),
                    provider: EmailProvider::Outlook,
                    unread_count: Some(0),
                    state: EmailAccountState::Available,
                    stale: false,
                },
                EmailAccountSnapshot {
                    address: "two@example.com".to_owned(),
                    provider: EmailProvider::Outlook,
                    unread_count: Some(4),
                    state: EmailAccountState::Available,
                    stale: false,
                },
            ],
            retrieved_at_unix: 0,
        };
        assert_eq!(snapshot.total_unread(), Some(4));

        let stale_only = EmailActivitySnapshot {
            accounts: vec![EmailAccountSnapshot {
                address: "old@example.com".to_owned(),
                provider: EmailProvider::Outlook,
                unread_count: Some(8),
                state: EmailAccountState::AuthenticationRequired,
                stale: true,
            }],
            retrieved_at_unix: 0,
        };
        assert_eq!(stale_only.total_unread(), None);

        let mixed = EmailActivitySnapshot {
            accounts: vec![
                EmailAccountSnapshot {
                    address: "current@example.com".to_owned(),
                    provider: EmailProvider::Outlook,
                    unread_count: Some(2),
                    state: EmailAccountState::Available,
                    stale: false,
                },
                EmailAccountSnapshot {
                    address: "old@example.com".to_owned(),
                    provider: EmailProvider::Outlook,
                    unread_count: Some(8),
                    state: EmailAccountState::AuthenticationRequired,
                    stale: true,
                },
            ],
            retrieved_at_unix: 0,
        };
        assert_eq!(mixed.total_unread(), Some(2));
    }

    #[test]
    fn gmail_access_tokens_are_reused_until_shortly_before_expiry() {
        let cache = GmailTokenCache::default();
        let mints = std::cell::Cell::new(0);
        let token_at = |now: u64, expires: u64| {
            cache
                .access_token("client", "refresh", now, |_, _| {
                    mints.set(mints.get() + 1);
                    let minted = mints.get();
                    Ok(opentaskbar_platform::google_auth::GoogleTokens {
                        access_token: format!("token-{minted}"),
                        refresh_token: "refresh".to_owned(),
                        expires_at_unix: expires,
                    })
                })
                .expect("token")
        };
        assert_eq!(token_at(1_000, 4_600).access_token, "token-1");
        // Still fresh: no second token POST.
        assert_eq!(token_at(4_000, 9_999).access_token, "token-1");
        assert_eq!(mints.get(), 1);
        // Within the 60 s expiry margin: mint again.
        assert_eq!(token_at(4_541, 8_000).access_token, "token-2");
        assert_eq!(mints.get(), 2);
        // Invalidate drops the cached token.
        cache.invalidate("client", "refresh");
        assert_eq!(token_at(5_000, 8_000).access_token, "token-3");
        assert_eq!(mints.get(), 3);
    }

    #[test]
    fn gmail_token_cache_follows_a_rotated_refresh_token() {
        let cache = GmailTokenCache::default();
        let tokens = cache
            .access_token("client", "old-refresh", 1_000, |_, _| {
                Ok(opentaskbar_platform::google_auth::GoogleTokens {
                    access_token: "access".to_owned(),
                    refresh_token: "new-refresh".to_owned(),
                    expires_at_unix: 4_600,
                })
            })
            .expect("mint");
        assert_eq!(tokens.refresh_token, "new-refresh");
        assert!(
            cache
                .cached(&("client".to_owned(), "new-refresh".to_owned()), 1_100)
                .is_some()
        );
        assert!(
            cache
                .cached(&("client".to_owned(), "old-refresh".to_owned()), 1_100)
                .is_none()
        );
    }

    #[test]
    fn failed_gmail_refresh_is_not_cached() {
        let cache = GmailTokenCache::default();
        let error = cache
            .access_token("client", "refresh", 1_000, |_, _| {
                Err(opentaskbar_platform::google_auth::GoogleAuthError::ProviderRejected)
            })
            .err();
        assert_eq!(
            error,
            Some(opentaskbar_platform::google_auth::GoogleAuthError::ProviderRejected)
        );
        assert!(
            cache
                .cached(&("client".to_owned(), "refresh".to_owned()), 1_000)
                .is_none()
        );
    }
}
