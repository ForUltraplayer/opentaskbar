//! Best-effort redaction for free-form diagnostic text.
//!
//! This is defence in depth, not a privacy guarantee: a log line can contain
//! data no pattern list anticipates. The manifest and the Settings UI say so
//! explicitly; users are expected to review a package before sharing it.
//!
//! Rules, applied in order:
//! 1. URL user-info, fragments and sensitive query values are redacted on the
//!    raw text, while the URL structure is still intact.
//! 2. Known identity terms from the environment (user, machine, home and
//!    other well-known folders) are replaced by stable placeholders.
//! 3. UNC and drive-letter paths become `<unc-path>` / `<path>`.
//! 4. `key=value` assignments with a sensitive key are redacted.

use std::path::Path;

/// Placeholder for the current user's account name.
pub const USER_PLACEHOLDER: &str = "<user>";
/// Placeholder for the machine name.
pub const MACHINE_PLACEHOLDER: &str = "<machine>";
/// Placeholder for a drive-letter path.
pub const PATH_PLACEHOLDER: &str = "<path>";
/// Placeholder for a UNC path.
pub const UNC_PLACEHOLDER: &str = "<unc-path>";
/// Placeholder for a redacted value.
pub const REDACTED: &str = "<redacted>";

/// Environment-derived replacement list. Terms shorter than two characters
/// are ignored so a one-letter account name cannot shred every line.
#[derive(Clone, Debug, Default)]
pub struct RedactionTerms {
    /// `(needle, placeholder)` sorted by descending needle length.
    replacements: Vec<(String, &'static str)>,
}

impl RedactionTerms {
    /// Collects the current process environment. Missing variables simply
    /// remove that rule; redaction still applies to paths and URLs.
    #[must_use]
    pub fn from_environment() -> Self {
        let var = |name: &str| std::env::var_os(name).map(std::path::PathBuf::from);
        let home = var("USERPROFILE").or_else(|| var("HOME"));
        let user = std::env::var("USERNAME")
            .ok()
            .filter(|name| !name.trim().is_empty())
            .or_else(|| {
                home.as_deref()
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned())
            });
        let machine = std::env::var("COMPUTERNAME").ok();
        Self::new(
            user.as_deref(),
            machine.as_deref(),
            home.as_deref(),
            var("LOCALAPPDATA").as_deref(),
            var("APPDATA").as_deref(),
            var("TEMP").as_deref(),
        )
    }

    /// Explicit terms for tests and callers that already resolved the paths.
    #[must_use]
    pub fn new(
        user: Option<&str>,
        machine: Option<&str>,
        home: Option<&Path>,
        local_app_data: Option<&Path>,
        roaming_app_data: Option<&Path>,
        temp: Option<&Path>,
    ) -> Self {
        let mut replacements = Vec::new();
        let mut add = |needle: String, placeholder: &'static str| {
            if needle.chars().count() >= 2 {
                replacements.push((needle, placeholder));
            }
        };
        if let Some(home) = home {
            add(home.to_string_lossy().into_owned(), "<home>");
            add(home.to_string_lossy().replace('\\', "/"), "<home>");
        }
        if let Some(path) = local_app_data {
            add(path.to_string_lossy().into_owned(), "<localappdata>");
            add(path.to_string_lossy().replace('\\', "/"), "<localappdata>");
        }
        if let Some(path) = roaming_app_data {
            add(path.to_string_lossy().into_owned(), "<appdata>");
            add(path.to_string_lossy().replace('\\', "/"), "<appdata>");
        }
        if let Some(path) = temp {
            add(path.to_string_lossy().into_owned(), "<temp>");
            add(path.to_string_lossy().replace('\\', "/"), "<temp>");
        }
        if let Some(user) = user {
            add(user.to_owned(), USER_PLACEHOLDER);
        }
        if let Some(machine) = machine {
            add(machine.to_owned(), MACHINE_PLACEHOLDER);
        }
        // Longest first so `C:\Users\alice` wins over `alice`.
        replacements.sort_by_key(|replacement| std::cmp::Reverse(replacement.0.len()));
        replacements.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
        Self { replacements }
    }

    /// Redacts one text fragment. Always returns valid UTF-8.
    #[must_use]
    pub fn redact(&self, text: &str) -> String {
        // URLs first: identity placeholders contain `<`/`>`, which end a URL
        // token, so substituting terms earlier would hide the URL structure.
        let mut out = redact_urls(text);
        for (needle, placeholder) in &self.replacements {
            out = replace_term(&out, needle, placeholder);
        }
        out = redact_paths(&out);
        redact_sensitive_assignments(&out)
    }
}

