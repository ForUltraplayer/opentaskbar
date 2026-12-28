#![allow(clippy::ignored_unit_patterns, clippy::ref_option)]
use crate::components::{WIDGET_ICON_GLYPH, WIDGET_ICON_SLOT};
use crate::*;

/// Ring colour of a style card's radio dot plus, while selected, its fill and check glyph.
pub(crate) fn style_check_colors(selected: bool, t: &UiTheme) -> (u32, Option<(u32, u32)>) {
    if selected {
        (t.accent, Some((t.accent, t.accent_fg)))
    } else {
        (t.border, None)
    }
}

/// Fill of an unselected style card under the pointer. High contrast turns the hover role
/// into the text colour, which would hide the card's own title and description.
pub(crate) fn style_card_hover(t: &UiTheme) -> u32 {
    if t.surface_hover == t.text_primary {
        t.surface_muted
    } else {
        t.surface_hover
    }
}

/// Radio dot at the end of a selectable style card.
pub(crate) fn style_check_dot(selected: bool, t: &UiTheme) -> gpui::Div {
    let (ring, check) = style_check_colors(selected, t);
    div()
        .w(px(17.0))
        .h(px(17.0))
        .rounded_full()
        .border_1()
        .border_color(rgba(ring))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .when_some(check, |dot, (fill, glyph)| {
            dot.bg(rgba(fill))
                .child(icon_glyph("\u{E73E}", 10.0, glyph))
        })
}

/// Brand vector widget ids, in the order the lazy logo cache is indexed by.
const BRAND_LOGO_IDS: [&str; 25] = [
    "aiusage_claude",
    "aiusage_codex",
    "aiusage_opencode",
    "aiusage_copilot",
    "aiusage_deepseek",
    "aiusage_ollama",
    "aiusage_kimi",
    "aiusage_openrouter",
    "aiusage_cursor",
    "dev_resend",
    "dev_linear",
    "dev_supabase",
    "dev_github_notifications",
    "dev_github_activity",
    "dev_github_overview",
    "dev_leetcode",
    "twitch",
    "dev_plausible",
    "dev_datafast",
    "dev_dub",
    "social_youtube",
    "social_instagram",
    "social_x",
    "kick",
    "gitstatus",
];

/// One parsed provider silhouette in its own (screen-independent) path units.
struct BrandLogo {
    winding: bool,
    ops: Vec<opentaskbar_design::brand_paths::PathOp>,
    min_x: f32,
    min_y: f32,
    width: f32,
    height: f32,
}

static BRAND_LOGO_CACHE: [std::sync::OnceLock<Option<std::sync::Arc<BrandLogo>>>; 25] =
    [const { std::sync::OnceLock::new() }; 25];

/// Parses `Design/Icons/Brand.xaml` geometry once per provider. `None` when the released
/// catalog has no vector for the id, so the badge falls back to its monogram.
fn brand_logo(provider_id: &str) -> Option<std::sync::Arc<BrandLogo>> {
    // Short catalog aliases share the canonical provider's cached vector:
    // githubactivity -> dev_github_activity, social_twitch -> twitch,
    // social_kick -> kick (identical brand path data).
    let provider_id = if provider_id.eq_ignore_ascii_case("githubactivity") {
        "dev_github_activity"
    } else if provider_id.eq_ignore_ascii_case("social_twitch") {
        "twitch"
    } else if provider_id.eq_ignore_ascii_case("social_kick") {
        "kick"
    } else {
        provider_id
    };
    let (index, id) = BRAND_LOGO_IDS
        .into_iter()
        .enumerate()
        .find(|(_, id)| id.eq_ignore_ascii_case(provider_id))?;
    BRAND_LOGO_CACHE[index]
        .get_or_init(|| {
            let data = opentaskbar_design::brand_paths::brand_path_data(id)?;
            parse_brand_logo(data)
        })
        .clone()
}

