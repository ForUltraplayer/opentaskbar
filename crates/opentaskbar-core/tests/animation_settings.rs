// Tests exercise failure paths by design.
#![allow(clippy::expect_used)]
use opentaskbar_core::settings::{
    DockSettings, EventAnimation, IconAnimationSettings, IconEffect, animation_limits,
};

#[test]
fn settings_without_animations_load_the_stock_ones() {
    let loaded: DockSettings = serde_json::from_str("{}").expect("empty settings");
    assert_eq!(loaded.icon_animations, IconAnimationSettings::default());
    let partial: DockSettings =
        serde_json::from_str(r#"{"IconAnimations":{"PressDepth":0}}"#).expect("partial");
    assert_eq!(partial.icon_animations.press_depth, 0);
    assert_eq!(partial.icon_animations.launch.effect, IconEffect::Bounce);
}

#[test]
fn genie_is_opt_in_and_round_trips_independently_of_icon_effects() {
    let original: DockSettings = serde_json::from_str("{}").expect("legacy settings");
    assert!(!original.genie_effect);
    let opted_in: DockSettings =
        serde_json::from_str(r#"{"GenieEffect":true}"#).expect("Genie enabled");
    assert!(opted_in.genie_effect);
    assert_eq!(opted_in.icon_animations, original.icon_animations);

    let encoded = serde_json::to_string(&opted_in).expect("serializing Genie setting");
    let restored: DockSettings = serde_json::from_str(&encoded).expect("reloading Genie setting");
    assert!(restored.genie_effect);
}

#[test]
fn out_of_range_values_are_clamped_not_rejected() {
    let mut settings = DockSettings::default();
    settings.icon_animations.magnify_size = Some(5000);
    settings.icon_animations.press_depth = -4;
    settings.icon_animations.launch.duration_ms = 0;
    settings.icon_animations.launch.repeat = 99;
    assert!(settings.validate().is_empty(), "{:?}", settings.validate());
    let clean = settings.icon_animations.sanitized();
    assert_eq!(clean.magnify_size, Some(animation_limits::MAGNIFY_SIZE.1));
    assert_eq!(clean.press_depth, 0);
    assert_eq!(
        clean.launch.duration_ms,
        animation_limits::EVENT_DURATION_MS.0
    );
    assert_eq!(clean.launch.repeat, animation_limits::REPEAT.1);
}

#[test]
fn loading_clamps_icon_animation_limits_once() {
    let raw = br#"{"IconAnimations":{"MagnifySize":5000,"PressDepth":-4}}"#;
    let loaded = opentaskbar_core::settings::parse_settings_json(raw).expect("settings");
    assert_eq!(
        loaded.icon_animations.magnify_size,
        Some(animation_limits::MAGNIFY_SIZE.1)
    );
    assert_eq!(loaded.icon_animations.press_depth, 0);

    // The lower bound clamps symmetrically.
    let below = br#"{"IconAnimations":{"MagnifySize":50}}"#;
    let loaded = opentaskbar_core::settings::parse_settings_json(below).expect("settings");
    assert_eq!(
        loaded.icon_animations.magnify_size,
        Some(animation_limits::MAGNIFY_SIZE.0)
    );

    // An absent value stays `None` so the peak keeps following `FisheyeIntensity`
    // instead of being materialized by the sanitizer.
    let unset = br#"{"IconAnimations":{"PressDepth":-4}}"#;
    let loaded = opentaskbar_core::settings::parse_settings_json(unset).expect("settings");
    assert_eq!(loaded.icon_animations.magnify_size, None);
    assert_eq!(
        loaded.icon_animations.magnify_size,
        IconAnimationSettings::default().magnify_size
    );
}

#[test]
fn changing_effect_keeps_strength_in_its_range() {
    let mut event = EventAnimation::new(IconEffect::Hop, 600, 1);
    event.strength = 55;
    event.set_effect(IconEffect::Spin);
    assert_eq!(event.strength, 100);
    event.strength = 300;
    event.set_effect(IconEffect::Pulse);
    assert_eq!(event.strength, 200);
}
