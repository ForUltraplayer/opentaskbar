#![allow(clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_untyped)]
#![allow(clippy::cast_lossless)]
use crate::flyout::*;

/// Minimum and maximum logical width bounds (DIP) for adaptive flyout sizing.
///
/// Small flyouts (e.g. 280–360 DIP) keep their requested compact width while
/// richer detail flyouts (440 DIP financial/developer/email views and custom
/// widgets up to 640 DIP) expand without being needlessly squeezed to 380 DIP,
/// always clamped inside the target monitor's usable work area.
pub const FLYOUT_MIN_WIDTH_DIPS: f32 = 240.0;
pub const FLYOUT_MAX_WIDTH_DIPS: f32 = 640.0;

/// Resolves the physical width (px) for a flyout from its requested logical
/// width, monitor work-area width (minus margins), and monitor DPI.
#[must_use]
pub fn resolve_flyout_width_px(preferred_dips: f32, work_w_px: i32, dpi: f32) -> i32 {
    let safe_dpi = if dpi.is_finite() && dpi > 0.0 {
        dpi.max(0.5)
    } else {
        1.0
    };
    let clamped_dips = if preferred_dips.is_finite() {
        preferred_dips.clamp(FLYOUT_MIN_WIDTH_DIPS, FLYOUT_MAX_WIDTH_DIPS)
    } else {
        FLYOUT_MIN_WIDTH_DIPS
    };
    let wanted_px = (clamped_dips * safe_dpi).round() as i32;
    wanted_px.min(work_w_px.max(1)).max(1)
}

/// Largest flyout height (physical px) that keeps the whole popup, including its
/// bottom controls, inside the work area `work` (inset by `margin`). An anchored
/// popup only gets the room on its own side of the anchor, but never less than a
/// usable minimum: below that it is better to slide over the anchor than to shrink.
pub fn flyout_available_height(
    edge: FlyoutEdge,
    anchored: bool,
    work: &RECT,
    anchor_y: i32,
    margin: i32,
    min_h: i32,
) -> i32 {
    let work_h = (work.bottom - work.top - 2 * margin).max(1);
    let room = match edge {
        FlyoutEdge::Top => work.bottom - margin - anchor_y,
        FlyoutEdge::Bottom if anchored => anchor_y - work.top - margin,
        _ => work_h,
    };
    room.max(min_h.min(work_h)).clamp(1, work_h)
}

/// Top-left corner (physical px) of a `width` x `height` flyout anchored at
/// `(anchor_x, anchor_y)` on `edge`, clamped inside the work area `work`.
pub fn flyout_origin(
    edge: FlyoutEdge,
    work: &RECT,
    anchor_x: i32,
    anchor_y: i32,
    width: i32,
    height: i32,
    margin: i32,
) -> (i32, i32) {
    let side = match edge {
        FlyoutEdge::Bottom => PopupSide::Above,
        FlyoutEdge::Top => PopupSide::Below,
        FlyoutEdge::Left => PopupSide::Right,
        FlyoutEdge::Right => PopupSide::Left,
    };
    let result = place_popup(PlacementRequest {
        anchor: ScreenRect {
            left: anchor_x,
            top: anchor_y,
            right: anchor_x,
            bottom: anchor_y,
        },
        work_area: ScreenRect {
            left: work.left,
            top: work.top,
            right: work.right,
            bottom: work.bottom,
        },
        popup_width: width,
        popup_height: height,
        preferred_side: side,
        alignment: PopupAlignment::Center,
        gap: 0,
        margin,
        flip_when_needed: false,
    });
    (result.rect.left, result.rect.top)
}

/// Culture weekday order for calendar headers. Indices follow the .NET
/// `DayOfWeek` convention (`0 = Sunday .. 6 = Saturday`) used by
/// `telemetry::weekday_name` / `weekday_of`.
#[must_use]
pub fn calendar_weekday_order(first_day_of_week: u32) -> [u32; 7] {
    let first = first_day_of_week % 7;
    std::array::from_fn(|i| (first + i as u32) % 7)
}