fn parse_brand_logo(data: &str) -> Option<std::sync::Arc<BrandLogo>> {
    let (winding, ops, _) = opentaskbar_design::brand_paths::parse_stream_geometry(data);
    if ops.is_empty() {
        return None;
    }
    let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
    let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
    let mut grow = |x: f32, y: f32| {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    };
    use opentaskbar_design::brand_paths::PathOp;
    for op in &ops {
        match *op {
            PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) => grow(x, y),
            PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                grow(x1, y1);
                grow(x2, y2);
                grow(x, y);
            }
            PathOp::QuadTo(x1, y1, x, y) => {
                grow(x1, y1);
                grow(x, y);
            }
            PathOp::ArcTo { x, y, .. } => grow(x, y),
            PathOp::Close => {}
        }
    }
    if !(min_x.is_finite() && min_y.is_finite() && max_x.is_finite() && max_y.is_finite()) {
        return None;
    }
    let width = (max_x - min_x).max(0.01);
    let height = (max_y - min_y).max(0.01);
    Some(std::sync::Arc::new(BrandLogo {
        winding,
        ops,
        min_x,
        min_y,
        width,
        height,
    }))
}

const MAX_PATH_DATA_CACHE: usize = 64;
static PATH_DATA_CACHE: std::sync::LazyLock<
    std::sync::RwLock<std::collections::HashMap<String, Option<std::sync::Arc<BrandLogo>>>>,
> = std::sync::LazyLock::new(|| std::sync::RwLock::new(std::collections::HashMap::new()));

fn cached_path_logo(data: &str) -> Option<std::sync::Arc<BrandLogo>> {
    if let Ok(cache) = PATH_DATA_CACHE.read()
        && let Some(hit) = cache.get(data)
    {
        return hit.clone();
    }
    let parsed = parse_brand_logo(data);
    if let Ok(mut cache) = PATH_DATA_CACHE.write() {
        if cache.len() >= MAX_PATH_DATA_CACHE {
            cache.clear();
        }
        cache.insert(data.to_owned(), parsed.clone());
    }
    parsed
}

/// Paints arbitrary `StreamGeometry` path data in GPUI at `size_px` using `tint`.
pub fn path_data_canvas(data: &str, tint: (u8, u8, u8), size_px: f32) -> Option<impl IntoElement> {
    cached_path_logo(data).map(|logo| brand_logo_canvas(logo, tint, size_px))
}

/// Paints a named Lucide vector using its Figma fill mode and 18 DIP scale.
pub fn lucide_icon_canvas(
    name: &str,
    scale: opentaskbar_ui::chip_spec::LucideScale,
    style: opentaskbar_ui::chip_spec::LucideStyle,
    tint: (u8, u8, u8),
    size_px: f32,
) -> Option<gpui::AnyElement> {
    let path = opentaskbar_design::icons::lucide(name)?;
    let logo = cached_path_logo(path)?;
    let scale_factor = size_px * (scale.factor() / 18.0);
    let stroke_px = (size_px * (2.0 / 18.0) * scale.factor()).max(1.0);
    Some(
        gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let scale = scale_factor;
                let tx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5
                    - (logo.min_x + logo.width * 0.5) * scale;
                let ty = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5
                    - (logo.min_y + logo.height * 0.5) * scale;
                let map = |x: f32, y: f32| gpui::point(px(tx + x * scale), px(ty + y * scale));

                use opentaskbar_design::brand_paths::PathOp;
                let mut builder = match style {
                    opentaskbar_ui::chip_spec::LucideStyle::Outline => {
                        gpui::PathBuilder::stroke(px(stroke_px))
                    }
                    opentaskbar_ui::chip_spec::LucideStyle::Fill => gpui::PathBuilder::fill()
                        .with_style(gpui::PathStyle::Fill(gpui::FillOptions {
                            fill_rule: if logo.winding {
                                gpui::FillRule::NonZero
                            } else {
                                gpui::FillRule::EvenOdd
                            },
                        })),
                };
                for op in &logo.ops {
                    match *op {
                        PathOp::MoveTo(x, y) => builder.move_to(map(x, y)),
                        PathOp::LineTo(x, y) => builder.line_to(map(x, y)),
                        PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                            builder.cubic_bezier_to(map(x, y), map(x1, y1), map(x2, y2));
                        }
                        PathOp::QuadTo(x1, y1, x, y) => {
                            builder.curve_to(map(x, y), map(x1, y1));
                        }
                        PathOp::ArcTo {
                            rx,
                            ry,
                            rot,
                            large,
                            sweep,
                            x,
                            y,
                        } => builder.arc_to(
                            gpui::point(px(rx * scale), px(ry * scale)),
                            px(rot),
                            large,
                            sweep,
                            map(x, y),
                        ),
                        PathOp::Close => builder.close(),
                    }
                }
                if let Ok(path) = builder.build() {
                    window.paint_path(path, rgba(opentaskbar_design::gpui_rgba(tint, 0xff)));
                }
            },
        )
        .size(px(size_px))
        .flex_shrink_0()
        .into_any_element(),
    )
}

