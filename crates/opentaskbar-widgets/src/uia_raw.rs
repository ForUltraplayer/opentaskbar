//! Minimal raw-COM UI Automation bindings used by `media_ext::librewolf_timeline`.
//!
//! The workspace `windows` crate (owned by the orchestrator) does not enable the
//! `Win32_UI_Accessibility` feature, so the strongly-typed `IUIAutomation*` interfaces are not
//! available. These vtables are the exact ABI layout of `uiautomationclient.h` (verified against
//! the generated `windows` 0.61 bindings), which lets the production reader call the same COM
//! objects without changing any `Cargo.toml`. When the feature is enabled later, `media_ext` can
//! switch to the typed bindings; this module stays private and warning-clean.
#![allow(
    clippy::borrow_as_ptr,
    clippy::ptr_cast_constness,
    clippy::undocumented_unsafe_blocks
)]

use std::ffi::c_void;
use std::marker::PhantomData;
use std::ptr;

use windows::core::{BSTR, GUID};

const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;

/// Minimal COM `VARIANT` layout matching `oaidl.h` on both x86 (16 B) and
/// x86_64 (24 B), 8-byte aligned. Keeping this local avoids enabling the
/// `Win32_System_Ole` feature (~930 KB plus 1,100+ OLE-gated methods across
/// Shell, Accessibility, and COM) in `windows 0.62` solely for
/// `IUIAutomation::CreatePropertyCondition`.
#[repr(C)]
#[derive(Clone, Copy)]
union RawVariantData {
    l_val: i32,
    bstr_val: *const u16,
    _align_i64: i64,
    _record_pair: [usize; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    data: RawVariantData,
}

impl RawVariant {
    const fn from_i32(value: i32) -> Self {
        Self {
            vt: VT_I4,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            data: RawVariantData { l_val: value },
        }
    }

    /// Borrows `bstr`'s COM `BSTR` pointer for a synchronous `[in]` call.
    /// The caller must keep `bstr` alive until the COM call returns.
    fn from_bstr_ref(bstr: &BSTR) -> Self {
        let bstr_val = bstr.as_ptr();
        Self {
            vt: VT_BSTR,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            data: RawVariantData { bstr_val },
        }
    }
}

pub type ComPtr = *mut c_void;

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoCreateInstance(
        clsid: *const GUID,
        outer: *mut c_void,
        cls_context: u32,
        iid: *const GUID,
        out: *mut ComPtr,
    ) -> i32;
}

// CLSID / IID values from uiautomationclient.h.
const CLSID_CUI_AUTOMATION: GUID = GUID::from_u128(0xff48dba4_60ef_4201_aa87_54103eef594e);
const IID_IUI_AUTOMATION: GUID = GUID::from_u128(0x30cbe57d_d9d0_452a_ab13_7ac5ac4825ee);
const IID_IUI_AUTOMATION_RANGE_VALUE_PATTERN: GUID =
    GUID::from_u128(0x59213f4f_7346_49e5_b120_80555987a148);
const IID_IUI_AUTOMATION_VALUE_PATTERN: GUID =
    GUID::from_u128(0xa94cd8b1_0844_4cd6_9d2d_640537ab39e9);

pub const TREE_SCOPE_DESCENDANTS: i32 = 4;
pub const UIA_CONTROL_TYPE_PROPERTY_ID: i32 = 30003;
pub const UIA_AUTOMATION_ID_PROPERTY_ID: i32 = 30011;
pub const UIA_DOCUMENT_CONTROL_TYPE_ID: i32 = 50030;
pub const UIA_SLIDER_CONTROL_TYPE_ID: i32 = 50015;
pub const UIA_RANGE_VALUE_PATTERN_ID: i32 = 10003;
pub const UIA_VALUE_PATTERN_ID: i32 = 10002;

#[repr(C)]
struct UnknownVtbl {
    query_interface: unsafe extern "system" fn(ComPtr, *const GUID, *mut ComPtr) -> i32,
    add_ref: unsafe extern "system" fn(ComPtr) -> u32,
    release: unsafe extern "system" fn(ComPtr) -> u32,
}

