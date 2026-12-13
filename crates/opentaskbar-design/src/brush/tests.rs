use super::*;

#[test]
fn hsv_round_trips_primary_and_neutral_colors() {
    for color in [
        Rgba::from_rgb(255, 0, 0),
        Rgba::from_rgb(0, 255, 0),
        Rgba::from_rgb(0, 0, 255),
        Rgba::from_rgb(24, 28, 36),
        Rgba::from_rgb(255, 255, 255),
    ] {
        let hsv = Hsv::from(color);
        assert_eq!(hsv.to_rgba(255), color, "hsv={hsv:?}");
    }
}

#[test]
fn hue_wraps_and_alpha_slider_is_preserved() {
    assert!((Hsv::new(-30.0, 1.0, 1.0).h - 330.0).abs() < 1e-9);
    let color = Hsv::new(200.0, 0.5, 0.8).to_rgba(0x80);
    assert_eq!(color.a, 0x80);
    assert_eq!(Hsv::from(color).h.round() as i32, 200);
}

#[test]
fn gradient_picker_builds_sixteen_normalized_stops() {
    let spec =
        GradientSpec::from_endpoints(Rgba::from_rgb(0, 0, 0), Rgba::from_rgb(255, 255, 255), 90.0);
    assert_eq!(spec.stops.len(), MAX_GRADIENT_STOPS);
    let gradient = spec.to_gradient();
    assert_eq!(gradient.stops.len(), MAX_GRADIENT_STOPS);
    assert_eq!(gradient.stops[0].position, 0.0);
    assert_eq!(gradient.stops.last().unwrap().position, 1.0);
    // 8/15 of 255 rounds to 136 with the token palette's integer mixer.
    assert!((120..=140).contains(&gradient.stops[8].color.r));
    // 90 degrees -> vertical gradient (cos ~ 0, sin = 1).
    assert!((gradient.start.0 - gradient.end.0).abs() < 1e-9);
    assert!(gradient.start.1 < gradient.end.1);
}

#[test]
fn brush_spec_converts_to_tokens_and_applies_alpha() {
    let spec = BrushSpec::Gradient(GradientSpec::from_endpoints(
        Rgba::from_rgb(10, 20, 30),
        Rgba::from_rgb(40, 50, 60),
        0.0,
    ));
    let TokenValue::Gradient(g) = spec.with_alpha(0x40).to_token_value() else {
        panic!("expected gradient token")
    };
    assert!(g.stops.iter().all(|s| s.color.a == 0x40));
    assert_eq!(
        BrushSpec::Solid(Rgba::from_rgb(1, 2, 3))
            .to_token_value()
            .kind(),
        super::super::tokens::TokenKind::Brush
    );
    assert_eq!(parse_hex("#38BDF8"), Some(Rgba::from_rgb(0x38, 0xBD, 0xF8)));
}