/// Paints one provider silhouette, uniformly scaled and centred inside `size_px` at `tint`.
fn brand_logo_canvas(
    logo: std::sync::Arc<BrandLogo>,
    tint: (u8, u8, u8),
    size_px: f32,
) -> impl IntoElement {
    let color = opentaskbar_design::gpui_rgba(tint, 0xff);
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let ox = f32::from(bounds.origin.x);
            let oy = f32::from(bounds.origin.y);
            let box_w = f32::from(bounds.size.width);
            let box_h = f32::from(bounds.size.height);
            if box_w <= 0.0 || box_h <= 0.0 {
                return;
            }
            let scale = (box_w / logo.width).min(box_h / logo.height);
            let tx = ox + (box_w - logo.width * scale) * 0.5 - logo.min_x * scale;
            let ty = oy + (box_h - logo.height * scale) * 0.5 - logo.min_y * scale;
            let map = |x: f32, y: f32| gpui::point(px(tx + x * scale), px(ty + y * scale));

            use opentaskbar_design::brand_paths::PathOp;
            let mut pb =
                gpui::PathBuilder::fill().with_style(gpui::PathStyle::Fill(gpui::FillOptions {
                    fill_rule: if logo.winding {
                        gpui::FillRule::NonZero
                    } else {
                        gpui::FillRule::EvenOdd
                    },
                }));
            for op in &logo.ops {
                match *op {
                    PathOp::MoveTo(x, y) => pb.move_to(map(x, y)),
                    PathOp::LineTo(x, y) => pb.line_to(map(x, y)),
                    PathOp::CubicTo(x1, y1, x2, y2, x, y) => {
                        pb.cubic_bezier_to(map(x, y), map(x1, y1), map(x2, y2));
                    }
                    PathOp::QuadTo(x1, y1, x, y) => pb.curve_to(map(x, y), map(x1, y1)),
                    PathOp::ArcTo {
                        rx,
                        ry,
                        rot,
                        large,
                        sweep,
                        x,
                        y,
                    } => pb.arc_to(
                        gpui::point(px(rx * scale), px(ry * scale)),
                        px(rot),
                        large,
                        sweep,
                        map(x, y),
                    ),
                    PathOp::Close => pb.close(),
                }
            }
            if let Ok(path) = pb.build() {
                window.paint_path(path, rgba(color));
            }
        },
    )
    .size(px(size_px))
    .flex_shrink_0()
}

