#![allow(clippy::undocumented_unsafe_blocks)]
use crate::wireless_battery::vendors::*;

pub const MICROSOFT_VID: u16 = 0x045E;
pub const GAMESIR_VID: u16 = 0x3537;
pub const XBOX_360_WIRED_PID: u16 = 0x028E;
pub const XBOX_360_RECEIVER_PID: u16 = 0x0719;
pub const XBOX_360_WIRELESS_PID: u16 = 0x02A1;
pub const XBOX_ADAPTER_GEN1_PID: u16 = 0x02E6;
pub const XBOX_ADAPTER_GEN2_PID: u16 = 0x02FE;

pub const XINPUT_BATTERY_TYPE_DISCONNECTED: u8 = 0x00;
pub const XINPUT_BATTERY_TYPE_WIRED: u8 = 0x01;
pub const XINPUT_BATTERY_TYPE_ALKALINE: u8 = 0x02;
pub const XINPUT_BATTERY_TYPE_NIMH: u8 = 0x03;
pub const XINPUT_BATTERY_TYPE_UNKNOWN: u8 = 0xFF;

/// `XINPUT_VIBRATION` matching the Win32 XInput ABI.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct XInputVibration {
    pub left_motor_speed: u16,
    pub right_motor_speed: u16,
}

/// `XINPUT_CAPABILITIES_EX` returned by `xinput1_4.dll` ordinal `108`
/// (`XInputGetCapabilitiesEx`). Vendor and product IDs sit at byte offsets 20 and 22;
/// trailing reserved padding guards against Windows versions writing 28 or 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct XInputCapabilitiesEx {
    pub kind: u8,
    pub sub_type: u8,
    pub flags: u16,
    pub gamepad: XInputGamepad,
    pub vibration: XInputVibration,
    pub vendor_id: u16,
    pub product_id: u16,
    pub version_number: u16,
    pub unk1: u16,
    pub reserved: [u32; 4],
}

pub type XInputGetCapabilitiesExFn =
    unsafe extern "system" fn(u32, u32, u32, *mut XInputCapabilitiesEx) -> u32;

