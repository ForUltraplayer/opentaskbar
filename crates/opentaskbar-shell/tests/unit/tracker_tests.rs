use super::*;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WNDCLASSW, WS_CAPTION,
    WS_OVERLAPPEDWINDOW, WS_POPUP,
};
use windows_sys::core::PCWSTR;
use windows_sys::w;

struct HiddenWindow(HWND);

impl HiddenWindow {
    fn new(ex_style: u32, title: PCWSTR) -> Self {
        Self::with_style(ex_style, WS_OVERLAPPEDWINDOW, title)
    }

    fn with_style(ex_style: u32, style: u32, title: PCWSTR) -> Self {
        // SAFETY: STATIC is a system window class. No window is shown or activated.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                w!("STATIC"),
                title,
                style,
                0,
                0,
                200,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        Self(hwnd)
    }
}

impl Drop for HiddenWindow {
    fn drop(&mut self) {
        // SAFETY: The same test thread owns the fixture window.
        unsafe { DestroyWindow(self.0) };
    }
}

#[test]
fn close_request_reports_whether_the_message_was_posted() {
    let window = HiddenWindow::new(0, w!("Close request"));
    assert!(!close_window(0));
    assert!(!close_window_verified(
        window.0 as usize,
        std::process::id()
    ));
    assert!(!close_window_verified(window.0 as usize, 0));
    assert!(close_window(window.0 as usize));
}

/// Steam's real VGUI frame: a titled popup with a system menu, kept hidden.
fn steam_vgui_frame() -> HiddenWindow {
    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: default handling for the fixture window's own messages.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
    let class = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        lpszClassName: w!("vguiPopupWindow"),
        // SAFETY: WNDCLASSW is plain data; zero is valid for every other field.
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: the class name and window procedure are 'static.
    unsafe { RegisterClassW(&raw const class) };
    // SAFETY: the class was registered above; the window is never shown.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            w!("vguiPopupWindow"),
            w!("Untitled"),
            WS_POPUP | WS_OVERLAPPEDWINDOW,
            0,
            0,
            200,
            100,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    assert!(!hwnd.is_null());
    HiddenWindow(hwnd)
}

#[test]
fn background_app_lookup_skips_utility_windows_and_finds_a_hidden_app_window() {
    let pid = std::process::id();
    let _utility = HiddenWindow::new(WS_EX_TOOLWINDOW, w!("Utility"));
    let _untitled = HiddenWindow::new(0, w!(""));
    let _no_activate = HiddenWindow::new(WS_EX_NOACTIVATE, w!("Notification"));
    // Qt's tray message window: titled, ownerless, hidden, but no system menu.
    let _qt_tray = HiddenWindow::with_style(0, WS_CAPTION, w!("QTrayIconMessageWindow"));
    let _steam_vgui = steam_vgui_frame();
    assert_eq!(find_app_window(pid), None);

    let app = HiddenWindow::new(0, w!("Application window"));
    assert_eq!(find_app_window(pid), Some(app.0 as usize));
}

#[test]
fn running_window_carries_the_packaged_aumid() {
    let window = RunningWindow {
        hwnd: 42,
        pid: 7,
        title: "WhatsApp".into(),
        exe_path: r"C:\WhatsApp.Root.exe".into(),
        aumid: "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into(),
        is_foreground: false,
    };
    let cloned = window.clone();
    assert_eq!(cloned.aumid, "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App");
    assert_eq!(cloned.exe_path, r"C:\WhatsApp.Root.exe");
    assert_eq!(cloned.hwnd, 42);

    let classic = RunningWindow {
        aumid: String::new(),
        ..window
    };
    assert_eq!(classic.aumid, "");
}

#[test]
fn process_info_rejects_an_invalid_pid_and_aumid_rejects_a_null_handle() {
    assert!(process_info(u32::MAX).is_none());
    assert!(process_image_path(u32::MAX).is_none());
    // A null process handle is never a packaged app.
    assert_eq!(process_aumid(std::ptr::null_mut()), "");
}