/// Crisp tinted brand badge for AI Usage preview cards and card headers.
/// Same provider badge at an explicit slot and mark size. Widget cards use the shared
/// 26 DIP slot so vector logos stay optically equal to Fluent glyph and PNG icons.
pub fn ai_brand_badge_sized(
    provider_id: &str,
    brand_color: (u8, u8, u8),
    is_dark: bool,
    slot_px: f32,
    mark_px: f32,
) -> gpui::Div {
    let monogram = match provider_id {
        "aiusage_claude" => "C",
        "aiusage_codex" => "Cx",
        "aiusage_cursor" => "Cu",
        "aiusage_opencode" => "OC",
        "aiusage_copilot" => "Co",
        "aiusage_deepseek" => "DS",
        "aiusage_ollama" => "Ol",
        "aiusage_kimi" => "Ki",
        "aiusage_openrouter" => "OR",
        "dev_resend" => "R",
        "dev_linear" => "Ln",
        "dev_supabase" => "SB",
        "dev_github_notifications" | "dev_github_activity" | "dev_github_overview" => "GH",
        "dev_leetcode" => "LC",
        "dev_plausible" => "PL",
        "dev_datafast" => "DF",
        "dev_dub" => "DB",
        "social_youtube" => "YT",
        "social_twitch" => "TW",
        "social_kick" => "K",
        "social_instagram" => "IG",
        "social_x" => "X",
        "kick" => "K",
        _ => "AI",
    };
    let tint = if !is_dark && brand_color == (0xf3, 0xf4, 0xf6) {
        (0x3f, 0x3f, 0x46)
    } else {
        brand_color
    };
    let badge = div()
        .size(px(slot_px))
        .rounded(px((slot_px * 0.3).round()))
        .bg(rgba(opentaskbar_design::gpui_rgba(tint, 0x26)))
        .border_1()
        .border_color(rgba(opentaskbar_design::gpui_rgba(tint, 0x7a)))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0();
    match brand_logo(provider_id) {
        Some(logo) => badge.child(brand_logo_canvas(logo, tint, mark_px)),
        None => badge.child(
            div()
                .text_size(px(fonts::scaled_size(mark_px * 0.73)))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(rgba(opentaskbar_design::gpui_rgba(tint, 0xff)))
                .child(monogram),
        ),
    }
}

fn default_widget_card_icon(wid: &str) -> WidgetIcon {
    if let Some(brand_path) = opentaskbar_design::brand_paths::brand_path_data(wid) {
        return WidgetIcon::PathData(brand_path.to_owned());
    }
    if wid == "screenshot" {
        return WidgetIcon::PathData(
            opentaskbar_design::brand_paths::SCREENSHOT_CAPTURE_PATH.to_owned(),
        );
    }
    if wid == "githubactivity" {
        return WidgetIcon::Lucide {
            name: "IconGitHub",
            scale: opentaskbar_ui::chip_spec::LucideScale::ThreeQuarter,
            style: opentaskbar_ui::chip_spec::LucideStyle::Fill,
        };
    }
    let fallback_code = if widgets::custom_widgets::is_custom(wid) {
        0xE81E
    } else {
        widget_glyph(wid)
            .chars()
            .next()
            .map_or(0xF246, |ch| ch as u32)
    };
    WidgetIcon::Glyph(fallback_code as u16)
}

