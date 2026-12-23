use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND as AutomationHwnd;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, UIA_ButtonControlTypeId,
    UIA_InvokePatternId,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

// This test briefly displays a real, non-activating Island on the primary monitor.
// It deliberately uses a private clock runtime and never starts the dock or saves settings.
struct TestIsland(Option<Box<DynamicIslandWindow>>);

impl TestIsland {
    fn window(&self) -> &DynamicIslandWindow {
        self.0.as_deref().expect("test island is alive")
    }

    fn window_mut(&mut self) -> &mut DynamicIslandWindow {
        self.0.as_deref_mut().expect("test island is alive")
    }
}

impl Drop for TestIsland {
    fn drop(&mut self) {
        if let Some(window) = self.0.take() {
            (*window).destroy();
        }
    }
}

fn pump_messages() {
    let mut message: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: this test owns the Island and pumps only its own thread's messages.
    unsafe {
        while PeekMessageW(&raw mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
}

fn receive_while_pumping<T>(receiver: &Receiver<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        pump_messages();
        match receiver.try_recv() {
            Ok(value) => return value,
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => panic!("UI Automation worker disconnected"),
        }
        assert!(Instant::now() < deadline, "Island UI Automation timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop and briefly displays an Island"]
fn live_maximize_and_restore_via_uia() {
    let monitors = opentaskbar_platform::monitors::enumerate_monitors();
    let monitor = monitors
        .iter()
        .find(|monitor| monitor.is_primary)
        .expect("primary monitor required");
    let settings = DockSettings {
        animations_enabled: false,
        dynamic_island_enable: true,
        ..DockSettings::default()
    };
    let mut runtime = Box::new(WidgetRuntime::with_settings(&settings));
    // SAFETY: the boxed runtime stays at a stable address and outlives the Island on this thread.
    let shared = unsafe { SharedRuntime::new(&mut runtime) };
    register_island_class();
    let window = DynamicIslandWindow::create(
        monitor.clone(),
        vec!["clock".to_owned()],
        &settings,
        &monitors,
        true,
        0,
        shared,
        monitor.settings_id(),
    )
    .expect("create native Island");
    let mut island = TestIsland(Some(window));
    island.window_mut().show_window();
    island.window_mut().set_expanded(true);
    let token = target_token(AccessibleTarget::Header(IslandButton::Maximize));
    let hwnd = island
        .window()
        .accessible
        .items
        .iter()
        .find(|item| item.token == token && item.visible)
        .expect("visible maximize control")
        .hwnd;
    let maximize_name = AccessibleName::Maximize.text().into_owned();
    let restore_name = AccessibleName::RestoreSize.text().into_owned();
    let (events, results) = mpsc::channel();
    let (continue_tx, continue_rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        // SAFETY: the worker owns this COM apartment and the Island stays alive until it finishes.
        unsafe {
            let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let result = (|| -> windows::core::Result<()> {
                let automation: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                let button = automation.ElementFromHandle(AutomationHwnd(hwnd as _))?;
                assert_eq!(button.CurrentControlType()?, UIA_ButtonControlTypeId);
                assert_eq!(button.CurrentName()?.to_string(), maximize_name);
                let invoke: IUIAutomationInvokePattern =
                    button.GetCurrentPatternAs(UIA_InvokePatternId)?;
                invoke.Invoke()?;
                events.send(Ok(())).expect("test thread alive");
                continue_rx
                    .recv_timeout(Duration::from_secs(20))
                    .expect("maximize acknowledged");
                assert_eq!(button.CurrentName()?.to_string(), restore_name);
                invoke.Invoke()?;
                Ok(())
            })();
            if initialized {
                CoUninitialize();
            }
            events
                .send(result.map_err(|error| error.to_string()))
                .expect("test thread alive");
        }
    });
    for expected in [true, false] {
        receive_while_pumping(&results).expect("UI Automation action");
        let deadline = Instant::now() + Duration::from_secs(20);
        while island.window().maximized != expected {
            pump_messages();
            assert!(Instant::now() < deadline, "Island state change timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
        if expected {
            continue_tx.send(()).expect("UI Automation worker alive");
        }
    }
    worker.join().expect("UI Automation worker completed");
}
