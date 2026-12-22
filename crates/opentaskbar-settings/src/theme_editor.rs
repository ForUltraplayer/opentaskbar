use crate::*;
use opentaskbar_design::tokens::picker_to_theme_angle;

/// DIP height of the brush colour-bar track and diameter of its round thumb.
pub const BRUSH_TRACK_DIP: f32 = 14.0;

/// Top-left offset that keeps a `thumb`-wide handle centred on
/// `fraction * track` while staying inside `0..=track - thumb`.
///
/// The visible thumb, the stop markers and the SV marker share this mapping so
/// the handle is drawn exactly where the pointer fraction says it is, including
/// both clamped ends.
pub fn clamped_thumb_offset(fraction: f64, track: f32, thumb: f32) -> f32 {
    let travel = (track - thumb).max(0.0);
    (fraction as f32 * track - thumb * 0.5).clamp(0.0, travel)
}

/// Maps a cell of the 2D saturation/value field to HSV (x = saturation, y = 1 - value).
pub fn field_cell_hsv(hue: f64, col: usize, row: usize, cols: usize, rows: usize) -> Hsv {
    Hsv::new(
        hue,
        if cols == 0 {
            0.0
        } else {
            (col as f64 + 0.5) / cols as f64
        },
        if rows == 0 {
            1.0
        } else {
            1.0 - (row as f64 + 0.5) / rows as f64
        },
    )
}

/// Reorders a gradient stop and returns its new index (bounded by the stop count).
pub fn reorder_gradient_stop(
    stops: &mut Vec<opentaskbar_design::tokens::Rgba>,
    from: usize,
    to: usize,
) -> usize {
    let len = stops.len();
    if len == 0 {
        return 0;
    }
    let target = to.min(len - 1);
    if from < len && from != target {
        let color = stops.remove(from);
        stops.insert(target, color);
    }
    target
}

/// Nearest stop index for a normalized position on the gradient strip.
///
/// Stop `i` of `len` sits at `i / (len - 1)`, so this is the inverse mapping
/// used by both the stop markers and the pointer hit-test.
pub fn gradient_stop_at(position: f64, len: usize) -> usize {
    let last = len.saturating_sub(1);
    if last == 0 {
        return 0;
    }
    ((position.clamp(0.0, 1.0) * last as f64).round() as usize).min(last)
}

/// Builds the brush currently edited by the picker widgets.
///
/// Gradient stops carry their own alpha; the single alpha slider edits the
/// selected stop, so it is not re-applied uniformly here (that would flatten
/// per-stop alpha authored by a theme pack).
pub fn build_brush(
    mode: BrushMode,
    hsv: Hsv,
    alpha: u8,
    angle: f64,
    stops: &[opentaskbar_design::tokens::Rgba],
) -> BrushSpec {
    match mode {
        BrushMode::Solid => BrushSpec::Solid(hsv.to_rgba(alpha)),
        BrushMode::Gradient => {
            let mut list = stops.to_vec();
            if list.is_empty() {
                list.push(hsv.to_rgba(alpha));
            }
            BrushSpec::Gradient(GradientSpec::new(list, angle))
        }
    }
}

/// Serializes a brush into the JSON shape understood by `token_overrides_from_json`.
///
/// [`GradientSpec::angle_deg`] is a picker angle (`0° = left→right`,
/// `90° = top→bottom`) while the persisted theme format uses the theme
/// convention (`0° = bottom→top`, `90° = left→right`), so the angle is converted
/// here - the single save boundary - instead of storing the raw picker value.
pub fn brush_to_json(spec: &BrushSpec) -> Value {
    brush_to_json_with_positions(spec, None)
}