/// Resolves and renders the shared DIP icon slot shown beside a widget card title.
/// Respects custom/theme overrides via `resolve_widget_icon` and renders AI provider
/// brands with their tinted vector badge.
pub fn widget_card_icon(
    wid: &str,
    settings: &DockSettings,
    theme: &UiTheme,
    is_dark: bool,
) -> gpui::AnyElement {
    let default = default_widget_card_icon(wid);
    let resolved = widgets::widget_icons::resolve_widget_icon(wid, settings, default);
    if let Some(brand_path) = opentaskbar_design::brand_paths::brand_path_data(wid)
        && matches!(&resolved, WidgetIcon::PathData(data) if data == brand_path)
    {
        return ai_brand_badge_sized(
            wid,
            widgets::ai_provider_color_for_theme(wid, is_dark),
            is_dark,
            WIDGET_ICON_SLOT,
            WIDGET_ICON_GLYPH,
        )
        .into_any_element();
    }

    let tint_rgb = (
        ((theme.text_primary >> 24) & 0xff) as u8,
        ((theme.text_primary >> 16) & 0xff) as u8,
        ((theme.text_primary >> 8) & 0xff) as u8,
    );
    let inner: gpui::AnyElement = match resolved {
        WidgetIcon::Asset(path) => img(SharedString::from(path.to_string_lossy().into_owned()))
            .w(px(WIDGET_ICON_GLYPH))
            .h(px(WIDGET_ICON_GLYPH))
            .rounded(px(4.0))
            .flex_shrink_0()
            .into_any_element(),
        WidgetIcon::PathData(data) => path_data_canvas(&data, tint_rgb, WIDGET_ICON_GLYPH)
            .map_or_else(
                || {
                    icon_glyph(widget_glyph(wid), WIDGET_ICON_GLYPH, theme.text_primary)
                        .into_any_element()
                },
                IntoElement::into_any_element,
            ),
        WidgetIcon::Lucide { name, scale, style } => {
            lucide_icon_canvas(name, scale, style, tint_rgb, WIDGET_ICON_GLYPH).unwrap_or_else(
                || {
                    icon_glyph(widget_glyph(wid), WIDGET_ICON_GLYPH, theme.text_primary)
                        .into_any_element()
                },
            )
        }
        WidgetIcon::Glyph(code) => icon_glyph_owned(
            char::from_u32(u32::from(code))
                .unwrap_or('\u{F246}')
                .to_string(),
            WIDGET_ICON_GLYPH,
            theme.text_primary,
        )
        .into_any_element(),
    };

    div()
        .size(px(WIDGET_ICON_SLOT))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(inner)
        .into_any_element()
}

/// Reads a widget density override using its canonical PascalCase key (`"Clock"`, `"Weather"`,
/// `"SystemStats"`), falling back to any legacy casing stored before canonicalization.
pub fn read_density_override(settings: &DockSettings, canonical_id: &str) -> WidgetDensityMode {
    settings
        .widget_density_overrides
        .get(canonical_id)
        .copied()
        .or_else(|| {
            settings
                .widget_density_overrides
                .iter()
                .find(|(k, _)| settings::canonical_widget_setting_id(k) == canonical_id)
                .map(|(_, &v)| v)
        })
        .unwrap_or(WidgetDensityMode::Auto)
}

/// Persists a widget density override under its canonical PascalCase key, removing any stale
/// legacy-cased entry and omitting `Auto` entries so the map stays clean.
pub fn write_density_override(
    settings: &mut DockSettings,
    canonical_id: &str,
    mode: WidgetDensityMode,
) {
    settings
        .widget_density_overrides
        .retain(|k, _| settings::canonical_widget_setting_id(k) != canonical_id);
    if mode != WidgetDensityMode::Auto {
        settings
            .widget_density_overrides
            .insert(canonical_id.to_owned(), mode);
    }
}

/// Country/city data now comes from `platform::country_city` (offline fallback
/// catalogue plus the countriesnow.space API). No static UI-side copy remains.
pub fn city_list(country: &str) -> Vec<String> {
    country_city::cities(country)
}