fn replace_term(haystack: &str, needle: &str, replacement: &str) -> String {
    if needle.is_empty() || !haystack.to_lowercase().contains(&needle.to_lowercase()) {
        return haystack.to_owned();
    }
    if !needle.is_ascii() {
        return haystack.replace(needle, replacement);
    }
    let mut out = String::with_capacity(haystack.len());
    let bytes = haystack.as_bytes();
    let needle = needle.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let end = index + needle.len();
        if end <= bytes.len()
            && haystack.is_char_boundary(index)
            && haystack.is_char_boundary(end)
            && bytes[index..end].eq_ignore_ascii_case(needle)
        {
            out.push_str(replacement);
            index = end;
        } else {
            let ch = haystack[index..].chars().next().unwrap_or('\u{fffd}');
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

fn is_path_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\'' | '`' | ',' | ';' | ')' | ']' | '}' | '>' | '|' | '\n' | '\r'
        )
}

/// Replaces UNC and drive-letter paths with placeholders. Runs on UTF-8 char
/// boundaries only, so non-ASCII path components stay valid.
fn redact_paths(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        // A path starts at a token boundary: `C:` inside `https://` is a URL
        // scheme, not a drive, and the `//` after a scheme colon is not a
        // share. Without this, the whole URL would be replaced as a path and
        // the URL redactor would never see it.
        let previous = out.chars().last();
        let token_start = previous.is_none_or(|ch| !ch.is_ascii_alphanumeric());
        let after_colon = previous == Some(':');
        let path = unc_path_len(rest)
            .filter(|_| token_start && !after_colon)
            .or_else(|| drive_path_len(rest).filter(|_| token_start));
        if let Some(consumed) = path {
            out.push_str(if rest.starts_with("\\\\") || rest.starts_with("//") {
                UNC_PLACEHOLDER
            } else {
                PATH_PLACEHOLDER
            });
            // Keep a trailing separator out of the placeholder so punctuation
            // such as a closing quote still reads naturally.
            index += consumed;
        } else {
            let ch = rest.chars().next().unwrap_or('\u{fffd}');
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

fn unc_path_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let starts = bytes.starts_with(b"\\\\") || bytes.starts_with(b"//");
    if !starts {
        return None;
    }
    // `\\?\` and `\\.\` are extended device paths, not network shares, but
    // they are just as personal and are redacted the same way.
    let mut len = 0;
    for ch in text.chars() {
        if len > 0 && is_path_delimiter(ch) {
            break;
        }
        len += ch.len_utf8();
    }
    (len > 2).then_some(len)
}

fn drive_path_len(text: &str) -> Option<usize> {
    let mut chars = text.chars();
    let drive = chars.next()?;
    if !drive.is_ascii_alphabetic() {
        return None;
    }
    if chars.next()? != ':' {
        return None;
    }
    if !matches!(chars.next()?, '\\' | '/') {
        return None;
    }
    let mut len = 0;
    for ch in text.chars() {
        if len > 0 && is_path_delimiter(ch) {
            break;
        }
        len += ch.len_utf8();
    }
    Some(len)
}

/// Redacts URL user-info, fragments and sensitive query values. Non-sensitive
/// query parameters and the scheme/host/path stay readable for support.
fn redact_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let bytes = rest.as_bytes();
        let scheme_len = if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
            8
        } else if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
            7
        } else {
            0
        };
        if scheme_len == 0 {
            let ch = rest.chars().next().unwrap_or('\u{fffd}');
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        let mut end = scheme_len;
        for ch in rest[scheme_len..].chars() {
            if ch.is_whitespace() || matches!(ch, '"' | '\'' | '<' | '>' | ')' | ']' | '}') {
                break;
            }
            end += ch.len_utf8();
        }
        out.push_str(&sanitize_url(&rest[..end]));
        index += end;
    }
    out
}