/// Like [`brush_to_json`] but keeps authored stop positions (percent) when the
/// caller still has one position per stop. The parser re-spaces stops evenly
/// when positions are absent, so dropping them silently rewrites the theme.
pub fn brush_to_json_with_positions(spec: &BrushSpec, positions: Option<&[f64]>) -> Value {
    match spec {
        BrushSpec::Solid(color) => json!(color.hex()),
        BrushSpec::Gradient(gradient) => {
            let mut object = serde_json::Map::new();
            object.insert(
                "stops".to_owned(),
                json!(
                    gradient
                        .stops
                        .iter()
                        .map(|color| color.hex())
                        .collect::<Vec<_>>()
                ),
            );
            object.insert(
                "angle".to_owned(),
                json!(picker_to_theme_angle(gradient.angle_deg)),
            );
            if let Some(positions) = positions.filter(|list| list.len() == gradient.stops.len()) {
                object.insert("positions".to_owned(), json!(positions));
            }
            Value::Object(object)
        }
    }
}

/// Serializes a radial brush into the JSON shape understood by
/// `token_overrides_from_json`, keeping the radial kind and geometry.
///
/// The brush picker edits linear brushes; without this, applying a radial token
/// would replace it with a solid/linear override. `stops` are the colours the
/// picker can represent (padded to the two-stop minimum the parser accepts).
pub fn radial_brush_to_json(
    gradient: &opentaskbar_design::tokens::RadialGradient,
    stops: &[opentaskbar_design::tokens::Rgba],
) -> Value {
    let mut colors: Vec<String> = stops
        .iter()
        .take(MAX_GRADIENT_STOPS)
        .map(|color| color.hex())
        .collect();
    // `parse_brush` rejects fewer than two stops.
    let fill = colors
        .first()
        .cloned()
        .unwrap_or_else(|| opentaskbar_design::tokens::Rgba::new(0, 0, 0, 0).hex());
    while colors.len() < 2 {
        colors.push(fill.clone());
    }
    json!({
        "type": "radial",
        "stops": colors,
        "center": [gradient.center.0, gradient.center.1],
        "origin": [gradient.origin.0, gradient.origin.1],
        "radius": [gradient.radius.0, gradient.radius.1],
    })
}

/// Persists manual token overrides under `extra["ThemeTokens"]` and applies them to the
/// highest `overrides` layer without disturbing the active theme-pack layer.
pub fn persist_theme_tokens(settings: &mut DockSettings, map: Map<String, Value>) {
    apply_token_overrides(token_overrides_from_json(&map));
    if map.is_empty() {
        settings.extra.remove("ThemeTokens");
    } else {
        settings
            .extra
            .insert("ThemeTokens".to_owned(), Value::Object(map));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentaskbar_design::brush::GradientSpec;
    use opentaskbar_design::tokens::{Rgba, TokenValue};

    #[test]
    fn gradient_positions_survive_serialization() {
        let spec = BrushSpec::Gradient(GradientSpec::new(
            vec![
                Rgba::from_rgb(1, 2, 3),
                Rgba::from_rgb(4, 5, 6),
                Rgba::from_rgb(7, 8, 9),
            ],
            0.0,
        ));
        let value = brush_to_json_with_positions(&spec, Some(&[0.0, 20.0, 100.0]));
        assert_eq!(
            value.get("positions"),
            Some(&serde_json::json!([0.0, 20.0, 100.0]))
        );

        let mut object = serde_json::Map::new();
        object.insert("DockMaterial".to_owned(), value);
        let tokens = opentaskbar_design::theme::token_overrides_from_json(&object);
        let Some(TokenValue::Gradient(gradient)) = tokens.get("DockMaterial") else {
            panic!("expected gradient")
        };
        assert_eq!(
            gradient
                .stops
                .iter()
                .map(|stop| stop.position)
                .collect::<Vec<_>>(),
            vec![0.0, 0.2, 1.0]
        );
    }

    #[test]
    fn mismatched_positions_are_dropped() {
        let spec = BrushSpec::Gradient(GradientSpec::new(
            vec![Rgba::from_rgb(1, 2, 3), Rgba::from_rgb(4, 5, 6)],
            0.0,
        ));
        let value = brush_to_json_with_positions(&spec, Some(&[0.0, 50.0, 100.0]));
        assert!(value.get("positions").is_none());
    }
}
