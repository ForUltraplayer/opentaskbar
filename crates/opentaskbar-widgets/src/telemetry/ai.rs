#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::expect_used)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]
use crate::telemetry::*;

pub struct AiProviderMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub short: &'static str,
    pub dashboard_url: &'static str,
    pub signin_hint: &'static str,
}

pub const AI_PROVIDERS: &[AiProviderMeta] = &[
    AiProviderMeta {
        id: "aiusage_claude",
        name: "Claude Code",
        short: "Claude",
        dashboard_url: "https://claude.ai/settings/usage",
        signin_hint: "claude auth login",
    },
    AiProviderMeta {
        id: "aiusage_codex",
        name: "Codex",
        short: "Codex",
        dashboard_url: "https://chatgpt.com/codex/settings/usage",
        signin_hint: "codex login",
    },
    AiProviderMeta {
        id: "aiusage_opencode",
        name: "OpenCode Go",
        short: "OpenCode",
        dashboard_url: "https://opencode.ai/go",
        signin_hint: "opencode auth login",
    },
    AiProviderMeta {
        id: "aiusage_copilot",
        name: "GitHub Copilot",
        short: "Copilot",
        dashboard_url: "https://github.com/settings/copilot",
        signin_hint: "gh auth login",
    },
    AiProviderMeta {
        id: "aiusage_deepseek",
        name: "DeepSeek",
        short: "DeepSeek",
        dashboard_url: "https://platform.deepseek.com/usage",
        signin_hint: "DEEPSEEK_API_KEY",
    },
    AiProviderMeta {
        id: "aiusage_ollama",
        name: "Ollama",
        short: "Ollama",
        dashboard_url: "https://ollama.com/settings",
        signin_hint: "OLLAMA_API_KEY",
    },
    AiProviderMeta {
        id: "aiusage_kimi",
        name: "Kimi",
        short: "Kimi",
        dashboard_url: "https://platform.moonshot.ai/console/account",
        signin_hint: "MOONSHOT_API_KEY",
    },
    AiProviderMeta {
        id: "aiusage_openrouter",
        name: "OpenRouter",
        short: "OpenRouter",
        dashboard_url: "https://openrouter.ai/settings/credits",
        signin_hint: "OPENROUTER_API_KEY",
    },
    AiProviderMeta {
        id: "aiusage_cursor",
        name: "Cursor",
        short: "Cursor",
        dashboard_url: "https://cursor.com/dashboard?tab=usage",
        signin_hint: "Sign in to Cursor",
    },
];

pub fn ai_provider_meta(id: &str) -> Option<&'static AiProviderMeta> {
    AI_PROVIDERS.iter().find(|p| p.id.eq_ignore_ascii_case(id))
}

/// Providers that read an existing local CLI/OAuth sign-in, local credential
/// files, the GitHub CLI (`gh auth token` / hosts file), Cursor session
/// storage, or the related environment variables, instead of only a key
/// saved inside OpenTaskbar. Reading those local credentials requires the
/// user's explicit consent (see [`ai_local_consent_granted`]); a manually
/// pasted DPAPI key never does. API-key-only providers (DeepSeek, Kimi,
/// Ollama, OpenRouter) read no local credential files and are not listed.
pub const AI_LOCAL_CREDENTIAL_PROVIDERS: &[&str] = &[
    "aiusage_claude",
    "aiusage_codex",
    "aiusage_opencode",
    "aiusage_copilot",
    "aiusage_cursor",
];

/// Settings `extra` key holding the per-provider local-credential consent
/// record, e.g. `{"aiusage_claude": true}`.
pub const AI_LOCAL_CONSENT_SETTING: &str = "AiLocalCredentialConsent";

/// True when `provider_id` reads a local CLI/OAuth sign-in and therefore
/// needs the user's consent recorded before any local source is touched.
pub fn ai_requires_local_consent(provider_id: &str) -> bool {
    canonical_ai_provider_id(provider_id)
        .is_some_and(|canonical| AI_LOCAL_CREDENTIAL_PROVIDERS.contains(&canonical))
}

fn consent_value_grants(value: Option<&serde_json::Value>, canonical: &str) -> bool {
    value
        .and_then(serde_json::Value::as_object)
        .is_some_and(|map| {
            map.iter().any(|(key, granted)| {
                canonical_ai_provider_id(key) == Some(canonical)
                    && (granted.as_bool() == Some(true)
                        || granted
                            .as_str()
                            .is_some_and(|text| text.eq_ignore_ascii_case("true")))
            })
        })
}

/// Whether reading `provider_id`'s local CLI sign-in is allowed by the
/// consent recorded in `settings`. Providers without a local credential
/// source never need consent and always return `true`; unknown providers
/// return `false`.
pub fn ai_local_consent_granted(settings: &DockSettings, provider_id: &str) -> bool {
    let Some(canonical) = canonical_ai_provider_id(provider_id) else {
        return false;
    };
    if !AI_LOCAL_CREDENTIAL_PROVIDERS.contains(&canonical) {
        return true;
    }
    consent_value_grants(settings.extra.get(AI_LOCAL_CONSENT_SETTING), canonical)
}

/// Records the user's consent to read `provider_id`'s local CLI sign-in in
/// `settings`. Returns `false` for unknown providers (nothing recorded).
pub fn record_ai_local_consent(settings: &mut DockSettings, provider_id: &str) -> bool {
    let Some(canonical) = canonical_ai_provider_id(provider_id) else {
        return false;
    };
    let mut map = settings
        .extra
        .get(AI_LOCAL_CONSENT_SETTING)
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    map.insert(canonical.to_owned(), serde_json::Value::Bool(true));
    settings.extra.insert(
        AI_LOCAL_CONSENT_SETTING.to_owned(),
        serde_json::Value::Object(map),
    );
    true
}

/// Technical (unlocalized) description of the local sources the consent
/// dialog tells the user will be read for `provider_id`; empty when the
/// provider has no local credential source.
pub fn ai_local_credential_source_hint(provider_id: &str) -> &'static str {
    match canonical_ai_provider_id(provider_id) {
        Some("aiusage_claude") => {
            "~/.claude/.credentials.json and the ANTHROPIC_API_KEY environment variable"
        }
        Some("aiusage_codex") => "~/.codex/auth.json and the CODEX_API_KEY environment variable",
        Some("aiusage_opencode") => {
            "OPENCODE_AUTH_CONTENT, XDG_DATA_HOME/opencode/auth.json, ~/.opencode/auth.json, ~/.local/share/opencode/auth.json, %LOCALAPPDATA%\\opencode\\auth.json, and the OPENCODE_GO_API_KEY / OPENCODE_API_KEY / OPENCODE_ZEN_API_KEY environment variables"
        }
        Some("aiusage_copilot") => {
            "the GitHub Copilot app data, the GitHub CLI hosts file and `gh auth token`, and the GITHUB_TOKEN / GH_TOKEN environment variables"
        }
        Some("aiusage_cursor") => {
            "the Cursor session storage on this device and the CURSOR_API_KEY environment variable"
        }
        _ => "",
    }
}

/// (settings file mtime, settings file length, consented canonical provider ids).
type PersistedConsentSnapshot = (SystemTime, u64, std::collections::HashSet<String>);

fn persisted_ai_local_consent_cache() -> &'static Mutex<Option<PersistedConsentSnapshot>> {
    static CACHE: OnceLock<Mutex<Option<PersistedConsentSnapshot>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Canonical provider ids with consent recorded in the persisted settings
/// file. The runtime token readers have no settings handle (the dock's
/// pollers call them from worker threads), so they consult this snapshot;
/// it refreshes whenever the settings file's mtime/size changes, which is
/// exactly when a consent accepted in Settings has been saved. The file is
/// parsed minimally (no full settings load, no side effects) and oversized
/// files are treated as "no consent recorded".
fn persisted_ai_local_consent_providers() -> std::collections::HashSet<String> {
    let path = opentaskbar_core::paths::settings_path();
    let Ok(meta) = std::fs::metadata(&path) else {
        return std::collections::HashSet::new();
    };
    if meta.len() > 4 * 1024 * 1024 {
        return std::collections::HashSet::new();
    }
    let stamp = (meta.modified().unwrap_or(UNIX_EPOCH), meta.len());
    {
        let guard = persisted_ai_local_consent_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((at, len, providers)) = guard.as_ref()
            && (*at, *len) == stamp
        {
            return providers.clone();
        }
    }
    let providers: std::collections::HashSet<String> =
        read_bounded_utf8(&path, opentaskbar_core::settings::MAX_SETTINGS_FILE_BYTES)
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|root| root.get(AI_LOCAL_CONSENT_SETTING).cloned())
            .and_then(|value| value.as_object().cloned())
            .map(|map| {
                map.iter()
                    .filter_map(|(key, granted)| {
                        let granted = granted.as_bool() == Some(true)
                            || granted
                                .as_str()
                                .is_some_and(|text| text.eq_ignore_ascii_case("true"));
                        granted
                            .then(|| canonical_ai_provider_id(key))
                            .flatten()
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
    if let Ok(mut guard) = persisted_ai_local_consent_cache().lock() {
        *guard = Some((stamp.0, stamp.1, providers.clone()));
    }
    providers
}

fn persisted_ai_local_consent(provider_id: &str) -> bool {
    canonical_ai_provider_id(provider_id)
        .is_some_and(|canonical| persisted_ai_local_consent_providers().contains(canonical))
}

/// Whether local (non-DPAPI) credential sources may be read for
/// `provider_id` right now: always for providers without a local credential
/// source, otherwise only with persisted consent.
fn ai_local_reading_allowed(provider_id: &str) -> bool {
    !ai_requires_local_consent(provider_id) || persisted_ai_local_consent(provider_id)
}

#[derive(Clone, Debug, Default)]
pub struct AiWindowData {
    pub label: String,
    pub used: f32,
    pub reset_text: String,
    /// Reset moment (Unix ms) when the provider reports one, so the countdown
    /// can be re-rendered between fetches instead of freezing at fetch time.
    pub reset_unix_ms: Option<i64>,
}

/// Settings key: show a toast when a 5-hour quota window resets.
pub const AI_RESET_NOTIFY_SETTING: &str = "AiResetNotify";
/// Settings key: blink the AI usage chip after a 5-hour reset until it is clicked.
pub const AI_RESET_BLINK_SETTING: &str = "AiResetBlink";
/// Settings key: clicking the Claude usage chip opens the Claude desktop app
/// instead of the usage flyout.
pub const AI_CLAUDE_OPEN_APP_SETTING: &str = "AiClaudeOpenApp";

/// True when a click on chip `widget_id` opens the Claude desktop app.
pub fn chip_click_opens_claude(widget_id: &str, settings: &DockSettings) -> bool {
    canonical_ai_provider_id(widget_id) == Some("aiusage_claude")
        && provider_flag(settings, AI_CLAUDE_OPEN_APP_SETTING, "aiusage_claude")
}

/// Whether the Claude MSIX package is registered for the current user. An
/// in-place upgrade can leave the old per-user launcher behind, so prefer the
/// package that is actually installed.
fn claude_msix_installed() -> bool {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW,
    };
    const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let subkey = wide(PACKAGES);
    let mut key = std::ptr::null_mut();
    // SAFETY: `subkey` is NUL-terminated; `key` is a valid out pointer.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut key) } != 0 {
        return false;
    }
    let mut found = false;
    let mut index = 0u32;
    loop {
        let mut name = [0u16; 256];
        let mut name_len = name.len() as u32;
        // SAFETY: the name buffer and length are valid; optional out pointers are null.
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if status != 0 {
            break;
        }
        let name = String::from_utf16_lossy(&name[..name_len as usize]);
        if name
            .to_ascii_lowercase()
            .starts_with("claude_pzs8sxrjxfjjc_")
        {
            found = true;
            break;
        }
        index += 1;
    }
    // SAFETY: `key` came from a successful `RegOpenKeyExW`.
    unsafe { RegCloseKey(key) };
    found
}

/// Launch target of the Claude desktop app. Launching it while it already runs
/// hands off to the running instance, which restores and focuses its window
/// (also from the tray), so one target covers both "bring to front" and
/// "start". The MSIX package wins when it is registered; older per-user
/// installs keep their launcher under `%LOCALAPPDATA%\AnthropicClaude`.
pub fn claude_app_target() -> String {
    const MSIX: &str = r"shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude";
    let legacy = std::env::var_os("LOCALAPPDATA")
        .map(|local| std::path::Path::new(&local).join(r"AnthropicClaude\claude.exe"))
        .filter(|exe| exe.is_file());
    if claude_msix_installed() {
        return MSIX.to_owned();
    }
    match legacy {
        Some(exe) => exe.to_string_lossy().into_owned(),
        None => MSIX.to_owned(),
    }
}

/// Settings key: which quota percent to show beside the Claude/Codex bars.
pub const AI_SHOW_PERCENT_SETTING: &str = "AiUsageShowPercent";

/// Per-widget key of an AI setting: `<global>_<provider>` (e.g. `AiResetNotify_aiusage_claude`).
pub fn provider_setting_key(global: &str, provider: &str) -> String {
    format!("{global}_{provider}")
}

fn provider_flag(settings: &DockSettings, global: &str, provider: &str) -> bool {
    let key = provider_setting_key(global, provider);
    settings
        .extra
        .get(&key)
        .or_else(|| settings.extra.get(global))
        .and_then(|value| {
            value
                .as_bool()
                .or_else(|| value.as_str().map(|s| s.eq_ignore_ascii_case("true")))
        })
        .unwrap_or(false)
}

/// Whether a reset toast is enabled for `provider` (per-widget override, else global).
pub fn ai_reset_notify_enabled(settings: &DockSettings, provider: &str) -> bool {
    provider_flag(settings, AI_RESET_NOTIFY_SETTING, provider)
}

/// Whether a reset blink is enabled for `provider` (per-widget override, else global).
pub fn ai_reset_blink_enabled(settings: &DockSettings, provider: &str) -> bool {
    provider_flag(settings, AI_RESET_BLINK_SETTING, provider)
}

pub use opentaskbar_core::remaining_quota_ratio;

/// Percent column beside the Claude/Codex quota bars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AiPercentMode {
    #[default]
    Off,
    /// Share of the limit still available (what the bar shows).
    Remaining,
    /// Share of the limit already consumed, as Claude itself reports it.
    Used,
}

