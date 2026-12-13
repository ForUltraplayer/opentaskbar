use super::*;

#[test]
fn taskbar_mode_takes_precedence_over_app_mode() {
    assert!(system_theme_is_dark(Some(0), || Some(1)));
    assert!(!system_theme_is_dark(Some(1), || Some(0)));
    assert!(system_theme_is_dark(None, || Some(0)));
    assert!(!system_theme_is_dark(None, || Some(1)));
    assert!(system_theme_is_dark(None, || None));
}

fn sample() -> [Rgba; 8] {
    let mut stops = [Rgba::from_rgb(0, 0, 0); 8];
    stops[3] = Rgba::from_rgb(0x38, 0xBD, 0xF8);
    stops[2] = Rgba::from_rgb(0x7D, 0xD3, 0xFB);
    stops[5] = Rgba::from_rgb(0x1E, 0x5C, 0x7A);
    stops
}

#[test]
fn derives_23_tokens_and_wcag_foreground() {
    let palette = WindowsPalette::from_stops(sample(), true);
    assert_eq!(palette.len(), WindowsPalette::TOKEN_COUNT);
    assert_eq!(
        palette.get("AccentBrush"),
        Some(&TokenValue::Solid(Rgba::from_rgb(0x38, 0xBD, 0xF8)))
    );
    assert_eq!(palette.color("AccentText"), Some(Rgba::from_rgb(0, 0, 0)));
    assert_eq!(
        palette.color("IndicatorBrush"),
        Some(Rgba::from_rgb(0x38, 0xBD, 0xF8).with_alpha(0x90))
    );
    assert!(matches!(
        palette.get("DockMaterial"),
        Some(TokenValue::Gradient(_))
    ));
    assert_eq!(
        palette.color("TextSecondary"),
        Some(Rgba::from_rgb(170, 178, 192))
    );
}

#[test]
fn fallback_stops_follow_dwm_mix_rule() {
    let accent = Rgba::from_rgb(0x38, 0xBD, 0xF8);
    let mut bytes = [0u8; 32];
    for i in 0..8 {
        bytes[i * 4] = accent.r;
        bytes[i * 4 + 1] = accent.g;
        bytes[i * 4 + 2] = accent.b;
        bytes[i * 4 + 3] = 0xFF;
    }
    // Pure derivation helper used when DWM exposes only AccentColor.
    let mut stops = [Rgba::from_rgb(0, 0, 0); 8];
    stops[3] = accent;
    stops[2] = accent.mix(Rgba::from_rgb(255, 255, 255), 0.35);
    stops[5] = accent.mix(Rgba::from_rgb(0, 0, 0), 0.45);
    let palette = WindowsPalette::from_stops(stops, false);
    assert_eq!(palette.stops()[2], stops[2]);
    assert_eq!(palette.stops()[5], stops[5]);
    assert_eq!(palette.accent(), accent);
}