fn sanitize_url(url: &str) -> String {
    let (url, fragment) = match url.split_once('#') {
        Some((url, fragment)) => (url, Some(fragment)),
        None => (url, None),
    };
    let (base, query) = match url.split_once('?') {
        Some((base, query)) => (base, Some(query)),
        None => (url, None),
    };
    // Drop `user:password@` before the host.
    let base = match base.split_once("://") {
        Some((scheme, rest)) => match rest.split_once('@') {
            Some((_userinfo, host)) => format!("{scheme}://{REDACTED}@{host}"),
            None => base.to_owned(),
        },
        None => base.to_owned(),
    };
    let mut out = base;
    if let Some(query) = query {
        let pairs: Vec<String> = query
            .split('&')
            .map(|pair| {
                let Some((key, value)) = pair.split_once('=') else {
                    return pair.to_owned();
                };
                if is_sensitive_param(key) || looks_like_token(value) {
                    format!("{key}={REDACTED}")
                } else {
                    pair.to_owned()
                }
            })
            .collect();
        out.push('?');
        out.push_str(&pairs.join("&"));
    }
    if fragment.is_some() {
        out.push('#');
        out.push_str(REDACTED);
    }
    out
}

fn is_sensitive_param(key: &str) -> bool {
    let key = key.trim().to_ascii_lowercase();
    matches!(
        key.as_str(),
        "password"
            | "passwd"
            | "pwd"
            | "secret"
            | "token"
            | "api_key"
            | "apikey"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "auth"
            | "authorization"
            | "cookie"
            | "session"
            | "sig"
            | "signature"
            | "code"
            | "key"
    ) || key.ends_with("_token")
        || key.ends_with("_secret")
        || key.ends_with("_key")
}

/// Opaque values (long, no spaces) are treated as credentials even under a
/// benign key such as `state` or `data`.
fn looks_like_token(value: &str) -> bool {
    value.len() >= 24
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~' | '%' | '+'))
}