impl AiPercentMode {
    /// Legacy/global switch, kept for callers that do not scope by widget.
    pub fn from_settings(settings: &DockSettings) -> Self {
        Self::from_value(settings.extra.get(AI_SHOW_PERCENT_SETTING))
    }

    /// Per-widget mode: the provider override wins, else the legacy global switch.
    pub fn for_provider(settings: &DockSettings, provider: &str) -> Self {
        let key = provider_setting_key(AI_SHOW_PERCENT_SETTING, provider);
        Self::from_value(
            settings
                .extra
                .get(&key)
                .or_else(|| settings.extra.get(AI_SHOW_PERCENT_SETTING)),
        )
    }

    fn from_value(value: Option<&serde_json::Value>) -> Self {
        match value {
            // The first release stored an on/off switch for the remaining share.
            Some(serde_json::Value::Bool(true)) => Self::Remaining,
            Some(serde_json::Value::String(mode)) if mode.eq_ignore_ascii_case("Remaining") => {
                Self::Remaining
            }
            Some(serde_json::Value::String(mode)) if mode.eq_ignore_ascii_case("Used") => {
                Self::Used
            }
            _ => Self::Off,
        }
    }

    pub fn setting_value(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Remaining => "Remaining",
            Self::Used => "Used",
        }
    }

    /// Whole percent to print for a window with `used` in `[0, 1]`, or `None` when off.
    pub fn percent(self, used: f32) -> Option<u32> {
        (self != Self::Off).then(|| (self.bar_ratio(used) * 100.0).round() as u32)
    }

    /// Bar fill for a window with `used` in `[0, 1]`: usage in `Used` mode, so the bar agrees
    /// with the printed percent; otherwise the remaining share (the chip's default look).
    pub fn bar_ratio(self, used: f32) -> f32 {
        match self {
            Self::Used => used.clamp(0.0, 1.0),
            Self::Off | Self::Remaining => remaining_quota_ratio(used),
        }
    }
}
/// Providers whose chip shows a 5-hour session window.
pub const AI_SESSION_PROVIDERS: [&str; 2] = ["aiusage_claude", "aiusage_codex"];

/// Watches one quota window's reset moment and reports each reset once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AiResetWatch {
    pending_ms: Option<i64>,
}

impl AiResetWatch {
    /// Feeds the latest reported reset moment (Unix ms). Returns `true` exactly
    /// once when a reset that was still ahead has passed; resets already in the
    /// past when first seen (stale data, startup) never fire.
    pub fn observe(&mut self, reset_ms: Option<i64>, now_ms: i64) -> bool {
        let fired = self.pending_ms.is_some_and(|pending| now_ms >= pending);
        if fired {
            self.pending_ms = None;
        }
        if let Some(reset) = reset_ms.filter(|&reset| reset > now_ms) {
            self.pending_ms = Some(reset);
        }
        fired
    }
}

impl AiWindowData {
    /// Countdown to the reset as of `now_secs`, or the fetched text when the
    /// provider gave no timestamp.
    pub fn live_reset_text(&self, now_secs: u64) -> String {
        self.reset_unix_ms
            .filter(|&ms| ms > 0)
            .and_then(|ms| countdown_from_unix(ms / 1000, now_secs))
            .unwrap_or_else(|| self.reset_text.clone())
    }
}

#[derive(Clone, Debug, Default)]
pub struct AiUsageSnapshot {
    pub balance_text: Option<String>,
    pub plan: Option<String>,
    pub windows: Vec<AiWindowData>,
    /// Remaining credit fraction in `[0.0, 1.0]` for credit-based providers (e.g. OpenRouter).
    pub credit_ratio: Option<f32>,
    pub last_fetch: Option<Instant>,
    /// When the readings shown (`windows`, `balance_text`, `credit_ratio`) were fetched; older
    /// than `last_fetch` while a failed fetch keeps showing the previous readings.
    pub data_at: Option<Instant>,
    pub loading: bool,
    pub has_cred: bool,
    /// Stable fingerprint of the credential this snapshot was fetched with
    /// (empty for providers without a token). Stale readings are only merged
    /// forward when the credential identity is unchanged, so rotating an
    /// account never displays the previous account's usage.
    pub credential_id: String,
}

impl AiUsageSnapshot {
    fn has_readings(&self) -> bool {
        !self.windows.is_empty() || self.balance_text.is_some() || self.credit_ratio.is_some()
    }
}

/// How long the last successful readings stay on screen while later fetches fail (rate limit,
/// network), so one rejected request does not blank the chip.
const AI_STALE_READINGS_TTL: Duration = Duration::from_mins(30);

/// Automatic dock polling interval for AI usage providers (5 minutes).
pub const AI_REFRESH_INTERVAL: Duration = Duration::from_secs(300);

/// Connected AI provider usage data is considered stale once it has not refreshed
/// within 2× [`AI_REFRESH_INTERVAL`] (10 minutes).
pub const AI_ACCOUNT_STALE_THRESHOLD: Duration = Duration::from_secs(600);

const AI_REFRESH_STATE_FILE_NAME: &str = "ai-refresh-state.json";
const MAX_AI_REFRESH_STATE_BYTES: u64 = 64 * 1024;

/// Visual state of the robot icon in an AI provider's Account row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiAccountRobotState {
    /// Connected and usage data refreshed within [`AI_ACCOUNT_STALE_THRESHOLD`].
    Awake,
    /// Not connected, signed out, or no credential configured.
    Sleeping,
    /// Connected, but usage data has not refreshed recently (stale) or is refreshing.
    Thinking,
}

/// Non-secret persisted freshness metadata for one AI provider.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AiProviderRefreshRecord {
    /// Unix timestamp (ms) of the last successful data/usage refresh.
    pub refreshed_at_unix_ms: i64,
    /// Non-secret credential source tag active when the refresh succeeded.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

/// Stable non-secret tag for an [`AiAuthSource`], used to avoid reusing freshness
/// across a credential source change.
#[must_use]
pub const fn ai_auth_source_tag(source: AiAuthSource) -> &'static str {
    match source {
        AiAuthSource::None => "",
        AiAuthSource::Env => "env",
        AiAuthSource::Dpapi => "dpapi",
        AiAuthSource::CliFile => "cli",
        AiAuthSource::GhKeyring => "gh",
        AiAuthSource::CursorPkce => "pkce",
    }
}

/// Maps a provider's connection state, in-flight refresh flag, and last successful
/// usage refresh timestamp (Unix ms) to the account-row robot icon state.
///
/// - Disconnected (`!connected`) -> [`AiAccountRobotState::Sleeping`]
/// - Connected and actively refreshing -> [`AiAccountRobotState::Thinking`]
/// - Connected with a refresh strictly newer than `stale_threshold` -> [`AiAccountRobotState::Awake`]
/// - Connected with no recorded refresh or age `>= stale_threshold` -> [`AiAccountRobotState::Thinking`]
#[must_use]
pub fn ai_account_robot_state(
    connected: bool,
    refreshing: bool,
    last_refresh_unix_ms: Option<i64>,
    now_unix_ms: i64,
    stale_threshold: Duration,
) -> AiAccountRobotState {
    if !connected {
        return AiAccountRobotState::Sleeping;
    }
    if refreshing {
        return AiAccountRobotState::Thinking;
    }
    let Some(refreshed_at) = last_refresh_unix_ms.filter(|&ms| ms > 0) else {
        return AiAccountRobotState::Thinking;
    };
    let threshold_ms = i64::try_from(stale_threshold.as_millis()).unwrap_or(i64::MAX);
    let age_ms = now_unix_ms.saturating_sub(refreshed_at).max(0);
    if age_ms < threshold_ms {
        AiAccountRobotState::Awake
    } else {
        AiAccountRobotState::Thinking
    }
}

/// Resolves the account-row robot state for `provider_id` from a credential probe and
/// the persisted refresh records map.
#[must_use]
pub fn ai_provider_robot_state_from_records<S: std::hash::BuildHasher>(
    provider_id: &str,
    probe: &AiAuthProbe,
    refreshing: bool,
    records: &HashMap<String, AiProviderRefreshRecord, S>,
    now_unix_ms: i64,
) -> AiAccountRobotState {
    let connected = probe.has_token || probe.env_override;
    let last_refresh = canonical_ai_provider_id(provider_id).and_then(|canonical| {
        let record = records.get(canonical)?;
        let expected_source = ai_auth_source_tag(probe.source);
        if !record.source.is_empty()
            && !expected_source.is_empty()
            && record.source != expected_source
        {
            return None;
        }
        Some(record.refreshed_at_unix_ms)
    });
    ai_account_robot_state(
        connected,
        refreshing,
        last_refresh,
        now_unix_ms,
        AI_ACCOUNT_STALE_THRESHOLD,
    )
}

fn ai_refresh_state_path() -> PathBuf {
    opentaskbar_core::paths::shared_app_data_dir().join(AI_REFRESH_STATE_FILE_NAME)
}

fn ai_refresh_state_io_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

type PersistedAiRefreshCache = (SystemTime, u64, HashMap<String, AiProviderRefreshRecord>);

fn ai_refresh_state_read_cache() -> &'static Mutex<Option<PersistedAiRefreshCache>> {
    static CACHE: OnceLock<Mutex<Option<PersistedAiRefreshCache>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Loads persisted non-secret AI refresh records from `path`. Missing, oversized, or
/// malformed files safely return an empty map.
#[must_use]
pub fn load_ai_refresh_records_from(path: &Path) -> HashMap<String, AiProviderRefreshRecord> {
    let Ok(meta) = std::fs::metadata(path) else {
        return HashMap::new();
    };
    if meta.len() == 0 || meta.len() > MAX_AI_REFRESH_STATE_BYTES {
        return HashMap::new();
    }
    let Some(raw) = read_bounded_utf8(path, MAX_AI_REFRESH_STATE_BYTES) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, AiProviderRefreshRecord>>(&raw)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, record)| {
            let canonical = canonical_ai_provider_id(&key)?;
            (record.refreshed_at_unix_ms > 0).then(|| (canonical.to_owned(), record))
        })
        .collect()
}

/// Atomically writes non-secret AI refresh records to `path`.
pub fn save_ai_refresh_records_to<S: std::hash::BuildHasher>(
    path: &Path,
    records: &HashMap<String, AiProviderRefreshRecord, S>,
) -> bool {
    let Ok(body) = serde_json::to_string(records) else {
        return false;
    };
    if std::fs::create_dir_all(secret_parent(path)).is_err() {
        return false;
    }
    let tmp = guid_tmp_path(path);
    let saved = std::fs::write(&tmp, body)
        .and_then(|()| std::fs::rename(&tmp, path))
        .is_ok();
    if !saved {
        let _ = std::fs::remove_file(&tmp);
    }
    saved
}

/// Reads the cross-process AI provider refresh records, reusing an mtime+size cache
/// so unchanged files do not get re-parsed on UI renders.
#[must_use]
pub fn ai_provider_refresh_records() -> HashMap<String, AiProviderRefreshRecord> {
    let path = ai_refresh_state_path();
    let Ok(meta) = std::fs::metadata(&path) else {
        if let Ok(mut guard) = ai_refresh_state_read_cache().lock() {
            *guard = None;
        }
        return HashMap::new();
    };
    if meta.len() == 0 || meta.len() > MAX_AI_REFRESH_STATE_BYTES {
        return HashMap::new();
    }
    let stamp = (meta.modified().unwrap_or(UNIX_EPOCH), meta.len());
    {
        let guard = ai_refresh_state_read_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((at, len, records)) = guard.as_ref()
            && (*at, *len) == stamp
        {
            return records.clone();
        }
    }
    let records = load_ai_refresh_records_from(&path);
    if let Ok(mut guard) = ai_refresh_state_read_cache().lock() {
        *guard = Some((stamp.0, stamp.1, records.clone()));
    }
    records
}