/// A clock tick may rebuild from today. Never apply dots for a different
/// range to the weeks the user is actually looking at.
pub fn preserve_calendar_navigation(current: &FlyoutSpec, next: &mut FlyoutSpec) {
    let Some(FlyoutBlock::CalendarGrid {
        year,
        month,
        weeks,
        selected,
        view,
        marked_cells,
        note_cells,
        ics_cells,
        ..
    }) = current
        .blocks
        .iter()
        .find(|block| matches!(block, FlyoutBlock::CalendarGrid { .. }))
    else {
        return;
    };
    for block in &mut next.blocks {
        if let FlyoutBlock::CalendarGrid {
            year: next_year,
            month: next_month,
            weeks: next_weeks,
            selected: next_selected,
            view: next_view,
            marked_cells: next_marked,
            note_cells: next_notes,
            ics_cells: next_ics,
            ..
        } = block
        {
            if next_weeks != weeks {
                *next_weeks = *weeks;
                *next_marked = *marked_cells;
                *next_notes = *note_cells;
                *next_ics = *ics_cells;
            }
            *next_year = *year;
            *next_month = *month;
            *next_selected = *selected;
            *next_view = *view;
            return;
        }
    }
}

/// Short localized weekday label (`Sun`, `Mon`, ...) for a .NET day index
/// under an explicit language tag, avoiding Turkish 3-char collisions
/// (`Pazar`/`Pazartesi` -> `Paz`/`Pzt`, `Cuma`/`Cumartesi` -> `Cum`/`Cmt`).
#[must_use]
pub fn weekday_short_label_for_lang(day_of_week: u32, lang: &str) -> String {
    loc::weekday_short(lang, day_of_week)
}

/// Short localized weekday label (`Sun`, `Mon`, ...) for a .NET day index.
#[must_use]
pub fn weekday_short_label(day_of_week: u32) -> String {
    weekday_short_label_for_lang(day_of_week, loc::language())
}

/// Shows a flyout for primary clicks with explicit placement options, e.g.
/// `FlyoutOptions::default().with_edge(edge)` for the invoking dock edge.
pub fn show_primary_with_options(
    owner_hwnd: usize,
    is_dark: bool,
    anchor_center_x_px: i32,
    anchor_bottom_y_px: i32,
    spec: FlyoutSpec,
    border: BorderStyle,
    options: FlyoutOptions,
) -> Option<u32> {
    let tag = spec.title.clone();
    match show_flyout_interactive_with_options(
        tag.as_ref(),
        owner_hwnd,
        is_dark,
        anchor_center_x_px,
        anchor_bottom_y_px,
        spec,
        None,
        border,
        options,
    ) {
        Some(FlyoutAction::Primary(id)) => Some(id),
        _ => None,
    }
}

/// Interactive flyout with both a secondary-click callback and explicit
/// lifecycle options. This is the tray entry point for: `FlyoutOptions::tray`
/// keeps the popup alive while the app's own native context menu is on screen.
#[allow(clippy::too_many_arguments)]
pub fn show_flyout_interactive_with_options(
    tag: &str,
    owner_hwnd: usize,
    is_dark: bool,
    anchor_center_x_px: i32,
    anchor_bottom_y_px: i32,
    spec: FlyoutSpec,
    on_secondary: Option<&mut dyn FnMut(u32) -> bool>,
    border: BorderStyle,
    options: FlyoutOptions,
) -> Option<FlyoutAction> {
    show_flyout_impl(
        tag,
        owner_hwnd,
        is_dark,
        anchor_center_x_px,
        anchor_bottom_y_px,
        spec,
        on_secondary,
        None,
        border,
        options,
    )
}