/// IUIAutomation vtable (0-based slots, `IUnknown` occupies 0..2).
///
/// SDK order: 3 `CompareElements`, 4 `CompareRuntimeIds`, 5 `GetRootElement`,
/// 6 `ElementFromHandle`, …, 21 `CreateTrueCondition`, 22 `CreateFalseCondition`,
/// 23 `CreatePropertyCondition`. The previously used slots (5 / 22) pointed at
/// `GetRootElement` / `CreateFalseCondition`, which wrote through the caller's
/// arguments as if they were COM out-parameters and could crash the process.
#[repr(C)]
struct AutomationVtbl {
    base: UnknownVtbl,
    _p3: usize,
    _p4: usize,
    get_root_element: unsafe extern "system" fn(ComPtr, *mut ComPtr) -> i32,
    element_from_handle: unsafe extern "system" fn(ComPtr, ComPtr, *mut ComPtr) -> i32,
    _p7: usize,
    _p8: usize,
    _p9: usize,
    _p10: usize,
    _p11: usize,
    _p12: usize,
    _p13: usize,
    _p14: usize,
    _p15: usize,
    _p16: usize,
    _p17: usize,
    _p18: usize,
    _p19: usize,
    _p20: usize,
    _p21: usize,
    _p22: usize,
    create_property_condition:
        unsafe extern "system" fn(ComPtr, i32, RawVariant, *mut ComPtr) -> i32,
}

/// IUIAutomationElement vtable (0-based slots, `IUnknown` occupies 0..2).
///
/// SDK order: 3 `SetFocus`, 4 `GetRuntimeId`, 5 `FindFirst`, 6 `FindAll`,
/// 14 `GetCurrentPatternAs`, 15 `GetCachedPatternAs`, 16 `GetCurrentPattern`,
/// 20 `CurrentProcessId`, 21 `CurrentControlType`, 22 `CurrentLocalizedControlType`,
/// 23 `CurrentName`. Slots 5/15/21 previously called `FindFirst` /
/// `GetCachedPatternAs` / `CurrentControlType`, producing empty results or a
/// bogus BSTR pointer.
#[repr(C)]
struct ElementVtbl {
    base: UnknownVtbl,
    _p3: usize,
    _p4: usize,
    _p5: usize,
    find_all: unsafe extern "system" fn(ComPtr, i32, ComPtr, *mut ComPtr) -> i32,
    _p7: usize,
    _p8: usize,
    _p9: usize,
    _p10: usize,
    _p11: usize,
    _p12: usize,
    _p13: usize,
    _p14: usize,
    _p15: usize,
    get_current_pattern: unsafe extern "system" fn(ComPtr, i32, *mut ComPtr) -> i32,
    _p17: usize,
    _p18: usize,
    _p19: usize,
    _p20: usize,
    _p21: usize,
    _p22: usize,
    current_name: unsafe extern "system" fn(ComPtr, *mut *mut u16) -> i32,
}

#[repr(C)]
struct ArrayVtbl {
    base: UnknownVtbl,
    length: unsafe extern "system" fn(ComPtr, *mut i32) -> i32,
    get_element: unsafe extern "system" fn(ComPtr, i32, *mut ComPtr) -> i32,
}

/// `IUIAutomationRangeValuePattern`: 3 `SetValue`, 4 `CurrentValue`,
/// 5 `CurrentIsReadOnly`, 6 `CurrentMaximum`, 7 `CurrentMinimum`.
#[repr(C)]
struct RangeValueVtbl {
    base: UnknownVtbl,
    _set_value: usize,
    value: unsafe extern "system" fn(ComPtr, *mut f64) -> i32,
    _is_read_only: usize,
    maximum: unsafe extern "system" fn(ComPtr, *mut f64) -> i32,
    minimum: unsafe extern "system" fn(ComPtr, *mut f64) -> i32,
}

