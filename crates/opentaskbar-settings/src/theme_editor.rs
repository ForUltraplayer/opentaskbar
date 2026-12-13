use crate::*;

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
pub fn gradient_stop_at(position: f64, len: usize) -> usize {
    ((position * len as f64).round() as usize).min(len.saturating_sub(1))
}

/// Builds the brush currently edited by the picker widgets.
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
            BrushSpec::Gradient(GradientSpec::new(list, angle)).with_alpha(alpha)
        }
    }
}

/// Serializes a brush into the JSON shape understood by `token_overrides_from_json`.
pub fn brush_to_json(spec: &BrushSpec) -> Value {
    match spec {
        BrushSpec::Solid(color) => json!(color.hex()),
        BrushSpec::Gradient(gradient) => json!({
            "stops": gradient
                .stops
                .iter()
                .map(|color| color.hex())
                .collect::<Vec<_>>(),
            "angle": gradient.angle_deg,
        }),
    }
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

/// Maps an editor token key into one of the `THEME_TOKEN_CATEGORIES` indices so the
/// Theme Studio advanced token inspector filters `EDITOR_TOKENS` accurately.
pub fn token_category_index(key: &str) -> usize {
    let lower = key.to_ascii_lowercase();
    if lower.contains("text") || lower.contains("font") {
        1 // ThemeCategoryText
    } else if lower.contains("accent")
        || lower.contains("indicator")
        || lower.contains("notification")
        || lower.contains("logo")
        || lower.contains("blue")
        || lower.contains("green")
        || lower.contains("warning")
        || lower.contains("danger")
    {
        2 // ThemeCategoryAccents
    } else if lower.contains("border") || lower.contains("stroke") || lower.contains("divider") {
        3 // ThemeCategoryBorders
    } else if lower.starts_with("widget") || lower.starts_with("dockwidget") {
        4 // Widgets
    } else if lower.contains("shadow")
        || lower.contains("glow")
        || lower.contains("highlight")
        || lower.contains("sheen")
        || lower.contains("bevel")
        || lower.contains("scrim")
    {
        5 // ThemeCategoryEffects
    } else if lower.contains("material")
        || lower.contains("surface")
        || lower.contains("background")
        || lower.contains("sidebar")
        || lower.contains("control")
        || lower.contains("tile")
    {
        0 // SectionSurfaces
    } else {
        6 // ThemeSectionAdvanced
    }
}

/// Filters `EDITOR_TOKENS` to those belonging to `category_index` in `THEME_TOKEN_CATEGORIES`.
pub fn editor_tokens_for_category(category_index: usize) -> Vec<&'static str> {
    EDITOR_TOKENS
        .iter()
        .filter(|tok| {
            matches!(tok.kind, TokenKind::Brush | TokenKind::Color)
                && token_category_index(tok.key) == category_index
        })
        .map(|tok| tok.key)
        .collect()
}

/// Shared handler shape used by the theme-editor sliders.
pub type UiHandler = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

pub const THEME_TOKEN_CATEGORIES: &[&str] = &[
    "SectionSurfaces",
    "ThemeCategoryText",
    "ThemeCategoryAccents",
    "ThemeCategoryBorders",
    "Widgets",
    "ThemeCategoryEffects",
    "ThemeSectionAdvanced",
];