/// Resolves an executable on `PATH` (`AiUsageService.FindExecutableOnPath`).
pub fn find_executable_on_path(command: &str) -> Option<std::path::PathBuf> {
    let paths = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&paths) {
        for extension in [".exe", ".cmd", ".bat"] {
            let candidate = dir.join(format!("{command}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// CLI sign-in command per provider (`AiUsageService.CliSignInArguments`).
pub fn ai_cli_sign_in_command(provider_id: &str) -> Option<(&'static str, Vec<&'static str>)> {
    match provider_id {
        "aiusage_claude" => Some(("claude", vec!["claude", "auth", "login"])),
        "aiusage_codex" => Some(("codex", vec!["codex", "login"])),
        "aiusage_copilot" => Some(("gh", vec!["gh", "auth", "login"])),
        "aiusage_opencode" => Some(("opencode", vec!["opencode", "auth", "login"])),
        _ => None,
    }
}

/// Launches the provider's CLI sign-in in Windows Terminal when available,
/// otherwise in a visible `cmd.exe`. Returns `false` when the CLI is missing.
///
/// Terminal and shell executables are resolved to absolute paths before
/// spawning (never bare names, so the current directory cannot shadow them).
/// On systems where no terminal host can be started (for example Windows
/// 10 S mode, which blocks `cmd.exe`), the exact command line is copied to
/// the clipboard instead so the sign-in can still be run manually; the
/// feature outcome is preserved. The CLI name and arguments come from the
/// fixed provider table above, no user input reaches the command line.
pub fn launch_ai_cli_sign_in(provider_id: &str) -> bool {
    let Some((executable, args)) = ai_cli_sign_in_command(provider_id) else {
        return false;
    };
    if find_executable_on_path(executable).is_none() {
        return false;
    }
    let command_line = args.join(" ");
    // `cmd.exe /c` treats `& pause` as a literal argument when passed separately.
    // Pass the full fixed command line via `raw_arg` so `& pause` runs after sign-in.
    #[cfg(windows)]
    let shell_command = {
        use std::os::windows::process::CommandExt;
        let _ = &command_line;
        let raw = format!("\"{command_line} & pause\"");
        let spawn_with = |program: &std::path::Path, prefix: &[&str]| {
            std::process::Command::new(program)
                .args(prefix)
                .raw_arg(&raw)
                .spawn()
                .is_ok()
        };
        if let Some(wt) = find_executable_on_path("wt").filter(|path| path.is_absolute())
            && spawn_with(&wt, &["-w", "new", "--", "cmd.exe", "/d", "/c"])
        {
            return true;
        }
        system_cmd_exe().is_some_and(|cmd| spawn_with(&cmd, &["/d", "/c"]))
    };
    #[cfg(not(windows))]
    let shell_command = false;
    if shell_command {
        return true;
    }
    // No usable terminal host: leave the command on the clipboard.
    opentaskbar_platform::clipboard::set_text(&command_line)
}

/// Absolute path to the inbox `System32\cmd.exe`, if it exists.
fn system_cmd_exe() -> Option<std::path::PathBuf> {
    let root = std::env::var_os("SystemRoot")?;
    let candidate = std::path::PathBuf::from(root)
        .join("System32")
        .join("cmd.exe");
    candidate.is_file().then_some(candidate)
}

#[cfg(test)]
mod widget_card_icon_tests {
    use super::*;

    #[test]
    fn every_builtin_catalog_widget_resolves_a_specific_icon() {
        let settings = DockSettings::default();
        for w in widgets::registry::BUILTINS.iter().filter(|w| w.catalog) {
            let icon = default_widget_card_icon(w.id.as_ref());
            if let Some(brand) = opentaskbar_design::brand_paths::brand_path_data(w.id.as_ref()) {
                assert!(
                    matches!(&icon, WidgetIcon::PathData(data) if data == brand),
                    "AI widget `{}` must use its brand path",
                    w.id
                );
                assert!(
                    brand_logo(w.id.as_ref()).is_some(),
                    "AI widget `{}` must parse its brand logo",
                    w.id
                );
            } else if w.id == "screenshot" {
                assert!(matches!(
                    &icon,
                    WidgetIcon::PathData(data) if data == opentaskbar_design::brand_paths::SCREENSHOT_CAPTURE_PATH
                ));
            } else if w.id == "githubactivity" {
                let expected = opentaskbar_design::icons::lucide("IconGitHub")
                    .expect("GitHub Activity has a Lucide logo path");
                assert!(matches!(
                    &icon,
                    WidgetIcon::Lucide {
                        name: "IconGitHub",
                        scale: opentaskbar_ui::chip_spec::LucideScale::ThreeQuarter,
                        style: opentaskbar_ui::chip_spec::LucideStyle::Fill,
                    } if expected.starts_with("F1 ")
                ));
            } else {
                let fallback_code = FALLBACK_WIDGET_GLYPH.chars().next().map_or(0, |c| c as u16);
                assert!(
                    matches!(icon, WidgetIcon::Glyph(code) if code != fallback_code),
                    "Built-in widget `{}` should not fall back to the generic glyph",
                    w.id
                );
            }

            let resolved =
                widgets::widget_icons::resolve_widget_icon(w.id.as_ref(), &settings, icon);
            assert!(matches!(
                resolved,
                WidgetIcon::PathData(_)
                    | WidgetIcon::Lucide { .. }
                    | WidgetIcon::Glyph(_)
                    | WidgetIcon::Asset(_)
            ));
        }
    }

    #[test]
    fn custom_widget_respects_icon_override() {
        let mut settings = DockSettings::default();
        widgets::set_setting(
            &mut settings,
            "CustomWidgetIcons",
            serde_json::json!({ "custom_demo": "M0 0 L10 10 Z" }),
        );
        let default = default_widget_card_icon("custom_demo");
        let fallback_code = FALLBACK_WIDGET_GLYPH.chars().next().map_or(0, |c| c as u16);
        assert!(matches!(default, WidgetIcon::Glyph(code) if code == fallback_code));

        let resolved =
            widgets::widget_icons::resolve_widget_icon("custom_demo", &settings, default);
        assert!(matches!(resolved, WidgetIcon::PathData(ref p) if p == "M0 0 L10 10 Z"));
    }

    #[test]
    fn ai_provider_colors_adapt_between_light_and_dark_themes() {
        for wid in BRAND_LOGO_IDS {
            let dark = widgets::ai_provider_color_for_theme(wid, true);
            let light = widgets::ai_provider_color_for_theme(wid, false);
            assert_ne!(
                dark, light,
                "AI provider `{wid}` should adapt color for light vs dark contrast"
            );
        }
    }

    #[test]
    fn every_provider_logo_parses_with_distinct_readable_geometry() {
        use std::collections::HashSet;

        let shared_github = |id: &str| matches!(id, "dev_github_activity" | "dev_github_overview");
        let mut paths = HashSet::new();
        for id in BRAND_LOGO_IDS {
            let data = opentaskbar_design::brand_paths::brand_path_data(id)
                .unwrap_or_else(|| panic!("missing brand path for `{id}`"));
            if shared_github(id) {
                assert_eq!(
                    Some(data),
                    opentaskbar_design::brand_paths::brand_path_data("dev_github_notifications"),
                    "GitHub widget `{id}` should share the GitHub brand path"
                );
            } else {
                assert!(paths.insert(data), "duplicate brand path for `{id}`");
            }
            let logo = brand_logo(id).unwrap_or_else(|| panic!("failed to parse `{id}`"));
            assert!(
                logo.width.is_finite()
                    && logo.height.is_finite()
                    && (8.0..=32.0).contains(&logo.width)
                    && (8.0..=32.0).contains(&logo.height),
                "provider `{id}` has implausible bounds {}x{}",
                logo.width,
                logo.height
            );
            assert!(!logo.ops.is_empty(), "provider `{id}` has no draw ops");
        }
        assert_eq!(
            paths.len(),
            BRAND_LOGO_IDS
                .iter()
                .filter(|id| !shared_github(id))
                .count()
        );
    }

    #[test]
    fn invalid_path_data_does_not_panic_and_returns_none() {
        assert!(parse_brand_logo("").is_none());
        assert!(parse_brand_logo("not valid path data").is_none());
        assert!(cached_path_logo("").is_none());
    }
}