/// WinRT `Windows.System.Power.BatteryStatus` mirrored as a pure enum for unit tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WgiBatteryStatus {
    NotPresent,
    Discharging,
    Idle,
    Charging,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WgiBatterySample {
    pub vid: u16,
    pub pid: u16,
    pub non_roamable_id: String,
    pub display_name: String,
    pub status: WgiBatteryStatus,
    pub remaining_mwh: Option<i32>,
    pub full_charge_mwh: Option<i32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XInputSlotInfo {
    pub slot: u32,
    pub battery_type: u8,
    pub battery_level: u8,
    pub vid_pid: Option<(u16, u16)>,
}

pub fn is_xbox_360_pid(pid: u16) -> bool {
    matches!(
        pid,
        XBOX_360_WIRED_PID | XBOX_360_RECEIVER_PID | XBOX_360_WIRELESS_PID
    )
}

/// Returns `true` for third-party controller VIDs/PIDs that are handled by dedicated vendor
/// HID readers and must not be double-reported with bogus coarse XInput "Full" levels.
pub fn is_third_party_xinput_claimed(vid: u16, pid: u16) -> bool {
    matches!(
        vid,
        0x054C // Sony PlayStation
            | 0x057E // Nintendo
            | 0x2DC8 // 8BitDo
            | 0x37D7 // Flydigi
            | 0x20BC // BEITONG
            | 0x413D // BIGBIGWON
            | 0xE2B7 // MOJHON
            | 0x4131 // LeadJoy
            | 0x0955 // NVIDIA SHIELD
            | 0x28DE // Steam
    ) || (vid == 0x0B05 && pid == 0x1C92) // ASUS ROG Raikiri II
}

/// Converts one `Windows.Gaming.Input.RawGameController::TryGetBatteryReport()` sample
/// into a [`WirelessReading`], rejecting Xbox 360 legacy/emulated PIDs and synthetic
/// `1000/1000` (or GameSir fake `100/1000`) reports.
pub fn parse_wgi_battery_sample(
    sample: &WgiBatterySample,
    xinput_slots: &[XInputSlotInfo],
) -> Option<WirelessReading> {
    let allowed = (sample.vid == MICROSOFT_VID
        && !is_xbox_360_pid(sample.pid)
        && sample.pid != XBOX_WIRELESS_HEADSET_PID)
        || sample.vid == GAMESIR_VID;
    if !allowed {
        return None;
    }
    if sample.status == WgiBatteryStatus::NotPresent {
        return None;
    }
    let (Some(rem), Some(full)) = (sample.remaining_mwh, sample.full_charge_mwh) else {
        return None;
    };
    if full <= 0 || rem < 0 {
        return None;
    }
    // GameSir WGI stub reports a constant fake 100/1000 on some models.
    if sample.vid == GAMESIR_VID && rem == 100 && full == 1000 {
        return None;
    }
    // Synthetic full-charge filter: wired/emulated XInput controllers synthesize
    // Discharging with remaining == full (often 1000/1000).
    if sample.status == WgiBatteryStatus::Discharging && rem == full {
        if sample.vid == MICROSOFT_VID && sample.pid == XBOX_360_WIRED_PID {
            return None;
        }
        let matching_slots: Vec<&XInputSlotInfo> = xinput_slots
            .iter()
            .filter(|s| s.vid_pid == Some((sample.vid, sample.pid)))
            .collect();
        if !matching_slots.is_empty() {
            let any_wireless = matching_slots.iter().any(|s| {
                matches!(
                    s.battery_type,
                    XINPUT_BATTERY_TYPE_ALKALINE | XINPUT_BATTERY_TYPE_NIMH
                )
            });
            if !any_wireless {
                return None;
            }
        } else if (!xinput_slots.is_empty()
            && xinput_slots.iter().all(|s| {
                matches!(
                    s.battery_type,
                    XINPUT_BATTERY_TYPE_DISCONNECTED
                        | XINPUT_BATTERY_TYPE_WIRED
                        | XINPUT_BATTERY_TYPE_UNKNOWN
                )
            }))
            || (sample.vid == GAMESIR_VID && rem == 1000 && full == 1000)
        {
            return None;
        }
    }

    let percent = ((i64::from(rem) * 100) / i64::from(full)).clamp(0, 100) as i32;
    let charging = sample.status == WgiBatteryStatus::Charging;
    let name = if sample.display_name.trim().is_empty() {
        "Xbox Wireless Controller".to_owned()
    } else {
        sample.display_name.trim().to_owned()
    };
    let fallback_path = format!("{:04X}:{:04X}:{name}", sample.vid, sample.pid);
    let id = build_device_id(
        "xinput",
        sample.vid,
        sample.pid,
        &sample.non_roamable_id,
        &fallback_path,
    );
    Some(reading_with_meta(
        id,
        name,
        percent_01(percent),
        true,
        charging,
        BatterySource::XInput,
        WirelessDeviceKind::Gamepad,
        None,
    ))
}

/// Combines primary WGI exact-mWh readings with coarse `XInputGetBatteryInformation`
/// fallback, suppressing duplicates and third-party vendor-claimed controllers via
/// `XInputGetCapabilitiesEx` VID/PID matching.
pub fn resolve_xinput_readings(
    wgi_samples: &[WgiBatterySample],
    xinput_slots: &[XInputSlotInfo],
) -> Vec<WirelessReading> {
    let mut result = Vec::new();
    let mut wgi_covered: HashMap<(u16, u16), usize> = HashMap::new();
    let mut seen_ids = HashSet::new();

    for sample in wgi_samples {
        if let Some(item) = parse_wgi_battery_sample(sample, xinput_slots)
            && seen_ids.insert(item.id.clone())
        {
            *wgi_covered.entry((sample.vid, sample.pid)).or_insert(0) += 1;
            result.push(item);
        }
    }

    for slot in xinput_slots {
        if !matches!(
            slot.battery_type,
            XINPUT_BATTERY_TYPE_ALKALINE | XINPUT_BATTERY_TYPE_NIMH
        ) {
            continue;
        }
        if let Some((vid, pid)) = slot.vid_pid {
            // Skip generic wired / emulated Xbox 360, Xbox Wireless Headset, and third-party
            // vendor-claimed pads.
            if (vid == MICROSOFT_VID
                && matches!(pid, XBOX_360_WIRED_PID | XBOX_WIRELESS_HEADSET_PID))
                || is_third_party_xinput_claimed(vid, pid)
            {
                continue;
            }
            if let Some(count) = wgi_covered.get_mut(&(vid, pid))
                && *count > 0
            {
                *count -= 1;
                continue;
            }
        } else if !wgi_covered.is_empty() && xinput_slots.len() <= result.len() {
            // Without CapabilitiesEx VID/PID info, avoid duplicating when WGI already
            // accounted for every active XInput slot.
            continue;
        }
        let Some(level) = xinput_level_01(slot.battery_level) else {
            continue;
        };
        let (id, name) = match slot.vid_pid {
            Some((MICROSOFT_VID, XBOX_ADAPTER_GEN1_PID | XBOX_ADAPTER_GEN2_PID)) => (
                format!("xinput:slot:{}", slot.slot),
                format!("Xbox Wireless Controller ({})", slot.slot + 1),
            ),
            Some((vid, pid)) => (
                format!("xinput:{vid:04X}:{pid:04X}:SLOT{}", slot.slot),
                format!("Xbox Wireless Controller ({})", slot.slot + 1),
            ),
            None => (
                format!("xinput:slot:{}", slot.slot),
                format!("Xbox Wireless Controller ({})", slot.slot + 1),
            ),
        };
        result.push(reading_with_meta(
            id,
            name,
            level,
            true,
            false,
            BatterySource::XInput,
            WirelessDeviceKind::Gamepad,
            None,
        ));
    }
    result
}

fn collect_xinput_slots(cancel: &AtomicBool) -> Vec<XInputSlotInfo> {
    // LOAD_LIBRARY_SEARCH_SYSTEM32 (0x800): bare system DLL names only.
    let mut module =
        unsafe { LoadLibraryExW(wide("xinput1_4.dll").as_ptr(), std::ptr::null_mut(), 0x800) };
    let is_v14 = !invalid(module);
    if !is_v14 {
        module =
            unsafe { LoadLibraryExW(wide("xinput1_3.dll").as_ptr(), std::ptr::null_mut(), 0x800) };
    }
    if invalid(module) {
        return Vec::new();
    }
    let (Some(state_proc), Some(battery_proc)) = (
        get_proc(module, "XInputGetState"),
        get_proc(module, "XInputGetBatteryInformation"),
    ) else {
        unsafe { FreeLibrary(module) };
        return Vec::new();
    };
    let get_state: XInputGetStateFn = unsafe { std::mem::transmute_copy(&state_proc) };
    let get_battery: XInputGetBatteryFn = unsafe { std::mem::transmute_copy(&battery_proc) };
    // Ordinal 108 in xinput1_4.dll is XInputGetCapabilitiesEx.
    let get_caps_ex: Option<XInputGetCapabilitiesExFn> = if is_v14 {
        let proc = unsafe { GetProcAddressWb(module, 108usize as *const u8) };
        (!proc.is_null()).then(|| unsafe { std::mem::transmute_copy(&proc) })
    } else {
        None
    };

    let mut slots = Vec::new();
    for slot in 0..4u32 {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut state = XInputState::default();
        if unsafe { get_state(slot, &raw mut state) } != 0 {
            continue;
        }
        let mut info = XInputBatteryInformation::default();
        if unsafe { get_battery(slot, 0, &raw mut info) } != 0 {
            continue;
        }
        let vid_pid = get_caps_ex.and_then(|caps_fn| {
            let mut caps = XInputCapabilitiesEx::default();
            if unsafe { caps_fn(1, slot, 0, &raw mut caps) } == 0
                && caps.vendor_id != 0
                && caps.product_id != 0
            {
                Some((caps.vendor_id, caps.product_id))
            } else {
                None
            }
        });
        slots.push(XInputSlotInfo {
            slot,
            battery_type: info.battery_type,
            battery_level: info.battery_level,
            vid_pid,
        });
    }
    unsafe { FreeLibrary(module) };
    slots
}

static WGI_WARMED: AtomicBool = AtomicBool::new(false);

fn collect_wgi_samples(cancel: &AtomicBool) -> Vec<WgiBatterySample> {
    use windows::Gaming::Input::RawGameController;
    use windows::System::Power::BatteryStatus;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() && hr.0 != 0x8001_0106u32 as i32 {
        return Vec::new();
    }
    let initialized = hr.is_ok();
    let samples = (|| -> Vec<WgiBatterySample> {
        let Ok(mut list) = RawGameController::RawGameControllers() else {
            return Vec::new();
        };
        // WGI populates RawGameControllers asynchronously on first activation; warm up
        // once per process (up to 300 ms, cancel-checked) when the initial list is empty.
        if list.Size().unwrap_or(0) == 0 && !WGI_WARMED.swap(true, Ordering::AcqRel) {
            let deadline = Instant::now() + Duration::from_millis(300);
            while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
                if let Ok(next) = RawGameController::RawGameControllers() {
                    list = next;
                    if list.Size().unwrap_or(0) > 0 {
                        break;
                    }
                }
            }
        } else {
            WGI_WARMED.store(true, Ordering::Release);
        }

        let mut out = Vec::new();
        let count = list.Size().unwrap_or(0).min(16);
        for idx in 0..count {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(controller) = list.GetAt(idx) else {
                continue;
            };
            let Ok(vid) = controller.HardwareVendorId() else {
                continue;
            };
            let Ok(pid) = controller.HardwareProductId() else {
                continue;
            };
            let Ok(report) = controller.TryGetBatteryReport() else {
                continue;
            };
            let status = match report.Status() {
                Ok(BatteryStatus::Charging) => WgiBatteryStatus::Charging,
                Ok(BatteryStatus::Discharging) => WgiBatteryStatus::Discharging,
                Ok(BatteryStatus::Idle) => WgiBatteryStatus::Idle,
                _ => WgiBatteryStatus::NotPresent,
            };
            let remaining_mwh = report
                .RemainingCapacityInMilliwattHours()
                .ok()
                .and_then(|v| v.Value().ok());
            let full_charge_mwh = report
                .FullChargeCapacityInMilliwattHours()
                .ok()
                .and_then(|v| v.Value().ok());
            let non_roamable_id = controller
                .NonRoamableId()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            let display_name = controller
                .DisplayName()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            out.push(WgiBatterySample {
                vid,
                pid,
                non_roamable_id,
                display_name,
                status,
                remaining_mwh,
                full_charge_mwh,
            });
        }
        out
    })();
    if initialized {
        unsafe { CoUninitialize() };
    }
    samples
}