/// Interactive flyout with live updates and explicit lifecycle options.
#[allow(clippy::too_many_arguments)]
pub fn show_flyout_interactive_live_with_options<'a>(
    tag: &str,
    owner_hwnd: usize,
    is_dark: bool,
    anchor_center_x_px: i32,
    anchor_bottom_y_px: i32,
    spec: FlyoutSpec,
    on_secondary: Option<&'a mut dyn FnMut(u32) -> bool>,
    border: BorderStyle,
    options: FlyoutOptions,
    on_live: &'a mut dyn FnMut(LiveEvent) -> LiveOutcome,
) -> Option<FlyoutAction> {
    show_flyout_impl(
        tag,
        owner_hwnd,
        is_dark,
        anchor_center_x_px,
        anchor_bottom_y_px,
        spec,
        on_secondary,
        Some(on_live),
        border,
        options,
    )
}

/// Live-updating flyout with explicit lifecycle options (stacks / widget ticks).
#[allow(clippy::too_many_arguments)]
pub fn show_flyout_live_with_options(
    tag: &str,
    owner_hwnd: usize,
    is_dark: bool,
    anchor_center_x_px: i32,
    anchor_bottom_y_px: i32,
    spec: FlyoutSpec,
    border: BorderStyle,
    options: FlyoutOptions,
    on_live: impl FnMut(LiveEvent) -> LiveOutcome,
) {
    let mut on_live = on_live;
    let _ = show_flyout_impl(
        tag,
        owner_hwnd,
        is_dark,
        anchor_center_x_px,
        anchor_bottom_y_px,
        spec,
        None,
        Some(&mut on_live),
        border,
        options,
    );
}

/// Screen coordinates are carried through the private message as `(wparam,
/// lparam)`. Cast via `u32` so negative multi-monitor coordinates survive the
/// round trip regardless of pointer width.
#[must_use]
pub fn pack_point(x: i32, y: i32) -> (WPARAM, LPARAM) {
    (x as u32 as WPARAM, y as u32 as LPARAM)
}

#[must_use]
pub fn unpack_point(wparam: WPARAM, lparam: LPARAM) -> (i32, i32) {
    (wparam as u32 as i32, lparam as u32 as i32)
}

/// The hook's entire payload path, factored so it can be tested without
/// installing a real low-level hook. `target == 0` is a no-op.
pub fn post_menu_candidate(
    target: usize,
    point: POINT,
    mut post: impl FnMut(HWND, u32, WPARAM, LPARAM),
) {
    if target == 0 {
        return;
    }
    let (x, y) = pack_point(point.x, point.y);
    post(target as HWND, WM_APP_MENU_CANDIDATE, x, y);
}

/// Kept pure so the `#32768` discrimination can be tested off the UI thread.
#[must_use]
pub fn is_native_menu_class(class: &[u16]) -> bool {
    String::from_utf16_lossy(class).starts_with("#32768")
}

/// How long a `WindowFromPoint` + `GetClassNameW` result is reused. One animation
/// frame (~16 ms) is enough: a click posts several candidates in that window,
/// but a genuinely new menu opened later is still detected.
pub const MENU_CLASS_CACHE_TTL: Duration = Duration::from_millis(16);

#[derive(Clone, Copy)]
pub struct MenuClassProbe {
    pub(crate) point: POINT,
    pub(crate) is_menu: bool,
    pub(crate) at: Option<Instant>,
}

impl MenuClassProbe {
    pub(crate) const fn empty() -> Self {
        Self {
            point: POINT { x: 0, y: 0 },
            is_menu: false,
            at: None,
        }
    }

    pub(crate) fn is_fresh(self, point: POINT, now: Instant) -> bool {
        self.at
            .is_some_and(|at| now.duration_since(at) < MENU_CLASS_CACHE_TTL)
            && self.point.x == point.x
            && self.point.y == point.y
    }
}

/// Thread-safe handle allowing a background worker to wake an open live flyout
/// (`show_flyout_live_with_options`) and dispatch `LiveEvent::Update` on its UI
/// thread immediately without polling.
#[derive(Clone)]
pub struct LiveUpdateHandle {
    pub(crate) inner: Arc<LiveUpdateSignal>,
}

pub struct LiveUpdateSignal {
    pub(crate) hwnd: AtomicUsize,
    pub(crate) pending: AtomicBool,
    pub(crate) closed: AtomicBool,
    native_tray_layer: std::sync::Mutex<()>,
}