/// Redacts `key=value` pairs in structured log lines. Only `=` is handled so
/// registry paths and prose are left alone; JSON-style `"key": "value"` pairs
/// are covered by the URL/identity rules when they contain personal data.
fn redact_sensitive_assignments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let ch = rest.chars().next().unwrap_or('\u{fffd}');
        if !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')) {
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        // Consume the whole identifier run once; the previous version retried
        // the run from every character, which was quadratic on a long token.
        let key_start = index;
        let mut key_end = index;
        for key_ch in text[key_start..].chars() {
            if !(key_ch.is_ascii_alphanumeric() || matches!(key_ch, '_' | '-' | '.')) {
                break;
            }
            key_end += key_ch.len_utf8();
        }
        if text[key_end..].starts_with('=') && is_sensitive_param(&text[key_start..key_end]) {
            out.push_str(&text[key_start..=key_end]);
            out.push_str(REDACTED);
            index = key_end + 1;
            if text[index..].starts_with(REDACTED) {
                // Already redacted by the URL pass: consume the placeholder as
                // a whole so its closing `>` is not treated as a delimiter.
                index += REDACTED.len();
            } else {
                for value_ch in text[index..].chars() {
                    if is_path_delimiter(value_ch) || matches!(value_ch, '&' | '#' | '=') {
                        break;
                    }
                    index += value_ch.len_utf8();
                }
            }
        } else {
            out.push_str(&text[key_start..key_end]);
            index = key_end;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terms() -> RedactionTerms {
        RedactionTerms::new(
            Some("alice"),
            Some("DESKTOP-ABC"),
            Some(Path::new(r"C:\Users\alice")),
            Some(Path::new(r"C:\Users\alice\AppData\Local")),
            Some(Path::new(r"C:\Users\alice\AppData\Roaming")),
            Some(Path::new(r"C:\Users\alice\AppData\Local\Temp")),
        )
    }

    #[test]
    fn identity_terms_are_case_insensitive_for_ascii() {
        let redacted = terms().redact("user=ALICE host=desktop-abc");
        assert_eq!(redacted, "user=<user> host=<machine>");
    }

    #[test]
    fn home_path_wins_over_the_bare_user_name() {
        let redacted = terms().redact(r"failed to open C:\Users\alice\settings.json");
        assert_eq!(redacted, r"failed to open <home>\settings.json");
        assert!(!redacted.contains("alice"));
    }

    #[test]
    fn forward_slash_home_paths_are_redacted_too() {
        let redacted = terms().redact("file:///C:/Users/alice/AppData/Local/Temp/x.txt");
        assert!(!redacted.contains("alice"), "{redacted}");
    }

    #[test]
    fn drive_and_unc_paths_are_replaced() {
        let redacted = terms()
            .redact(r"source D:\projects\secret\a.rs and \\fileserver\share\private.txt done");
        assert_eq!(redacted, "source <path> and <unc-path> done");
    }

    #[test]
    fn extended_device_paths_are_redacted_as_unc() {
        let redacted = terms().redact(r"opened \\?\C:\Users\alice\very\long\path.log");
        assert!(!redacted.contains("alice"), "{redacted}");
        assert!(redacted.contains(UNC_PLACEHOLDER), "{redacted}");
    }

    #[test]
    fn url_userinfo_fragment_and_sensitive_query_values_are_redacted() {
        let redacted = terms().redact(
            "GET https://alice:hunter2@example.com/cb?code=abc123&state=ok#access_token=xyz",
        );
        assert_eq!(
            redacted,
            "GET https://<redacted>@example.com/cb?code=<redacted>&state=ok#<redacted>"
        );
        assert!(!redacted.contains("hunter2"));
        assert!(!redacted.contains("abc123"));
    }

    #[test]
    fn opaque_query_values_are_redacted_even_under_benign_keys() {
        let redacted = redact_urls("https://example.com/x?data=abcdefghijklmnopqrstuvwxyz012345");
        assert_eq!(redacted, "https://example.com/x?data=<redacted>");
    }

    #[test]
    fn sensitive_assignments_are_redacted() {
        let redacted = terms().redact("EVENT Auth token=abc123 password=hunter2 ok=1");
        assert_eq!(
            redacted,
            "EVENT Auth token=<redacted> password=<redacted> ok=1"
        );
    }

    #[test]
    fn short_values_and_ordinary_keys_survive() {
        let redacted = terms().redact("state=ok seq=12 dock_hotkey=Ctrl+Space");
        assert_eq!(redacted, "state=ok seq=12 dock_hotkey=Ctrl+Space");
    }

    #[test]
    fn non_ascii_terms_and_text_stay_valid_utf8() {
        let redaction = RedactionTerms::new(
            Some("Şükrü"),
            None,
            Some(Path::new(r"C:\Users\Şükrü")),
            None,
            None,
            None,
        );
        let redacted = redaction.redact(r"Şükrü opened C:\Users\Şükrü\notes.txt — tamam");
        assert_eq!(redacted, "<user> opened <home>\\notes.txt — tamam");
    }

    #[test]
    fn empty_terms_leave_text_alone() {
        let redaction = RedactionTerms::default();
        assert_eq!(redaction.redact("plain message 123"), "plain message 123");
    }

    #[test]
    fn long_identifier_runs_are_scanned_once() {
        // A hostile 100 KiB token must not make the assignment scanner
        // quadratic; the previous per-character retry took effectively forever.
        let long = "a".repeat(100_000);
        let output = redact_sensitive_assignments(&long);
        assert_eq!(output.len(), long.len());
    }

    #[test]
    fn single_character_terms_are_ignored() {
        let redaction = RedactionTerms::new(Some("a"), Some("b"), None, None, None, None);
        assert_eq!(redaction.redact("a normal sentence"), "a normal sentence");
    }
}
