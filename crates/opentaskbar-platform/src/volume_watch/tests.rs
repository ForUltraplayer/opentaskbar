use super::VolumeLevel;

#[test]
fn scalar_maps_to_rounded_clamped_percent() {
    assert_eq!(VolumeLevel::from_scalar(0.364, false).pct, 36);
    assert_eq!(VolumeLevel::from_scalar(0.366, false).pct, 37);
    assert_eq!(VolumeLevel::from_scalar(1.5, false).pct, 100);
    assert_eq!(VolumeLevel::from_scalar(-0.2, false).pct, 0);
    assert_eq!(VolumeLevel::from_scalar(f32::NAN, true).pct, 0);
}

#[test]
fn pack_round_trips_level_and_mute() {
    for level in [
        VolumeLevel {
            pct: 0,
            muted: false,
        },
        VolumeLevel {
            pct: 0,
            muted: true,
        },
        VolumeLevel {
            pct: 40,
            muted: false,
        },
        VolumeLevel {
            pct: 100,
            muted: true,
        },
    ] {
        assert_eq!(VolumeLevel::unpack(level.pack()), level);
    }
}