fn invalidate_ai_refresh_read_cache() {
    if let Ok(mut guard) = ai_refresh_state_read_cache().lock() {
        *guard = None;
    }
}

/// Records a successful data/usage refresh timestamp for `provider_id` so the separate
/// Settings process reflects live freshness.
pub fn record_ai_provider_refresh(provider_id: &str, now_unix_ms: i64) {
    let Some(canonical) = canonical_ai_provider_id(provider_id) else {
        return;
    };
    if now_unix_ms <= 0 {
        return;
    }
    let source = ai_auth_source_tag(ai_auth_probe(canonical).source).to_owned();
    let _guard = ai_refresh_state_io_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = ai_refresh_state_path();
    let mut records = load_ai_refresh_records_from(&path);
    records.insert(
        canonical.to_owned(),
        AiProviderRefreshRecord {
            refreshed_at_unix_ms: now_unix_ms,
            source,
        },
    );
    if save_ai_refresh_records_to(&path, &records) {
        invalidate_ai_refresh_read_cache();
    }
}

/// Clears any persisted refresh timestamp for `provider_id` (for example after signing out,
/// rotating/clearing a key, or receiving an auth rejection). No-ops when no state file exists.
pub fn clear_ai_provider_refresh(provider_id: &str) {
    let Some(canonical) = canonical_ai_provider_id(provider_id) else {
        return;
    };
    let _guard = ai_refresh_state_io_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = ai_refresh_state_path();
    if !path.is_file() {
        return;
    }
    let mut records = load_ai_refresh_records_from(&path);
    if records.remove(canonical).is_some() && save_ai_refresh_records_to(&path, &records) {
        invalidate_ai_refresh_read_cache();
    }
}

fn ai_provider_for_secret_key(secret_key: &str) -> Option<&'static str> {
    AI_PROVIDERS.iter().find_map(|meta| {
        (ai_secret_key_for_provider(meta.id) == Some(secret_key)).then_some(meta.id)
    })
}

/// Current stable fingerprint of the credential stored for `provider_id`, or
/// empty when the provider has no readable credential. Full-detail completion
/// handlers compare a fetched payload's `credential_id` against this so a
/// rotation mid-flight drops the old account's result. Call from a worker
/// thread: resolving some providers reads local CLI session files.
pub fn ai_provider_credential_id(provider_id: &str) -> String {
    read_provider_token(provider_id)
        .map_or_else(String::new, |(token, _)| credential_fingerprint(&token))
}

/// Stable non-secret fingerprint of a credential (FNV-1a over the token bytes),
/// used only for equality comparisons between snapshots of one provider.
fn credential_fingerprint(token: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in token.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("fnv1a:{hash:016x}")
}

/// Result of a fetch that may have failed: a fetch without readings keeps the previous recent
/// readings, minus windows that have reset since (their usage is no longer current).
pub(crate) fn merge_ai_snapshot(
    previous: Option<&AiUsageSnapshot>,
    mut next: AiUsageSnapshot,
    now_unix_ms: i64,
) -> AiUsageSnapshot {
    if next.has_readings() {
        next.data_at = next.last_fetch;
        return next;
    }
    let Some(previous) = previous.filter(|previous| {
        next.has_cred
            && previous.credential_id == next.credential_id
            && previous
                .data_at
                .is_some_and(|at| at.elapsed() < AI_STALE_READINGS_TTL)
    }) else {
        return next;
    };
    next.windows = previous
        .windows
        .iter()
        .filter(|window| window.reset_unix_ms.is_none_or(|reset| reset > now_unix_ms))
        .cloned()
        .collect();
    next.balance_text.clone_from(&previous.balance_text);
    next.credit_ratio = previous.credit_ratio;
    next.data_at = previous.data_at;
    next
}

/// Delay before the automatic poll retries a failed full-detail fetch. Honours the provider's
/// `Retry-After` within sane bounds; polling every tick would keep a rate limit from expiring.
pub fn ai_full_retry_delay(retry_after_secs: Option<u32>) -> Duration {
    Duration::from_secs(retry_after_secs.map_or(300, |secs| u64::from(secs).clamp(60, 1800)))
}

#[derive(Default)]
pub struct AiUsageCache {
    pub providers: HashMap<String, AiUsageSnapshot>,
}

/// `AiSecretStore.EntropyBytes`, must never change or old blobs become unreadable.
pub const AI_SECRET_ENTROPY: &[u8; 28] = b"OpenTaskbar.AiSecretStore.v1";

/// Reads an encrypted per-user DPAPI secret stored by `AiSecretStore.cs` (never logged).
pub fn read_dpapi_secret(secret_key: &str) -> Option<String> {
    use std::io::Read as _;
    const MAX_SECRET_BYTES: u64 = 65_536;
    let path = secret_file_path(secret_key)?;
    let file = std::fs::File::open(&path).ok()?;
    let mut enc = Vec::new();
    file.take(MAX_SECRET_BYTES + 1).read_to_end(&mut enc).ok()?;
    if enc.is_empty() || enc.len() as u64 > MAX_SECRET_BYTES {
        return None;
    }
    let mut entropy = *AI_SECRET_ENTROPY;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: enc.len() as u32,
        pbData: enc.as_mut_ptr(),
    };
    let ent_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    unsafe {
        if CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            &ent_blob,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        ) == 0
            || out_blob.pbData.is_null()
            || out_blob.cbData == 0
        {
            return None;
        }
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let text = String::from_utf8_lossy(slice).trim().to_owned();
        // Zero decrypted memory before freeing.
        std::ptr::write_bytes(out_blob.pbData, 0, out_blob.cbData as usize);
        LocalFree(out_blob.pbData.cast());
        (!text.is_empty()).then_some(text)
    }
}

/// Same sanitizer as `AiSecretStore.SecretPath` (letters/digits/`-`/`_`, rest `_`).
pub fn sanitize_secret_key(secret_key: &str) -> Option<String> {
    let trimmed = secret_key.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(
        trimmed
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect(),
    )
}

pub fn secret_file_path(secret_key: &str) -> Option<PathBuf> {
    let sanitized = sanitize_secret_key(secret_key)?;
    Some(opentaskbar_core::paths::secrets_dir().join(format!("{sanitized}.bin")))
}

/// `AiSecretStore.Set` writes `<key>.bin.<guid-N>.tmp` and moves it into place.
pub fn guid_tmp_path(path: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let seed = nanos.rotate_left(19) ^ (sequence << 32) ^ u64::from(std::process::id());
    let words = [seed, seed.rotate_left(29) ^ nanos ^ sequence];
    let mut name = path.as_os_str().to_os_string();
    let hex: String = words.into_iter().flat_map(u64::to_le_bytes).fold(
        String::with_capacity(32),
        |mut out, byte| {
            use std::fmt::Write;
            let _ = write!(out, "{byte:02x}");
            out
        },
    );
    name.push(format!(".{hex}.tmp"));
    PathBuf::from(name)
}

/// Validates a sidecar's in-band secret request. Only `widget:<own-slug>:<key>` is accepted:
/// AI provider keys (`api-key:deepseek`, …) and other widgets' namespaces stay unreachable.
/// `slug` is the *loaded widget's* slug, never supplied by the sidecar itself.
pub fn widget_scoped_secret_name(name: &str, slug: &str) -> Option<String> {
    if name.len() > 256 || slug.is_empty() || slug.len() > 128 {
        return None;
    }
    let prefix_len = "widget:".len();
    if !name
        .get(..prefix_len)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("widget:"))
    {
        return None;
    }
    let (requested_slug, key) = name[prefix_len..].split_once(':')?;
    if requested_slug.is_empty()
        || !requested_slug.eq_ignore_ascii_case(slug)
        || key.is_empty()
        || key.len() > 128
    {
        return None;
    }
    // Canonical spelling is the widget's own slug: the sanitizer maps `:`/`-` consistently,
    // so this is the same DPAPI file for every correctly scoped request.
    Some(format!("widget:{slug}:{key}"))
}

/// Reads a DPAPI secret for a custom widget sidecar. Never logged, never sent anywhere.
/// Returns `None` for out-of-scope names (the caller still sends an empty `secretResult`).
pub fn read_dpapi_secret_for_widget(name: &str, slug: &str) -> Option<String> {
    let scoped = widget_scoped_secret_name(name, slug)?;
    read_dpapi_secret(&scoped)
}

fn secret_parent(path: &std::path::Path) -> &std::path::Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."))
}

#[test]
fn relative_secret_paths_use_the_current_directory() {
    use std::path::Path;
    assert_eq!(secret_parent(Path::new("key.txt")), Path::new("."));
    assert_eq!(secret_parent(Path::new("keys/key.txt")), Path::new("keys"));
}

/// Encrypts and stores a secret using the same per-user DPAPI format as the reference app.
pub fn save_dpapi_secret(secret_key: &str, value: &str) -> bool {
    let Some(path) = secret_file_path(secret_key) else {
        return false;
    };
    if value.trim().is_empty() {
        return false;
    }
    let mut plain = value.as_bytes().to_vec();
    let mut entropy = *AI_SECRET_ENTROPY;
    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_mut_ptr(),
    };
    let ent_blob = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_mut_ptr(),
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // SAFETY: all blobs point at live buffers; the output blob is owned by us and freed below.
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            &ent_blob,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        ) != 0
            && !out_blob.pbData.is_null()
            && out_blob.cbData > 0
    };
    unsafe {
        std::ptr::write_bytes(plain.as_mut_ptr(), 0, plain.len());
    }
    if !ok {
        return false;
    }
    let encrypted =
        unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(out_blob.pbData.cast());
    }
    if std::fs::create_dir_all(secret_parent(&path)).is_err() {
        return false;
    }
    let tmp = guid_tmp_path(&path);
    let saved = std::fs::write(&tmp, &encrypted)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .is_ok();
    if !saved {
        let _ = std::fs::remove_file(&tmp);
    } else {
        invalidate_dpapi_exists_cache(secret_key);
        if let Some(provider_id) = ai_provider_for_secret_key(secret_key) {
            clear_ai_provider_refresh(provider_id);
        }
    }
    saved
}

fn dpapi_exists_cache() -> &'static Mutex<HashMap<String, (Instant, bool)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn invalidate_dpapi_exists_cache(secret_key: &str) {
    if let Ok(mut guard) = dpapi_exists_cache().lock() {
        guard.remove(secret_key);
    }
}

pub fn clear_dpapi_secret(secret_key: &str) -> bool {
    let Some(path) = secret_file_path(secret_key) else {
        return false;
    };
    invalidate_dpapi_exists_cache(secret_key);
    if let Some(provider_id) = ai_provider_for_secret_key(secret_key) {
        clear_ai_provider_refresh(provider_id);
    }
    match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}

pub fn has_dpapi_secret(secret_key: &str) -> bool {
    const TTL: Duration = Duration::from_secs(5);
    let now = Instant::now();
    if let Ok(guard) = dpapi_exists_cache().lock()
        && let Some(&(at, present)) = guard.get(secret_key)
        && now.saturating_duration_since(at) < TTL
    {
        return present;
    }
    let present = secret_file_path(secret_key)
        .is_some_and(|path| std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0));
    if let Ok(mut guard) = dpapi_exists_cache().lock() {
        if guard.len() > 64 {
            guard.clear();
        }
        guard.insert(secret_key.to_owned(), (now, present));
    }
    present
}

pub fn canonical_ai_provider_id(provider_id: &str) -> Option<&'static str> {
    match provider_id.trim().to_ascii_lowercase().as_str() {
        "aiusage_claude" | "claude" => Some("aiusage_claude"),
        "aiusage_codex" | "codex" => Some("aiusage_codex"),
        "aiusage_opencode" | "opencode" => Some("aiusage_opencode"),
        "aiusage_copilot" | "copilot" => Some("aiusage_copilot"),
        "aiusage_deepseek" | "deepseek" => Some("aiusage_deepseek"),
        "aiusage_ollama" | "ollama" => Some("aiusage_ollama"),
        "aiusage_kimi" | "kimi" => Some("aiusage_kimi"),
        "aiusage_openrouter" | "openrouter" => Some("aiusage_openrouter"),
        "aiusage_cursor" | "cursor" => Some("aiusage_cursor"),
        _ => None,
    }
}

