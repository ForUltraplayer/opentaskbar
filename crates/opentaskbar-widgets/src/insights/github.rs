//! Contribution calendar layout and fetch gating.

use std::time::{Duration, Instant};

/// Minimum interval between successful contribution calendar refreshes (30 minutes).
pub const CONTRIBUTION_POLL_INTERVAL: Duration = Duration::from_mins(30);
/// Initial failure retry delay before exponential backoff.
pub const CONTRIBUTION_BASE_BACKOFF: Duration = Duration::from_mins(5);
/// Upper bound on failure retry backoff.
pub const CONTRIBUTION_MAX_BACKOFF: Duration = Duration::from_hours(1);
/// Number of weekday rows in the contribution heatmap.
pub const HEATMAP_ROWS: u8 = 7;
/// Maximum number of week columns rendered in the flyout heatmap.
pub const HEATMAP_MAX_COLS: u8 = 20;

/// Decision returned by [`evaluate_fetch_gate`] for a contribution calendar poll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContributionFetchGate {
    Fetch,
    SettingOff,
    WidgetDisabled,
    DelegatedToActivityWidget,
    NoCredential,
    Offline,
    InFlight,
    TooSoon,
}

/// Inputs to [`evaluate_fetch_gate`].
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools)] // independent request conditions, not a state machine
pub struct ContributionGateInput {
    pub setting_enabled: bool,
    pub widget_enabled: bool,
    pub activity_widget_enabled: bool,
    pub has_credential: bool,
    pub remote_allowed: bool,
    pub in_flight: bool,
    pub now: Instant,
    pub next_allowed: Option<Instant>,
}

/// Pure request gate for background contribution calendar fetches.
#[must_use]
pub fn evaluate_fetch_gate(input: ContributionGateInput) -> ContributionFetchGate {
    if !input.setting_enabled {
        return ContributionFetchGate::SettingOff;
    }
    if !input.widget_enabled {
        return ContributionFetchGate::WidgetDisabled;
    }
    if input.activity_widget_enabled {
        return ContributionFetchGate::DelegatedToActivityWidget;
    }
    if !input.has_credential {
        return ContributionFetchGate::NoCredential;
    }
    if !input.remote_allowed {
        return ContributionFetchGate::Offline;
    }
    if input.in_flight {
        return ContributionFetchGate::InFlight;
    }
    if input.next_allowed.is_some_and(|next| input.now < next) {
        return ContributionFetchGate::TooSoon;
    }
    ContributionFetchGate::Fetch
}

/// Exponential backoff after failed contribution fetches, respecting any rate-limit hint.
#[must_use]
pub fn next_retry_delay(failures: u8, rate_limit: Option<Duration>) -> Duration {
    if let Some(delay) = rate_limit {
        return delay.clamp(CONTRIBUTION_BASE_BACKOFF, CONTRIBUTION_MAX_BACKOFF);
    }
    let shift = u32::from(failures.saturating_sub(1)).min(4);
    let secs = CONTRIBUTION_BASE_BACKOFF
        .as_secs()
        .saturating_mul(1u64 << shift)
        .min(CONTRIBUTION_MAX_BACKOFF.as_secs());
    Duration::from_secs(secs)
}

/// Validated heatmap grid payload for the contribution calendar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContributionGrid {
    pub rows: u8,
    pub cols: u8,
    pub cells: Vec<u8>,
    pub total: u64,
}

/// Normalizes contribution intensity cells into a `7 x cols` grid (up to 20 weeks).
/// An all-zero calendar is valid data and returns `Some`.
#[must_use]
pub fn build_contribution_grid(flyout_cells: &[u8], total: u64) -> Option<ContributionGrid> {
    let rows = usize::from(HEATMAP_ROWS);
    if flyout_cells.len() < rows {
        return None;
    }
    let cols = (flyout_cells.len() / rows).min(usize::from(HEATMAP_MAX_COLS));
    let take = cols * rows;
    let start = flyout_cells.len() - take;
    let cells = flyout_cells[start..]
        .iter()
        .map(|&level| level.min(4))
        .collect();
    Some(ContributionGrid {
        rows: HEATMAP_ROWS,
        cols: cols as u8,
        cells,
        total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input(now: Instant) -> ContributionGateInput {
        ContributionGateInput {
            setting_enabled: true,
            widget_enabled: true,
            activity_widget_enabled: false,
            has_credential: true,
            remote_allowed: true,
            in_flight: false,
            now,
            next_allowed: None,
        }
    }

    #[test]
    fn request_gate_blocks_setting_off_no_credential_offline_and_too_soon() {
        let now = Instant::now();
        assert_eq!(
            evaluate_fetch_gate(base_input(now)),
            ContributionFetchGate::Fetch
        );

        let mut off = base_input(now);
        off.setting_enabled = false;
        assert_eq!(evaluate_fetch_gate(off), ContributionFetchGate::SettingOff);

        let mut no_cred = base_input(now);
        no_cred.has_credential = false;
        assert_eq!(
            evaluate_fetch_gate(no_cred),
            ContributionFetchGate::NoCredential
        );

        let mut offline = base_input(now);
        offline.remote_allowed = false;
        assert_eq!(evaluate_fetch_gate(offline), ContributionFetchGate::Offline);

        let mut too_soon = base_input(now);
        too_soon.next_allowed = Some(now + Duration::from_secs(60));
        assert_eq!(
            evaluate_fetch_gate(too_soon),
            ContributionFetchGate::TooSoon
        );

        let mut delegated = base_input(now);
        delegated.activity_widget_enabled = true;
        assert_eq!(
            evaluate_fetch_gate(delegated),
            ContributionFetchGate::DelegatedToActivityWidget
        );
    }

    #[test]
    fn retry_backoff_grows_and_clamps() {
        assert_eq!(next_retry_delay(1, None), Duration::from_mins(5));
        assert_eq!(next_retry_delay(2, None), Duration::from_mins(10));
        assert_eq!(next_retry_delay(3, None), Duration::from_mins(20));
        assert_eq!(next_retry_delay(10, None), CONTRIBUTION_MAX_BACKOFF);
        assert_eq!(
            next_retry_delay(1, Some(Duration::from_secs(120))),
            CONTRIBUTION_BASE_BACKOFF
        );
    }

    #[test]
    fn all_zero_calendar_is_valid_grid_data() {
        let zeros = vec![0u8; 140];
        let grid = build_contribution_grid(&zeros, 0).expect("all-zero calendar is valid");
        assert_eq!(grid.rows, 7);
        assert_eq!(grid.cols, 20);
        assert_eq!(grid.cells.len(), 140);
        assert_eq!(grid.total, 0);
        assert!(grid.cells.iter().all(|&c| c == 0));

        assert_eq!(build_contribution_grid(&[0, 1, 2], 0), None);
    }
}