/// `IUIAutomationValuePattern`: 3 `SetValue`, 4 `CurrentValue`.
#[repr(C)]
struct ValueVtbl {
    base: UnknownVtbl,
    _set_value: usize,
    value: unsafe extern "system" fn(ComPtr, *mut *mut u16) -> i32,
}

// Compile-time ABI guards: every vtable entry is pointer-sized, so a wrong
// placeholder count would shift every subsequent method call at runtime.
const _: () = assert!(size_of::<AutomationVtbl>() == 24 * size_of::<usize>());
const _: () = assert!(size_of::<ElementVtbl>() == 24 * size_of::<usize>());
const _: () = assert!(size_of::<ArrayVtbl>() == 5 * size_of::<usize>());
const _: () = assert!(size_of::<RangeValueVtbl>() == usize::BITS as usize);
const _: () = assert!(size_of::<ValueVtbl>() == 5 * size_of::<usize>());
const _: () = assert!(size_of::<RawVariant>() == 8 + 2 * size_of::<usize>());
const _: () = assert!(align_of::<RawVariant>() == 8);

/// Reference-counted COM pointer, released exactly once on Drop.
pub struct Com(ComPtr, PhantomData<u8>);

impl Com {
    fn from_ptr(ptr: ComPtr) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr, PhantomData))
        }
    }

    pub fn as_ptr(&self) -> ComPtr {
        self.0
    }

    /// Borrows the COM object's vtable tied to `&self` so it cannot outlive the object.
    ///
    /// Null and alignment checks guard against malformed pointers; they do not by
    /// themselves prove mapped memory or ABI compatibility.
    ///
    /// # Safety
    /// `self.0` must point to a live COM object whose vtable layout matches `T`.
    unsafe fn vtable<T>(&self) -> Option<&T> {
        if self.0.is_null() {
            return None;
        }
        let vtbl_ptr = self.0.cast::<*const T>();
        if !vtbl_ptr.is_aligned() {
            return None;
        }
        // SAFETY: `self.0` is non-null, aligned, and owned by `&self` for this borrow.
        let vtbl = unsafe { vtbl_ptr.read() };
        if vtbl.is_null() || !vtbl.is_aligned() {
            return None;
        }
        // SAFETY: `vtbl` is non-null, aligned, and tied to `&self`'s lifetime.
        Some(unsafe { &*vtbl })
    }

    /// Obtains another interface from the same object (`QueryInterface`).
    fn query(&self, iid: &GUID) -> Option<Self> {
        let mut out: ComPtr = ptr::null_mut();
        // SAFETY: `self.0` is live and `out` receives one owned reference only when `SUCCEEDED(hr)`.
        // On `FAILED(hr)` COM does not transfer ownership and `out` must not be released
        // (matching `windows_core::Interface::cast`).
        let query_interface = unsafe { self.vtable::<UnknownVtbl>()?.query_interface };
        let hr = unsafe { query_interface(self.0, iid, &mut out) };
        if hr >= 0 { Self::from_ptr(out) } else { None }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // Copy `release` out before clearing `self.0` and invoking it so no vtable borrow
            // overlaps with `Release`, and avoid panicking inside `Drop`.
            let ptr = self.0;
            // SAFETY: `self.0` is a live reference acquired via CoCreateInstance / QueryInterface.
            let release_fn = unsafe { self.vtable::<UnknownVtbl>().map(|vtbl| vtbl.release) };
            self.0 = ptr::null_mut();
            if let Some(release_fn) = release_fn {
                // SAFETY: `ptr` owns one COM reference and is released exactly once.
                unsafe {
                    release_fn(ptr);
                }
            }
        }
    }
}

