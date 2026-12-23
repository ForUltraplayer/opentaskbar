//! MSAA/UIA elements for the DirectComposition Dynamic Island.
//!
//! The island paints everything into a DirectComposition visual tree, so assistive
//! technology would otherwise see only an empty top-level window. Every visible island
//! control gets a transparent native control carrying its localized name and
//! forwarding input back to the island. Children are pooled by stable token and
//! only touched when their name or rectangle changed; they paint nothing and are
//! transparent to hit-testing, so the island keeps all drawing, pointer and keyboard
//! handling.
use crate::dock::dynamic_island::*;
use crate::widgets::island_system::SystemSlider;
use opentaskbar_core::{i18n as loc, wide};
use windows_sys::Win32::Graphics::Gdi::ValidateRect;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TBM_SETPOS, TBM_SETPOSNOTIFY,
    TBM_SETRANGEMAX, TBM_SETRANGEMIN, TBS_NOTICKS, TRACKBAR_CLASSW,
};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_CLICK, BM_SETCHECK, BS_AUTOCHECKBOX, EVENT_OBJECT_FOCUS, EVENT_OBJECT_STATECHANGE,
    EVENT_OBJECT_VALUECHANGE, GetParent, OBJID_CLIENT, PostMessageW, SW_HIDE, SW_SHOWNA,
    SetWindowTextW, ShowWindow, WM_APP, WM_CHAR, WM_CLEAR, WM_CUT, WM_ERASEBKGND, WM_KEYDOWN,
    WM_NCHITTEST, WM_PAINT, WM_PASTE, WM_SETFOCUS, WM_SETTEXT, WM_UNDO, WM_USER, WS_CHILD,
};

/// Posted to the island when assistive technology invokes an element; `wparam` is the
/// element's stable token.
pub(crate) const WM_APP_ISLAND_ACCESSIBLE_INVOKE: u32 = WM_APP + 0x0B;
pub(crate) const WM_APP_ISLAND_ACCESSIBLE_VALUE: u32 = WM_APP + 0x0C;
const WM_SYNC_SLIDER_VALUE: u32 = WM_APP + 0x0D;
pub(crate) const WM_APP_ISLAND_ACCESSIBLE_NOTE: u32 = WM_APP + 0x0E;
const WM_SYNC_NOTE_TEXT: u32 = WM_APP + 0x0F;
// TBM_GETPOS is defined as WM_USER in Commctrl.h.
const TBM_GET_POSITION: u32 = WM_USER;

/// Five header controls, nine page dots, the clock action, 31 days and six drawer controls.
pub(crate) const MAX_ACCESSIBLE_ELEMENTS: usize = 52;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessibleClockAction {
    Close,
    Input,
    Add,
    Delete(u64),
}

/// What an element activates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessibleTarget {
    Header(IslandButton),
    Overlay(IslandOverlayButton),
    Detail(usize),
    Slider(SystemSlider),
    MediaSeek,
    ClockDay(i32, u32, u32),
    ClockDrawer((i32, u32, u32), AccessibleClockAction),
}

/// Stable token of `target`. Tokens never change meaning, so a queued invocation
/// cannot cross to another control when the layout shifts.
pub(crate) const fn target_token(target: AccessibleTarget) -> usize {
    match target {
        AccessibleTarget::Header(button) => match button {
            IslandButton::Prev => 1,
            IslandButton::Next => 2,
            IslandButton::Expand => 3,
            IslandButton::Pin => 4,
            IslandButton::Maximize => 6,
            IslandButton::Dot(page) => 0x100 + page as usize,
        },
        AccessibleTarget::Overlay(IslandOverlayButton::Dismiss) => 5,
        // Detail tokens are allocated per action lifetime and never reused.
        AccessibleTarget::Detail(_)
        | AccessibleTarget::Slider(_)
        | AccessibleTarget::MediaSeek
        | AccessibleTarget::ClockDay(..)
        | AccessibleTarget::ClockDrawer(..) => 0,
    }
}

/// Accessible name as a comparable value: an unchanged element never formats a
/// localized string again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessibleName {
    Expand,
    Collapse,
    Maximize,
    RestoreSize,
    Pin,
    Previous,
    Next,
    Page { index: usize, count: usize },
    Dismiss,
    Date(i32, u32, u32),
    ClockClose,
    ClockInput,
    ClockAdd,
    ClockDelete,
    Detail,
}

impl AccessibleName {
    fn text(self) -> std::borrow::Cow<'static, str> {
        use std::borrow::Cow;
        match self {
            Self::Expand => Cow::Borrowed(loc::t(loc::Key::DynamicIslandExpand)),
            Self::Collapse => Cow::Borrowed(loc::t(loc::Key::DynamicIslandCollapse)),
            Self::Maximize => Cow::Borrowed(loc::t(loc::Key::DynamicIslandMaximize)),
            Self::RestoreSize => Cow::Borrowed(loc::t(loc::Key::DynamicIslandRestoreSize)),
            Self::Pin => Cow::Borrowed(loc::t(loc::Key::DynamicIslandPin)),
            Self::Previous => Cow::Borrowed(loc::t(loc::Key::MediaPrevious)),
            Self::Next => Cow::Borrowed(loc::t(loc::Key::MediaNext)),
            Self::Page { index, count } => {
                let page = (index + 1).to_string();
                let pages = count.to_string();
                Cow::Owned(loc::t(loc::Key::WindowPickerPage.args(&[&page, &pages])))
            }
            Self::Dismiss => Cow::Borrowed(loc::t(loc::Key::Close)),
            Self::Date(year, month, day) => Cow::Owned(widgets::telemetry::format_long_date(
                loc::language(),
                year,
                month,
                day,
            )),
            Self::ClockClose => Cow::Borrowed(loc::t(loc::Key::Close)),
            Self::ClockInput => Cow::Borrowed(loc::t(loc::Key::CalendarAddNote)),
            Self::ClockAdd => Cow::Borrowed(loc::t(loc::Key::ReminderSave)),
            Self::ClockDelete => Cow::Borrowed(loc::t(loc::Key::StickyNoteDelete)),
            Self::Detail => Cow::Borrowed(""),
        }
    }
}

/// One control the island currently paints, in client pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AccessibleElement<'a> {
    pub(crate) token: usize,
    pub(crate) target: AccessibleTarget,
    pub(crate) name: AccessibleName,
    pub(crate) checked: Option<bool>,
    value: Option<u8>,
    pub(crate) rect: (i32, i32, i32, i32),
    label_rect: Option<(i32, i32, i32, i32)>,
    detail: Option<DetailIdentity<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DetailIdentity<'a> {
    page: &'a str,
    action: &'a str,
    label: &'a str,
}

fn detail_action_identity(
    actions: &[widgets::IslandDetailAction],
    index: usize,
    system: bool,
) -> (&str, &str) {
    // The generic card reserves its final slot for opening the full flyout.
    match actions.get(index).filter(|_| index < 3 || system) {
        Some(action) => (&action.id, &action.label),
        None => ("open_flyout", loc::t(loc::Key::WidgetOpenDetails)),
    }
}

/// Only actions that change a visible toggle expose a checked state.
fn system_action_checked(card: &widgets::island_system::SystemCard, action: &str) -> Option<bool> {
    use widgets::island_system::SystemCard;

    let SystemCard::Quick(quick) = card else {
        return None;
    };
    match action {
        "wifi" => Some(quick.wifi.on),
        "bluetooth" => Some(quick.bluetooth.on),
        "nightlight" => Some(quick.night_light.on),
        // The notification action opens Windows Settings.
        _ => None,
    }
}

/// Returns only actions whose order and identity match the painted Pack 7 controls.
fn pack7_action_identity<'a>(
    detail: &widgets::IslandPack7Detail,
    actions: &'a [widgets::IslandDetailAction],
    index: usize,
) -> Option<(&'a str, &'a str, Option<bool>)> {
    use widgets::IslandPack7Detail;

    let action = actions.get(index)?;
    let checked = match detail {
        IslandPack7Detail::Email(email) => {
            let expected = if email.signed_out {
                ["configure"].as_slice().get(index)
            } else {
                ["openinbox", "refresh"].as_slice().get(index)
            }?;
            if action.id != *expected {
                return None;
            }
            None
        }
        IslandPack7Detail::Todo(todo) => {
            if let Some(task) = todo.tasks.get(index) {
                if action.id.strip_prefix("toggle:")?.parse::<u64>().ok()? != task.id {
                    return None;
                }
                Some(task.completed)
            } else if index == todo.tasks.len() && action.id == "open_flyout" {
                None
            } else {
                return None;
            }
        }
        IslandPack7Detail::Keyboard(keyboard) => {
            let row = keyboard.rows.get(index)?;
            if action.id == "next_layout" {
                if index != 0 || keyboard.rows.len() != 1 {
                    return None;
                }
            } else if action.id.strip_prefix("select:")?.parse::<isize>().ok()? != row.hkl {
                return None;
            }
            Some(row.active)
        }
        IslandPack7Detail::Screenshot(_) => {
            let expected = [
                "mode_region",
                "mode_window",
                "mode_fullscreen",
                "copy_last",
                "open_folder",
            ];
            if action.id != *expected.get(index)? {
                return None;
            }
            None
        }
        IslandPack7Detail::FileDrop(files) => {
            match index {
                0 if action.id == "clear" && !files.files.is_empty() => {}
                1 if action.id == "open_flyout" => {}
                2.. => {
                    let tile = files.files.get((index - 2) / 2)?;
                    let prefix = if index.is_multiple_of(2) {
                        "remove_id:"
                    } else {
                        "copy_id:"
                    };
                    if action.id.strip_prefix(prefix)?.parse::<u64>().ok()? != tile.id {
                        return None;
                    }
                }
                _ => return None,
            }
            None
        }
    };
    Some((&action.id, &action.label, checked))
}

