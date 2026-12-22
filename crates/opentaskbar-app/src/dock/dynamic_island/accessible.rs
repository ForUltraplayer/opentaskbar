//! MSAA/UIA elements for the DirectComposition Dynamic Island.
//!
//! The island paints everything into a DirectComposition visual tree, so assistive
//! technology would otherwise see only an empty top-level window. Every visible island
//! control gets a transparent native button or trackbar carrying its localized name and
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
    SetWindowTextW, ShowWindow, WM_APP, WM_ERASEBKGND, WM_KEYDOWN, WM_NCHITTEST, WM_PAINT, WM_USER,
    WS_CHILD,
};

/// Posted to the island when assistive technology invokes an element; `wparam` is the
/// element's stable token.
pub(crate) const WM_APP_ISLAND_ACCESSIBLE_INVOKE: u32 = WM_APP + 0x0B;
pub(crate) const WM_APP_ISLAND_ACCESSIBLE_VALUE: u32 = WM_APP + 0x0C;
const WM_SYNC_SLIDER_VALUE: u32 = WM_APP + 0x0D;
// TBM_GETPOS is defined as WM_USER in Commctrl.h.
const TBM_GET_POSITION: u32 = WM_USER;

/// Four header controls, nine page dots, six system actions and two sliders.
pub(crate) const MAX_ACCESSIBLE_ELEMENTS: usize = 21;

/// What an element activates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessibleTarget {
    Header(IslandButton),
    Overlay(IslandOverlayButton),
    Detail(usize),
    Slider(SystemSlider),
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
            IslandButton::Dot(page) => 0x100 + page as usize,
        },
        AccessibleTarget::Overlay(IslandOverlayButton::Dismiss) => 5,
        // Detail tokens are allocated per action lifetime and never reused.
        AccessibleTarget::Detail(_) | AccessibleTarget::Slider(_) => 0,
    }
}

/// Accessible name as a comparable value: an unchanged element never formats a
/// localized string again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccessibleName {
    Expand,
    Collapse,
    Pin,
    Previous,
    Next,
    Page { index: usize, count: usize },
    Dismiss,
    Detail,
}

