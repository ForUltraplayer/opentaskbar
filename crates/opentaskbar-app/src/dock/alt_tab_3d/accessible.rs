//! Native accessibility for the selected window caption in the composition overlay.
//!
//! The overlay retains keyboard and pointer ownership. A transparent native button
//! exposes the current caption and forwards accessibility invocation to the session.

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicUsize, Ordering};

use opentaskbar_core::{log, wide};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::ValidateRect,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Accessibility::NotifyWinEvent,
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub(super) const INVOKE: u32 = WM_APP + 0x20;
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);

fn next_token() -> Option<usize> {
    NEXT_TOKEN
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .ok()
}

#[derive(Default)]
pub(super) struct Selection {
    child: usize,
    token: usize,
    key: Option<(usize, u32)>,
    title: String,
    rect: Option<(i32, i32, i32, i32)>,
}

impl Selection {
    pub(super) fn matches(&self, token: usize) -> bool {
        self.child != 0 && self.token == token
    }

    pub(super) fn sync(
        &mut self,
        parent: HWND,
        key: (usize, u32),
        title: &str,
        rect: (i32, i32, i32, i32),
    ) {
        if self.key == Some(key) && self.title == title {
            if self.rect != Some(rect) && self.child != 0 {
                // SAFETY: the child belongs to this overlay and its rectangle is in client pixels.
                let moved = unsafe {
                    SetWindowPos(
                        self.child as HWND,
                        null_mut(),
                        rect.0,
                        rect.1,
                        rect.2,
                        rect.3,
                        SWP_NOACTIVATE | SWP_NOZORDER,
                    )
                };
                if moved != 0 {
                    self.rect = Some(rect);
                }
            }
            return;
        }
        self.clear();
        let Some(token) = next_token() else {
            log::warn("Alt+Tab accessibility token space exhausted.");
            return;
        };
        let class = wide("BUTTON");
        let name = wide(title);
        // SAFETY: the parent is owned by this UI thread, and both strings are NUL-terminated.
        let child = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE,
                class.as_ptr(),
                name.as_ptr(),
                WS_CHILD,
                rect.0,
                rect.1,
                rect.2,
                rect.3,
                parent,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if child.is_null() {
            log::warn("Alt+Tab could not create its accessibility control.");
            return;
        }
        // SAFETY: the subclass lives until the child is destroyed on this thread.
        let ready = unsafe {
            SetWindowSubclass(child, Some(child_proc), 1, token) != 0
                && SetWindowPos(
                    child,
                    null_mut(),
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
                ) != 0
        };
        if !ready {
            // SAFETY: creation succeeded and the child belongs to this thread.
            unsafe {
                DestroyWindow(child);
            }
            log::warn("Alt+Tab could not expose its accessibility control.");
            return;
        }
        self.child = child as usize;
        self.token = token;
        self.key = Some(key);
        title.clone_into(&mut self.title);
        self.rect = Some(rect);
        // SAFETY: the child is visible and remains owned by this selection.
        unsafe {
            NotifyWinEvent(EVENT_OBJECT_FOCUS, child, OBJID_CLIENT, 0);
        }
    }

    pub(super) fn clear(&mut self) {
        if self.child != 0 {
            // SAFETY: this child is owned by the overlay's UI thread.
            unsafe {
                DestroyWindow(self.child as HWND);
            }
        }
        self.child = 0;
        self.token = 0;
        self.key = None;
        self.title.clear();
        self.rect = None;
    }
}

impl Drop for Selection {
    fn drop(&mut self) {
        self.clear();
    }
}