fn awake_action_identity(
    detail: &widgets::island_productivity::ProductivityDetail,
    index: usize,
) -> Option<(&str, &str, Option<bool>)> {
    use widgets::island_productivity::ProductivityDetail;
    let ProductivityDetail::Awake {
        active,
        presets,
        keep_display_label,
        keep_display,
        ..
    } = detail
    else {
        return None;
    };
    if index == 0 {
        return Some((
            "awake_toggle",
            loc::t(if *active {
                loc::Key::AwakeTurnOff
            } else {
                loc::Key::AwakeStayAwake
            }),
            Some(*active),
        ));
    }
    if let Some(preset) = presets.get(index - 1) {
        return Some(("awake_preset", &preset.label, Some(preset.selected)));
    }
    (index == presets.len() + 1).then_some((
        "awake_keep_display",
        keep_display_label.as_str(),
        Some(*keep_display),
    ))
}

impl AccessibleElement<'_> {
    const EMPTY: Self = Self {
        token: 0,
        target: AccessibleTarget::Header(IslandButton::Expand),
        name: AccessibleName::Expand,
        checked: None,
        value: None,
        rect: (0, 0, 1, 1),
        label_rect: None,
        detail: None,
    };

    fn text(&self) -> std::borrow::Cow<'static, str> {
        match self.detail {
            Some(detail) => detail.label.to_owned().into(),
            None => self.name.text(),
        }
    }
}

#[derive(Debug)]
struct Item {
    token: usize,
    target: AccessibleTarget,
    name: AccessibleName,
    detail: Option<(String, String)>,
    detail_label: Option<String>,
    locale_gen: u32,
    checked: Option<bool>,
    value: Option<u8>,
    note_text: Option<String>,
    rect: (i32, i32, i32, i32),
    hwnd: usize,
    native_label: Option<NativeLabel>,
    /// Part of the currently painted control set.
    wanted: bool,
    /// Last `ShowWindow` state applied to the child.
    visible: bool,
}

#[derive(Debug)]
struct NativeLabel {
    hwnd: usize,
    rect: (i32, i32, i32, i32),
}

impl Item {
    fn create(hwnd: HWND, element: &AccessibleElement) -> Option<Self> {
        let class = wide("BUTTON");
        let note = matches!(
            element.target,
            AccessibleTarget::ClockDrawer(_, AccessibleClockAction::Input)
        );
        let text = wide(&element.text());
        let slider = match (element.target, element.value) {
            (target @ (AccessibleTarget::Slider(_) | AccessibleTarget::MediaSeek), Some(value)) => {
                Some((target, value))
            }
            (AccessibleTarget::Slider(_) | AccessibleTarget::MediaSeek, None) => return None,
            _ => None,
        };
        // Child creation notifies the parent synchronously; the guard keeps the
        // island's window procedure from re-entering while its state is borrowed.
        let guard = IslandWndProcGuard::try_enter();
        if slider.is_some() {
            let init = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_BAR_CLASSES,
            };
            // SAFETY: the initialization structure remains live for the call.
            if unsafe { InitCommonControlsEx(&raw const init) } == 0 {
                return None;
            }
        }
        // Windows derives the edit or trackbar's UIA name from the preceding static label.
        // Create it first so its position in the dialog order matches the control.
        let native_label = if slider.is_some() || note {
            let rect = if note {
                element.rect
            } else {
                element.label_rect?
            };
            let class = wide("STATIC");
            // SAFETY: the strings and parent remain live throughout creation.
            let label = unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    text.as_ptr(),
                    WS_CHILD,
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    hwnd,
                    std::ptr::null_mut(),
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null(),
                )
            };
            if label.is_null() {
                return None;
            }
            Some(NativeLabel {
                hwnd: label as usize,
                rect,
            })
        } else {
            None
        };
        // SAFETY: standard child-window creation under this thread's island window;
        // both strings are NUL-terminated and outlive the call.
        let edit_class = wide("EDIT");
        let child = unsafe {
            CreateWindowExW(
                0,
                if note {
                    edit_class.as_ptr()
                } else if slider.is_some() {
                    TRACKBAR_CLASSW
                } else {
                    class.as_ptr()
                },
                if note {
                    std::ptr::null()
                } else {
                    text.as_ptr()
                },
                WS_CHILD
                    | if note {
                        windows_sys::Win32::UI::WindowsAndMessaging::ES_AUTOHSCROLL as u32
                    } else if slider.is_some() {
                        TBS_NOTICKS
                    } else if element.checked.is_some() {
                        BS_AUTOCHECKBOX as u32
                    } else {
                        0
                    },
                element.rect.0,
                element.rect.1,
                element.rect.2,
                element.rect.3,
                hwnd,
                element.token as _,
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        drop(guard);
        if child.is_null() {
            if let Some(label) = native_label {
                destroy_child(label.hwnd as HWND);
            }
            return None;
        }
        if let Some((kind, value)) = slider {
            send_slider_range(child, kind, value);
        }
        // SAFETY: `child` is a live child of this thread's island window.
        let proc = if note {
            note_proc
        } else if slider.is_some() {
            slider_proc
        } else {
            element_proc
        };
        if unsafe { SetWindowSubclass(child, Some(proc), 1, element.token) } == 0 {
            destroy_child(child);
            if let Some(label) = native_label {
                destroy_child(label.hwnd as HWND);
            }
            return None;
        }
        if let Some(label) = &native_label {
            // SAFETY: the label is a live child and paints nothing of its own.
            if unsafe {
                SetWindowSubclass(label.hwnd as HWND, Some(element_proc), 1, element.token)
            } == 0
            {
                destroy_child(child);
                destroy_child(label.hwnd as HWND);
                return None;
            }
        }
        let item = Self {
            token: element.token,
            target: element.target,
            name: element.name,
            detail: element
                .detail
                .map(|d| (d.page.to_owned(), d.action.to_owned())),
            detail_label: element.detail.map(|d| d.label.to_owned()),
            locale_gen: loc::locale_generation(),
            checked: None,
            value: element.value,
            note_text: None,
            rect: element.rect,
            hwnd: child as usize,
            native_label,
            wanted: true,
            visible: false,
        };
        if let Some(checked) = element.checked {
            apply_checked(child, checked, false);
        }
        Some(Self {
            checked: element.checked,
            ..item
        })
    }

    fn update(&mut self, element: &AccessibleElement) {
        self.target = element.target;
        let locale_gen = loc::locale_generation();
        if self.name != element.name
            || self.locale_gen != locale_gen
            || self.detail_label.as_deref() != element.detail.map(|d| d.label)
        {
            self.name = element.name;
            self.locale_gen = locale_gen;
            self.detail_label = element.detail.map(|d| d.label.to_owned());
            let text = wide(&element.text());
            // SAFETY: `self.hwnd` is a live child of this thread's island window and
            // `text` is NUL-terminated for the duration of the call.
            unsafe {
                if !matches!(
                    self.target,
                    AccessibleTarget::ClockDrawer(_, AccessibleClockAction::Input)
                ) {
                    SetWindowTextW(self.hwnd as HWND, text.as_ptr());
                }
                if let Some(label) = &self.native_label {
                    SetWindowTextW(label.hwnd as HWND, text.as_ptr());
                }
            }
        }
        if let (Some(label), Some(rect)) = (&mut self.native_label, element.label_rect)
            && label.rect != rect
        {
            label.rect = rect;
            // SAFETY: the label is a live child of the island window.
            unsafe {
                SetWindowPos(
                    label.hwnd as HWND,
                    std::ptr::null_mut(),
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        if self.checked != element.checked {
            self.checked = element.checked;
            if let Some(checked) = element.checked {
                apply_checked(self.hwnd as HWND, checked, self.visible);
            }
        }
        if self.value != element.value {
            self.value = element.value;
            if let Some(value) = element.value {
                // SAFETY: this is the live trackbar for this item. The private message
                // updates the native value without forwarding it as user input.
                unsafe {
                    let child = self.hwnd as HWND;
                    windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                        child,
                        WM_SYNC_SLIDER_VALUE,
                        0,
                        isize::from(value),
                    );
                    if self.visible {
                        NotifyWinEvent(EVENT_OBJECT_VALUECHANGE, child, OBJID_CLIENT, 0);
                    }
                }
            }
        }
        if self.rect != element.rect {
            self.rect = element.rect;
            // SAFETY: `self.hwnd` is a live child of this thread's island window.
            unsafe {
                SetWindowPos(
                    self.hwnd as HWND,
                    std::ptr::null_mut(),
                    self.rect.0,
                    self.rect.1,
                    self.rect.2,
                    self.rect.3,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn apply_visible(&mut self, shown: bool) {
        let visible = shown && self.wanted;
        if visible == self.visible {
            return;
        }
        self.visible = visible;
        // SAFETY: `self.hwnd` is a live child of this thread's island window;
        // `SW_SHOWNA` never activates the no-activate island.
        unsafe {
            if visible && let Some(label) = &self.native_label {
                ShowWindow(label.hwnd as HWND, SW_SHOWNA);
            }
            ShowWindow(self.hwnd as HWND, if visible { SW_SHOWNA } else { SW_HIDE });
            if !visible && let Some(label) = &self.native_label {
                ShowWindow(label.hwnd as HWND, SW_HIDE);
            }
        }
    }

    fn destroy(&self) {
        destroy_child(self.hwnd as HWND);
        if let Some(label) = &self.native_label {
            destroy_child(label.hwnd as HWND);
        }
    }
}

fn apply_checked(child: HWND, checked: bool, announce: bool) {
    const BST_UNCHECKED: usize = 0;
    const BST_CHECKED: usize = 1;
    // SAFETY: `child` is a live BUTTON child window owned by this thread.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
            child,
            BM_SETCHECK,
            if checked { BST_CHECKED } else { BST_UNCHECKED },
            0,
        );
        if announce {
            NotifyWinEvent(EVENT_OBJECT_STATECHANGE, child, OBJID_CLIENT, 0);
        }
    }
}

fn slider_minimum(target: AccessibleTarget) -> u8 {
    match target {
        AccessibleTarget::Slider(SystemSlider::Opacity) => {
            widgets::island_system::opacity_percent(widgets::island_system::MIN_ISLAND_OPACITY)
        }
        _ => 0,
    }
}

fn slider_identity(
    kind: SystemSlider,
    card: &widgets::island_system::SystemCard,
) -> Option<(&'static str, &str, u8)> {
    use widgets::island_system::SystemCard;
    let value = slider_value(kind, card)?;
    let (id, label) = match (kind, card) {
        (SystemSlider::Volume, SystemCard::Audio(audio)) => {
            ("volume_slider", audio.volume_label.as_str())
        }
        (SystemSlider::Brightness, SystemCard::Quick(quick)) => {
            ("brightness_slider", quick.brightness_label)
        }
        (SystemSlider::Opacity, SystemCard::Quick(quick)) => {
            ("opacity_slider", quick.opacity_label)
        }
        _ => return None,
    };
    Some((id, label, value))
}

fn media_seek_percent(title: &str, can_seek: bool, position: f64, duration: f64) -> Option<u8> {
    if title.is_empty()
        || !can_seek
        || !position.is_finite()
        || !duration.is_finite()
        || duration <= 0.0
    {
        return None;
    }
    Some(((position / duration).clamp(0.0, 1.0) * 100.0).round() as u8)
}

fn send_slider_range(child: HWND, target: AccessibleTarget, value: u8) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;
    // SAFETY: `child` is a newly created trackbar owned by this thread.
    unsafe {
        SendMessageW(
            child,
            TBM_SETRANGEMIN,
            0,
            isize::from(slider_minimum(target)),
        );
        SendMessageW(child, TBM_SETRANGEMAX, 0, 100);
        SendMessageW(child, TBM_SETPOS, 0, isize::from(value));
    }
}

fn destroy_child(child: HWND) {
    // A child destroy notifies the parent synchronously; see `Item::create`.
    let guard = IslandWndProcGuard::try_enter();
    // SAFETY: `child` belongs to this thread and is no longer referenced.
    unsafe {
        DestroyWindow(child);
    }
    drop(guard);
}

/// Pool of child BUTTON windows mirroring the island's painted controls.
#[derive(Debug, Default)]
pub(crate) struct AccessibleElements {
    items: Vec<Item>,
    next_detail_token: usize,
}

impl AccessibleElements {
    fn sync_clock_note(&mut self, text: &str) {
        for item in &mut self.items {
            if !item.wanted
                || !matches!(
                    item.target,
                    AccessibleTarget::ClockDrawer(_, AccessibleClockAction::Input)
                )
                || item.note_text.as_deref() == Some(text)
            {
                continue;
            }
            let wide_text = wide(text);
            // SAFETY: the private message synchronously copies the NUL-terminated
            // text into this thread's edit control without reporting a user edit.
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                    item.hwnd as HWND,
                    WM_SYNC_NOTE_TEXT,
                    0,
                    wide_text.as_ptr() as isize,
                );
                if item.visible {
                    NotifyWinEvent(EVENT_OBJECT_VALUECHANGE, item.hwnd as HWND, OBJID_CLIENT, 0);
                }
            }
            item.note_text = Some(text.to_owned());
        }
    }

    fn take_clock_note(&mut self, token: usize) -> Option<String> {
        let item = self.items.iter_mut().find(|item| {
            item.token == token
                && item.visible
                && matches!(
                    item.target,
                    AccessibleTarget::ClockDrawer(_, AccessibleClockAction::Input)
                )
        })?;
        // Bound the UTF-16 read to the maximum number of scalar values accepted
        // by the note editor, including surrogate pairs and the terminator.
        let mut buffer = [0_u16; CLOCK_NOTE_MAX_CHARS * 2 + 1];
        // SAFETY: the buffer is writable and the child belongs to this UI thread.
        let length = unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW(
                item.hwnd as HWND,
                buffer.as_mut_ptr(),
                buffer.len() as i32,
            )
        };
        let text = String::from_utf16_lossy(&buffer[..length as usize]);
        item.note_text = None;
        Some(
            text.chars()
                .filter(|ch| !ch.is_control())
                .take(CLOCK_NOTE_MAX_CHARS)
                .collect(),
        )
    }

    /// Brings the pool in line with `elements`. Does nothing, and allocates nothing,
    /// while names, positions and visibility are unchanged.
    pub(crate) fn sync(&mut self, hwnd: HWND, elements: &[AccessibleElement], shown: bool) {
        if hwnd.is_null() {
            return;
        }
        for item in &mut self.items {
            item.wanted = false;
        }
        // Retire detail buttons when their page or action disappears. A queued
        // invocation for an old token must never activate a replacement action.
        self.items.retain(|item| {
            if item.detail.is_none()
                && !matches!(
                    item.target,
                    AccessibleTarget::ClockDay(..) | AccessibleTarget::ClockDrawer(..)
                )
            {
                return true;
            }
            let present = elements.iter().any(|element| item.matches(element));
            if !present {
                item.destroy();
            }
            present
        });
        for &element in elements {
            if let Some(item) = self.items.iter_mut().find(|item| item.matches(&element)) {
                item.wanted = true;
                item.update(&element);
            } else {
                self.reserve();
                let mut element = element;
                if element.detail.is_some()
                    || matches!(
                        element.target,
                        AccessibleTarget::ClockDay(..) | AccessibleTarget::ClockDrawer(..)
                    )
                {
                    let Some(token) = self.allocate_detail_token() else {
                        continue;
                    };
                    element.token = token;
                }
                if let Some(item) = Item::create(hwnd, &element) {
                    self.items.push(item);
                }
            }
        }
        for item in &mut self.items {
            item.apply_visible(shown);
        }
    }

    /// Shows or hides every element with the island's slide animation. Cheap to
    /// call every frame: an unchanged state touches no window.
    pub(crate) fn set_shown(&mut self, shown: bool) {
        for item in &mut self.items {
            item.apply_visible(shown);
        }
    }

    /// Target of a pending invocation, only while its element is on screen.
    pub(crate) fn target(&self, token: usize) -> Option<AccessibleTarget> {
        self.items
            .iter()
            .find(|item| item.token == token && item.visible)
            .map(|item| item.target)
    }

    /// Raises `EVENT_OBJECT_FOCUS` for `target` when its element is on screen.
    /// The island keeps the real keyboard focus.
    pub(crate) fn announce_focus(&self, hwnd: HWND, target: AccessibleTarget) {
        if hwnd.is_null() {
            return;
        }
        let Some(item) = self
            .items
            .iter()
            .find(|item| item.target == target && item.visible)
        else {
            return;
        };
        // SAFETY: `item.hwnd` is a live child BUTTON owned by this thread.
        unsafe {
            NotifyWinEvent(EVENT_OBJECT_FOCUS, item.hwnd as HWND, OBJID_CLIENT, 0);
        }
    }

    /// Destroys every child window (island teardown).
    pub(crate) fn clear(&mut self) {
        for item in self.items.drain(..) {
            item.destroy();
        }
    }

    /// Makes room for one more element by destroying an element that is no longer
    /// part of the painted set.
    fn reserve(&mut self) {
        if self.items.len() < MAX_ACCESSIBLE_ELEMENTS {
            return;
        }
        if let Some(index) = self.items.iter().position(|item| !item.wanted) {
            let item = self.items.swap_remove(index);
            item.destroy();
        }
    }

    fn allocate_detail_token(&mut self) -> Option<usize> {
        let token = self.next_detail_token.max(0x1_0000);
        self.next_detail_token = token.checked_add(1)?;
        Some(token)
    }
}

