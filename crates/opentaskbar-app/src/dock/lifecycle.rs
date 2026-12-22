use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum ShutdownReason {
    SystemShutdown = 16,
    WindowClose,
    ExternalQuit,
    RestoreTaskbar,
    UserExit,
    UnexpectedMessageLoopExit,
    MessageLoopFailure,
    DockInitializationFailed,
    Update,
}

impl ShutdownReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::SystemShutdown => "WM_ENDSESSION",
            Self::WindowClose => "WM_CLOSE",
            Self::ExternalQuit => "external quit command",
            Self::RestoreTaskbar => "restore taskbar action",
            Self::UserExit => "exit action",
            Self::UnexpectedMessageLoopExit => "unattributed WM_QUIT",
            Self::MessageLoopFailure => "GetMessageW failure",
            Self::DockInitializationFailed => "dock initialization failure",
            Self::Update => "verified updater request",
        }
    }
}

impl std::fmt::Display for ShutdownReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum RebuildReason {
    DisplayTopology = 2,
    Dpi,
    Settings,
    /// The GPU device was lost; every dock window and graphics resource is
    /// recreated from the same settings.
    Graphics,
}

impl RebuildReason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::DisplayTopology => "display topology",
            Self::Dpi => "DPI",
            Self::Settings => "settings",
            Self::Graphics => "graphics device",
        }
    }
}

const STARTING: u8 = 0;
const RUNNING: u8 = 1;
const SHUTDOWN: u8 = 16;
const TERMINATED: u8 = 128;

/// A single atomic value orders rebuild and shutdown requests and retains the
/// first shutdown reason even when a rebuild was already queued.
pub(crate) struct Lifecycle(AtomicU8);

impl Lifecycle {
    pub(crate) const fn new() -> Self {
        Self(AtomicU8::new(STARTING))
    }

    pub(crate) fn running(&self) {
        let _ = self
            .0
            .compare_exchange(STARTING, RUNNING, Ordering::AcqRel, Ordering::Acquire);
    }

    pub(crate) fn request_rebuild(&self, reason: RebuildReason) -> bool {
        self.update_state(Ordering::AcqRel, Ordering::Acquire, |state| {
            (state == STARTING || state == RUNNING).then_some(reason as u8)
        })
    }

    fn update_state(
        &self,
        success: Ordering,
        failure: Ordering,
        mut update: impl FnMut(u8) -> Option<u8>,
    ) -> bool {
        let mut current = self.0.load(failure);
        loop {
            let Some(next) = update(current) else {
                return false;
            };
            match self.0.compare_exchange(current, next, success, failure) {
                Ok(_) => return true,
                Err(observed) => current = observed,
            }
        }
    }

    pub(crate) fn take_rebuild(&self) -> Option<RebuildReason> {
        let state = self.0.load(Ordering::Acquire);
        let reason = match state {
            value if value == RebuildReason::DisplayTopology as u8 => {
                RebuildReason::DisplayTopology
            }
            value if value == RebuildReason::Dpi as u8 => RebuildReason::Dpi,
            value if value == RebuildReason::Settings as u8 => RebuildReason::Settings,
            value if value == RebuildReason::Graphics as u8 => RebuildReason::Graphics,
            _ => return None,
        };
        self.0
            .compare_exchange(state, STARTING, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| reason)
    }

    pub(crate) fn rebuilding(&self) -> bool {
        let state = self.0.load(Ordering::Acquire);
        (2..SHUTDOWN).contains(&state)
    }

    pub(crate) fn request_shutdown(&self, reason: ShutdownReason) -> bool {
        self.update_state(Ordering::AcqRel, Ordering::Acquire, |state| {
            (state < SHUTDOWN).then_some(reason as u8)
        })
    }

    pub(crate) fn shutdown_requested(&self) -> bool {
        self.0.load(Ordering::Acquire) >= SHUTDOWN
    }

    pub(crate) fn terminate(&self) {
        let _ = self.update_state(Ordering::AcqRel, Ordering::Acquire, |state| {
            (state >= SHUTDOWN).then_some(state | TERMINATED)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_supersedes_rebuild_and_preserves_first_reason() {
        let lifecycle = Lifecycle::new();
        lifecycle.running();
        assert!(lifecycle.request_rebuild(RebuildReason::Dpi));
        assert!(lifecycle.request_shutdown(ShutdownReason::UserExit));
        assert_eq!(lifecycle.take_rebuild(), None);
        assert!(!lifecycle.request_rebuild(RebuildReason::Settings));
        assert!(!lifecycle.request_shutdown(ShutdownReason::WindowClose));
        lifecycle.terminate();
        assert_eq!(
            lifecycle.0.load(Ordering::Acquire),
            ShutdownReason::UserExit as u8 | TERMINATED
        );
    }

    #[test]
    fn rebuild_returns_to_starting_before_running() {
        let lifecycle = Lifecycle::new();
        lifecycle.running();
        assert!(lifecycle.request_rebuild(RebuildReason::DisplayTopology));
        assert!(!lifecycle.request_rebuild(RebuildReason::Settings));
        assert_eq!(
            lifecycle.take_rebuild(),
            Some(RebuildReason::DisplayTopology)
        );
        assert_eq!(lifecycle.take_rebuild(), None);
        lifecycle.running();
        assert!(lifecycle.request_rebuild(RebuildReason::Settings));
    }

    #[test]
    fn startup_changes_are_coalesced_and_shutdown_wins_after_consumption() {
        let lifecycle = Lifecycle::new();
        assert!(lifecycle.request_rebuild(RebuildReason::Dpi));
        assert!(!lifecycle.request_rebuild(RebuildReason::Settings));
        lifecycle.running();
        assert_eq!(lifecycle.take_rebuild(), Some(RebuildReason::Dpi));
        assert!(lifecycle.request_shutdown(ShutdownReason::SystemShutdown));
        lifecycle.running();
        assert!(!lifecycle.request_rebuild(RebuildReason::DisplayTopology));
        assert_eq!(lifecycle.take_rebuild(), None);
        assert!(lifecycle.shutdown_requested());
    }
}
