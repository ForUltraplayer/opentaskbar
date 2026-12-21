//! Hub for extended USB/HID/Serial wireless audio headset families.
//!
//! Dispatches strictly listed VID/PIDs under one bounded budget inside `StandardHid`,
//! performing zero I/O when no listed device is connected, honoring `multi_brand_enabled`,
//! `listen_only` (passive/read-only readers stay active; active writers skip), and
//! per-vendor disable tokens.

use crate::wireless_battery::vendors::*;

/// Shared `--dump-wireless-hid` descriptor matcher for extended USB/HID audio headset families.
pub fn usb_audio_diagnostic_match(
    d: &HidDevice,
) -> Option<(&'static str, Result<&'static str, &'static str>)> {
    if sony_audio_profile(d.vid, d.pid).is_some() {
        return Some(("SonyAudio", sony_audio_collection_match(d)));
    }
    if jbl_audio_profile(d.vid, d.pid).is_some() {
        return Some((
            "JblAudio",
            jbl_audio_collection_match(d).map(jbl_audio_diagnostic_label),
        ));
    }
    if jabra_audio_profile(d.vid, d.pid).is_some() {
        return Some(("JabraAudio", jabra_audio_collection_match(d)));
    }
    if audeze_audio_profile(d.vid, d.pid).is_some() {
        return Some(("AudezeAudio", audeze_audio_collection_match(d)));
    }
    if d.vid == TURTLE_BEACH_VID
        && (turtle_beach_profile(d.vid, d.pid).is_some() || d.pid == TURTLE_BEACH_DEFERRED_600X_PID)
    {
        return Some(("TurtleBeachAudio", turtle_beach_collection_match(d)));
    }
    if poly_audio_profile(d.vid, d.pid).is_some() {
        return Some(("PolyAudio", poly_audio_collection_match(d)));
    }
    if sennheiser_audio_profile(d.vid, d.pid).is_some() {
        return Some(("SennheiserAudio", sennheiser_audio_collection_match(d)));
    }
    if d.vid == ROCCAT_VID
        && (is_roccat_audio_pid(d.vid, d.pid) || d.pid == ROCCAT_DEFERRED_ELO_71_PID)
    {
        return Some(("RoccatAudio", roccat_audio_collection_match(d)));
    }
    if asus_audio_profile(d.vid, d.pid).is_some() {
        return Some(("AsusAudio", asus_audio_collection_match(d)));
    }
    if mchose_audio_profile(d.vid, d.pid).is_some() {
        return Some(("MchoseAudio", mchose_audio_collection_match(d)));
    }
    if atk_audio_profile(d.vid, d.pid).is_some()
        || (d.vid == ACTIONS_DEFERRED_VID && matches!(d.pid, 0x0016 | 0xB011))
    {
        return Some(("AtkAudio", atk_audio_collection_match(d)));
    }
    if xhm_audio_profile(d.vid, d.pid).is_some()
        || (d.vid == HECATE_VID
            && matches!(
                d.pid,
                HECATE_DEFERRED_G2_RX_PID | HECATE_DEFERRED_G2_CABLE_PID
            ))
    {
        return Some((
            "XhmAudio",
            xhm_audio_collection_match(d).map(xhm_diagnostic_label),
        ));
    }
    if misc_usb1_audio_profile(d.vid, d.pid).is_some() {
        return Some(("MiscUsb1Audio", misc_usb1_collection_match(d)));
    }
    if misc_usb2_audio_profile(d.vid, d.pid).is_some() {
        return Some(("MiscUsb2Audio", misc_usb2_collection_match(d)));
    }
    if is_misc_usb3_hid_pid(d.vid, d.pid) {
        return Some(("MiscUsb3Audio", misc_usb3_collection_match(d)));
    }
    None
}

/// Drops cached persistent handles and rate-limit state across extended USB audio readers.
pub fn clear_usb_audio_state() {
    clear_sony_audio_state();
    clear_jabra_audio_state();
    clear_audeze_audio_state();
    clear_asus_audio_state();
    clear_xhm_audio_state();
    clear_misc_usb1_state();
    clear_misc_usb2_state();
}

/// Probes connected extended USB/HID/Serial headset families within one bounded budget.
pub fn probe_usb_audio_headsets_with_emit(
    devices: &[HidDevice],
    cancel: &AtomicBool,
    policy: &ProbePolicy,
    emit: &dyn Fn(WirelessReading),
) {
    if !policy.multi_brand_enabled || cancel.load(Ordering::Relaxed) {
        return;
    }
    let budget = Budget::new(1050);
    probe_sony_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_jbl_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_jabra_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_audeze_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_turtle_beach_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_poly_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_sennheiser_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_roccat_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_asus_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_mchose_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_atk_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_xhm_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_misc_usb1_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_misc_usb2_audio_with_emit(devices, &budget, cancel, policy, emit);
    probe_misc_usb3_audio_with_emit(devices, &budget, cancel, policy, emit);
}