/// DPAPI secret store key for any supported AI usage provider.
pub fn ai_secret_key_for_provider(provider_id: &str) -> Option<&'static str> {
    match canonical_ai_provider_id(provider_id)? {
        "aiusage_claude" => Some("api-key:claude"),
        "aiusage_codex" => Some("api-key:codex"),
        "aiusage_opencode" => Some("api-key:opencode"),
        "aiusage_copilot" => Some("api-key:copilot"),
        "aiusage_deepseek" => Some("api-key:deepseek"),
        "aiusage_ollama" => Some("api-key:ollama"),
        "aiusage_kimi" => Some("api-key:kimi"),
        "aiusage_openrouter" => Some("api-key:openrouter"),
        "aiusage_cursor" => Some("api-key:cursor"),
        _ => None,
    }
}

/// Source that supplies credentials for an AI provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiAuthSource {
    None,
    Env,
    Dpapi,
    CliFile,
    GhKeyring,
    CursorPkce,
}

/// Non-blocking credential and CLI presence probe for Settings UI & telemetry diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiAuthProbe {
    pub source: AiAuthSource,
    pub cli_installed: bool,
    pub has_token: bool,
    pub env_override: bool,
    pub secret_key: &'static str,
    pub env_var_hint: &'static str,
}

pub fn find_executable_on_path(command: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        for extension in [".exe", ".cmd", ".bat", ""] {
            let candidate = dir.join(format!("{command}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn json_has_non_empty_str(val: &serde_json::Value, keys: &[&str]) -> bool {
    keys.iter().any(|k| {
        val.get(*k)
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty())
    })
}

pub fn claude_cli_file_has_token(home: Option<&Path>) -> bool {
    home.is_some_and(|path| read_active_claude_token(path, unix_now_ms()).is_some())
}

const MAX_AUTH_FILE_BYTES: u64 = 256 * 1024;

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= max_bytes).then_some(text)
}

pub fn codex_cli_file_has_token(home: Option<&Path>) -> bool {
    let paths = [
        home.map(|h| h.join(".codex").join("auth.json")),
        home.map(|h| {
            h.join(".local")
                .join("share")
                .join("codex")
                .join("auth.json")
        }),
    ];
    paths.into_iter().flatten().any(|path| {
        let Some(raw) = read_bounded_utf8(&path, MAX_AUTH_FILE_BYTES) else {
            return false;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return false;
        };
        let tokens = v.get("tokens").unwrap_or(&v);
        json_has_non_empty_str(tokens, &["access_token", "api_key"])
    })
}

/// Secret-free category describing where an OpenCode credential was loaded from.
/// Values are stable diagnostic labels and must never contain tokens or paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenCodeTokenSource {
    Env,
    Dpapi,
    AuthContentEnv,
    XdgAuthJson,
    LocalShareAuthJson,
    DotOpencodeAuthJson,
    LocalAppDataAuthJson,
}

impl OpenCodeTokenSource {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::Dpapi => "dpapi",
            Self::AuthContentEnv => "auth_content_env",
            Self::XdgAuthJson => "xdg_auth_json",
            Self::LocalShareAuthJson => "local_share_auth_json",
            Self::DotOpencodeAuthJson => "dot_opencode_auth_json",
            Self::LocalAppDataAuthJson => "local_appdata_auth_json",
        }
    }
}

pub fn opencode_cli_file_token(home: Option<&Path>, local: Option<&Path>) -> Option<String> {
    opencode_cli_file_token_with_source(home, local).map(|(token, _)| token)
}

fn opencode_cli_file_token_with_source(
    home: Option<&Path>,
    local: Option<&Path>,
) -> Option<(String, OpenCodeTokenSource)> {
    // The CLI reads this variable *instead of* the file when it is set, so a
    // session started that way has no auth.json on disk at all. Only the
    // provider entry is extracted; the content is never logged.
    if let Some(raw) = std::env::var_os("OPENCODE_AUTH_CONTENT")
        && let Some(found) = opencode_token_from_auth_content(&raw)
    {
        return Some(found);
    }
    let xdg = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    opencode_token_from_files_with_source(home, local, xdg.as_deref())
}

fn opencode_token_from_auth_content(
    raw: &std::ffi::OsStr,
) -> Option<(String, OpenCodeTokenSource)> {
    let value = serde_json::from_str::<serde_json::Value>(&raw.to_string_lossy()).ok()?;
    opencode_auth_token(&value).map(|token| (token, OpenCodeTokenSource::AuthContentEnv))
}

#[cfg(test)]
fn opencode_token_from_files(
    home: Option<&Path>,
    local: Option<&Path>,
    xdg: Option<&Path>,
) -> Option<String> {
    opencode_token_from_files_with_source(home, local, xdg).map(|(token, _)| token)
}

fn opencode_token_from_files_with_source(
    home: Option<&Path>,
    local: Option<&Path>,
    xdg: Option<&Path>,
) -> Option<(String, OpenCodeTokenSource)> {
    fn read_auth(dir: &Path) -> Option<serde_json::Value> {
        let text = read_bounded_utf8(&dir.join("auth.json"), MAX_AUTH_FILE_BYTES)?;
        serde_json::from_str(&text).ok()
    }

    let token_in = |dir: &Path| opencode_auth_token(&read_auth(dir)?);
    // An explicit CLI data directory takes precedence over the default paths.
    if let Some(root) = xdg.filter(|root| root.is_absolute())
        && let Some(token) = token_in(&root.join("opencode"))
    {
        return Some((token, OpenCodeTokenSource::XdgAuthJson));
    }

    // A stale ~/.opencode login must not mask Go in the CLI's default data
    // directory. Keep the previous fallback order when that Go entry is absent.
    let cli = home.and_then(|h| read_auth(&h.join(".local/share/opencode")));
    cli.as_ref()
        .and_then(|auth| opencode_provider_token(auth, "opencode-go"))
        .map(|token| (token, OpenCodeTokenSource::LocalShareAuthJson))
        .or_else(|| {
            token_in(&home?.join(".opencode"))
                .map(|token| (token, OpenCodeTokenSource::DotOpencodeAuthJson))
        })
        .or_else(|| {
            cli.as_ref()
                .and_then(opencode_auth_token)
                .map(|token| (token, OpenCodeTokenSource::LocalShareAuthJson))
        })
        .or_else(|| {
            token_in(&local?.join("opencode"))
                .map(|token| (token, OpenCodeTokenSource::LocalAppDataAuthJson))
        })
}

/// One OpenCode credential entry. OAuth access tokens are skipped once expired;
/// an expired entry must not shadow a valid sibling or an API key.
fn opencode_entry_token(entry: &serde_json::Value) -> Option<String> {
    let kind = entry.get("type").and_then(|value| value.as_str());
    if kind == Some("oauth")
        && let Some(expires_val) = entry.get("expires")
    {
        let expiry = full_unix_ms(entry, &["expires"])
            .or_else(|| expires_val.as_str().and_then(|s| parse_reset_ms(Some(s))));
        if expiry.is_none_or(|ms| ms <= unix_now_ms()) {
            return None;
        }
    }
    let fields: &[&str] = match kind {
        Some("api" | "zen") => &["key"],
        Some("oauth") => &["access_token", "access", "token"],
        // Legacy entries have no type discriminator.
        _ => &["key", "access_token", "access", "token"],
    };
    fields
        .iter()
        .filter_map(|key| entry.get(*key).and_then(|value| value.as_str()))
        .map(str::trim)
        .find(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Picks a token out of an OpenCode `auth.json`. The CLI stores one entry per
/// provider (`{"opencode-go": {"type": "api", "key": "..."}}`), so prefer the
/// Go entry, then the other OpenCode providers, and only then the legacy
/// top-level `token` / `access_token` shape. The array form exported by newer
/// tooling is accepted without changing the object-form precedence.
fn opencode_auth_token(v: &serde_json::Value) -> Option<String> {
    ["opencode-go", "opencode", "opencode-zen"]
        .into_iter()
        .find_map(|provider| opencode_provider_token(v, provider))
        .or_else(|| opencode_entry_token(v))
}

fn opencode_provider_token(v: &serde_json::Value, provider: &str) -> Option<String> {
    if let Some(items) = v.as_array() {
        fn provider_name(item: &serde_json::Value) -> &str {
            item.get("integrationID")
                .or_else(|| item.get("integrationId"))
                .and_then(|value| value.as_str())
                .unwrap_or_default()
        }
        return items
            .iter()
            .filter(|item| provider_name(item) == provider)
            .find_map(|item| opencode_entry_token(item.get("value").unwrap_or(item)));
    }
    opencode_entry_token(v.get(provider)?)
}

pub fn copilot_cli_file_token(home: Option<&Path>, local: Option<&Path>) -> Option<String> {
    let paths = [
        home.map(|h| h.join(".config").join("github-copilot").join("apps.json")),
        local.map(|l| l.join("github-copilot").join("apps.json")),
    ];
    for path in paths.into_iter().flatten() {
        if let Some(raw) = read_bounded_utf8(&path, MAX_AUTH_FILE_BYTES)
            && let Ok(serde_json::Value::Object(map)) = serde_json::from_str(&raw)
        {
            for val in map.values() {
                if let Some(tok) = val.get("oauth_token").and_then(|s| s.as_str())
                    && !tok.trim().is_empty()
                {
                    return Some(tok.trim().to_owned());
                }
            }
        }
    }
    None
}

pub fn gh_hosts_has_auth(home: Option<&PathBuf>, appdata: Option<&PathBuf>) -> bool {
    let paths = [
        appdata.map(|d| d.join("GitHub CLI").join("hosts.yml")),
        home.map(|h| h.join(".config").join("gh").join("hosts.yml")),
    ];
    paths
        .into_iter()
        .flatten()
        .any(|p| read_bounded_utf8(&p, MAX_AUTH_FILE_BYTES).is_some_and(|s| !s.trim().is_empty()))
}

/// Fast, non-blocking probe of credential sources and CLI availability for `provider_id`.
/// Local CLI/env/`gh` sources are only probed when the user has consented to
/// reading them; the DPAPI key path is always probed.
pub fn ai_auth_probe(provider_id: &str) -> AiAuthProbe {
    ai_auth_probe_inner(provider_id, ai_local_reading_allowed(provider_id))
}

fn ai_auth_probe_inner(provider_id: &str, local_allowed: bool) -> AiAuthProbe {
    let Some(canonical) = canonical_ai_provider_id(provider_id) else {
        return AiAuthProbe {
            source: AiAuthSource::None,
            cli_installed: false,
            has_token: false,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        };
    };
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let secret_key = ai_secret_key_for_provider(canonical).unwrap_or("");
    let has_dpapi = !secret_key.is_empty() && has_dpapi_secret(secret_key);

    match canonical {
        "aiusage_claude" => {
            let env_override = local_allowed && env_token(&["ANTHROPIC_API_KEY"]).is_some();
            let cli_installed = find_executable_on_path("claude").is_some();
            let cli_file = local_allowed && claude_cli_file_has_token(home.as_deref());
            let source = if env_override {
                AiAuthSource::Env
            } else if cli_file {
                AiAuthSource::CliFile
            } else if has_dpapi {
                AiAuthSource::Dpapi
            } else {
                AiAuthSource::None
            };
            AiAuthProbe {
                source,
                cli_installed,
                has_token: source != AiAuthSource::None,
                env_override,
                secret_key,
                env_var_hint: "ANTHROPIC_API_KEY",
            }
        }
        "aiusage_codex" => {
            let env_override = local_allowed && env_token(&["CODEX_API_KEY"]).is_some();
            let cli_installed = find_executable_on_path("codex").is_some();
            let cli_file = local_allowed && codex_cli_file_has_token(home.as_deref());
            let source = if env_override {
                AiAuthSource::Env
            } else if cli_file {
                AiAuthSource::CliFile
            } else if has_dpapi {
                AiAuthSource::Dpapi
            } else {
                AiAuthSource::None
            };
            AiAuthProbe {
                source,
                cli_installed,
                has_token: source != AiAuthSource::None,
                env_override,
                secret_key,
                env_var_hint: "CODEX_API_KEY",
            }
        }
        "aiusage_opencode" => {
            let env_override = local_allowed
                && env_token(&[
                    "OPENCODE_GO_API_KEY",
                    "OPENCODE_API_KEY",
                    "OPENCODE_ZEN_API_KEY",
                ])
                .is_some();
            let cli_installed = find_executable_on_path("opencode").is_some();
            let cli_file = local_allowed
                && opencode_cli_file_token(home.as_deref(), local.as_deref()).is_some();
            let source = if env_override {
                AiAuthSource::Env
            } else if has_dpapi {
                AiAuthSource::Dpapi
            } else if cli_file {
                AiAuthSource::CliFile
            } else {
                AiAuthSource::None
            };
            AiAuthProbe {
                source,
                cli_installed,
                has_token: source != AiAuthSource::None,
                env_override,
                secret_key,
                env_var_hint: "OPENCODE_GO_API_KEY",
            }
        }
        "aiusage_copilot" => {
            let env_override = local_allowed && env_token(&["GITHUB_TOKEN", "GH_TOKEN"]).is_some();
            let cli_installed = find_executable_on_path("gh").is_some();
            let cli_file = local_allowed
                && copilot_cli_file_token(home.as_deref(), local.as_deref()).is_some();
            let gh_keyring = local_allowed
                && cli_installed
                && gh_hosts_has_auth(home.as_ref(), appdata.as_ref());
            let source = if env_override {
                AiAuthSource::Env
            } else if cli_file {
                AiAuthSource::CliFile
            } else if has_dpapi {
                AiAuthSource::Dpapi
            } else if gh_keyring {
                AiAuthSource::GhKeyring
            } else {
                AiAuthSource::None
            };
            AiAuthProbe {
                source,
                cli_installed,
                has_token: source != AiAuthSource::None,
                env_override,
                secret_key,
                env_var_hint: "GITHUB_TOKEN",
            }
        }
        "aiusage_deepseek" | "aiusage_kimi" | "aiusage_ollama" => {
            let env_var_hint = ai_provider_meta(canonical).map_or("", |meta| meta.signin_hint);
            let env_override = env_token(&[env_var_hint]).is_some();
            let source = if env_override {
                AiAuthSource::Env
            } else if has_dpapi {
                AiAuthSource::Dpapi
            } else {
                AiAuthSource::None
            };
            AiAuthProbe {
                source,
                cli_installed: false,
                has_token: source != AiAuthSource::None,
                env_override,
                secret_key,
                env_var_hint,
            }
        }
        "aiusage_openrouter" => {
            let env_override = env_token(&["OPENROUTER_API_KEY"]).is_some();
            let source = if env_override {
                AiAuthSource::Env
            } else if has_dpapi {
                AiAuthSource::Dpapi
            } else {
                AiAuthSource::None
            };
            AiAuthProbe {
                source,
                cli_installed: false,
                has_token: source != AiAuthSource::None,
                env_override,
                secret_key,
                env_var_hint: "OPENROUTER_API_KEY",
            }
        }
        "aiusage_cursor" => {
            let env_override = local_allowed && env_token(&["CURSOR_API_KEY"]).is_some();
            let pkce = local_allowed && opentaskbar_platform::cursor_auth::has_session();
            let source = if env_override {
                AiAuthSource::Env
            } else if pkce {
                AiAuthSource::CursorPkce
            } else if has_dpapi {
                AiAuthSource::Dpapi
            } else {
                AiAuthSource::None
            };
            AiAuthProbe {
                source,
                cli_installed: false,
                has_token: source != AiAuthSource::None,
                env_override,
                secret_key,
                env_var_hint: "CURSOR_API_KEY",
            }
        }
        _ => AiAuthProbe {
            source: AiAuthSource::None,
            cli_installed: false,
            has_token: false,
            env_override: false,
            secret_key: "",
            env_var_hint: "",
        },
    }
}

/// Reads a token from an environment override. Environment variables always win over stored
/// credentials so a user can rotate a key without touching the DPAPI store (`AiUsageService`).
pub fn env_token(names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// Reads a GitHub token from the `gh` CLI keyring when no stored credential is present,
/// bounded by a 4-second timeout so a wedged `gh` shim can never hang the worker thread.
///
/// The executable is resolved to an absolute `.exe` path on `PATH` first:
/// spawning the bare name would let `CreateProcess` search the application
/// and current directories, where an unrelated `gh.exe` planted next to a
/// shortcut target could otherwise be picked up. Relative or non-`.exe`
/// candidates (including `.cmd`/`.bat` shims) are rejected.
pub fn gh_cli_token() -> Option<String> {
    use std::io::Read as _;
    use std::process::Stdio;

    let gh = find_executable_on_path("gh").filter(|path| {
        path.is_absolute()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    })?;
    let mut child = Command::new(gh)
        .args(["auth", "token"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(4);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if !status.success() {
        return None;
    }
    let mut stdout = child.stdout.take()?;
    let mut raw = Vec::new();
    let _ = stdout.by_ref().take(1024).read_to_end(&mut raw);
    let token = String::from_utf8_lossy(&raw).trim().to_owned();
    (!token.is_empty()).then_some(token)
}

/// Milliseconds since the Unix epoch, the unit of Claude's `expiresAt`.
pub fn unix_now_ms() -> i64 {
    unix_now_millis_i64()
}

/// True when a Claude OAuth `expiresAt` (ms) has passed or ends within a minute.
/// The CLI only refreshes its token while it runs, so the stored one goes stale.
pub(crate) fn claude_oauth_expired(auth: &serde_json::Value, now_ms: i64) -> bool {
    auth.get("expiresAt")
        .and_then(serde_json::Value::as_i64)
        .is_some_and(|expires_ms| expires_ms <= now_ms.saturating_add(60_000))
}

/// `CLAUDE_CONFIG_DIR` as the user's environment holds it now. Read from the
/// registry rather than this process's environment, which is frozen at launch:
/// switching Claude accounts by changing the variable must reach a running dock.
fn claude_config_dir_from_user_environment() -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (subkey, name) = (wide("Environment"), wide("CLAUDE_CONFIG_DIR"));
    let mut buf = [0u16; 1024];
    let mut len = std::mem::size_of_val(&buf) as u32;
    // SAFETY: both names are NUL-terminated; `buf`/`len` describe a writable buffer.
    // A REG_EXPAND_SZ value is expanded by RegGetValueW and returned as REG_SZ.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &raw mut len,
        )
    };
    if status != 0 {
        return None;
    }
    let chars = (len as usize / 2).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..chars]);
    let text = text.trim_end_matches('\u{0}').trim();
    (!text.is_empty()).then(|| PathBuf::from(text))
}