#[test]
fn shell_flyout_exe_matches_start_search_and_shell_hosts_only() {
    for exe in [
        r"C:\Windows\SystemApps\Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe",
        r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe",
        r"C:\Windows\SystemApps\Microsoft.Windows.Search_cw5n1h2txyewy\SearchApp.exe",
        r"C:\Windows\SystemApps\ShellExperienceHost_cw5n1h2txyewy\ShellExperienceHost.exe",
    ] {
        assert!(is_shell_flyout_exe(exe), "{exe}");
    }
    for exe in [
        r"C:\Windows\explorer.exe",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Temp\fake-searchhost.exe",
    ] {
        assert!(!is_shell_flyout_exe(exe), "{exe}");
    }
}

#[test]
fn async_snapshot_delivers_a_vector_without_blocking() {
    let (tx, rx) = mpsc::channel();
    enumerate_windows_async(tx);
    let snapshot = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("worker must deliver a snapshot");
    // In a headless CI run there may be no eligible windows; elevated or
    // restricted windows may legitimately have an empty `exe_path`, so only
    // require valid top-level identity fields.
    assert!(
        snapshot
            .iter()
            .all(|window| window.hwnd != 0 && window.pid != 0 && !window.title.is_empty())
    );
}

#[test]
fn async_snapshot_posts_wake_after_delivering_reply() {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_APP};

    const SNAPSHOT_READY: u32 = WM_APP + 0x31;
    // Untitled utility window cannot interfere with parallel app lookup tests.
    let window = HiddenWindow::new(WS_EX_TOOLWINDOW, w!(""));
    let (tx, rx) = mpsc::channel();
    enumerate_windows_async_and_notify(tx, window.0 as usize, SNAPSHOT_READY, None);

    let deadline = Instant::now() + Duration::from_secs(10);
    // SAFETY: MSG is a plain Win32 structure and zero is a valid initialization.
    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: this thread owns the fixture window and message storage.
        if unsafe {
            PeekMessageW(
                &mut message,
                window.0,
                SNAPSHOT_READY,
                SNAPSHOT_READY,
                PM_REMOVE,
            )
        } != 0
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "worker did not post snapshot wake"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(message.message, SNAPSHOT_READY);
    assert!(
        rx.try_recv().is_ok(),
        "reply must be queued before the wake"
    );
}

#[test]
fn enumeration_apartment_balances_com_init_and_tolerates_changed_mode() {
    use windows::Win32::System::Com::COINIT_MULTITHREADED;

    std::thread::spawn(|| {
        // SAFETY: fresh thread initializes STA, then verifies RAII drop balances it.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        assert!(hr.is_ok());
        let apartment = EnumerationApartment(hr.is_ok());
        drop(apartment);

        // Switch thread to MTA, then verify STA init returns RPC_E_CHANGED_MODE
        // without owning the foreign apartment.
        let mta = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        assert!(mta.is_ok());
        let mta_guard = EnumerationApartment(mta.is_ok());
        let changed = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        assert_eq!(changed, RPC_E_CHANGED_MODE);
        let nested = EnumerationApartment(changed.is_ok());
        assert!(!nested.0);
        drop(nested);
        drop(mta_guard);
    })
    .join()
    .expect("COM apartment guard must not fault");
}

#[test]
fn persistent_worker_serves_repeated_snapshots() {
    // Same parked worker thread answers every request; nothing is respawned.
    for _ in 0..3 {
        let (tx, rx) = mpsc::channel();
        enumerate_windows_async(tx);
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("the parked worker must answer every request");
    }
}

fn cached(exe_path: &str, aumid: &str, anchor: usize) -> CachedPidInfo {
    CachedPidInfo {
        exe_path: exe_path.to_owned(),
        aumid: aumid.to_owned(),
        anchor,
    }
}

#[test]
fn pid_cache_evicts_every_pid_the_current_pass_did_not_observe() {
    let mut cache = SnapshotCache::with_capacity(8);
    cache.begin_pass();
    cache.store_pid(10, cached(r"C:\a.exe", "aumid-a", 100));
    cache.store_pid(20, cached(r"C:\b.exe", "aumid-b", 200));
    cache.end_pass();
    assert_eq!(cache.pid_count(), 2);

    // A pass that only sees PID 20 drops the vanished PID 10 immediately,
    // so a recycled PID can never answer with the exited process' facts.
    cache.begin_pass();
    assert!(cache.lookup_pid(20, true).is_some());
    cache.end_pass();
    assert_eq!(cache.pid_count(), 1);
    assert!(cache.lookup_pid(20, true).is_some());
    assert!(cache.lookup_pid(10, true).is_none());
}

