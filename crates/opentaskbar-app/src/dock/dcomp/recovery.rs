//! Graphics fault classification, health reporting and the bounded recovery
//! budget.
//!
//! Hot paths only call [`report`] after a COM call has already failed; it is a
//! thread-local cell write. Healthy frames never touch this module beyond an
//! inlined comparison. There is no device polling: the device is consulted only
//! when an operation failed, and the dock is woken with one posted message.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, E_OUTOFMEMORY};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET,
    DXGI_ERROR_DRIVER_INTERNAL_ERROR, DXGI_ERROR_WAS_STILL_DRAWING,
};
use windows::core::HRESULT;

/// Worst graphics fault seen since the last [`take_fault`]. Variant order is
/// the severity order used by `Ord`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Fault {
    /// No failure, or only failures that are safe to retry.
    #[default]
    Healthy,
    /// Back-pressure, a destroyed window or a short-lived allocation failure:
    /// retry, never rebuild.
    Transient,
    /// The render target must be recreated; the device may survive.
    RecreateTarget,
    /// The device is gone: only a new device generation can render again.
    DeviceLost,
}

/// Classifies one HRESULT. An unrecognised code is [`Fault::Transient`]: a
/// failure is never promoted to device loss without the device itself saying so
/// (see [`classify_failure`]).
pub(crate) fn classify(code: HRESULT) -> Fault {
    match code {
        DXGI_ERROR_DEVICE_REMOVED
        | DXGI_ERROR_DEVICE_RESET
        | DXGI_ERROR_DEVICE_HUNG
        | DXGI_ERROR_DRIVER_INTERNAL_ERROR => Fault::DeviceLost,
        D2DERR_RECREATE_TARGET => Fault::RecreateTarget,
        // DXGI_ERROR_WAS_STILL_DRAWING is Present back-pressure and
        // DCOMPOSITION_ERROR_WINDOW_ALREADY_DESTROYED means the window went
        // away; neither says anything about the device.
        DXGI_ERROR_WAS_STILL_DRAWING | E_OUTOFMEMORY => Fault::Transient,
        _ => Fault::Transient,
    }
}

/// Classifies a failed call given whether the device itself reports removal.
/// The device is only consulted after a failure - never polled.
pub(crate) fn classify_failure(code: HRESULT, device_removed: bool) -> Fault {
    if device_removed {
        Fault::DeviceLost
    } else {
        classify(code)
    }
}

thread_local! {
    static HEALTH: Cell<Fault> = const { Cell::new(Fault::Healthy) };
    /// Dock HWND woken when a fault is reported; 0 before the dock registers.
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static BUDGET: RefCell<Budget> = RefCell::new(Budget::new());
}

/// Records the dock window that should be woken when a fault is reported.
///
/// A different HWND means a rebuild replaced the window that owned any pending
/// retry timer. That retry can never fire, so its pending state is dropped
/// instead of suppressing the new dock's commits forever. The attempt history
/// is kept, so recovery stays bounded.
pub(crate) fn register_window(hwnd: usize) {
    WINDOW.with(|slot| {
        let previous = slot.get();
        slot.set(hwnd as isize);
        if previous != 0 && previous != hwnd as isize {
            HEALTH.with(|health| health.set(Fault::Healthy));
            BUDGET.with(|budget| budget.borrow_mut().pending = Fault::Healthy);
        }
    });
}

/// Reports a fault from a failed graphics call. Keeps the worst fault and
/// posts one wake-up message to the dock.
pub(crate) fn report(fault: Fault) {
    if fault == Fault::Healthy {
        return;
    }
    let first = HEALTH.with(|slot| {
        let current = slot.get();
        if fault > current {
            slot.set(fault);
        }
        current == Fault::Healthy
    });
    if first {
        WINDOW.with(|slot| {
            let hwnd = slot.get();
            if hwnd != 0 {
                // SAFETY: the HWND belongs to this UI thread; the handler only reads it.
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(windows::Win32::Foundation::HWND(
                            hwnd as *mut core::ffi::c_void,
                        )),
                        crate::dock::WM_APP_GRAPHICS_FAULT,
                        windows::Win32::Foundation::WPARAM(0),
                        windows::Win32::Foundation::LPARAM(0),
                    );
                };
            }
        });
    }
}

/// Takes the worst fault since the last call, leaving the slot healthy.
pub(crate) fn take_fault() -> Fault {
    HEALTH.with(Cell::take)
}

/// What the dock should do after a fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Nothing to recover.
    None,
    /// A recovery attempt is allowed now.
    Rebuild,
    /// Wait before the next attempt; GPU work stays suppressed meanwhile.
    Wait(Duration),
    /// Attempts are exhausted: shut down safely instead of looping.
    GiveUp,
}