/// Claude Code config folders to read the signed-in account from, in order: the
/// user's current `CLAUDE_CONFIG_DIR`, this process's copy of it, then the default
/// `~/.claude`. Each folder is listed once.
#[must_use]
pub(crate) fn claude_config_dirs(
    user_setting: Option<PathBuf>,
    process_setting: Option<PathBuf>,
    home: &Path,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for dir in [user_setting, process_setting, Some(home.join(".claude"))]
        .into_iter()
        .flatten()
    {
        if !dirs.iter().any(|seen| seen == &dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// The token of the Claude account Claude Code currently uses: the first
/// config folder of [`claude_config_dirs`] with a live token.
pub(crate) fn read_active_claude_token(
    home: &Path,
    now_ms: i64,
) -> Option<(String, Option<String>)> {
    let process = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    claude_config_dirs(claude_config_dir_from_user_environment(), process, home)
        .iter()
        .find_map(|dir| read_claude_token_in(dir, now_ms))
}

/// Reads Claude Code's current access token. Claude Code owns renewal of this file.
#[cfg(test)]
pub(crate) fn read_claude_cli_token(home: &Path, now_ms: i64) -> Option<(String, Option<String>)> {
    read_claude_token_in(&home.join(".claude"), now_ms)
}

/// Reads the access token stored in the Claude Code config folder `dir`.
pub(crate) fn read_claude_token_in(dir: &Path, now_ms: i64) -> Option<(String, Option<String>)> {
    let path = dir.join(".credentials.json");
    let raw = read_bounded_utf8(&path, MAX_AUTH_FILE_BYTES)?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let auth = value.get("claudeAiOauth").unwrap_or(&value);
    if claude_oauth_expired(auth, now_ms) {
        return None;
    }
    let token = auth
        .get("accessToken")
        .or_else(|| auth.get("access_token"))
        .and_then(serde_json::Value::as_str)?
        .trim();
    let plan = auth
        .get("subscriptionType")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    (!token.is_empty()).then(|| (token.to_owned(), plan))
}

/// Reads a provider token. For providers in [`AI_LOCAL_CREDENTIAL_PROVIDERS`]
/// the local CLI file / environment / `gh` sources are only read when the
/// user has consented (see [`ai_local_consent_granted`]); without consent
/// those sources are not touched at all (not even probed for existence) and
/// only the DPAPI key saved in OpenTaskbar itself is used. The DPAPI path
/// works regardless of consent for every provider.
pub fn read_provider_token(provider_id: &str) -> Option<(String, Option<String>)> {
    let canonical = canonical_ai_provider_id(provider_id)?;
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    read_provider_token_inner(
        canonical,
        home.as_deref(),
        local.as_deref(),
        ai_local_reading_allowed(canonical),
    )
}

fn read_opencode_token_with_source() -> Option<(String, OpenCodeTokenSource)> {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    read_opencode_token_inner(
        home.as_deref(),
        local.as_deref(),
        ai_local_reading_allowed("aiusage_opencode"),
    )
}

fn read_opencode_token_inner(
    home: Option<&Path>,
    local: Option<&Path>,
    local_allowed: bool,
) -> Option<(String, OpenCodeTokenSource)> {
    if local_allowed
        && let Some(key) = env_token(&[
            "OPENCODE_GO_API_KEY",
            "OPENCODE_API_KEY",
            "OPENCODE_ZEN_API_KEY",
        ])
    {
        return Some((key, OpenCodeTokenSource::Env));
    }
    if let Some(key) = read_dpapi_secret("api-key:opencode") {
        return Some((key, OpenCodeTokenSource::Dpapi));
    }
    if local_allowed {
        opencode_cli_file_token_with_source(home, local)
    } else {
        None
    }
}

fn read_provider_token_inner(
    canonical: &str,
    home: Option<&Path>,
    local: Option<&Path>,
    local_allowed: bool,
) -> Option<(String, Option<String>)> {
    match canonical {
        "aiusage_deepseek" => env_token(&["DEEPSEEK_API_KEY"])
            .or_else(|| read_dpapi_secret("api-key:deepseek"))
            .map(|t| (t, None)),
        "aiusage_ollama" => env_token(&["OLLAMA_API_KEY"])
            .or_else(|| read_dpapi_secret("api-key:ollama"))
            .map(|t| (t, None)),
        "aiusage_kimi" => env_token(&["MOONSHOT_API_KEY"])
            .or_else(|| read_dpapi_secret("api-key:kimi"))
            .map(|t| (t, None)),
        "aiusage_openrouter" => env_token(&["OPENROUTER_API_KEY"])
            .or_else(|| read_dpapi_secret("api-key:openrouter"))
            .map(|t| (t, None)),
        "aiusage_opencode" => {
            read_opencode_token_inner(home, local, local_allowed).map(|(t, _)| (t, None))
        }
        "aiusage_claude" => {
            if local_allowed {
                if let Some(key) = env_token(&["ANTHROPIC_API_KEY"]) {
                    return Some((key, None));
                }
                if let Some(home) = home
                    && let Some(token) = read_active_claude_token(home, unix_now_ms())
                {
                    return Some(token);
                }
            }
            read_dpapi_secret("api-key:claude").map(|key| (key, None))
        }
        "aiusage_codex" => {
            if local_allowed {
                if let Some(key) = env_token(&["CODEX_API_KEY"]) {
                    return Some((key, None));
                }
                let paths = [
                    home.map(|h| h.join(".codex").join("auth.json")),
                    home.map(|h| {
                        h.join(".local")
                            .join("share")
                            .join("codex")
                            .join("auth.json")
                    }),
                ];
                for path in paths.into_iter().flatten() {
                    let Some(raw) = read_bounded_utf8(&path, MAX_AUTH_FILE_BYTES) else {
                        continue;
                    };
                    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
                        continue;
                    };
                    let tokens = v.get("tokens").unwrap_or(&v);
                    let Some(tok) = tokens
                        .get("access_token")
                        .or_else(|| tokens.get("api_key"))
                        .and_then(|t| t.as_str())
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                    else {
                        continue;
                    };
                    let acct = tokens
                        .get("account_id")
                        .and_then(|s| s.as_str())
                        .map(str::to_owned);
                    return Some((tok.to_owned(), acct));
                }
            }
            read_dpapi_secret("api-key:codex").map(|t| (t, None))
        }
        "aiusage_copilot" => {
            if local_allowed {
                if let Some(key) = env_token(&["GITHUB_TOKEN", "GH_TOKEN"]) {
                    return Some((key, None));
                }
                if let Some(tok) = copilot_cli_file_token(home, local) {
                    return Some((tok, None));
                }
            }
            if let Some(tok) = read_dpapi_secret("api-key:copilot") {
                return Some((tok, None));
            }
            if local_allowed {
                gh_cli_token().map(|tok| (tok, None))
            } else {
                None
            }
        }
        "aiusage_cursor" => {
            if local_allowed && let Some(key) = env_token(&["CURSOR_API_KEY"]) {
                return Some((key, None));
            }
            if local_allowed && let Some(tok) = opentaskbar_platform::cursor_auth::token() {
                return Some((tok, None));
            }
            read_dpapi_secret("api-key:cursor").map(|tok| (tok, None))
        }
        _ => None,
    }
}

/// Account details that are already present in a trusted local CLI/OAuth session.
///
/// This is display-only data. It is never fetched over the network and the struct
/// deliberately does not implement `Debug`, so an accidental diagnostic format cannot
/// print an e-mail address.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AiAccountIdentity {
    /// Non-secret account label such as a GitHub login.
    pub account: Option<String>,
    /// E-mail address from the provider's local session file, if it provides one.
    pub email: Option<String>,
    /// Subscription/plan label from the same local session data.
    pub plan: Option<String>,
}

impl AiAccountIdentity {
    pub fn is_empty(&self) -> bool {
        self.account.is_none() && self.email.is_none() && self.plan.is_none()
    }
}

/// Masks the local part of an e-mail while keeping the domain readable.
pub fn mask_email(email: &str) -> String {
    let email = email.trim();
    let Some((local, domain)) = email.rsplit_once('@') else {
        return mask_identity_text(email);
    };
    if local.is_empty() || domain.is_empty() {
        return mask_identity_text(email);
    }
    let first = local.chars().next().unwrap_or('*');
    format!("{first}***@{domain}")
}

fn mask_identity_text(text: &str) -> String {
    match text.chars().next() {
        Some(first) => format!("{first}***"),
        None => String::new(),
    }
}

fn string_field(value: &serde_json::Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        value
            .get(*key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    })
}