impl Item {
    fn matches_detail(&self, page: &str, action: &str) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|(current_page, current_action)| {
                current_page == page && current_action == action
            })
    }

    fn matches(&self, element: &AccessibleElement<'_>) -> bool {
        if matches!(
            element.target,
            AccessibleTarget::ClockDay(..) | AccessibleTarget::ClockDrawer(..)
        ) {
            return self.target == element.target;
        }
        match element.detail {
            Some(detail) => {
                self.target == element.target && self.matches_detail(detail.page, detail.action)
            }
            None => self.detail.is_none() && self.token == element.token,
        }
    }
}

impl DynamicIslandWindow {
    pub(crate) fn media_seek_value(&mut self) -> Option<u8> {
        if self.current_presentation() != Presentation::Full || !self.media_detail_expanded() {
            return None;
        }
        let bar = self.detail_layout.as_ref()?.media.as_ref()?.progress_bar;
        if bar.2 - bar.0 <= 1.0 {
            return None;
        }
        let snap = self.runtime.get().media_snapshot();
        media_seek_percent(
            &snap.title,
            snap.can_seek && snap.timeline_status.is_ready(),
            snap.effective_position_secs_f64(),
            snap.effective_duration_secs_f64(),
        )
    }

    /// Mirrors the currently painted controls into the accessible child windows.
    /// Called from the paint path so both always share one geometry snapshot.
    pub(crate) fn sync_accessible(&mut self) {
        if is_modal_flyout_active() {
            // A nested modal loop owns the island state; the next paint after it
            // closes re-syncs the elements.
            return;
        }
        let mut elements = [AccessibleElement::EMPTY; MAX_ACCESSIBLE_ELEMENTS];
        let mut count = self.collect_accessible_elements(&mut elements);
        if self.current_presentation() == Presentation::Full
            && self.island.expanded
            && let (Some(page), Some(spec), Some(layout)) = (
                self.detail_page_id.as_deref(),
                self.detail_spec.as_ref(),
                self.detail_layout
                    .as_ref()
                    .filter(|layout| layout.clock.is_some()),
            )
            && let Some(&rect) = layout.buttons.first()
            && let Some(action) = spec.actions.first()
            && let Some(slot) = elements.get_mut(count)
        {
            *slot = AccessibleElement {
                token: 0,
                target: AccessibleTarget::Detail(0),
                name: AccessibleName::Detail,
                checked: None,
                value: None,
                rect: self.client_rect_px(rect),
                label_rect: None,
                detail: Some(DetailIdentity {
                    page,
                    action: &action.id,
                    label: &action.label,
                }),
            };
            count += 1;
        }
        if self.current_presentation() == Presentation::Full
            && self.island.expanded
            && let (Some((year, month, grid)), Some(clock)) = (
                self.clock_calendar,
                self.detail_layout
                    .as_ref()
                    .and_then(|layout| layout.clock.as_ref()),
            )
        {
            for day in 1..=grid.days_in_month {
                let Some(rect) = clock_calendar_day_rect(
                    clock.cal_grid,
                    grid,
                    day,
                    opentaskbar_ui::direction::direction().is_rtl(),
                ) else {
                    continue;
                };
                let Some(slot) = elements.get_mut(count) else {
                    break;
                };
                *slot = AccessibleElement {
                    token: 0,
                    target: AccessibleTarget::ClockDay(year, month, day),
                    name: AccessibleName::Date(year, month, day),
                    checked: Some(self.clock_selected_day == Some((year, month, day))),
                    value: None,
                    rect: self.client_rect_px(rect),
                    label_rect: None,
                    detail: None,
                };
                count += 1;
            }
        }
        if self.current_presentation() == Presentation::Full
            && self.island.expanded
            && let (Some(day), Some(drawer)) = (
                self.clock_selected_day,
                self.detail_layout
                    .as_ref()
                    .and_then(|layout| layout.clock.as_ref())
                    .and_then(|clock| clock.notes_drawer.as_ref()),
            )
        {
            let controls = [
                (
                    AccessibleClockAction::Close,
                    AccessibleName::ClockClose,
                    drawer.close_btn,
                ),
                (
                    AccessibleClockAction::Input,
                    AccessibleName::ClockInput,
                    drawer.input_rect,
                ),
                (
                    AccessibleClockAction::Add,
                    AccessibleName::ClockAdd,
                    drawer.add_btn,
                ),
            ];
            let deletes =
                drawer
                    .note_chips
                    .iter()
                    .zip(&self.clock_note_ids)
                    .map(|((_, rect), &id)| {
                        (
                            AccessibleClockAction::Delete(id),
                            AccessibleName::ClockDelete,
                            *rect,
                        )
                    });
            for (action, name, rect) in controls.into_iter().chain(deletes) {
                let Some(slot) = elements.get_mut(count) else {
                    break;
                };
                *slot = AccessibleElement {
                    token: 0,
                    target: AccessibleTarget::ClockDrawer(day, action),
                    name,
                    checked: None,
                    value: None,
                    rect: self.client_rect_px(rect),
                    label_rect: (action == AccessibleClockAction::Input)
                        .then_some(self.client_rect_px(rect)),
                    detail: None,
                };
                count += 1;
            }
        }
        if self.current_presentation() == Presentation::Full
            && self.island.expanded
            && let (Some(page), Some(spec), Some(layout)) = (
                self.detail_page_id.as_deref(),
                self.detail_spec.as_ref(),
                self.detail_layout.as_ref(),
            )
            && spec.productivity.is_none()
            && spec.dev.is_none()
            && spec.live.is_none()
            && layout.clock.is_none()
            && layout.pack7.is_none()
            && layout.notch_stats.is_none()
        {
            let system_card = self.active_system_card().map(|(_, _, card)| card);
            for (index, &rect) in layout.buttons.iter().enumerate() {
                // System cards use every action in their layout, including timer presets
                // and secondary network pickers. Generic cards show at most three.
                let (action, label) =
                    detail_action_identity(&spec.actions, index, layout.system.is_some());
                let checked = system_card.and_then(|card| system_action_checked(card, action));
                let Some(slot) = elements.get_mut(count) else {
                    break;
                };
                *slot = AccessibleElement {
                    token: 0,
                    target: AccessibleTarget::Detail(index),
                    name: AccessibleName::Detail,
                    checked,
                    value: None,
                    rect: self.client_rect_px(rect),
                    label_rect: None,
                    detail: Some(DetailIdentity {
                        page,
                        action,
                        label,
                    }),
                };
                count += 1;
            }
        }
        if self.current_presentation() == Presentation::Full
            && self.island.expanded
            && let (Some(page), Some(spec), Some(layout)) = (
                self.detail_page_id.as_deref(),
                self.detail_spec.as_ref(),
                self.detail_layout.as_ref(),
            )
            && let Some(detail) = spec.productivity.as_ref()
        {
            for (index, &rect) in layout.buttons.iter().enumerate() {
                let Some((action, label, checked)) = awake_action_identity(detail, index) else {
                    break;
                };
                let Some(slot) = elements.get_mut(count) else {
                    break;
                };
                *slot = AccessibleElement {
                    token: 0,
                    target: AccessibleTarget::Detail(index),
                    name: AccessibleName::Detail,
                    checked,
                    value: None,
                    rect: self.client_rect_px(rect),
                    label_rect: None,
                    detail: Some(DetailIdentity {
                        page,
                        action,
                        label,
                    }),
                };
                count += 1;
            }
        }
        if self.current_presentation() == Presentation::Full
            && self.island.expanded
            && let (Some(page), Some(spec), Some(layout)) = (
                self.detail_page_id.as_deref(),
                self.detail_spec.as_ref(),
                self.detail_layout
                    .as_ref()
                    .filter(|layout| layout.pack7.is_some()),
            )
            && let Some(detail) = self.detail_pack7.as_ref()
        {
            for (index, &rect) in layout.buttons.iter().enumerate() {
                let Some((action, label, checked)) =
                    pack7_action_identity(detail, &spec.actions, index)
                else {
                    continue;
                };
                let Some(slot) = elements.get_mut(count) else {
                    break;
                };
                *slot = AccessibleElement {
                    token: 0,
                    target: AccessibleTarget::Detail(index),
                    name: AccessibleName::Detail,
                    checked,
                    value: None,
                    rect: self.client_rect_px(rect),
                    label_rect: None,
                    detail: Some(DetailIdentity {
                        page,
                        action,
                        label,
                    }),
                };
                count += 1;
            }
        }
        if self.current_presentation() == Presentation::Full
            && self.island.expanded
            && let (Some(page), Some(layout), Some((_, _, card))) = (
                self.detail_page_id.as_deref(),
                self.detail_layout
                    .as_ref()
                    .and_then(|layout| layout.system.as_ref()),
                self.system_card.as_ref().filter(|(id, _, _)| {
                    self.current_widget_id()
                        .is_some_and(|current| current == id)
                }),
            )
        {
            for slider in &layout.sliders {
                let Some((action, label, value)) = slider_identity(slider.kind, card) else {
                    continue;
                };
                let Some(slot) = elements.get_mut(count) else {
                    break;
                };
                *slot = AccessibleElement {
                    token: 0,
                    target: AccessibleTarget::Slider(slider.kind),
                    name: AccessibleName::Detail,
                    checked: None,
                    value: Some(value),
                    rect: self.client_rect_px((
                        slider.track.0 - 4.0,
                        slider.track.1 - 4.0,
                        slider.track.2 + 4.0,
                        slider.track.3 + 4.0,
                    )),
                    label_rect: Some(self.client_rect_px(slider.label)),
                    detail: Some(DetailIdentity {
                        page,
                        action,
                        label,
                    }),
                };
                count += 1;
            }
        }
        if self.current_presentation() == Presentation::Full
            && self.media_detail_expanded()
            && let Some(layout) = self
                .detail_layout
                .as_ref()
                .and_then(|layout| layout.media.as_ref())
        {
            let bar = layout.progress_bar;
            let label = layout.position_label;
            let snap = self.runtime.get().media_snapshot();
            let identity = snap.session_identity();
            if bar.2 - bar.0 > 1.0
                && let Some(value) = media_seek_percent(
                    &snap.title,
                    snap.can_seek && snap.timeline_status.is_ready(),
                    snap.effective_position_secs_f64(),
                    snap.effective_duration_secs_f64(),
                )
                && let Some(slot) = elements.get_mut(count)
            {
                *slot = AccessibleElement {
                    token: 0,
                    target: AccessibleTarget::MediaSeek,
                    name: AccessibleName::Detail,
                    checked: None,
                    value: Some(value),
                    rect: self.client_rect_px((bar.0 - 4.0, bar.1 - 8.0, bar.2 + 4.0, bar.3 + 8.0)),
                    label_rect: Some(self.client_rect_px(label)),
                    detail: Some(DetailIdentity {
                        page: &identity,
                        action: "media_seek",
                        label: loc::t(loc::Key::TodoProgress),
                    }),
                };
                // The snapshot's strings must remain live until the pool has copied them.
                self.accessible.sync(
                    self.hwnd as HWND,
                    &elements[..=count],
                    self.hide_progress <= 0.001,
                );
                return;
            }
        }
        let shown = self.hide_progress <= 0.001;
        self.accessible
            .sync(self.hwnd as HWND, &elements[..count], shown);
        self.accessible.sync_clock_note(&self.clock_note_draft);
    }