/// Recovery attempts allowed inside one healthy window.
const MAX_ATTEMPTS: u8 = 3;
/// Delay before the next attempt, indexed by the attempt just made.
const BACKOFF: [Duration; (MAX_ATTEMPTS - 1) as usize] =
    [Duration::from_millis(1_500), Duration::from_secs(5)];
/// A fault-free span after which the attempt counter starts over.
const HEALTHY_WINDOW: Duration = Duration::from_secs(30);

struct Budget {
    attempts: u8,
    next_allowed: Instant,
    last_fault: Option<Instant>,
    /// Fault that still needs an attempt. Kept across [`Action::Wait`] so the
    /// one-shot retry timer can resume the same recovery.
    pending: Fault,
}

impl Budget {
    fn new() -> Self {
        Self {
            attempts: 0,
            next_allowed: Instant::now(),
            last_fault: None,
            pending: Fault::Healthy,
        }
    }
}

/// Consumes the pending fault and decides what to do. Bounded: at most
/// [`MAX_ATTEMPTS`] rebuilds per healthy window, then [`Action::GiveUp`].
pub(crate) fn poll(now: Instant) -> Action {
    let fault = take_fault();
    BUDGET.with(|budget| {
        let mut budget = budget.borrow_mut();
        budget.pending = budget.pending.max(fault);
        if budget.pending < Fault::RecreateTarget {
            return Action::None;
        }
        if budget
            .last_fault
            .is_some_and(|last| now.duration_since(last) > HEALTHY_WINDOW)
        {
            budget.attempts = 0;
            budget.next_allowed = now;
        }
        budget.last_fault = Some(now);
        if budget.attempts >= MAX_ATTEMPTS {
            budget.pending = Fault::Healthy;
            return Action::GiveUp;
        }
        if now < budget.next_allowed {
            return Action::Wait(budget.next_allowed - now);
        }
        budget.next_allowed = if budget.attempts + 1 < MAX_ATTEMPTS {
            now + BACKOFF[usize::from(budget.attempts)]
        } else {
            now
        };
        budget.attempts += 1;
        budget.pending = Fault::Healthy;
        Action::Rebuild
    })
}

/// Attempts made in the current window (reported in the recovery log line).
pub(crate) fn attempts() -> u8 {
    BUDGET.with(|budget| budget.borrow().attempts)
}

/// True while a fault is waiting for its retry: the dock must not submit more
/// GPU work until [`poll`] allows the next attempt.
pub(crate) fn suppressed() -> bool {
    BUDGET.with(|budget| budget.borrow().pending >= Fault::RecreateTarget)
}

/// Drops a pending retry whose timer could not be armed. The attempt was
/// already counted, so calling [`poll`] again stays bounded.
pub(crate) fn retry_now() {
    BUDGET.with(|budget| budget.borrow_mut().pending = Fault::Healthy);
}

/// A controlled fault for the opt-in diagnostic build
/// (`OPENTASKBAR_FAULT_INJECT=device-lost-once` or `device-lost-repeat`).
/// Never compiled into a production build and never a real driver reset.
#[cfg(nui_counters)]
pub(crate) fn injected_fault() -> Fault {
    use std::sync::atomic::{AtomicBool, Ordering};
    /// `(fire after, keep firing)`.
    static MODE: std::sync::OnceLock<Option<(Instant, bool)>> = std::sync::OnceLock::new();
    static FIRED: AtomicBool = AtomicBool::new(false);
    let mode = *MODE.get_or_init(|| {
        let value = std::env::var_os("OPENTASKBAR_FAULT_INJECT");
        let repeat = value.as_deref() == Some(std::ffi::OsStr::new("device-lost-repeat"));
        let once = value.as_deref() == Some(std::ffi::OsStr::new("device-lost-once"));
        // Fire at least five seconds after startup so the dock is fully
        // initialized and idle.
        (repeat || once).then(|| (Instant::now() + Duration::from_secs(5), repeat))
    });
    let Some((at, repeat)) = mode else {
        return Fault::Healthy;
    };
    if Instant::now() >= at && (repeat || !FIRED.swap(true, Ordering::Relaxed)) {
        return Fault::DeviceLost;
    }
    Fault::Healthy
}

#[cfg(not(nui_counters))]
#[inline]
pub(crate) fn injected_fault() -> Fault {
    Fault::Healthy
}