/// Converts a COM out-parameter into an owned `Com`.
///
/// COM transfers ownership only on `SUCCEEDED(hr)`; the out pointer is
/// contractually null on failure. Neutralize `out` in every case so a
/// non-conforming value can never be released twice, but do not release it
/// after failure: its validity is not proven (matching
/// `windows_core::Interface::cast`).
fn take_com_out(hr: i32, out: &mut ComPtr) -> Option<Com> {
    let ptr = std::mem::replace(out, ptr::null_mut());
    if hr < 0 {
        return None;
    }
    Com::from_ptr(ptr)
}

/// Owns `IUIAutomation` created by `CUIAutomation`.
pub struct Automation(Com);

impl Automation {
    pub fn new() -> Option<Self> {
        let mut out: ComPtr = ptr::null_mut();
        // SAFETY: all pointers are valid out-parameters; COM is initialized by the caller.
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_CUI_AUTOMATION,
                ptr::null_mut(),
                1, // CLSCTX_INPROC_SERVER
                &IID_IUI_AUTOMATION,
                &mut out,
            )
        };
        take_com_out(hr, &mut out).map(Self)
    }

    /// `IUIAutomation::GetRootElement` (slot 5) — the desktop root element.
    pub fn root_element(&self) -> Option<Com> {
        let mut out: ComPtr = ptr::null_mut();
        // SAFETY: `self.0` is live; `out` receives one reference on success.
        let hr = unsafe {
            (self.0.vtable::<AutomationVtbl>()?.get_root_element)(self.0.as_ptr(), &mut out)
        };
        take_com_out(hr, &mut out)
    }

    #[allow(clippy::not_unsafe_ptr_arg_deref)] // `hwnd` is an opaque Win32 handle, not a Rust pointer.
    pub fn element_from_handle(&self, hwnd: ComPtr) -> Option<Com> {
        let mut out: ComPtr = ptr::null_mut();
        // SAFETY: `self.0` is live; `hwnd` is a live window handle from EnumWindows.
        let hr = unsafe {
            (self.0.vtable::<AutomationVtbl>()?.element_from_handle)(
                self.0.as_ptr(),
                hwnd,
                &mut out,
            )
        };
        take_com_out(hr, &mut out)
    }

    pub fn property_condition_i32(&self, property_id: i32, value: i32) -> Option<Com> {
        let mut out: ComPtr = ptr::null_mut();
        // SAFETY: `RawVariant` matches COM `VARIANT` ABI (VT_I4 has no heap ownership).
        let hr = unsafe {
            (self.0.vtable::<AutomationVtbl>()?.create_property_condition)(
                self.0.as_ptr(),
                property_id,
                RawVariant::from_i32(value),
                &mut out,
            )
        };
        take_com_out(hr, &mut out)
    }

    pub fn property_condition_text(&self, property_id: i32, value: &str) -> Option<Com> {
        let mut out: ComPtr = ptr::null_mut();
        let bstr = BSTR::from(value);
        // SAFETY: `bstr` remains live for the synchronous `[in]` COM call and is freed on drop.
        let hr = unsafe {
            (self.0.vtable::<AutomationVtbl>()?.create_property_condition)(
                self.0.as_ptr(),
                property_id,
                RawVariant::from_bstr_ref(&bstr),
                &mut out,
            )
        };
        take_com_out(hr, &mut out)
    }
}

/// Owns an `IUIAutomationElement`.
pub struct Element(Com);

impl Element {
    pub fn from_com(com: Com) -> Self {
        Self(com)
    }

    pub fn find_all(&self, scope: i32, condition: &Com) -> Option<Com> {
        let mut out: ComPtr = ptr::null_mut();
        // SAFETY: both interfaces are live for the duration of the call.
        let hr = unsafe {
            (self.0.vtable::<ElementVtbl>()?.find_all)(
                self.0.as_ptr(),
                scope,
                condition.as_ptr(),
                &mut out,
            )
        };
        take_com_out(hr, &mut out)
    }