unsafe extern "system" fn child_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    token: usize,
) -> LRESULT {
    // SAFETY: Windows calls this subclass only while the child and its parent are live.
    unsafe {
        match msg {
            WM_PAINT => {
                ValidateRect(hwnd, null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            BM_CLICK => {
                PostMessageW(GetParent(hwnd), INVOKE, token, 0);
                0
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Parent(HWND);

    impl Drop for Parent {
        fn drop(&mut self) {
            // SAFETY: the test owns this window on the current thread.
            unsafe {
                DestroyWindow(self.0);
            }
        }
    }

    fn parent() -> Parent {
        let class = wide("STATIC");
        // SAFETY: the off-screen window and its children belong to this test thread.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                null(),
                WS_POPUP | WS_VISIBLE,
                -30000,
                -30000,
                300,
                60,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        assert!(!hwnd.is_null());
        Parent(hwnd)
    }

    #[test]
    fn selection_retires_old_tokens_and_forwards_only_current_invocations() {
        let parent = parent();
        let mut selection = Selection::default();
        selection.sync(parent.0, (1, 10), "First window", (0, 0, 120, 30));
        let first = selection.token;
        assert!(selection.matches(first));
        selection.sync(parent.0, (1, 10), "First window", (10, 0, 120, 30));
        assert!(selection.matches(first));
        selection.sync(parent.0, (2, 10), "Second window", (10, 0, 120, 30));
        let second = selection.token;
        assert!(!selection.matches(first));
        assert!(selection.matches(second));
        // SAFETY: the current child is live and BM_CLICK is handled by its subclass.
        unsafe {
            SendMessageW(selection.child as HWND, BM_CLICK, 0, 0);
        }
        let mut message = std::mem::MaybeUninit::<MSG>::uninit();
        // SAFETY: a successful PeekMessageW initializes the message.
        unsafe {
            assert_ne!(
                PeekMessageW(message.as_mut_ptr(), parent.0, INVOKE, INVOKE, PM_REMOVE),
                0
            );
            assert_eq!(message.assume_init().wParam, second);
        }
        selection.clear();
        assert!(!selection.matches(second));
    }

    #[test]
    #[ignore = "requires a Windows UI Automation session"]
    fn selected_caption_exposes_uia_name_and_invoke() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        use windows::Win32::Foundation::HWND as AutomationHwnd;
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        };
        use windows::Win32::UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, UIA_ButtonControlTypeId,
            UIA_InvokePatternId,
        };

        let parent = parent();
        let mut selection = Selection::default();
        selection.sync(parent.0, (1, 10), "Selected window", (0, 0, 180, 30));
        let child = selection.child;
        let token = selection.token;
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            // SAFETY: this worker owns its COM apartment and the test keeps the child alive.
            let result = unsafe {
                let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                let result = (|| -> windows::core::Result<_> {
                    let automation: IUIAutomation =
                        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                    let element = automation.ElementFromHandle(AutomationHwnd(child as _))?;
                    let name = element.CurrentName()?.to_string();
                    let kind = element.CurrentControlType()?;
                    let invoke: IUIAutomationInvokePattern =
                        element.GetCurrentPatternAs(UIA_InvokePatternId)?;
                    invoke.Invoke()?;
                    Ok((name, kind))
                })();
                if initialized {
                    CoUninitialize();
                }
                result
            };
            let _ = sender.send(result);
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut forwarded = false;
        let mut result = None;
        loop {
            // SAFETY: the test thread owns the window and pumps its messages for UIA.
            unsafe {
                let mut message = std::mem::MaybeUninit::<MSG>::uninit();
                while PeekMessageW(message.as_mut_ptr(), null_mut(), 0, 0, PM_REMOVE) != 0 {
                    let message = message.assume_init_read();
                    if message.message == INVOKE && message.wParam == token {
                        forwarded = true;
                    } else {
                        TranslateMessage(&raw const message);
                        DispatchMessageW(&raw const message);
                    }
                }
            }
            if result.is_none() {
                match receiver.try_recv() {
                    Ok(value) => result = Some(value),
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => panic!("UI Automation worker exited"),
                }
            }
            if (forwarded && result.is_some()) || result.as_ref().is_some_and(Result::is_err) {
                break;
            }
            assert!(Instant::now() < deadline, "UI Automation timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
        worker.join().expect("UI Automation worker");
        let (name, kind) = result
            .expect("UI Automation result")
            .expect("UI Automation caption");
        assert_eq!(name, "Selected window");
        assert_eq!(kind, UIA_ButtonControlTypeId);
        assert!(forwarded, "UI Automation invocation must reach the overlay");
    }
}