#[cfg(test)]
pub(crate) fn reset() {
    HEALTH.with(|slot| slot.set(Fault::Healthy));
    BUDGET.with(|budget| *budget.borrow_mut() = Budget::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_device_errors_are_device_loss() {
        assert_eq!(classify(DXGI_ERROR_DEVICE_REMOVED), Fault::DeviceLost);
        assert_eq!(classify(DXGI_ERROR_DEVICE_RESET), Fault::DeviceLost);
        assert_eq!(classify(DXGI_ERROR_DEVICE_HUNG), Fault::DeviceLost);
        assert_eq!(
            classify(DXGI_ERROR_DRIVER_INTERNAL_ERROR),
            Fault::DeviceLost
        );
        assert_eq!(classify(D2DERR_RECREATE_TARGET), Fault::RecreateTarget);
        assert_eq!(classify(DXGI_ERROR_WAS_STILL_DRAWING), Fault::Transient);
        assert_eq!(classify(E_OUTOFMEMORY), Fault::Transient);
        assert_eq!(classify(HRESULT(0x8000_4005u32 as i32)), Fault::Transient);
    }

    #[test]
    fn a_failed_call_with_a_removed_device_is_device_loss() {
        // An unknown HRESULT from a lost device is still device loss.
        assert_eq!(
            classify_failure(HRESULT(0x8000_4005u32 as i32), true),
            Fault::DeviceLost
        );
        // A known transient code on a healthy device stays transient.
        assert_eq!(
            classify_failure(DXGI_ERROR_WAS_STILL_DRAWING, false),
            Fault::Transient
        );
    }

    #[test]
    fn health_keeps_the_worst_fault_and_resets() {
        reset();
        report(Fault::Transient);
        report(Fault::DeviceLost);
        report(Fault::RecreateTarget);
        assert_eq!(take_fault(), Fault::DeviceLost);
        assert_eq!(take_fault(), Fault::Healthy);
    }

    #[test]
    fn budget_is_bounded_and_backs_off() {
        reset();
        let t0 = Instant::now();
        report(Fault::DeviceLost);
        assert_eq!(poll(t0), Action::Rebuild, "first attempt is immediate");
        report(Fault::DeviceLost);
        assert_eq!(
            poll(t0 + Duration::from_millis(100)),
            Action::Wait(Duration::from_millis(1_400))
        );
        // While waiting, GPU work is suppressed; a rebuild lifts it.
        assert!(suppressed());
        report(Fault::DeviceLost);
        assert_eq!(poll(t0 + Duration::from_millis(1_600)), Action::Rebuild);
        assert!(!suppressed());
        report(Fault::DeviceLost);
        assert_eq!(
            poll(t0 + Duration::from_secs(3)),
            Action::Wait(Duration::from_millis(3_600))
        );
        report(Fault::DeviceLost);
        assert_eq!(poll(t0 + Duration::from_secs(8)), Action::Rebuild);
        report(Fault::DeviceLost);
        assert_eq!(poll(t0 + Duration::from_secs(20)), Action::GiveUp);
    }

    #[test]
    fn a_new_dock_window_drops_a_pending_retry_but_keeps_the_budget() {
        reset();
        register_window(1);
        let t0 = Instant::now();
        report(Fault::DeviceLost);
        assert_eq!(poll(t0), Action::Rebuild);
        report(Fault::DeviceLost);
        assert_eq!(
            poll(t0 + Duration::from_millis(100)),
            Action::Wait(Duration::from_millis(1_400))
        );
        assert!(suppressed());
        // A rebuild replaced the window that owned the retry timer.
        register_window(2);
        assert!(
            !suppressed(),
            "the stale retry must not suppress the new dock"
        );
        assert_eq!(attempts(), 1, "attempt history stays bounded");
        report(Fault::DeviceLost);
        assert_eq!(poll(t0 + Duration::from_millis(1_600)), Action::Rebuild);
    }

    #[test]
    fn a_healthy_window_resets_the_budget() {
        reset();
        let t0 = Instant::now();
        report(Fault::DeviceLost);
        assert_eq!(poll(t0), Action::Rebuild);
        report(Fault::DeviceLost);
        assert_eq!(poll(t0 + Duration::from_secs(2)), Action::Rebuild);
        report(Fault::DeviceLost);
        assert_eq!(poll(t0 + Duration::from_secs(8)), Action::Rebuild);
        report(Fault::DeviceLost);
        assert_eq!(poll(t0 + Duration::from_secs(20)), Action::GiveUp);
        // A later fault after a long healthy period starts a fresh window.
        report(Fault::DeviceLost);
        assert_eq!(
            poll(t0 + HEALTHY_WINDOW + Duration::from_secs(21)),
            Action::Rebuild
        );
    }

    #[test]
    fn transient_faults_never_trigger_recovery() {
        reset();
        report(Fault::Transient);
        assert_eq!(poll(Instant::now()), Action::None);
        assert_eq!(attempts(), 0);
    }
}