    pub fn current_name(&self) -> Option<String> {
        let mut raw: *mut u16 = ptr::null_mut();
        // SAFETY: `raw` is a live BSTR out-parameter freed by `BSTR::from_raw` below.
        let hr =
            unsafe { (self.0.vtable::<ElementVtbl>()?.current_name)(self.0.as_ptr(), &mut raw) };
        if hr < 0 || raw.is_null() {
            return None;
        }
        // SAFETY: UIA owns and returns a freshly allocated BSTR we take ownership of here.
        let text = unsafe { BSTR::from_raw(raw as *const u16) }.to_string();
        (!text.is_empty()).then_some(text)
    }

    fn pattern(&self, pattern_id: i32, iid: &GUID) -> Option<Com> {
        let mut out: ComPtr = ptr::null_mut();
        // SAFETY: `self.0` is live and `out` receives an IUnknown pattern reference.
        let hr = unsafe {
            (self.0.vtable::<ElementVtbl>()?.get_current_pattern)(
                self.0.as_ptr(),
                pattern_id,
                &mut out,
            )
        };
        if hr < 0 {
            return None;
        }
        let unknown = Com::from_ptr(out)?;
        unknown.query(iid)
    }

    /// ValuePattern.CurrentValue — the address bar of a document or label of a slider.
    pub fn value_text(&self) -> Option<String> {
        let pattern = self.pattern(UIA_VALUE_PATTERN_ID, &IID_IUI_AUTOMATION_VALUE_PATTERN)?;
        let mut raw: *mut u16 = ptr::null_mut();
        // SAFETY: the pattern is live; the BSTR out-parameter is freed below.
        let hr = unsafe { (pattern.vtable::<ValueVtbl>()?.value)(pattern.as_ptr(), &mut raw) };
        if hr < 0 || raw.is_null() {
            return None;
        }
        // SAFETY: ownership of the returned BSTR transfers to `BSTR`.
        let text = unsafe { BSTR::from_raw(raw as *const u16) }.to_string();
        (!text.is_empty()).then_some(text)
    }

    /// RangeValuePattern `(minimum, maximum, value)`.
    pub fn range_value(&self) -> Option<(f64, f64, f64)> {
        let pattern = self.pattern(
            UIA_RANGE_VALUE_PATTERN_ID,
            &IID_IUI_AUTOMATION_RANGE_VALUE_PATTERN,
        )?;
        let vtbl = unsafe { pattern.vtable::<RangeValueVtbl>()? };
        let mut value = 0.0;
        let mut maximum = 0.0;
        let mut minimum = 0.0;
        // SAFETY: all out-parameters are live and the pattern interface is live.
        unsafe {
            if (vtbl.value)(pattern.as_ptr(), &mut value) < 0
                || (vtbl.maximum)(pattern.as_ptr(), &mut maximum) < 0
                || (vtbl.minimum)(pattern.as_ptr(), &mut minimum) < 0
            {
                return None;
            }
        }
        Some((minimum, maximum, value))
    }
}

/// Marker guard: keeps the `ElementArray` COM reference alive while iterating.
pub struct ElementArray(Com);

impl ElementArray {
    pub fn from_com(com: Com) -> Self {
        Self(com)
    }

    pub fn elements(&self) -> Option<Vec<Element>> {
        let vtbl = unsafe { self.0.vtable::<ArrayVtbl>()? };
        let mut count = 0i32;
        // SAFETY: the array is live and `count` is a live out-parameter.
        if unsafe { (vtbl.length)(self.0.as_ptr(), &mut count) } < 0 || count < 0 {
            return None;
        }
        let mut elements = Vec::with_capacity(count.min(256) as usize);
        for index in 0..count.min(256) {
            let mut raw: ComPtr = ptr::null_mut();
            // SAFETY: `raw` receives one reference and is released on Drop.
            if unsafe { (vtbl.get_element)(self.0.as_ptr(), index, &mut raw) } >= 0
                && let Some(com) = Com::from_ptr(raw)
            {
                elements.push(Element(com));
            }
        }
        Some(elements)
    }
}

#[cfg(test)]
#[path = "../tests/unit/uia_raw_tests.rs"]
mod tests;