impl Default for LiveUpdateHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveUpdateHandle {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(LiveUpdateSignal {
                hwnd: AtomicUsize::new(0),
                pending: AtomicBool::new(false),
                closed: AtomicBool::new(false),
                native_tray_layer: std::sync::Mutex::new(()),
            }),
        }
    }

    /// Signals that new live data is ready. If the flyout window is already attached,
    /// posts `WM_APP_LIVE_UPDATE`; otherwise leaves `pending` armed so `attach` fires it
    /// as soon as the window is created.
    pub fn notify(&self) {
        if self.inner.closed.load(Ordering::SeqCst) {
            return;
        }
        self.inner.pending.store(true, Ordering::SeqCst);
        let hwnd = self.inner.hwnd.load(Ordering::SeqCst);
        if hwnd != 0 && !self.inner.closed.load(Ordering::SeqCst) {
            unsafe {
                let _ = PostMessageW(hwnd as HWND, WM_APP_LIVE_UPDATE, 0, 0);
            }
        }
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.inner.closed.load(Ordering::Acquire)
    }

    pub(crate) fn forwarding_native_tray(&self) -> bool {
        self.inner.native_tray_layer.try_lock().is_err()
    }

    /// Let Explorer's actual tray receive a double-click without destroying
    /// the originating flyout. Serialize physical forwarding per session,
    /// then restore the topmost layer without taking focus from the app.
    pub fn with_native_tray_layer(&self, forward: impl FnOnce() -> bool) -> bool {
        use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_NOTOPMOST, SWP_NOMOVE};
        let forwarding = self
            .inner
            .native_tray_layer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let hwnd = self.inner.hwnd.load(Ordering::Acquire);
        if hwnd == 0 || self.is_closed() {
            return false;
        }
        let set_layer = |after| {
            // SAFETY: the HWND belongs to the currently attached flyout. No
            // window state is borrowed across this cross-thread Win32 call.
            unsafe {
                SetWindowPos(
                    hwnd as HWND,
                    after,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                ) != 0
            }
        };
        if !set_layer(HWND_NOTOPMOST) {
            return false;
        }
        let forwarded = forward();
        // Restore on the flyout's owning thread after releasing the forwarding
        // gate. This also lets the modal loop handle queued Dock activation
        // messages before it reasserts the flyout's layer.
        drop(forwarding);
        self.notify();
        forwarded
    }

    pub(crate) fn attach(&self, hwnd: usize) {
        if self.inner.closed.load(Ordering::SeqCst) {
            return;
        }
        self.inner.hwnd.store(hwnd, Ordering::SeqCst);
        if self.inner.pending.load(Ordering::SeqCst) && hwnd != 0 {
            unsafe {
                let _ = PostMessageW(hwnd as HWND, WM_APP_LIVE_UPDATE, 0, 0);
            }
        }
    }

    pub(crate) fn clear_pending(&self) {
        self.inner.pending.store(false, Ordering::SeqCst);
    }

    pub fn detach(&self) {
        self.inner.closed.store(true, Ordering::SeqCst);
        self.inner.hwnd.store(0, Ordering::SeqCst);
        self.inner.pending.store(false, Ordering::SeqCst);
    }
}

/// Arms (or clears) hover-leave auto-dismiss for the next flyout opened on this UI thread.
pub fn set_next_hover_anchor(rect: Option<(i32, i32, i32, i32)>) {
    NEXT_HOVER_ANCHOR.with(|slot| {
        *slot.borrow_mut() = rect.map(|(left, top, right, bottom)| RECT {
            left,
            top,
            right,
            bottom,
        });
    });
}

/// Binds an async wakeup handle to the next live flyout opened on this UI thread.
pub fn set_next_live_update_handle(handle: Option<LiveUpdateHandle>) {
    NEXT_LIVE_UPDATE_HANDLE.with(|slot| {
        *slot.borrow_mut() = handle;
    });
}