impl AccessibleName {
    fn text(self) -> std::borrow::Cow<'static, str> {
        use std::borrow::Cow;
        match self {
            Self::Expand => Cow::Borrowed(loc::t(loc::Key::DynamicIslandExpand)),
            Self::Collapse => Cow::Borrowed(loc::t(loc::Key::DynamicIslandCollapse)),
            Self::Pin => Cow::Borrowed(loc::t(loc::Key::DynamicIslandPin)),
            Self::Previous => Cow::Borrowed(loc::t(loc::Key::MediaPrevious)),
            Self::Next => Cow::Borrowed(loc::t(loc::Key::MediaNext)),
            Self::Page { index, count } => {
                let page = (index + 1).to_string();
                let pages = count.to_string();
                Cow::Owned(loc::t(loc::Key::WindowPickerPage.args(&[&page, &pages])))
            }
            Self::Dismiss => Cow::Borrowed(loc::t(loc::Key::Close)),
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
    rect: (i32, i32, i32, i32),
    hwnd: usize,
    slider_label: Option<SliderLabel>,
    /// Part of the currently painted control set.
    wanted: bool,
    /// Last `ShowWindow` state applied to the child.
    visible: bool,
}

#[derive(Debug)]
struct SliderLabel {
    hwnd: usize,
    rect: (i32, i32, i32, i32),
}

impl Item {
    fn create(hwnd: HWND, element: &AccessibleElement) -> Option<Self> {
        let class = wide("BUTTON");
        let text = wide(&element.text());
        let slider = match (element.target, element.value) {
            (AccessibleTarget::Slider(kind), Some(value)) => Some((kind, value)),
            (AccessibleTarget::Slider(_), None) => return None,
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
        // Windows derives a trackbar's UIA name from the preceding static label.
        // Create it first so its position in the dialog order matches the control.
        let slider_label = if slider.is_some() {
            let rect = element.label_rect?;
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
            Some(SliderLabel {
                hwnd: label as usize,
                rect,
            })
        } else {
            None
        };
        // SAFETY: standard child-window creation under this thread's island window;
        // both strings are NUL-terminated and outlive the call.
        let child = unsafe {
            CreateWindowExW(
                0,
                if slider.is_some() {
                    TRACKBAR_CLASSW
                } else {
                    class.as_ptr()
                },
                text.as_ptr(),
                WS_CHILD
                    | if slider.is_some() {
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
            if let Some(label) = slider_label {
                destroy_child(label.hwnd as HWND);
            }
            return None;
        }
        if let Some((kind, value)) = slider {
            send_slider_range(child, kind, value);
        }
        // SAFETY: `child` is a live child of this thread's island window.
        let proc = if slider.is_some() {
            slider_proc
        } else {
            element_proc
        };
        if unsafe { SetWindowSubclass(child, Some(proc), 1, element.token) } == 0 {
            destroy_child(child);
            if let Some(label) = slider_label {
                destroy_child(label.hwnd as HWND);
            }
            return None;
        }
        if let Some(label) = &slider_label {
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
            rect: element.rect,
            hwnd: child as usize,
            slider_label,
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
                SetWindowTextW(self.hwnd as HWND, text.as_ptr());
                if let Some(label) = &self.slider_label {
                    SetWindowTextW(label.hwnd as HWND, text.as_ptr());
                }
            }
        }
        if let (Some(label), Some(rect)) = (&mut self.slider_label, element.label_rect)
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
            if visible && let Some(label) = &self.slider_label {
                ShowWindow(label.hwnd as HWND, SW_SHOWNA);
            }
            ShowWindow(self.hwnd as HWND, if visible { SW_SHOWNA } else { SW_HIDE });
            if !visible && let Some(label) = &self.slider_label {
                ShowWindow(label.hwnd as HWND, SW_HIDE);
            }
        }
    }

    fn destroy(&self) {
        destroy_child(self.hwnd as HWND);
        if let Some(label) = &self.slider_label {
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

fn slider_minimum(kind: SystemSlider) -> u8 {
    match kind {
        SystemSlider::Opacity => {
            widgets::island_system::opacity_percent(widgets::island_system::MIN_ISLAND_OPACITY)
        }
        SystemSlider::Volume | SystemSlider::Brightness => 0,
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

fn send_slider_range(child: HWND, kind: SystemSlider, value: u8) {
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;
    // SAFETY: `child` is a newly created trackbar owned by this thread.
    unsafe {
        SendMessageW(child, TBM_SETRANGEMIN, 0, isize::from(slider_minimum(kind)));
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
            if item.detail.is_none() {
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
                if element.detail.is_some() {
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
    fn matches(&self, element: &AccessibleElement<'_>) -> bool {
        match element.detail {
            Some(detail) => {
                self.target == element.target
                    && self.detail.as_ref().is_some_and(|(page, action)| {
                        page == detail.page && action == detail.action
                    })
            }
            None => self.detail.is_none() && self.token == element.token,
        }
    }
}

impl DynamicIslandWindow {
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
                self.detail_layout.as_ref(),
            )
            && spec.productivity.is_none()
            && spec.dev.is_none()
            && spec.live.is_none()
            && layout.clock.is_none()
            && layout.weather.is_none()
            && layout.pack7.is_none()
            && layout.notch_stats.is_none()
        {
            for (index, &rect) in layout.buttons.iter().enumerate() {
                // System cards use every action in their layout, including timer presets
                // and secondary network pickers. Generic cards show at most three.
                let (action, label) =
                    detail_action_identity(&spec.actions, index, layout.system.is_some());
                let Some(slot) = elements.get_mut(count) else {
                    break;
                };
                *slot = AccessibleElement {
                    token: 0,
                    target: AccessibleTarget::Detail(index),
                    name: AccessibleName::Detail,
                    checked: None,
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
        let shown = self.hide_progress <= 0.001;
        self.accessible
            .sync(self.hwnd as HWND, &elements[..count], shown);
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
                    self.dispatch_detail_button(index);
                }
            }
            AccessibleTarget::Slider(_) => {}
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
        let Some(AccessibleTarget::Slider(kind)) = self.accessible.target(token) else {
            return;
        };
        let Ok(value) = u8::try_from(value) else {
            return;
        };
        if !(slider_minimum(kind)..=100).contains(&value) {
            return;
        }
        // The native control has already moved. Track that value so the next
        // synchronization can restore the model's value if the change fails.
        if let Some(item) = self
            .accessible
            .items
            .iter_mut()
            .find(|item| item.token == token)
        {
            item.value = Some(value);
        }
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
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires an interactive Windows UI Automation session"]
    fn native_slider_uia_range_and_value_change() {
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
            ("Opacity".to_owned(), 0.0, 100.0, 25.0)
        );
        assert!(
            forwarded.contains(&(element.token, 80)),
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
            rect: (0, 0, 1, 1),
            hwnd: 0,
            slider_label: None,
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