pub fn probe_xinput_wgi(cancel: &AtomicBool) -> Vec<WirelessReading> {
    let slots = collect_xinput_slots(cancel);
    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let wgi = collect_wgi_samples(cancel);
    resolve_xinput_readings(&wgi, &slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wgi(
        vid: u16,
        pid: u16,
        status: WgiBatteryStatus,
        rem: Option<i32>,
        full: Option<i32>,
    ) -> WgiBatterySample {
        WgiBatterySample {
            vid,
            pid,
            non_roamable_id: "DEV12345".to_owned(),
            display_name: "Xbox Wireless Controller".to_owned(),
            status,
            remaining_mwh: rem,
            full_charge_mwh: full,
        }
    }

    #[test]
    fn xinput_capabilities_ex_abi_offsets_match_windows() {
        assert_eq!(std::mem::offset_of!(XInputCapabilitiesEx, vendor_id), 20);
        assert_eq!(std::mem::offset_of!(XInputCapabilitiesEx, product_id), 22);
        assert_eq!(
            std::mem::offset_of!(XInputCapabilitiesEx, version_number),
            24
        );
    }

    #[test]
    fn wgi_computes_exact_percent_charging_and_boundaries() {
        let wireless_slot = XInputSlotInfo {
            slot: 0,
            battery_type: XINPUT_BATTERY_TYPE_NIMH,
            battery_level: 2,
            vid_pid: Some((MICROSOFT_VID, 0x0B12)),
        };

        // Exact mWh percentage (734 / 1000 -> 73%) and charging state.
        let charging = wgi(
            MICROSOFT_VID,
            0x0B12,
            WgiBatteryStatus::Charging,
            Some(734),
            Some(1000),
        );
        let parsed = parse_wgi_battery_sample(&charging, &[wireless_slot]).expect("WGI charging");
        assert_eq!(parsed.level_percent(), 73);
        assert!(parsed.is_charging);
        assert_eq!(parsed.device_kind, WirelessDeviceKind::Gamepad);

        // Full (1000/1000) while Idle or Charging is accepted.
        let full_idle = wgi(
            MICROSOFT_VID,
            0x0B12,
            WgiBatteryStatus::Idle,
            Some(1000),
            Some(1000),
        );
        let full = parse_wgi_battery_sample(&full_idle, &[wireless_slot]).expect("WGI full");
        assert_eq!(full.level_percent(), 100);
        assert!(!full.is_charging);

        // Genuine wireless 100% Discharging is accepted when matching XInput slot is NiMH/Alkaline.
        let full_wireless = wgi(
            MICROSOFT_VID,
            0x0B12,
            WgiBatteryStatus::Discharging,
            Some(1000),
            Some(1000),
        );
        assert_eq!(
            parse_wgi_battery_sample(&full_wireless, &[wireless_slot])
                .expect("wireless 100%")
                .level_percent(),
            100
        );

        // Boundary 0% and invalid / offline states.
        let zero = wgi(
            MICROSOFT_VID,
            0x0B12,
            WgiBatteryStatus::Discharging,
            Some(0),
            Some(1000),
        );
        assert_eq!(
            parse_wgi_battery_sample(&zero, &[wireless_slot])
                .unwrap()
                .level_percent(),
            0
        );
        let not_present = wgi(
            MICROSOFT_VID,
            0x0B12,
            WgiBatteryStatus::NotPresent,
            Some(500),
            Some(1000),
        );
        assert!(parse_wgi_battery_sample(&not_present, &[wireless_slot]).is_none());
        let bad_full = wgi(
            MICROSOFT_VID,
            0x0B12,
            WgiBatteryStatus::Discharging,
            Some(500),
            Some(0),
        );
        assert!(parse_wgi_battery_sample(&bad_full, &[wireless_slot]).is_none());
    }

    #[test]
    fn wgi_and_xinput_filter_synthetic_1000_and_third_party_pads() {
        // Generic wired Xbox 360 045E:028E is always rejected (deferred).
        let x360_wired = wgi(
            MICROSOFT_VID,
            XBOX_360_WIRED_PID,
            WgiBatteryStatus::Discharging,
            Some(1000),
            Some(1000),
        );
        assert!(parse_wgi_battery_sample(&x360_wired, &[]).is_none());

        // Synthetic 1000/1000 Discharging rejected when XInput slot reports WIRED or UNKNOWN.
        let wired_slot = XInputSlotInfo {
            slot: 0,
            battery_type: XINPUT_BATTERY_TYPE_WIRED,
            battery_level: 3,
            vid_pid: Some((MICROSOFT_VID, 0x0B12)),
        };
        let synth = wgi(
            MICROSOFT_VID,
            0x0B12,
            WgiBatteryStatus::Discharging,
            Some(1000),
            Some(1000),
        );
        assert!(parse_wgi_battery_sample(&synth, &[wired_slot]).is_none());

        // GameSir fake 100/1000 and synthetic 1000/1000 without wireless XInput confirmation rejected.
        let gamesir_fake = wgi(
            GAMESIR_VID,
            0x6701,
            WgiBatteryStatus::Discharging,
            Some(100),
            Some(1000),
        );
        assert!(parse_wgi_battery_sample(&gamesir_fake, &[]).is_none());
        let gamesir_synth = wgi(
            GAMESIR_VID,
            0x6701,
            WgiBatteryStatus::Discharging,
            Some(1000),
            Some(1000),
        );
        assert!(parse_wgi_battery_sample(&gamesir_synth, &[]).is_none());

        // Resolve: WGI exact 73% supersedes coarse XInput for same Xbox VID/PID, third-party
        // 8BitDo/PlayStation/Raikiri slots are suppressed, and genuine Xbox 360 wireless falls back.
        let slots = vec![
            XInputSlotInfo {
                slot: 0,
                battery_type: XINPUT_BATTERY_TYPE_NIMH,
                battery_level: 3,
                vid_pid: Some((MICROSOFT_VID, 0x0B12)),
            },
            XInputSlotInfo {
                slot: 1,
                battery_type: XINPUT_BATTERY_TYPE_ALKALINE,
                battery_level: 3,
                vid_pid: Some((0x2DC8, 0x310B)), // 8BitDo -> suppressed
            },
            XInputSlotInfo {
                slot: 2,
                battery_type: XINPUT_BATTERY_TYPE_ALKALINE,
                battery_level: 2,
                vid_pid: Some((MICROSOFT_VID, XBOX_360_WIRELESS_PID)), // 360 wireless -> coarse 60%
            },
            XInputSlotInfo {
                slot: 3,
                battery_type: XINPUT_BATTERY_TYPE_ALKALINE,
                battery_level: 3,
                vid_pid: Some((MICROSOFT_VID, XBOX_360_WIRED_PID)), // 028E -> suppressed
            },
        ];
        let wgi_list = vec![wgi(
            MICROSOFT_VID,
            0x0B12,
            WgiBatteryStatus::Discharging,
            Some(730),
            Some(1000),
        )];
        let resolved = resolve_xinput_readings(&wgi_list, &slots);
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].level_percent(), 73);
        assert_eq!(resolved[1].level_percent(), 60);
    }
}