#[test]
fn pid_cache_rejects_an_entry_whose_anchor_window_changed_owner() {
    let mut cache = SnapshotCache::with_capacity(4);
    cache.begin_pass();
    cache.store_pid(10, cached(r"C:\a.exe", "aumid-a", 100));
    cache.end_pass();

    cache.begin_pass();
    // The anchor window no longer belongs to PID 10, so the facts are stale.
    assert!(cache.lookup_pid(10, false).is_none());
    cache.end_pass();
    assert!(cache.lookup_pid(10, true).is_none());
}

#[test]
fn pid_cache_is_bounded_and_never_displaces_a_pid_seen_in_the_same_pass() {
    let mut cache = SnapshotCache::with_capacity(2);
    cache.begin_pass();
    cache.store_pid(1, cached(r"C:\a.exe", "aumid-a", 100));
    cache.store_pid(2, cached(r"C:\b.exe", "aumid-b", 200));
    // Capacity reached and every entry is live in this pass: the newcomer
    // stays uncached instead of shadowing a PID already in use.
    cache.store_pid(3, cached(r"C:\c.exe", "aumid-c", 300));
    assert_eq!(cache.pid_count(), 2);
    assert!(cache.lookup_pid(3, true).is_none());
    cache.end_pass();

    // Next pass: PID 1 is read first, so PID 2 is the least recently used
    // stale entry and the only eviction candidate.
    cache.begin_pass();
    assert!(cache.lookup_pid(1, true).is_some());
    cache.store_pid(4, cached(r"C:\d.exe", "aumid-d", 400));
    assert_eq!(cache.pid_count(), 2);
    assert!(cache.lookup_pid(1, true).is_some());
    assert!(cache.lookup_pid(4, true).is_some());
    assert!(cache.lookup_pid(2, true).is_none());
}

#[test]
fn settings_background_frame_requires_confirmed_current_desktop() {
    use crate::window_rules::CLOAKED_SHELL;

    let hidden = |cloak, id: &str, exe: &str, iconic, current| {
        is_background_settings_frame(cloak, id, exe, || iconic, || current)
    };
    let exe = r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe";
    let settings =
        "WINDOWS.IMMERSIVECONTROLPANEL_CW5N1H2TXYEWY!Microsoft.Windows.ImmersiveControlPanel";
    assert!(hidden(CLOAKED_SHELL, settings, "", false, Some(true)));
    assert!(hidden(CLOAKED_SHELL, "", exe, false, Some(true)));
    assert!(!hidden(0, settings, exe, false, Some(true)));
    assert!(!hidden(CLOAKED_SHELL, settings, exe, true, Some(true)));
    for desktop in [Some(false), None] {
        assert!(!hidden(CLOAKED_SHELL, settings, exe, false, desktop));
    }
    assert!(!hidden(
        CLOAKED_SHELL,
        "another!Settings",
        exe,
        false,
        Some(true)
    ));
    assert!(!hidden(
        CLOAKED_SHELL,
        "",
        "ApplicationFrameHost.exe",
        false,
        Some(true)
    ));
}

#[test]
fn only_a_cloaked_settings_candidate_needs_an_extra_window_query() {
    for (cloak, app) in [
        (0, SETTINGS_AUMID),
        (crate::window_rules::CLOAKED_SHELL, "other!App"),
    ] {
        assert!(!is_background_settings_frame(
            cloak,
            app,
            "",
            || unreachable!("unrelated windows need no extra style check"),
            || unreachable!("unrelated windows need no desktop query"),
        ));
    }
}

