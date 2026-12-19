//! Opt-in, bounded input tracing shared by the Dock and shell layers.
//!
//! Disabled unless `OPENTASKBAR_INPUT_TRACE` is set to a non-zero value
//! (checked once). Callers only record user-paced transitions - button,
//! activation, capture, region - never pointer motion, window content or text,
//! so an enabled session stays a few hundred lines in the shared log.

use std::sync::OnceLock;

/// Whether tracing was requested for this process.
pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("OPENTASKBAR_INPUT_TRACE").is_ok_and(|value| {
            let value = value.trim();
            !value.is_empty() && value != "0"
        })
    })
}

/// Records one trace line as an `InputTrace` shell event with `action` first.
pub fn event(action: &str, fields: &[(&str, String)]) {
    if !enabled() {
        return;
    }
    let mut all: Vec<(&str, String)> = Vec::with_capacity(fields.len() + 1);
    all.push(("action", action.to_owned()));
    all.extend(fields.iter().cloned());
    crate::log::event("InputTrace", &all);
}