/// Returns whether `pt` lies inside the flyout, its originating widget rect, or the corridor
/// connecting them so moving the cursor from a hovered widget up into its flyout never closes it.
pub fn point_in_hover_safe_zone(pt: POINT, flyout: RECT, anchor: RECT, pad: i32) -> bool {
    let in_rect = |r: RECT, p: i32| {
        pt.x >= r.left - p && pt.x <= r.right + p && pt.y >= r.top - p && pt.y <= r.bottom + p
    };
    if in_rect(flyout, pad) || in_rect(anchor, pad) {
        return true;
    }
    let bridge = RECT {
        left: flyout.left.min(anchor.left),
        top: flyout.top.min(anchor.top),
        right: flyout.right.max(anchor.right),
        bottom: flyout.bottom.max(anchor.bottom),
    };
    pt.x >= anchor.left.min(flyout.left) - pad
        && pt.x <= anchor.right.max(flyout.right) + pad
        && pt.y >= bridge.top - pad
        && pt.y <= bridge.bottom + pad
}

pub fn mouse_buttons_mask() -> u8 {
    unsafe {
        let l = u8::from((GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000) != 0);
        let r = u8::from((GetAsyncKeyState(VK_RBUTTON as i32) as u16 & 0x8000) != 0);
        let m = u8::from((GetAsyncKeyState(VK_MBUTTON as i32) as u16 & 0x8000) != 0);
        l | (r << 1) | (m << 2)
    }
}

/// Returns whether a native `#32768` menu sits under `point`, reusing a probe
/// from the same animation frame. `unsafe` because Win32 window lookup is involved.
pub fn external_menu_at(point: POINT) -> bool {
    let now = Instant::now();
    if MENU_CLASS_PROBE.with(|cache| cache.borrow().is_fresh(point, now)) {
        return MENU_CLASS_PROBE.with(|cache| cache.borrow().is_menu);
    }
    let under_cursor = unsafe { WindowFromPoint(point) };
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(under_cursor, class.as_mut_ptr(), class.len() as i32) };
    let is_menu = len > 0 && is_native_menu_class(&class[..len as usize]);
    MENU_CLASS_PROBE.with(|cache| {
        *cache.borrow_mut() = MenuClassProbe {
            point,
            is_menu,
            at: Some(now),
        };
    });
    is_menu
}

/// WH_MOUSE_LL observer for clicks (`DockFlyout` + `RetainForExternalContextMenu`).
///
/// Deliberately minimal: it only reads the system-provided point and posts a
/// private message to our own flyout. All `WindowFromPoint`/`GetClassNameW`
/// work happens later in `flyout_wnd_proc` on the UI thread, so a hung foreign
/// window cannot stall the low-level hook and lock the whole system's input.
/// # Safety
/// Called by Windows as a `WH_MOUSE_LL` hook; for `HC_ACTION`, `lparam` must
/// point to a valid `MSLLHOOKSTRUCT`.
pub unsafe extern "system" fn external_menu_hook(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code == HC_ACTION as i32
        && matches!(
            wparam as u32,
            WM_LBUTTONDOWN
                | WM_RBUTTONDOWN
                | windows_sys::Win32::UI::WindowsAndMessaging::WM_MBUTTONDOWN
                | windows_sys::Win32::UI::WindowsAndMessaging::WM_XBUTTONDOWN
        )
    {
        // SAFETY: for HC_ACTION mouse messages the system supplies a valid
        // MSLLHOOKSTRUCT pointer for the lifetime of this callback.
        let info = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        if info.dwExtraInfo != opentaskbar_platform::explorer_tray::NATIVE_TRAY_INPUT_TAG
            || info.flags & windows_sys::Win32::UI::WindowsAndMessaging::LLMHF_INJECTED == 0
        {
            let target = HOOK_TARGET.load(Ordering::Acquire);
            // SAFETY: a private message posted to the flyout window registered in
            // HOOK_TARGET; no synchronous Win32 calls against the window under the
            // cursor happen in the hook.
            post_menu_candidate(target, info.pt, |hwnd, msg, x, y| unsafe {
                PostMessageW(hwnd, msg, x, y);
            });
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}