fn read_json_file(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&read_bounded_utf8(path, MAX_AUTH_FILE_BYTES)?).ok()
}

/// Decodes the (unverified) payload of a local JWT so account labels can be shown.
/// The token is used only for display; no signature check or security decision happens here.
fn jwt_claims(token: &str) -> Option<serde_json::Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = opentaskbar_platform::cursor_auth::decode_base64url(payload)?;
    serde_json::from_slice(&bytes).ok()
}

fn display_plan(plan: &str) -> String {
    let label = crate::telemetry::full_plan_label(Some(plan.trim().to_owned())).unwrap_or_default();
    let mut chars = label.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn claude_identity(home: Option<&Path>) -> AiAccountIdentity {
    let Some(value) =
        home.and_then(|home| read_json_file(&home.join(".claude").join(".credentials.json")))
    else {
        return AiAccountIdentity::default();
    };
    let auth = value.get("claudeAiOauth").unwrap_or(&value);
    AiAccountIdentity {
        account: None,
        email: string_field(auth, &["email"]).or_else(|| string_field(&value, &["email"])),
        plan: string_field(auth, &["subscriptionType"]).map(|plan| display_plan(&plan)),
    }
}

fn codex_identity_from_value(value: &serde_json::Value) -> AiAccountIdentity {
    let tokens = value.get("tokens").unwrap_or(value);
    let claims = tokens
        .get("id_token")
        .and_then(serde_json::Value::as_str)
        .and_then(jwt_claims);
    let email = string_field(tokens, &["email"]).or_else(|| {
        claims
            .as_ref()
            .and_then(|claims| string_field(claims, &["email"]))
    });
    let plan = string_field(tokens, &["plan_type", "chatgpt_plan_type"]).or_else(|| {
        claims.as_ref().and_then(|claims| {
            claims
                .get("https://api.openai.com/auth")
                .and_then(|auth| string_field(auth, &["chatgpt_plan_type"]))
        })
    });
    AiAccountIdentity {
        account: None,
        email,
        plan: plan.map(|plan| display_plan(&plan)),
    }
}

fn codex_identity(home: Option<&Path>) -> AiAccountIdentity {
    let Some(home) = home else {
        return AiAccountIdentity::default();
    };
    let paths = [
        home.join(".codex").join("auth.json"),
        home.join(".local")
            .join("share")
            .join("codex")
            .join("auth.json"),
    ];
    paths
        .into_iter()
        .find_map(|path| read_json_file(&path).map(|value| codex_identity_from_value(&value)))
        .filter(|identity| !identity.is_empty())
        .unwrap_or_default()
}

fn copilot_identity_from_value(value: &serde_json::Value) -> AiAccountIdentity {
    let Some(entries) = value.as_object() else {
        return AiAccountIdentity::default();
    };
    for entry in entries.values() {
        if !entry.is_object() {
            continue;
        }
        let email = string_field(entry, &["email"]);
        let account = string_field(entry, &["user", "login"]).map(|login| format!("@{login}"));
        let plan = string_field(entry, &["plan", "copilot_plan"]).map(|plan| display_plan(&plan));
        if email.is_some() || account.is_some() || plan.is_some() {
            return AiAccountIdentity {
                account,
                email,
                plan,
            };
        }
    }
    AiAccountIdentity::default()
}

fn copilot_identity(home: Option<&Path>, local: Option<&Path>) -> AiAccountIdentity {
    let paths = [
        home.map(|home| {
            home.join(".config")
                .join("github-copilot")
                .join("apps.json")
        }),
        local.map(|local| local.join("github-copilot").join("apps.json")),
    ];
    paths
        .into_iter()
        .flatten()
        .find_map(|path| read_json_file(&path).map(|value| copilot_identity_from_value(&value)))
        .filter(|identity| !identity.is_empty())
        .unwrap_or_default()
}

fn cursor_identity() -> AiAccountIdentity {
    let Some(claims) =
        opentaskbar_platform::cursor_auth::token().and_then(|token| jwt_claims(&token))
    else {
        return AiAccountIdentity::default();
    };
    AiAccountIdentity {
        account: None,
        email: string_field(&claims, &["email"]),
        plan: string_field(&claims, &["plan", "planName", "subscription"])
            .map(|plan| display_plan(&plan)),
    }
}

/// Reads account identity and plan from existing trusted CLI/OAuth session data.
///
/// Returns empty data for API-key sources and providers whose session files do not
/// contain a reliable account label. No network request is made and nothing is stored
/// outside the provider's own local files.
pub fn ai_account_identity(provider_id: &str) -> AiAccountIdentity {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    ai_account_identity_inner(
        provider_id,
        home.as_deref(),
        local.as_deref(),
        ai_local_reading_allowed(provider_id),
    )
}

fn ai_account_identity_inner(
    provider_id: &str,
    home: Option<&Path>,
    local: Option<&Path>,
    local_allowed: bool,
) -> AiAccountIdentity {
    let Some(canonical) = canonical_ai_provider_id(provider_id) else {
        return AiAccountIdentity::default();
    };
    if !local_allowed {
        return AiAccountIdentity::default();
    }
    match canonical {
        "aiusage_claude" => claude_identity(home),
        "aiusage_codex" => codex_identity(home),
        "aiusage_copilot" => copilot_identity(home, local),
        "aiusage_cursor" => cursor_identity(),
        _ => AiAccountIdentity::default(),
    }
}

/// Concise local countdown for a Unix-seconds reset timestamp (used by AI chips & flyout headers).
pub fn countdown_from_unix(reset_secs: i64, now_secs: u64) -> Option<String> {
    let remaining = reset_secs.saturating_sub(now_secs as i64);
    if remaining <= 0 {
        return Some(loc::t(loc::Key::Expired).to_owned());
    }
    let (days, rem) = (remaining / 86_400, remaining % 86_400);
    let (hours, rem) = (rem / 3600, rem % 3600);
    let mins = rem / 60;
    Some(if days > 0 {
        loc::t(loc::Key::WidgetDurationDayHour.args(&[&days.to_string(), &hours.to_string()]))
    } else if hours > 0 {
        loc::t(loc::Key::StatsUptimeHoursFormat.args(&[&hours.to_string(), &mins.to_string()]))
    } else {
        loc::t(loc::Key::StatsUptimeMinutesFormat.args(&[&mins.to_string()]))
    })
}

pub fn format_reset_iso(iso: &str) -> String {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Some(ms) = parse_reset_ms(Some(iso))
        && let Some(countdown) = countdown_from_unix(ms / 1000, now_secs)
    {
        return countdown;
    }
    if let Some((date_part, time_part)) = iso.split_once('T') {
        let hm: String = time_part.chars().take(5).collect();
        if let Some(month_day) = date_part.get(5..10) {
            return format!("{month_day} {hm}");
        }
        return hm;
    }
    "–".to_owned()
}

pub fn format_reset_from_ms_or_dash(ms: Option<i64>) -> String {
    let Some(ms) = ms.filter(|&v| v > 0) else {
        return "–".to_owned();
    };
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    countdown_from_unix(ms / 1000, now_secs).unwrap_or_else(|| "–".to_owned())
}

pub(super) fn copilot_reset_ms(root: &serde_json::Value) -> Option<i64> {
    ["quota_reset_date_utc", "quota_reset_date"]
        .into_iter()
        .find_map(|key| parse_reset_ms(root.get(key)?.as_str()).filter(|&ms| ms > 0))
}

/// Formats Copilot's real quota reset timestamp (`quota_reset_date_utc` / `quota_reset_date`).
/// Never fabricates a fallback duration when the provider omits reset data.
pub fn copilot_reset_text(root: &serde_json::Value) -> String {
    format_reset_from_ms_or_dash(copilot_reset_ms(root))
}

pub(super) fn copilot_used(root: &serde_json::Value) -> Option<f32> {
    let premium = root.get("quota_snapshots")?.get("premium_interactions")?;
    let remaining = full_num(premium, "percent_remaining").filter(|n| n.is_finite())?;
    Some(((100.0 - remaining) / 100.0).clamp(0.0, 1.0) as f32)
}

pub(super) fn copilot_window(root: &serde_json::Value) -> Option<AiWindowData> {
    let used = copilot_used(root)?;
    let reset_unix_ms = copilot_reset_ms(root);
    Some(AiWindowData {
        label: loc::t(loc::Key::AiUsageMonthly).to_owned(),
        used,
        reset_text: format_reset_from_ms_or_dash(reset_unix_ms),
        reset_unix_ms,
    })
}

/// A usage share from an API that always reports whole percent (0–100), such as
/// Claude's `utilization` and Codex's `used_percent`. Unlike [`parse_pct_01`] it
/// never reads a value of 1 or less as a ratio, so 1% stays 1% instead of 100%.
pub fn parse_pct_100(v: &serde_json::Value) -> Option<f32> {
    let n = v.as_f64()?;
    n.is_finite().then(|| ((n / 100.0) as f32).clamp(0.0, 1.0))
}

pub fn parse_pct_01(v: &serde_json::Value) -> Option<f32> {
    let n = v.as_f64()?;
    if !n.is_finite() {
        return None;
    }
    let ratio = if n > 1.0 { n / 100.0 } else { n };
    Some((ratio as f32).clamp(0.0, 1.0))
}

pub(super) fn claude_windows(root: &serde_json::Value) -> impl Iterator<Item = AiWindowData> {
    let parse = |window: &serde_json::Value, label: &str| {
        let used = full_pct_100(window, &["utilization", "used_percent", "used"])?;
        let reset = window.get("resets_at").and_then(serde_json::Value::as_str);
        Some(AiWindowData {
            label: label.to_owned(),
            used,
            reset_text: reset
                .map(format_reset_iso)
                .unwrap_or_else(|| "–".to_owned()),
            reset_unix_ms: parse_reset_ms(reset),
        })
    };
    let mut session = parse(&root["five_hour"], "5h");
    let weekly = parse(&root["seven_day"], "7d");
    if session.is_none() && weekly.is_none() {
        session = parse(root, "5h");
    }
    session.into_iter().chain(weekly)
}

pub(super) fn codex_windows(root: &serde_json::Value) -> impl Iterator<Item = AiWindowData> {
    let limits = full_obj(root, "rate_limit").unwrap_or(root);
    let now = now_unix_ms();
    [("primary_window", "5h"), ("secondary_window", "7d")]
        .into_iter()
        .filter_map(move |(key, label)| {
            let window = full_obj(limits, key)?;
            let used = full_pct_100(window, &["used_percent", "utilization", "used"])?;
            let reset_unix_ms = super::detail::codex_reset_ms(window, now);
            Some(AiWindowData {
                label: label.to_owned(),
                used,
                reset_text: format_reset_from_ms_or_dash(reset_unix_ms),
                reset_unix_ms,
            })
        })
}

/// Keep compact and detail views on the same provider units and reset clock.
pub(super) fn opencode_windows(root: &serde_json::Value) -> impl Iterator<Item = AiWindowData> {
    let usage = full_obj(root, "usage").unwrap_or(root);
    let now = now_unix_ms();
    [
        (
            &["rolling", "rolling5h", "rollingUsage", "five_hour"][..],
            "5h",
        ),
        (&["weekly", "weeklyUsage", "seven_day"][..], "7d"),
        (&["monthly", "monthlyUsage", "thirty_day"][..], "30d"),
    ]
    .into_iter()
    .filter_map(move |(keys, label)| {
        keys.iter().find_map(|key| {
            let window = full_obj(usage, key)?;
            let used = full_pct_100(window, &["percent"])
                .or_else(|| full_pct(window, &["usagePercent", "used_percent", "utilization"]))?;
            let keys = &["resetsAt", "reset_at", "resetTime"];
            let reset_unix_ms = full_unix_ms(window, keys)
                .or_else(|| super::detail::first_reset_ms(window, keys))
                .or_else(|| {
                    let seconds = full_num(window, "resetInSec")?;
                    const MAX_OFFSET_SECS: f64 = 10.0 * 365.0 * 86_400.0;
                    if !seconds.is_finite() || !(0.0..=MAX_OFFSET_SECS).contains(&seconds) {
                        return None;
                    }
                    now.checked_add((seconds * 1000.0) as i64)
                });
            Some(AiWindowData {
                label: label.to_owned(),
                used,
                reset_text: format_reset_from_ms_or_dash(reset_unix_ms),
                reset_unix_ms,
            })
        })
    })
}

const OPENCODE_DIAG_NO_WINDOWS: &str = "HTTP 200 but no usage window could be parsed.";
const OPENCODE_DIAG_NO_RESPONSE: &str = "the usage request failed before a response.";

/// Last OpenCode usage diagnostic, so a repeated poll failure does not flood the
/// log. Only outcome text and a secret-free credential source category are
/// stored: never credentials, lengths, prefixes, paths, or response bodies.
static OPENCODE_USAGE_DIAGNOSTIC: Mutex<Option<String>> = Mutex::new(None);

fn format_opencode_usage_diagnostic(source: OpenCodeTokenSource, detail: &str) -> String {
    format!("OpenCode usage (source={}): {detail}", source.as_str())
}

fn record_opencode_usage_diagnostic(last: &mut Option<String>, message: String) -> Option<String> {
    if last.as_deref() == Some(message.as_str()) {
        return None;
    }
    *last = Some(message.clone());
    Some(message)
}

fn opencode_usage_diagnostic(source: OpenCodeTokenSource, detail: &str) {
    let message = format_opencode_usage_diagnostic(source, detail);
    let to_log = {
        let mut last = OPENCODE_USAGE_DIAGNOSTIC
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        record_opencode_usage_diagnostic(&mut last, message)
    };
    if let Some(message) = to_log {
        opentaskbar_core::log::warn(message);
    }
}

fn opencode_usage_diagnostic_for_body(source: OpenCodeTokenSource, body: &str) {
    // Deserializing into `serde_json::Value` avoids typed-value error messages
    // that could quote body contents; `serde_json::Error` only reports syntax
    // position and kind.
    match serde_json::from_str::<serde_json::Value>(body) {
        Ok(_) => opencode_usage_diagnostic(source, OPENCODE_DIAG_NO_WINDOWS),
        Err(error) => {
            opencode_usage_diagnostic(source, &format!("HTTP 200 with invalid JSON: {error}"));
        }
    }
}

fn clear_opencode_usage_diagnostic() {
    let mut last = OPENCODE_USAGE_DIAGNOSTIC
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *last = None;
}

pub fn fetch_ai_snapshot(provider_id: &str) -> AiUsageSnapshot {
    if matches!(provider_id, "aiusage_ollama" | "aiusage_kimi") {
        let detail = fetch_ai_detail(provider_id, false);
        return AiUsageSnapshot {
            has_cred: detail.error.as_deref() != Some("sign_in"),
            balance_text: detail.credits.map(|v| format!("${v:.2}")),
            plan: detail.plan,
            credit_ratio: detail.credit_ratio,
            windows: detail.windows,
            credential_id: detail.credential_id.clone(),
            last_fetch: Some(Instant::now()),
            ..Default::default()
        };
    }
    let (token, extra, opencode_source) = if provider_id == "aiusage_opencode" {
        let Some((token, source)) = read_opencode_token_with_source() else {
            return AiUsageSnapshot {
                has_cred: ai_provider_detected(provider_id),
                last_fetch: Some(Instant::now()),
                ..Default::default()
            };
        };
        (token, None, Some(source))
    } else {
        let Some((token, extra)) = read_provider_token(provider_id) else {
            return AiUsageSnapshot {
                has_cred: provider_id != "aiusage_claude" && ai_provider_detected(provider_id),
                last_fetch: Some(Instant::now()),
                ..Default::default()
            };
        };
        (token, extra, None)
    };
    let auth_hdr = format!("Bearer {token}");
    let mut snap = AiUsageSnapshot {
        has_cred: true,
        credential_id: credential_fingerprint(&token),
        last_fetch: Some(Instant::now()),
        ..Default::default()
    };

    match provider_id {
        "aiusage_deepseek" => {
            let response = super::http::winhttp_auth_get(
                "api.deepseek.com",
                "/user/balance",
                &[("Authorization", &auth_hdr)],
            );
            if matches!(response, Some((401 | 403, _))) {
                snap.has_cred = false;
            }
            if let Some((200, body)) = response
                && let Ok(root) = serde_json::from_str::<serde_json::Value>(&body)
                && let Some(infos) = root.get("balance_infos").and_then(|v| v.as_array())
            {
                for info in infos {
                    if let Some(bal_str) = info.get("total_balance").and_then(|v| v.as_str())
                        && let Ok(bal) = bal_str.parse::<f64>()
                    {
                        let cur = info
                            .get("currency")
                            .and_then(|v| v.as_str())
                            .unwrap_or("USD");
                        let sym = if cur.eq_ignore_ascii_case("USD") {
                            "$"
                        } else {
                            ""
                        };
                        snap.balance_text = Some(if sym.is_empty() {
                            format!("{bal:.2} {cur}")
                        } else {
                            format!("{sym}{bal:.2}")
                        });
                        snap.plan = Some(format!("{bal:.2} {cur}"));
                        break;
                    }
                }
            }
        }
        "aiusage_openrouter" => {
            let response = super::http::winhttp_auth_get(
                "openrouter.ai",
                "/api/v1/credits",
                &[("Authorization", &auth_hdr)],
            );
            if matches!(response, Some((401 | 403, _))) {
                snap.has_cred = false;
            }
            if let Some((200, body)) = response
                && let Ok(root) = serde_json::from_str::<serde_json::Value>(&body)
                && let Some(data) = root.get("data")
                && let (Some(total), Some(usage)) = (
                    data.get("total_credits").and_then(|v| v.as_f64()),
                    data.get("total_usage").and_then(|v| v.as_f64()),
                )
            {
                let rem = (total - usage).max(0.0);
                snap.balance_text = Some(format!("${rem:.2}"));
                snap.plan = Some(loc::t(
                    loc::Key::AiUsageBalanceLeft.args(&[&format!("${rem:.2}")]),
                ));
                snap.credit_ratio = (total > 0.0).then(|| (rem / total).clamp(0.0, 1.0) as f32);
            }
        }
        "aiusage_claude" => {
            let response = super::http::winhttp_auth_get(
                "api.anthropic.com",
                "/api/oauth/usage",
                &[
                    ("Authorization", &auth_hdr),
                    ("anthropic-beta", "oauth-2025-04-20"),
                ],
            );
            if matches!(response, Some((401 | 403, _))) {
                snap.has_cred = false;
            } else {
                snap.plan = extra;
            }
            if let Some((200, body)) = response
                && let Ok(root) = serde_json::from_str::<serde_json::Value>(&body)
            {
                snap.windows.extend(claude_windows(&root));
            }
        }
        "aiusage_codex" => {
            let mut hdrs = vec![("Authorization", auth_hdr.as_str())];
            if let Some(ref acct) = extra
                && !acct.is_empty()
            {
                hdrs.push(("ChatGPT-Account-Id", acct.as_str()));
            }
            let response =
                super::http::winhttp_auth_get("chatgpt.com", "/backend-api/wham/usage", &hdrs);
            if matches!(response, Some((401 | 403, _))) {
                snap.has_cred = false;
            }
            if let Some((200, body)) = response
                && let Ok(root) = serde_json::from_str::<serde_json::Value>(&body)
            {
                snap.windows.extend(codex_windows(&root));
            }
        }
        "aiusage_opencode" => {
            let response = super::http::winhttp_auth_get(
                "opencode.ai",
                "/zen/go/v1/usage",
                &[("Authorization", &auth_hdr)],
            );
            // Diagnose the fetch without ever recording the token, the
            // Authorization header or the response body.
            match response {
                Some((200, body)) => match serde_json::from_str::<serde_json::Value>(&body) {
                    Ok(root) => {
                        let windows: Vec<_> = opencode_windows(&root).collect();
                        if windows.is_empty() {
                            if let Some(source) = opencode_source {
                                opencode_usage_diagnostic(source, OPENCODE_DIAG_NO_WINDOWS);
                            }
                        } else {
                            clear_opencode_usage_diagnostic();
                        }
                        snap.windows.extend(windows);
                    }
                    Err(error) => {
                        if let Some(source) = opencode_source {
                            opencode_usage_diagnostic(
                                source,
                                &format!("HTTP 200 with invalid JSON: {error}"),
                            );
                        }
                    }
                },
                Some((status, _)) => {
                    if matches!(status, 401 | 403) {
                        snap.has_cred = false;
                    }
                    if let Some(source) = opencode_source {
                        opencode_usage_diagnostic(
                            source,
                            &format!("HTTP {status} from the usage endpoint."),
                        );
                    }
                }
                None => {
                    if let Some(source) = opencode_source {
                        opencode_usage_diagnostic(source, OPENCODE_DIAG_NO_RESPONSE);
                    }
                }
            }
        }
        "aiusage_copilot" => {
            let response = super::http::winhttp_auth_get(
                "api.github.com",
                "/copilot_internal/user",
                &[
                    ("Authorization", &auth_hdr),
                    ("Accept", "application/vnd.github+json"),
                ],
            );
            if matches!(response, Some((401 | 403, _))) {
                snap.has_cred = false;
            }
            if let Some((200, body)) = response
                && let Ok(root) = serde_json::from_str::<serde_json::Value>(&body)
                && let Some(window) = copilot_window(&root)
            {
                snap.windows.push(window);
            }
        }
        "aiusage_cursor" => {
            let headers = [
                ("Authorization", auth_hdr.as_str()),
                ("Connect-Protocol-Version", "1"),
                ("Content-Type", "application/json"),
            ];
            let response = super::http::winhttp_auth_json(
                "POST",
                "api2.cursor.sh",
                "/aiserver.v1.DashboardService/GetCurrentPeriodUsage",
                &headers,
                Some("{}"),
            );
            if matches!(response, Some((401 | 403, _, _))) {
                snap.has_cred = false;
            }
            if let Some((200, body, _)) = response
                && let Some(detail) = parse_full_detail(&body, "aiusage_cursor")
            {
                snap.plan = detail.plan;
                snap.windows.push(AiWindowData {
                    label: detail.label,
                    used: detail.used,
                    reset_text: format_reset_from_ms_or_dash(detail.reset_unix_ms),
                    reset_unix_ms: detail.reset_unix_ms,
                });
            }
        }
        _ => {}
    }
    snap
}

pub fn refresh_ai_provider(
    cache: &Arc<Mutex<AiUsageCache>>,
    provider_id: &'static str,
    force: bool,
) {
    refresh_ai_provider_with_spawner(cache, provider_id, force, spawn_named);
}

pub(crate) fn refresh_ai_provider_with_spawner<S>(
    cache: &Arc<Mutex<AiUsageCache>>,
    provider_id: &'static str,
    force: bool,
    spawn: S,
) where
    S: FnOnce(String, Box<dyn FnOnce() + Send + 'static>) -> std::io::Result<()>,
{
    let should = {
        let mut g = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = g.providers.entry(provider_id.to_owned()).or_default();
        let stale = entry
            .last_fetch
            .is_none_or(|t| t.elapsed() >= AI_REFRESH_INTERVAL);
        let take = !entry.loading && (force || stale);
        if take {
            entry.loading = true;
        }
        drop(g);
        take
    };
    if !should {
        return;
    }
    let worker_cache = Arc::clone(cache);
    let spawned = spawn(
        format!("otb-{provider_id}"),
        Box::new(move || {
            let snap = fetch_ai_snapshot(provider_id);
            let now_ms = unix_now_ms();
            if snap.has_readings() {
                record_ai_provider_refresh(provider_id, now_ms);
            } else if !snap.has_cred {
                clear_ai_provider_refresh(provider_id);
            }
            let mut g = worker_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let merged = merge_ai_snapshot(g.providers.get(provider_id), snap, now_ms);
            g.providers.insert(provider_id.to_owned(), merged);
            drop(g);
        }),
    )
    .is_ok();
    if !spawned {
        let mut g = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(entry) = g.providers.get_mut(provider_id) {
            // Clear `loading` so future refreshes are not permanently wedged, and stamp
            // `last_fetch` so 1 Hz polling respects the 300 s cooldown while `force = true`
            // can still retry immediately.
            entry.loading = false;
            entry.last_fetch = Some(Instant::now());
        }
        drop(g);
    }
}

/// Checks whether credentials or a CLI installation exist for `provider_id`.
pub fn ai_provider_detected(provider_id: &str) -> bool {
    let probe = ai_auth_probe(provider_id);
    probe.has_token || probe.cli_installed
}

/// Retries a full-detail request with exponential backoff and honours `Retry-After` on 5xx.
/// Network errors and 5xx responses are retried up to three times; the final response (including
/// its `Retry-After`) is returned so the flyout can show the rate-limit note.
pub fn winhttp_json_with_retry(
    method: &str,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Option<(u32, String, Option<u32>)> {
    let mut last = None;
    for attempt in 0..3u32 {
        last = super::http::winhttp_auth_json(method, host, path, headers, body);
        // `Retry-After` only *sets the delay*; it never turns a successful response into a retry.
        let retryable = last
            .as_ref()
            .is_none_or(|(status, _, _)| is_retryable_status(*status));
        if !retryable || attempt == 2 {
            break;
        }
        let delay = last
            .as_ref()
            .and_then(|(_, _, retry)| *retry)
            .map_or(500u64 * (1u64 << attempt), |secs| u64::from(secs) * 1000)
            .min(15_000);
        std::thread::sleep(std::time::Duration::from_millis(delay));
    }
    last
}

/// Synchronous full-detail fetch for one AI provider (`ai_fetch_full(id)`).
///
/// Reads credentials from the same DPAPI/CLI stores as `fetch_ai_snapshot`, performs the
/// provider request and returns a fully parsed `AiFullDetail` (never panics; errors are
/// carried in `AiFullDetail::error`).
pub fn ai_fetch_full(id: &str) -> AiFullDetail {
    fetch_ai_detail(id, true)
}

fn append_ollama_usage(detail: &mut AiFullDetail, body: &str) {
    let Ok(root) = serde_json::from_str::<serde_json::Value>(body) else {
        return;
    };
    let totals = &root["totals"];
    for (key, label) in [
        ("request_count", "AiUsageRequests"),
        ("input_tokens", "AiUsageInputTokens"),
        ("cached_input_tokens", "AiUsageCachedTokens"),
        ("output_tokens", "AiUsageOutputTokens"),
    ] {
        if let Some(value) = totals[key].as_u64() {
            detail
                .balance_rows
                .push((loc::t(label).to_owned(), value.to_string()));
        }
    }
    if let Some(usd) = totals["usage_usd"].as_f64() {
        detail.balance_rows.push((
            loc::t(loc::Key::AiUsageDailySpend).to_owned(),
            format!("${usd:.5}"),
        ));
    }
}

static OLLAMA_RETRY_AT: Mutex<Option<Instant>> = Mutex::new(None);
static KIMI_RETRY_AT: Mutex<Option<Instant>> = Mutex::new(None);

fn balance_request(
    cooldown: &Mutex<Option<Instant>>,
    request: impl FnOnce() -> Option<(u32, String, Option<u32>)>,
) -> Option<(u32, String, Option<u32>)> {
    if let Some(remaining) = cooldown
        .lock()
        .ok()
        .and_then(|guard| guard.and_then(|at| at.checked_duration_since(Instant::now())))
    {
        return Some((
            429,
            String::new(),
            Some(remaining.as_secs().saturating_add(1) as u32),
        ));
    }
    let response = request();
    if let Some((429, _, retry)) = &response
        && let Ok(mut at) = cooldown.lock()
    {
        *at = Some(Instant::now() + ai_full_retry_delay(*retry));
    }
    response
}

fn fetch_ai_detail(id: &str, include_usage: bool) -> AiFullDetail {
    let detail = fetch_ai_detail_inner(id, include_usage);
    if detail.error.is_none() {
        record_ai_provider_refresh(id, unix_now_ms());
    } else if detail.error.as_deref() == Some("sign_in") {
        clear_ai_provider_refresh(id);
    }
    detail
}

fn fetch_ai_detail_inner(id: &str, include_usage: bool) -> AiFullDetail {
    let provider = id.to_ascii_lowercase();
    let mut out = AiFullDetail {
        provider_id: id.to_owned(),
        label: "5h".to_owned(),
        reset_text: "–".to_owned(),
        ..Default::default()
    };

    if provider == "aiusage_cursor" || provider == "cursor" {
        let Some(token) = read_provider_token("aiusage_cursor").map(|(t, _)| t) else {
            out.error = Some("sign_in".to_owned());
            return out;
        };
        out.credential_id
            .clone_from(&credential_fingerprint(&token));
        let auth = format!("Bearer {token}");
        let headers = [
            ("Authorization", auth.as_str()),
            ("Connect-Protocol-Version", "1"),
            ("Content-Type", "application/json"),
        ];
        let Some((status, body, retry)) = winhttp_json_with_retry(
            "POST",
            "api2.cursor.sh",
            "/aiserver.v1.DashboardService/GetCurrentPeriodUsage",
            &headers,
            Some("{}"),
        ) else {
            out.error = Some("load".to_owned());
            return out;
        };
        out.retry_after_secs = retry;
        if status == 401 || status == 403 {
            out.error = Some("sign_in".to_owned());
            return out;
        }
        if status == 429 {
            out.error = Some("rate_limited".to_owned());
            return out;
        }
        if status != 200 {
            out.error = Some("load".to_owned());
            return out;
        }
        let plan_body = super::http::winhttp_auth_json(
            "POST",
            "api2.cursor.sh",
            "/aiserver.v1.DashboardService/GetPlanInfo",
            &headers,
            Some("{}"),
        )
        .filter(|(st, _, _)| *st == 200)
        .map(|(_, b, _)| b);
        let merged = if let Some(plan) = plan_body {
            let mut root: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            if let Ok(pv) = serde_json::from_str::<serde_json::Value>(&plan)
                && let Some(obj) = root.as_object_mut()
            {
                for (k, v) in pv.as_object().cloned().unwrap_or_default() {
                    obj.entry(k).or_insert(v);
                }
            }
            serde_json::to_string(&root).unwrap_or(body)
        } else {
            body
        };
        let mut detail = parse_full_detail(&merged, "aiusage_cursor").unwrap_or(AiFullDetail {
            provider_id: id.to_owned(),
            error: Some("load".to_owned()),
            ..out.clone()
        });
        detail.credential_id.clone_from(&out.credential_id);
        return detail;
    }

    let (host, path, extra_headers): (&str, &str, Vec<(&str, String)>) = match provider.as_str() {
        "aiusage_claude" | "claude" => (
            "api.anthropic.com",
            "/api/oauth/usage",
            vec![("anthropic-beta", "oauth-2025-04-20".to_owned())],
        ),
        "aiusage_codex" | "codex" => ("chatgpt.com", "/backend-api/wham/usage", Vec::new()),
        "aiusage_opencode" | "opencode" => ("opencode.ai", "/zen/go/v1/usage", Vec::new()),
        "aiusage_copilot" | "copilot" => (
            "api.github.com",
            "/copilot_internal/user",
            vec![("Accept", "application/vnd.github+json".to_owned())],
        ),
        "aiusage_kimi" | "kimi" => ("api.moonshot.ai", "/v1/users/me/balance", Vec::new()),
        "aiusage_ollama" | "ollama" => ("ollama.com", "/api/balance", Vec::new()),
        "aiusage_deepseek" | "deepseek" => ("api.deepseek.com", "/user/balance", Vec::new()),
        "aiusage_openrouter" | "openrouter" => ("openrouter.ai", "/api/v1/credits", Vec::new()),
        _ => {
            out.error = Some("unknown_provider".to_owned());
            return out;
        }
    };
    let (token, account, opencode_source) =
        if matches!(provider.as_str(), "aiusage_opencode" | "opencode") {
            let Some((token, source)) = read_opencode_token_with_source() else {
                out.error = Some("sign_in".to_owned());
                return out;
            };
            (token, None, Some(source))
        } else {
            let Some((token, account)) = read_provider_token(&provider) else {
                out.error = Some("sign_in".to_owned());
                return out;
            };
            (token, account, None)
        };
    out.credential_id
        .clone_from(&credential_fingerprint(&token));
    let auth = format!("Bearer {token}");
    let account = account.filter(|a| !a.is_empty());
    let mut headers: Vec<(&str, &str)> = vec![("Authorization", &auth)];
    for (k, v) in &extra_headers {
        headers.push((k, v.as_str()));
    }
    if let Some(acct) = &account {
        headers.push(("ChatGPT-Account-Id", acct.as_str()));
    }
    let request = || winhttp_json_with_retry("GET", host, path, &headers, None);
    let response = match host {
        "ollama.com" => balance_request(&OLLAMA_RETRY_AT, request),
        "api.moonshot.ai" => balance_request(&KIMI_RETRY_AT, request),
        _ => request(),
    };
    let Some((status, body, retry)) = response else {
        if let Some(source) = opencode_source {
            opencode_usage_diagnostic(source, OPENCODE_DIAG_NO_RESPONSE);
        }
        out.error = Some("load".to_owned());
        return out;
    };
    out.retry_after_secs = retry;
    if status != 200 {
        if let Some(source) = opencode_source {
            opencode_usage_diagnostic(source, &format!("HTTP {status} from the usage endpoint."));
        }
        out.error = Some(
            match status {
                401 | 403 => "sign_in",
                429 => "rate_limited",
                _ => "load",
            }
            .to_owned(),
        );
        return out;
    }
    let mut detail = if let Some(detail) = parse_full_detail(&body, &provider) {
        if opencode_source.is_some() {
            clear_opencode_usage_diagnostic();
        }
        detail
    } else {
        if let Some(source) = opencode_source {
            opencode_usage_diagnostic_for_body(source, &body);
        }
        AiFullDetail {
            provider_id: id.to_owned(),
            error: Some("load".to_owned()),
            ..out.clone()
        }
    };
    detail.credential_id.clone_from(&out.credential_id);
    if include_usage
        && host == "ollama.com"
        && detail.error.is_none()
        && let Some((status, body, retry)) = balance_request(&OLLAMA_RETRY_AT, || {
            winhttp_json_with_retry("GET", host, "/api/usage?range=24h", &headers, None)
        })
    {
        if status == 200 {
            append_ollama_usage(&mut detail, &body);
        } else if status == 429 {
            detail.retry_after_secs = Some(retry.unwrap_or(60));
        }
    }
    detail
}

/// Runs a live connection test for `provider_id`, returning `(true, summary)` on success or
/// `(false, error_reason)` on failure.
pub fn test_ai_connection(provider_id: &str) -> (bool, String) {
    let Some(canonical) = canonical_ai_provider_id(provider_id) else {
        return (false, loc::t(loc::Key::AiUsageUnknownProvider).to_owned());
    };
    let meta = ai_provider_meta(canonical);
    let probe = ai_auth_probe(canonical);
    let detail = ai_fetch_full(canonical);
    if let Some(err) = &detail.error {
        let reason = match err.as_str() {
            "sign_in" => {
                if !probe.has_token
                    || (canonical == "aiusage_claude" && probe.source == AiAuthSource::CliFile)
                {
                    let hint = meta.map_or(probe.env_var_hint, |m| m.signin_hint);
                    format!(
                        "{} ({hint})",
                        loc::t(loc::Key::AiUsageAccountSignInRequired)
                    )
                } else {
                    format!(
                        "{} (401/403)",
                        loc::t(loc::Key::AiUsageAccountSignInRequired)
                    )
                }
            }
            "rate_limited" => match detail.retry_after_secs {
                Some(secs) => format!(
                    "{} ({})",
                    loc::t(loc::Key::ErrorAiUsageRateLimited),
                    loc::t(loc::Key::AiUsageRetryAfter.args(&[&secs.to_string()]))
                ),
                None => loc::t(loc::Key::ErrorAiUsageRateLimited).to_owned(),
            },
            "unknown_provider" => loc::t(loc::Key::AiUsageUnknownProvider).to_owned(),
            _ => loc::t(loc::Key::ErrorAiUsageLoad).to_owned(),
        };
        return (false, reason);
    }

    let pct = (detail.used * 100.0).round() as u32;
    let pct_str = loc::t(loc::Key::Percent.args(&[&pct.to_string()]));
    let mut parts = vec![loc::t(loc::Key::AiUsageAccountConnected)];
    if let Some(plan) = detail.plan.as_deref().filter(|p| !p.is_empty()) {
        parts.push(plan);
    }
    if matches!(
        canonical,
        "aiusage_deepseek" | "aiusage_kimi" | "aiusage_ollama" | "aiusage_openrouter"
    ) {
        if detail.plan.is_none()
            && let Some(credits) = detail.credits
        {
            return (
                true,
                [parts.join(" · "), format!("${credits:.2}")].join(" · "),
            );
        }
    } else if !detail.label.is_empty() {
        return (
            true,
            format!("{} · {} {pct_str}", parts.join(" · "), detail.label),
        );
    } else {
        parts.push(&pct_str);
    }
    (true, parts.join(" · "))
}

#[cfg(test)]
#[path = "../../tests/unit/ai_identity_tests.rs"]
mod identity_tests;

// ============================================================================================
// GPU meter (`SystemSensors` GPU Engine counter + WMI thermal zone).
// ============================================================================================