#[test]
fn virtual_desktop_manager_cache_releases_before_com_uninitialize() {
    std::thread::spawn(|| {
        // SAFETY: dedicated STA thread initializes COM, exercises the thread-local
        // IVirtualDesktopManager cache, releases it, then uninitializes COM.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        assert!(hr.is_ok());
        assert!(!has_cached_virtual_desktop_manager());
        // Use an untitled WS_EX_TOOLWINDOW so parallel `find_app_window(pid)` tests ignore it.
        let window = HiddenWindow::new(WS_EX_TOOLWINDOW, w!(""));
        let _ = is_on_current_desktop(window.0 as usize);
        assert!(
            has_cached_virtual_desktop_manager(),
            "is_on_current_desktop must populate the per-thread cache"
        );
        release_thread_resources();
        assert!(
            !has_cached_virtual_desktop_manager(),
            "release_thread_resources must drop the COM proxy before CoUninitialize"
        );
        // Repeated release is idempotent.
        release_thread_resources();
        drop(window);
        // SAFETY: balances the successful CoInitializeEx above.
        unsafe {
            CoUninitialize();
        }
    })
    .join()
    .expect("virtual desktop manager thread teardown must complete cleanly");
}

#[test]
fn toggle_foreground_bridges_a_null_foreground_with_the_last_known_app() {
    assert_eq!(
        super::toggle_foreground(0x10, 0x20),
        0x10,
        "live foreground wins"
    );
    assert_eq!(
        super::toggle_foreground(0, 0x20),
        0x20,
        "activation gap keeps the last app"
    );
    assert_eq!(super::toggle_foreground(0, 0), 0, "no history stays empty");
}

#[test]
fn snapshot_batch_drains_every_queued_request() {
    let (tx, rx) = mpsc::channel();
    for request in 2..=4 {
        tx.send(request).expect("queue");
    }
    assert_eq!(drain_snapshot_batch(1, &rx), vec![1, 2, 3, 4]);
    assert!(
        rx.try_recv().is_err(),
        "the batch must leave the queue empty"
    );
    assert_eq!(drain_snapshot_batch(9, &rx), vec![9]);
}

#[test]
fn snapshot_pass_reuse_honours_every_max_age_in_the_batch() {
    let taken = Instant::now();
    let fresh_enough = taken + Duration::from_millis(100);
    let too_old = taken + Duration::from_millis(400);
    let periodic = Some(Duration::from_millis(250));

    // No previous pass: always enumerate.
    assert!(!snapshot_pass_reusable(
        None,
        fresh_enough,
        [periodic].into_iter()
    ));
    // Periodic scans from several monitors share a recent pass.
    assert!(snapshot_pass_reusable(
        Some(taken),
        fresh_enough,
        [periodic, periodic, periodic].into_iter()
    ));
    // A pass older than the requested age is refreshed.
    assert!(!snapshot_pass_reusable(
        Some(taken),
        too_old,
        [periodic].into_iter()
    ));
    // One urgent request (creation/activation follow-up) forces a fresh pass.
    assert!(!snapshot_pass_reusable(
        Some(taken),
        fresh_enough,
        [periodic, None].into_iter()
    ));
}

#[test]
fn aumid_memo_survives_a_transient_property_store_failure() {
    let memo = Some((7, "App.Id"));
    assert_eq!(
        merge_aumid(Some("New.Id".to_owned()), memo, 7).as_deref(),
        Some("New.Id")
    );
    assert_eq!(merge_aumid(None, memo, 7).as_deref(), Some("App.Id"));
    assert_eq!(merge_aumid(None, memo, 8), None);
    assert_eq!(merge_aumid(None, None, 7), None);

    let mut cache = SnapshotCache::new();
    let pass = |cache: &mut SnapshotCache, pid: u32, property: Option<&str>| {
        cache.begin_pass();
        let aumid =
            cache.resolve_window_aumid(1, pid, property.map(str::to_owned), "process".to_owned());
        cache.end_pass();
        aumid
    };
    assert_eq!(pass(&mut cache, 7, Some("App.Id")), "App.Id");
    assert_eq!(pass(&mut cache, 7, None), "App.Id");
    assert_eq!(pass(&mut cache, 8, None), "process", "a recycled handle");

    // A pass that no longer sees the window forgets it.
    cache.begin_pass();
    cache.end_pass();
    assert_eq!(pass(&mut cache, 8, None), "process");
    assert!(cache.window_ids.contains_key(&1));
    cache.begin_pass();
    cache.end_pass();
    assert!(cache.window_ids.is_empty());
}