    fn collect_accessible_elements(
        &self,
        out: &mut [AccessibleElement<'_>; MAX_ACCESSIBLE_ELEMENTS],
    ) -> usize {
        let mut count = 0;
        let mut push = |target: AccessibleTarget,
                        name: AccessibleName,
                        checked: Option<bool>,
                        rect: DipRect| {
            if let Some(slot) = out.get_mut(count) {
                *slot = AccessibleElement {
                    token: target_token(target),
                    target,
                    name,
                    checked,
                    value: None,
                    rect: self.client_rect_px(rect),
                    label_rect: None,
                    detail: None,
                };
                count += 1;
            }
        };
        match self.current_presentation() {
            Presentation::Full => {
                let header = self.header_layout();
                if let Some(rect) = header.expand {
                    push(
                        AccessibleTarget::Header(IslandButton::Expand),
                        if matches!(
                            self.view_mode(),
                            IslandViewMode::Expanded | IslandViewMode::Maximized
                        ) {
                            AccessibleName::Collapse
                        } else {
                            AccessibleName::Expand
                        },
                        None,
                        rect,
                    );
                }
                if self.pin_visible()
                    && let Some(rect) = header.pin
                {
                    push(
                        AccessibleTarget::Header(IslandButton::Pin),
                        AccessibleName::Pin,
                        Some(self.pinned),
                        rect,
                    );
                }
                if let Some(rect) = header.maximize {
                    push(
                        AccessibleTarget::Header(IslandButton::Maximize),
                        if self.maximized {
                            AccessibleName::RestoreSize
                        } else {
                            AccessibleName::Maximize
                        },
                        None,
                        rect,
                    );
                }
                if let Some(rect) = header.prev {
                    push(
                        AccessibleTarget::Header(IslandButton::Prev),
                        AccessibleName::Previous,
                        None,
                        rect,
                    );
                }
                if let Some(rect) = header.next {
                    push(
                        AccessibleTarget::Header(IslandButton::Next),
                        AccessibleName::Next,
                        None,
                        rect,
                    );
                }
                for (page, rect) in header.dots {
                    if let Ok(page) = u8::try_from(page) {
                        // Same padded target as `hit_button`, so the UIA bounds match
                        // what the pointer can actually click.
                        let hit = (rect.0 - 2.5, rect.1 - 4.0, rect.2 + 2.5, rect.3 + 4.0);
                        push(
                            AccessibleTarget::Header(IslandButton::Dot(page)),
                            AccessibleName::Page {
                                index: usize::from(page),
                                count: self.groups.len(),
                            },
                            Some(page as usize == self.current_page),
                            hit,
                        );
                    }
                }
            }
            Presentation::Overlay => {
                if let Some(layout) = &self.overlay_layout {
                    for (button, rect) in &layout.buttons {
                        push(
                            AccessibleTarget::Overlay(*button),
                            AccessibleName::Dismiss,
                            None,
                            *rect,
                        );
                    }
                }
            }
            Presentation::Minimal => {}
        }
        count
    }

    /// Capsule-local DIPs to client pixels, matching the DirectComposition root
    /// offset (`origin * dpi`, then the local DIP scaled by the same dpi).
    fn client_rect_px(&self, rect: DipRect) -> (i32, i32, i32, i32) {
        let dpi = self.dpi();
        let (ox, oy) = self.origin_dips();
        let ox_px = (ox * dpi).round();
        let oy_px = (oy * dpi).round();
        let left = (ox_px + rect.0 * dpi).round() as i32;
        let top = (oy_px + rect.1 * dpi).round() as i32;
        let right = (ox_px + rect.2 * dpi).round() as i32;
        let bottom = (oy_px + rect.3 * dpi).round() as i32;
        (left, top, (right - left).max(1), (bottom - top).max(1))
    }

    /// Runs an invocation posted by an accessible child button.
    pub(crate) fn invoke_accessible(&mut self, token: usize) {
        if is_modal_flyout_active() {
            return;
        }
        let Some(target) = self.accessible.target(token) else {
            return;
        };
        match target {
            AccessibleTarget::Header(button) => {
                if self.current_presentation() != Presentation::Full {
                    return;
                }
                self.activate_island_button(button);
                self.accessible.announce_focus(self.hwnd as HWND, target);
            }
            AccessibleTarget::Overlay(button) => {
                if self.current_presentation() == Presentation::Overlay {
                    self.dispatch_overlay_button(button);
                }
            }
            AccessibleTarget::Detail(index) => {
                if self.current_presentation() == Presentation::Full && self.island.expanded {
                    let (Some(page), Some(spec), Some(layout)) = (
                        self.detail_page_id.as_deref(),
                        self.detail_spec.as_ref(),
                        self.detail_layout.as_ref(),
                    ) else {
                        return;
                    };
                    if index >= layout.buttons.len() {
                        return;
                    }
                    let action = if let Some(detail) = spec.productivity.as_ref() {
                        awake_action_identity(detail, index).map(|(action, _, _)| action)
                    } else if layout.pack7.is_some() {
                        self.detail_pack7.as_ref().and_then(|detail| {
                            pack7_action_identity(detail, &spec.actions, index)
                                .map(|(action, _, _)| action)
                        })
                    } else if spec.dev.is_none()
                        && spec.live.is_none()
                        && layout.clock.is_none()
                        && layout.notch_stats.is_none()
                    {
                        Some(
                            detail_action_identity(&spec.actions, index, layout.system.is_some()).0,
                        )
                    } else {
                        None
                    };
                    // A posted invocation can outlive the card or action that created it.
                    if !action.is_some_and(|action| {
                        self.accessible
                            .items
                            .iter()
                            .any(|item| item.token == token && item.matches_detail(page, action))
                    }) {
                        return;
                    }
                    self.dispatch_detail_button(index);
                }
            }
            AccessibleTarget::ClockDay(year, month, day) => {
                if self.current_presentation() == Presentation::Full
                    && self.island.expanded
                    && self.clock_calendar.is_some_and(|(y, m, grid)| {
                        y == year && m == month && (1..=grid.days_in_month).contains(&day)
                    })
                {
                    self.toggle_clock_selected_day((year, month, day));
                }
            }
            AccessibleTarget::ClockDrawer(day, action) => {
                if self.current_presentation() != Presentation::Full
                    || !self.island.expanded
                    || self.clock_selected_day != Some(day)
                    || self
                        .detail_layout
                        .as_ref()
                        .and_then(|layout| layout.clock.as_ref())
                        .and_then(|clock| clock.notes_drawer.as_ref())
                        .is_none()
                {
                    return;
                }
                match action {
                    AccessibleClockAction::Close => self.close_clock_notes_drawer(),
                    AccessibleClockAction::Input => {
                        self.set_clock_note_input_focused(true);
                        self.render_all();
                    }
                    AccessibleClockAction::Add => self.commit_clock_note(),
                    AccessibleClockAction::Delete(id) => {
                        if let Some(index) = self.clock_note_ids.iter().position(|&note| note == id)
                        {
                            self.delete_clock_note(index);
                        }
                    }
                }
            }
            AccessibleTarget::Slider(_) | AccessibleTarget::MediaSeek => {}
        }
    }

    /// Applies a native edit value only to the currently visible drawer.
    pub(crate) fn set_accessible_note(&mut self, token: usize) {
        if is_modal_flyout_active()
            || self.current_presentation() != Presentation::Full
            || !self.island.expanded
        {
            return;
        }
        let Some(AccessibleTarget::ClockDrawer(day, AccessibleClockAction::Input)) =
            self.accessible.target(token)
        else {
            return;
        };
        if self.clock_selected_day != Some(day) {
            return;
        }
        if let Some(text) = self.accessible.take_clock_note(token) {
            self.clock_note_draft = text;
            self.render_all();
        }
    }

    /// Applies an accessible trackbar change only while that control is still visible.
    pub(crate) fn set_accessible_slider(&mut self, token: usize, value: isize) {
        if is_modal_flyout_active()
            || self.current_presentation() != Presentation::Full
            || !self.island.expanded
        {
            return;
        }
        let Some(target) = self.accessible.target(token) else {
            return;
        };
        if !matches!(
            target,
            AccessibleTarget::Slider(_) | AccessibleTarget::MediaSeek
        ) {
            return;
        }
        let Ok(value) = u8::try_from(value) else {
            return;
        };
        if !(slider_minimum(target)..=100).contains(&value) {
            return;
        }
        // Record the native value even if the model rejects it, so the next
        // synchronization restores the model's value.
        if let Some(item) = self
            .accessible
            .items
            .iter_mut()
            .find(|item| item.token == token)
        {
            item.value = Some(value);
        }
        if target == AccessibleTarget::MediaSeek {
            if !self.media_detail_expanded()
                || self
                    .detail_layout
                    .as_ref()
                    .and_then(|layout| layout.media.as_ref())
                    .is_none()
            {
                return;
            }
            let snap = self.runtime.get().media_snapshot();
            let identity = snap.session_identity();
            let matches_track = self.accessible.items.iter().any(|item| {
                item.token == token
                    && item
                        .detail
                        .as_ref()
                        .is_some_and(|(track, action)| track == &identity && action == "media_seek")
            });
            if !matches_track
                || media_seek_percent(
                    &snap.title,
                    snap.can_seek && snap.timeline_status.is_ready(),
                    snap.effective_position_secs_f64(),
                    snap.effective_duration_secs_f64(),
                )
                .is_none()
            {
                return;
            }
            self.seek_media_to_ratio(f32::from(value) / 100.0);
            self.render_all();
            return;
        }
        let AccessibleTarget::Slider(kind) = target else {
            return;
        };
        let Some((_, _, card)) = self.active_system_card() else {
            return;
        };
        if slider_value(kind, card).is_some_and(|current| current != value) {
            self.apply_system_slider(kind, slider_ratio(kind, value));
            if kind == SystemSlider::Opacity {
                self.save_and_broadcast();
            }
        }
    }
}

unsafe extern "system" fn slider_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    token: usize,
) -> LRESULT {
    // SAFETY: the subclass is attached to a live trackbar on the island's UI thread.
    unsafe {
        match msg {
            WM_PAINT => {
                ValidateRect(hwnd, std::ptr::null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_SYNC_SLIDER_VALUE => DefSubclassProc(hwnd, TBM_SETPOS, 0, lparam),
            TBM_SETPOS | TBM_SETPOSNOTIFY | WM_KEYDOWN => {
                let before = DefSubclassProc(hwnd, TBM_GET_POSITION, 0, 0);
                let result = DefSubclassProc(hwnd, msg, wparam, lparam);
                let after = DefSubclassProc(hwnd, TBM_GET_POSITION, 0, 0);
                if after != before {
                    PostMessageW(
                        GetParent(hwnd),
                        WM_APP_ISLAND_ACCESSIBLE_VALUE,
                        token,
                        after,
                    );
                }
                result
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe extern "system" fn note_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    token: usize,
) -> LRESULT {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN, VK_TAB};

    // SAFETY: the subclass belongs to this thread's live edit control.
    unsafe {
        match msg {
            WM_PAINT => {
                ValidateRect(hwnd, std::ptr::null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            WM_SYNC_NOTE_TEXT => DefSubclassProc(hwnd, WM_SETTEXT, 0, lparam),
            WM_SETFOCUS => {
                PostMessageW(GetParent(hwnd), WM_APP_ISLAND_ACCESSIBLE_INVOKE, token, 0);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_KEYDOWN if matches!(wparam as u16, VK_ESCAPE | VK_RETURN | VK_TAB) => {
                PostMessageW(GetParent(hwnd), WM_KEYDOWN, wparam, lparam);
                0
            }
            WM_CHAR if matches!(wparam as u16, VK_ESCAPE | VK_RETURN | VK_TAB) => 0,
            WM_SETTEXT | WM_CHAR | WM_CLEAR | WM_CUT | WM_PASTE | WM_UNDO => {
                let result = DefSubclassProc(hwnd, msg, wparam, lparam);
                PostMessageW(GetParent(hwnd), WM_APP_ISLAND_ACCESSIBLE_NOTE, token, 0);
                result
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe extern "system" fn element_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass_id: usize,
    token: usize,
) -> LRESULT {
    // SAFETY: called by the system for a live child window of the island.
    unsafe {
        match msg {
            WM_PAINT => {
                ValidateRect(hwnd, std::ptr::null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTTRANSPARENT as LRESULT,
            BM_CLICK => {
                PostMessageW(GetParent(hwnd), WM_APP_ISLAND_ACCESSIBLE_INVOKE, token, 0);
                0
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod live_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack7_controls_match_current_actions_and_checked_states() {
        use widgets::{
            IslandKeyboardDetail, IslandKeyboardRow, IslandPack7Detail, IslandTodoDetail,
            IslandTodoRow,
        };

        let action = |id: &str, label: &str| widgets::IslandDetailAction {
            id: id.to_owned(),
            label: label.to_owned().into(),
            primary: false,
        };
        let todo = IslandPack7Detail::Todo(IslandTodoDetail {
            title: String::new(),
            remaining_label: String::new(),
            tasks: vec![IslandTodoRow {
                id: 42,
                title: "Task".into(),
                completed: true,
            }],
            placeholder: String::new(),
            submit_label: String::new(),
            empty_label: String::new(),
        });
        let actions = [action("toggle:42", "Task"), action("open_flyout", "Add")];
        assert_eq!(
            pack7_action_identity(&todo, &actions, 0),
            Some(("toggle:42", "Task", Some(true)))
        );
        assert_eq!(
            pack7_action_identity(&todo, &actions, 1),
            Some(("open_flyout", "Add", None))
        );
        assert_eq!(
            pack7_action_identity(&todo, &[action("toggle:43", "Other")], 0),
            None
        );
        assert_eq!(pack7_action_identity(&todo, &actions, 2), None);

        let keyboard = IslandPack7Detail::Keyboard(IslandKeyboardDetail {
            title: String::new(),
            rows: vec![IslandKeyboardRow {
                hkl: 123,
                code: "en".into(),
                display_name: "English".into(),
                active: true,
            }],
        });
        assert_eq!(
            pack7_action_identity(&keyboard, &[action("select:123", "English")], 0),
            Some(("select:123", "English", Some(true)))
        );
        assert_eq!(
            pack7_action_identity(&keyboard, &[action("select:124", "Other")], 0),
            None
        );

        let screenshot = IslandPack7Detail::Screenshot(widgets::IslandScreenshotDetail {
            title: "Screenshot",
            modes: ["Region", "Window", "Fullscreen"],
            last_filename: None,
            copy_label: "Copy",
            folder_label: "Folder",
        });
        let actions = [
            action("mode_region", "Region"),
            action("mode_window", "Window"),
            action("mode_fullscreen", "Fullscreen"),
            action("copy_last", "Copy"),
            action("open_folder", "Folder"),
        ];
        assert_eq!(
            pack7_action_identity(&screenshot, &actions, 4),
            Some(("open_folder", "Folder", None))
        );
        assert_eq!(pack7_action_identity(&screenshot, &actions, 5), None);
        assert_eq!(
            pack7_action_identity(&screenshot, &[action("open_folder", "Folder")], 0),
            None
        );
    }

    #[test]
    fn file_drop_controls_require_the_current_reference_id() {
        use widgets::{IslandFileDropDetail, IslandFileTile, IslandPack7Detail};

        let tile = |id, index| IslandFileTile {
            id,
            index,
            thumbnail: None,
            name: "File".into(),
            size_label: String::new(),
            ext_badge: String::new(),
            badge_rgb: (0, 0, 0),
        };
        let files = |files| {
            IslandPack7Detail::FileDrop(IslandFileDropDetail {
                title: "File Drop",
                count_label: String::new(),
                clear_label: "Clear",
                drop_hint: "Drop",
                empty_label: "Empty",
                files,
            })
        };
        let action = |id: &str| widgets::IslandDetailAction {
            id: id.to_owned(),
            label: "File".into(),
            primary: false,
        };
        let actions = [
            action("clear"),
            action("open_flyout"),
            action("remove_id:42"),
            action("copy_id:42"),
        ];
        let current = files(vec![tile(42, 0)]);
        assert_eq!(
            pack7_action_identity(&current, &actions, 2),
            Some(("remove_id:42", "File", None))
        );
        assert_eq!(
            pack7_action_identity(&current, &actions, 3),
            Some(("copy_id:42", "File", None))
        );
        let reordered = files(vec![tile(43, 0), tile(42, 1)]);
        assert_eq!(pack7_action_identity(&reordered, &actions, 2), None);
        assert_eq!(pack7_action_identity(&reordered, &actions, 3), None);
        assert_eq!(pack7_action_identity(&files(Vec::new()), &actions, 0), None);
    }

    #[test]
    fn clock_controls_keep_tokens_and_synchronize_note_values() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            BM_GETCHECK, CreateWindowExW, MSG, PM_REMOVE, PeekMessageW, SendMessageW, WS_POPUP,
        };

        struct Parent(HWND);
        impl Drop for Parent {
            fn drop(&mut self) {
                destroy_child(self.0);
            }
        }

        let class = wide("STATIC");
        // SAFETY: the hidden parent belongs to this test thread and is released by `Parent`.
        let parent = Parent(unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                100,
                30,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        });
        assert!(!parent.0.is_null());
        let date = |month, checked| AccessibleElement {
            token: 0,
            target: AccessibleTarget::ClockDay(2026, month, 12),
            name: AccessibleName::Date(2026, month, 12),
            checked: Some(checked),
            value: None,
            rect: (0, 0, 24, 24),
            label_rect: None,
            detail: None,
        };
        let mut controls = AccessibleElements::default();
        controls.sync(parent.0, &[date(12, false)], true);
        let first = controls.items.first().expect("calendar control");
        let token = first.token;
        let child = first.hwnd as HWND;
        controls.sync(parent.0, &[date(12, true)], true);
        assert_eq!(
            controls.target(token),
            Some(AccessibleTarget::ClockDay(2026, 12, 12))
        );
        // SAFETY: the child is still live and owned by this thread.
        unsafe {
            assert_eq!(SendMessageW(child, BM_GETCHECK, 0, 0), 1);
            SendMessageW(child, BM_CLICK, 0, 0);
            let mut message = std::mem::MaybeUninit::<MSG>::uninit();
            assert_ne!(
                PeekMessageW(
                    message.as_mut_ptr(),
                    parent.0,
                    WM_APP_ISLAND_ACCESSIBLE_INVOKE,
                    WM_APP_ISLAND_ACCESSIBLE_INVOKE,
                    PM_REMOVE
                ),
                0
            );
            assert_eq!(message.assume_init().wParam, token);
        }
        controls.sync(parent.0, &[date(1, false)], true);
        assert_eq!(controls.target(token), None);
        assert_ne!(
            controls.items.first().expect("new calendar control").token,
            token
        );
        let delete = |id| AccessibleElement {
            target: AccessibleTarget::ClockDrawer((2026, 1, 12), AccessibleClockAction::Delete(id)),
            name: AccessibleName::ClockDelete,
            ..date(1, false)
        };
        controls.sync(parent.0, &[delete(42)], true);
        let old_delete = controls.items.first().expect("delete control").token;
        controls.sync(parent.0, &[delete(43)], true);
        assert_eq!(controls.target(old_delete), None);
        assert_eq!(
            controls
                .items
                .first()
                .expect("replacement delete control")
                .target,
            AccessibleTarget::ClockDrawer((2026, 1, 12), AccessibleClockAction::Delete(43))
        );
        let input = AccessibleElement {
            target: AccessibleTarget::ClockDrawer((2026, 1, 12), AccessibleClockAction::Input),
            name: AccessibleName::ClockInput,
            ..date(1, false)
        };
        controls.sync(parent.0, &[input], true);
        let input_item = controls.items.first().expect("note input");
        let input_token = input_item.token;
        let input_hwnd = input_item.hwnd as HWND;
        controls.sync_clock_note("Initial note");
        // SAFETY: the test owns the edit and the UTF-16 strings remain live for each call.
        unsafe {
            let text = wide(&"ğ".repeat(CLOCK_NOTE_MAX_CHARS + 5));
            SetWindowTextW(input_hwnd, text.as_ptr());
            let mut message = std::mem::MaybeUninit::<MSG>::uninit();
            assert_ne!(
                PeekMessageW(
                    message.as_mut_ptr(),
                    parent.0,
                    WM_APP_ISLAND_ACCESSIBLE_NOTE,
                    WM_APP_ISLAND_ACCESSIBLE_NOTE,
                    PM_REMOVE,
                ),
                0
            );
            assert_eq!(message.assume_init().wParam, input_token);
        }
        let text = controls.take_clock_note(input_token).expect("current note");
        assert_eq!(text, "ğ".repeat(CLOCK_NOTE_MAX_CHARS));
        controls.sync_clock_note(&text);
        assert_eq!(
            controls.take_clock_note(input_token).as_deref(),
            Some(text.as_str())
        );
        controls.sync(parent.0, &[date(1, false)], true);
        assert_eq!(controls.take_clock_note(input_token), None);
        let task = |action| AccessibleElement {
            token: 0,
            target: AccessibleTarget::Detail(0),
            name: AccessibleName::Detail,
            checked: Some(false),
            value: None,
            rect: (0, 0, 80, 24),
            label_rect: None,
            detail: Some(DetailIdentity {
                page: "todo",
                action,
                label: "Task",
            }),
        };
        controls.sync(parent.0, &[task("toggle:42")], true);
        let old_task = controls.items.first().expect("task control").token;
        controls.sync(parent.0, &[task("toggle:43")], true);
        assert_eq!(controls.target(old_task), None);
        assert_ne!(
            controls.items.first().expect("replacement task").token,
            old_task
        );
        for item in controls.items.drain(..) {
            item.destroy();
        }
    }

    #[test]
    #[ignore = "requires an interactive Windows UI Automation session"]
    fn clock_and_header_controls_expose_uia_names_and_actions() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        use windows::Win32::Foundation::HWND as AutomationHwnd;
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        };
        use windows::Win32::UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, IUIAutomationTogglePattern,
            IUIAutomationValuePattern, UIA_ButtonControlTypeId, UIA_EditControlTypeId,
            UIA_InvokePatternId, UIA_TogglePatternId, UIA_ValuePatternId,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
            WS_POPUP, WS_VISIBLE,
        };

        struct Parent(HWND);
        impl Drop for Parent {
            fn drop(&mut self) {
                destroy_child(self.0);
            }
        }

        let class = wide("STATIC");
        // SAFETY: the off-screen parent belongs to this test thread.
        let parent = Parent(unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | WS_VISIBLE,
                -30000,
                -30000,
                260,
                40,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        });
        assert!(!parent.0.is_null());
        let day = AccessibleElement {
            token: 0x1_0000,
            target: AccessibleTarget::ClockDay(2026, 12, 12),
            name: AccessibleName::Date(2026, 12, 12),
            checked: Some(false),
            value: None,
            rect: (0, 0, 40, 24),
            label_rect: None,
            detail: None,
        };
        let add = AccessibleElement {
            token: 0x1_0001,
            target: AccessibleTarget::ClockDrawer((2026, 12, 12), AccessibleClockAction::Add),
            name: AccessibleName::ClockAdd,
            checked: None,
            rect: (50, 0, 80, 24),
            ..day
        };
        let input = AccessibleElement {
            token: 0x1_0002,
            target: AccessibleTarget::ClockDrawer((2026, 12, 12), AccessibleClockAction::Input),
            name: AccessibleName::ClockInput,
            rect: (140, 0, 60, 24),
            label_rect: Some((140, 0, 60, 24)),
            ..day
        };
        let maximize = AccessibleElement {
            token: target_token(AccessibleTarget::Header(IslandButton::Maximize)),
            target: AccessibleTarget::Header(IslandButton::Maximize),
            name: AccessibleName::Maximize,
            checked: None,
            rect: (210, 0, 32, 24),
            ..day
        };
        let expected = (
            day.text().into_owned(),
            add.text().into_owned(),
            input.text().into_owned(),
            maximize.text().into_owned(),
        );
        let mut day_item = Item::create(parent.0, &day).expect("calendar day");
        let mut add_item = Item::create(parent.0, &add).expect("save button");
        let mut input_item = Item::create(parent.0, &input).expect("note input");
        let mut maximize_item = Item::create(parent.0, &maximize).expect("maximize button");
        day_item.apply_visible(true);
        add_item.apply_visible(true);
        input_item.apply_visible(true);
        maximize_item.apply_visible(true);
        let initial = wide("Initial note");
        // SAFETY: the private message copies the live string into the test edit.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW(
                input_item.hwnd as HWND,
                WM_SYNC_NOTE_TEXT,
                0,
                initial.as_ptr() as isize,
            );
        }
        let handles = (
            day_item.hwnd,
            add_item.hwnd,
            input_item.hwnd,
            maximize_item.hwnd,
        );
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            // SAFETY: this worker owns its COM apartment and the parent remains alive.
            let result = unsafe {
                let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                let result = (|| -> windows::core::Result<_> {
                    let automation: IUIAutomation =
                        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                    let day = automation.ElementFromHandle(AutomationHwnd(handles.0 as _))?;
                    let add = automation.ElementFromHandle(AutomationHwnd(handles.1 as _))?;
                    let input = automation.ElementFromHandle(AutomationHwnd(handles.2 as _))?;
                    let maximize = automation.ElementFromHandle(AutomationHwnd(handles.3 as _))?;
                    let names = (
                        day.CurrentName()?.to_string(),
                        add.CurrentName()?.to_string(),
                        input.CurrentName()?.to_string(),
                        maximize.CurrentName()?.to_string(),
                    );
                    assert_eq!(input.CurrentControlType()?, UIA_EditControlTypeId);
                    assert_eq!(maximize.CurrentControlType()?, UIA_ButtonControlTypeId);
                    let value: IUIAutomationValuePattern =
                        input.GetCurrentPatternAs(UIA_ValuePatternId)?;
                    assert_eq!(value.CurrentValue()?.to_string(), "Initial note");
                    value.SetValue(&windows::core::BSTR::from("Updated note"))?;
                    let toggle: IUIAutomationTogglePattern =
                        day.GetCurrentPatternAs(UIA_TogglePatternId)?;
                    let invoke: IUIAutomationInvokePattern =
                        add.GetCurrentPatternAs(UIA_InvokePatternId)?;
                    toggle.Toggle()?;
                    invoke.Invoke()?;
                    let maximize_invoke: IUIAutomationInvokePattern =
                        maximize.GetCurrentPatternAs(UIA_InvokePatternId)?;
                    maximize_invoke.Invoke()?;
                    Ok(names)
                })();
                if initialized {
                    CoUninitialize();
                }
                result
            };
            let _ = sender.send(result);
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut forwarded = Vec::new();
        let result = loop {
            // SAFETY: this thread owns the windows and pumps its messages for UIA.
            unsafe {
                let mut message = std::mem::MaybeUninit::<MSG>::uninit();
                while PeekMessageW(message.as_mut_ptr(), std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0
                {
                    let message = message.assume_init_read();
                    if matches!(
                        message.message,
                        WM_APP_ISLAND_ACCESSIBLE_INVOKE | WM_APP_ISLAND_ACCESSIBLE_NOTE
                    ) {
                        forwarded.push((message.message, message.wParam));
                    } else {
                        TranslateMessage(&raw const message);
                        DispatchMessageW(&raw const message);
                    }
                }
            }
            match receiver.try_recv() {
                Ok(result) => break result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    panic!("UIA worker exited without a result")
                }
                Err(mpsc::TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "UIA provider timed out");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        };
        worker.join().expect("UIA worker");
        assert_eq!(result.expect("native UIA patterns"), expected);
        assert!(forwarded.contains(&(WM_APP_ISLAND_ACCESSIBLE_INVOKE, day.token)));
        assert!(forwarded.contains(&(WM_APP_ISLAND_ACCESSIBLE_INVOKE, add.token)));
        assert!(forwarded.contains(&(WM_APP_ISLAND_ACCESSIBLE_INVOKE, maximize.token)));
        assert!(forwarded.contains(&(WM_APP_ISLAND_ACCESSIBLE_NOTE, input.token)));
        let mut controls = AccessibleElements {
            items: vec![input_item],
            ..AccessibleElements::default()
        };
        assert_eq!(
            controls.take_clock_note(input.token).as_deref(),
            Some("Updated note")
        );
        day_item.destroy();
        add_item.destroy();
        maximize_item.update(&AccessibleElement {
            name: AccessibleName::RestoreSize,
            ..maximize
        });
        maximize_item.destroy();
        controls.clear();
    }

    #[test]
    fn media_seek_requires_a_track_and_a_valid_seekable_timeline() {
        assert_eq!(media_seek_percent("Track", true, 25.0, 100.0), Some(25));
        assert_eq!(media_seek_percent("Track", true, 110.0, 100.0), Some(100));
        assert_eq!(media_seek_percent("Track", true, -1.0, 100.0), Some(0));
        assert_eq!(media_seek_percent("", true, 25.0, 100.0), None);
        assert_eq!(media_seek_percent("Track", false, 25.0, 100.0), None);
        assert_eq!(media_seek_percent("Track", true, 25.0, 0.0), None);
        assert_eq!(media_seek_percent("Track", true, f64::NAN, 100.0), None);
        assert_eq!(media_seek_percent("Track", true, 25.0, f64::INFINITY), None);
    }

    #[test]
    #[ignore = "requires an interactive Windows UI Automation session"]
    fn native_slider_uia_range_and_value_change() {
        check_native_slider_uia(
            AccessibleTarget::Slider(SystemSlider::Opacity),
            "Opacity",
            25.0,
            80,
        );
        check_native_slider_uia(AccessibleTarget::MediaSeek, "Progress", 40.0, 75);
    }

    fn check_native_slider_uia(
        target: AccessibleTarget,
        label: &'static str,
        initial: f64,
        changed: isize,
    ) {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        use windows::Win32::Foundation::HWND as AutomationHwnd;
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
        };
        use windows::Win32::UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationRangeValuePattern, UIA_RangeValuePatternId,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
            WS_POPUP,
        };

        struct Parent(HWND);
        impl Drop for Parent {
            fn drop(&mut self) {
                destroy_child(self.0);
            }
        }

        let class = wide("STATIC");
        // SAFETY: the off-screen parent belongs to this test thread and is released by `Parent`.
        let parent = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP | windows_sys::Win32::UI::WindowsAndMessaging::WS_VISIBLE,
                -30000,
                -30000,
                100,
                30,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        assert!(!parent.is_null());
        let parent = Parent(parent);
        let element = AccessibleElement {
            token: 0x1_0000,
            target,
            name: AccessibleName::Detail,
            checked: None,
            value: Some(40),
            rect: (0, 0, 100, 24),
            label_rect: Some((0, 0, 100, 10)),
            detail: Some(DetailIdentity {
                page: "quicksettings",
                action: "opacity_slider",
                label,
            }),
        };
        let mut item = Item::create(parent.0, &element).expect("create native trackbar");
        item.apply_visible(true);
        let child = item.hwnd;
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            // SAFETY: this test worker owns its COM apartment. All interfaces are
            // released before uninitializing it, and the parent remains alive.
            let result = unsafe {
                let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                let result = (|| -> windows::core::Result<_> {
                    let automation: IUIAutomation =
                        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
                    let element = automation.ElementFromHandle(AutomationHwnd(child as _))?;
                    let range: IUIAutomationRangeValuePattern =
                        element.GetCurrentPatternAs(UIA_RangeValuePatternId)?;
                    let values = (
                        element.CurrentName()?.to_string(),
                        range.CurrentMinimum()?,
                        range.CurrentMaximum()?,
                        range.CurrentValue()?,
                    );
                    range.SetValue(75.0)?;
                    Ok(values)
                })();
                if initialized {
                    CoUninitialize();
                }
                result
            };
            let _ = sender.send(result);
        });
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut forwarded = Vec::new();
        let result = loop {
            // SAFETY: the test thread pumps its own window messages while UIA
            // calls the native provider on the worker thread.
            unsafe {
                let mut message = std::mem::MaybeUninit::<MSG>::uninit();
                while PeekMessageW(message.as_mut_ptr(), std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0
                {
                    let message = message.assume_init_read();
                    if message.message == WM_APP_ISLAND_ACCESSIBLE_VALUE {
                        forwarded.push((message.wParam, message.lParam));
                    } else {
                        TranslateMessage(&raw const message);
                        DispatchMessageW(&raw const message);
                    }
                }
            }
            match receiver.try_recv() {
                Ok(result) => break result,
                Err(mpsc::TryRecvError::Disconnected) => {
                    panic!("UIA worker exited without a result")
                }
                Err(mpsc::TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "UIA provider timed out");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        };
        worker.join().expect("UIA worker");
        // The Windows trackbar provider exposes its range as a normalized percentage.
        assert_eq!(
            result.expect("native UIA range pattern"),
            (label.to_owned(), 0.0, 100.0, initial)
        );
        assert!(
            forwarded.contains(&(element.token, changed)),
            "UIA change was not forwarded"
        );
    }

    #[test]
    fn native_slider_forwards_external_changes_without_echoing_synchronization() {
        use windows_sys::Win32::UI::Controls::{TBM_GETRANGEMAX, TBM_GETRANGEMIN};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, MSG, PM_REMOVE, PeekMessageW, SendMessageW, WS_POPUP,
        };

        struct Parent(HWND);
        impl Drop for Parent {
            fn drop(&mut self) {
                destroy_child(self.0);
            }
        }

        fn take_message(parent: HWND) -> Option<(usize, isize)> {
            let mut message = std::mem::MaybeUninit::<MSG>::uninit();
            // SAFETY: PeekMessageW initializes `message` when it returns nonzero.
            unsafe {
                if PeekMessageW(
                    message.as_mut_ptr(),
                    parent,
                    WM_APP_ISLAND_ACCESSIBLE_VALUE,
                    WM_APP_ISLAND_ACCESSIBLE_VALUE,
                    PM_REMOVE,
                ) == 0
                {
                    return None;
                }
                let message = message.assume_init();
                Some((message.wParam, message.lParam))
            }
        }

        let class = wide("STATIC");
        // SAFETY: the class name is NUL-terminated. The hidden test window has no
        // shell integration and is destroyed by `Parent` on every exit path.
        let parent = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                100,
                30,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        assert!(!parent.is_null());
        let parent = Parent(parent);
        let element = AccessibleElement {
            token: 0x1_0000,
            target: AccessibleTarget::Slider(SystemSlider::Opacity),
            name: AccessibleName::Detail,
            checked: None,
            value: Some(40),
            rect: (0, 0, 100, 24),
            label_rect: Some((0, 0, 100, 10)),
            detail: Some(DetailIdentity {
                page: "quicksettings",
                action: "opacity_slider",
                label: "Opacity",
            }),
        };
        let mut item = Item::create(parent.0, &element).expect("create native trackbar");
        let child = item.hwnd as HWND;
        // SAFETY: `child` is a live trackbar owned by the hidden test parent.
        unsafe {
            assert_eq!(SendMessageW(child, TBM_GETRANGEMIN, 0, 0), 20);
            assert_eq!(SendMessageW(child, TBM_GETRANGEMAX, 0, 0), 100);
            assert_eq!(SendMessageW(child, TBM_GET_POSITION, 0, 0), 40);
        }
        item.update(&AccessibleElement {
            value: Some(60),
            ..element
        });
        assert_eq!(take_message(parent.0), None);
        // SAFETY: the same live trackbar receives the external value change.
        unsafe {
            assert_eq!(SendMessageW(child, TBM_GET_POSITION, 0, 0), 60);
            SendMessageW(child, TBM_SETPOS, 0, 75);
        }
        assert_eq!(take_message(parent.0), Some((element.token, 75)));
        // SAFETY: setting an unchanged value must not enqueue another change.
        unsafe {
            SendMessageW(child, TBM_SETPOS, 0, 75);
        }
        assert_eq!(take_message(parent.0), None);
    }

    #[test]
    fn awake_controls_expose_their_labels_and_checked_state() {
        use widgets::island_productivity::{AwakePreset, ProductivityDetail};

        let detail = ProductivityDetail::Awake {
            countdown: String::new(),
            active: true,
            ends: String::new(),
            presets: vec![AwakePreset {
                minutes: 30,
                label: "30 min".into(),
                selected: true,
            }],
            keep_display_label: "Keep display on".into(),
            keep_display: false,
        };
        assert_eq!(
            awake_action_identity(&detail, 0).map(|v| v.2),
            Some(Some(true))
        );
        assert_eq!(
            awake_action_identity(&detail, 1),
            Some(("awake_preset", "30 min", Some(true)))
        );
        assert_eq!(
            awake_action_identity(&detail, 2),
            Some(("awake_keep_display", "Keep display on", Some(false)))
        );
        assert_eq!(awake_action_identity(&detail, 3), None);
    }

    #[test]
    fn system_actions_keep_their_identity_after_the_third_button() {
        let actions: Vec<_> = ["wifi", "wifi_more", "bluetooth", "bluetooth_more"]
            .into_iter()
            .map(|id| widgets::IslandDetailAction {
                id: id.into(),
                label: id.into(),
                primary: false,
            })
            .collect();
        assert_eq!(
            detail_action_identity(&actions, 3, true),
            ("bluetooth_more", "bluetooth_more")
        );
        assert_eq!(detail_action_identity(&actions, 3, false).0, "open_flyout");
    }

    #[test]
    fn quick_settings_exposes_toggle_state_only_for_toggles() {
        use widgets::island_system::{QuickCard, QuickTile, SystemCard};

        let tile = |on| QuickTile {
            glyph: "",
            label: "",
            on,
        };
        let card = SystemCard::Quick(QuickCard {
            wifi: tile(true),
            bluetooth: tile(false),
            night_light: tile(true),
            do_not_disturb: tile(false),
            brightness_label: "",
            brightness: None,
            opacity_label: "",
            opacity: 100,
        });
        assert_eq!(system_action_checked(&card, "wifi"), Some(true));
        assert_eq!(system_action_checked(&card, "bluetooth"), Some(false));
        assert_eq!(system_action_checked(&card, "nightlight"), Some(true));
        for action in ["wifi_more", "bluetooth_more", "dnd", "open_flyout"] {
            assert_eq!(system_action_checked(&card, action), None);
        }
        let timer = SystemCard::Timer {
            clock: String::new(),
            countdown: None,
        };
        assert_eq!(system_action_checked(&timer, "wifi"), None);
    }

    #[test]
    fn detail_tokens_are_never_reused_or_confused_with_header_tokens() {
        let mut elements = AccessibleElements::default();
        let first = elements.allocate_detail_token().unwrap();
        let second = elements.allocate_detail_token().unwrap();
        assert!(first > 0x100 + usize::from(u8::MAX));
        assert!(second > first);
        elements.next_detail_token = usize::MAX;
        assert_eq!(elements.allocate_detail_token(), None);
    }

    #[test]
    fn maximize_header_has_a_stable_distinct_accessibility_token() {
        let maximize = target_token(AccessibleTarget::Header(IslandButton::Maximize));
        for button in [
            IslandButton::Expand,
            IslandButton::Pin,
            IslandButton::Prev,
            IslandButton::Next,
            IslandButton::Dot(0),
            IslandButton::Dot(u8::MAX),
        ] {
            assert_ne!(maximize, target_token(AccessibleTarget::Header(button)));
        }
        assert_ne!(
            AccessibleName::Maximize.text(),
            AccessibleName::RestoreSize.text()
        );
    }

    #[test]
    fn detail_identity_changes_with_page_or_action() {
        let item = Item {
            token: 0x1_0000,
            target: AccessibleTarget::Detail(0),
            name: AccessibleName::Detail,
            detail: Some(("audio".into(), "mute".into())),
            detail_label: Some("Mute".into()),
            locale_gen: 0,
            checked: None,
            value: None,
            note_text: None,
            rect: (0, 0, 1, 1),
            hwnd: 0,
            native_label: None,
            wanted: false,
            visible: false,
        };
        let element = AccessibleElement {
            token: 0,
            target: AccessibleTarget::Detail(0),
            name: AccessibleName::Detail,
            checked: None,
            value: None,
            rect: (0, 0, 1, 1),
            label_rect: None,
            detail: Some(DetailIdentity {
                page: "audio",
                action: "mute",
                label: "Unmute",
            }),
        };
        assert!(item.matches_detail("audio", "mute"));
        assert!(!item.matches_detail("video", "mute"));
        assert!(!item.matches_detail("audio", "volume"));
        assert!(item.matches(&element));
        assert!(!item.matches(&AccessibleElement {
            detail: Some(DetailIdentity {
                page: "video",
                ..element.detail.unwrap()
            }),
            ..element
        }));
        assert!(!item.matches(&AccessibleElement {
            detail: Some(DetailIdentity {
                action: "volume",
                ..element.detail.unwrap()
            }),
            ..element
        }));
    }
}
