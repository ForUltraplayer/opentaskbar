#![allow(clippy::borrow_as_ptr, clippy::undocumented_unsafe_blocks)]
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
#![allow(clippy::semicolon_if_nothing_returned)]
use crate::dock::dcomp::counters::{Counter, record};
use crate::dock::dcomp::*;
use opentaskbar_design::fonts::TextCache;

// Chip model types now live in `opentaskbar-ui` (shared with the widgets layer);
// re-exported so every `crate::dock::dcomp::*` path keeps resolving.
pub use opentaskbar_ui::chip_spec::{
    AiQuotaRow, ChipChrome, GLASS_CHIP_RADIUS_DIPS, LucideScale, LucideStyle, SystemStatColumn,
    WidgetChipSpec, WidgetIcon, WidgetInteraction, ai_dual_percent_dips, email_count_label,
};

const GRAPHICS_LOG_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
const GRAPHICS_LOG_MAX_CATEGORIES: usize = 64;

/// Emits a bounded graphics error log entry so a lost device or repeatedly
/// failing surface cannot flood the rotating log file.
pub(crate) fn log_graphics_error(category: &'static str, detail: impl std::fmt::Display) {
    thread_local! {
        static STATE: std::cell::RefCell<HashMap<&'static str, (std::time::Instant, u32)>> =
            std::cell::RefCell::new(HashMap::new());
    }
    let suppressed = STATE.with_borrow_mut(|map| {
        should_emit_throttled_log_in(map, category, std::time::Instant::now())
    });
    if let Some(suppressed) = suppressed {
        if suppressed > 0 {
            opentaskbar_core::log::error(format!(
                "{category}: {detail} (suppressed {suppressed} similar)"
            ));
        } else {
            opentaskbar_core::log::error(format!("{category}: {detail}"));
        }
    }
}

/// Decides whether `category` may log now. Returns `Some(suppressed_count)`
/// when emission is allowed, or `None` while inside the cooldown window.
pub(crate) fn should_emit_throttled_log_in(
    map: &mut HashMap<&'static str, (std::time::Instant, u32)>,
    category: &'static str,
    now: std::time::Instant,
) -> Option<u32> {
    if let Some((last, suppressed)) = map.get_mut(category) {
        if now.saturating_duration_since(*last) < GRAPHICS_LOG_INTERVAL {
            *suppressed = suppressed.saturating_add(1);
            return None;
        }
        let count = *suppressed;
        *last = now;
        *suppressed = 0;
        return Some(count);
    }
    if map.len() >= GRAPHICS_LOG_MAX_CATEGORIES {
        map.clear();
    }
    map.insert(category, (now, 0));
    Some(0)
}

/// The user's own fill for one widget card, drawn over the card and under its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChipGlass {
    pub(crate) rgb: Rgb,
    /// `1..=100`.
    pub(crate) opacity: u8,
}

impl ChipGlass {
    /// Text on the glass must keep the contrast of normal-size text.
    const MIN_INK_CONTRAST: f64 = 4.5;

    pub(crate) fn from_settings(glass: &opentaskbar_core::settings::WidgetGlass) -> Option<Self> {
        let rgb = glass.rgb()?;
        (glass.opacity > 0).then(|| Self {
            rgb,
            opacity: glass.opacity.min(100),
        })
    }

    /// Whether the chip is drawn for a dark surface. The dock's own choice stays unless its
    /// ink would be hard to read on this fill and the other ink reads better.
    pub(crate) fn is_dark(self, dock_is_dark: bool) -> bool {
        use opentaskbar_design::tokens::Rgba;

        let shade = |dark: bool| if dark { 24 } else { 250 };
        let ink = |dark: bool| {
            let (r, g, b) = opentaskbar_design::active_palette(dark).text_primary;
            Rgba::from_rgb(r, g, b)
        };
        let backdrop = shade(dock_is_dark);
        let (r, g, b) = self.rgb;
        let surface = Rgba::new(r, g, b, (f32::from(self.opacity) * 2.55).round() as u8)
            .composite_over(Rgba::from_rgb(backdrop, backdrop, backdrop));
        let current = surface.contrast_ratio(ink(dock_is_dark));
        if current >= Self::MIN_INK_CONTRAST
            || surface.contrast_ratio(ink(!dock_is_dark)) <= current
        {
            dock_is_dark
        } else {
            !dock_is_dark
        }
    }

    /// Fill alpha; hover and press stay visible on a tinted card.
    pub(crate) fn alpha(self, interaction: WidgetInteraction) -> f32 {
        let raise = match interaction {
            WidgetInteraction::Idle => 0.0,
            WidgetInteraction::Hovered(_) => 0.08,
            WidgetInteraction::Pressed(_) => 0.14,
        };
        let alpha = f32::from(self.opacity) / 100.0;
        // An almost opaque card answers by letting more of the dock through instead.
        if alpha + raise > 1.0 {
            alpha - raise
        } else {
            alpha + raise
        }
    }
}

/// Chrome of a chip card plus the user's fill, if the widget has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChipSkin {
    pub(crate) chrome: ChipChrome,
    pub(crate) glass: Option<ChipGlass>,
}

impl From<ChipChrome> for ChipSkin {
    fn from(chrome: ChipChrome) -> Self {
        Self {
            chrome,
            glass: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandButton {
    Prev,
    Next,
    Expand,
    /// Toggle the expanded widget's maximized presentation.
    Maximize,
    /// Pin toggle mirrored opposite the expand chevron: a pinned island never auto-collapses.
    Pin,
    /// Clickable page indicator dot (absolute page index).
    Dot(u8),
}

/// Hit-tested buttons of the transient island overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IslandOverlayButton {
    /// Notification pill `×`.
    Dismiss,
}

impl IslandOverlayButton {
    pub fn label(self) -> String {
        match self {
            Self::Dismiss => String::new(),
        }
    }
}

/// Theme-pack widget card overrides resolved once per chip render. `None` fields keep
/// the stock frosted recipe for that layer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemedChipCard {
    pub(crate) fill: Option<design::tokens::Rgba>,
    pub(crate) hover: Option<design::tokens::Rgba>,
    pub(crate) pressed: Option<design::tokens::Rgba>,
    pub(crate) stroke: Option<design::tokens::Rgba>,
    pub(crate) radius: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChipCardStyle {
    pub(crate) chrome: ChipChrome,
    pub(crate) orientation: ChipCardOrientation,
    pub(crate) themed: Option<ThemedChipCard>,
    pub(crate) surface: design::theme::SurfaceStyle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChipCardOrientation {
    Horizontal,
    Vertical,
}

impl ChipCardStyle {
    pub(crate) fn resolve(chrome: ChipChrome) -> Self {
        Self::resolve_for(chrome, ChipCardOrientation::Horizontal, None)
    }

    pub(crate) fn resolve_vertical(chrome: ChipChrome) -> Self {
        Self::resolve_for(chrome, ChipCardOrientation::Vertical, None)
    }

    pub(crate) fn resolve_for_polarity(chrome: ChipChrome, is_dark: bool) -> Self {
        Self::resolve_for(chrome, ChipCardOrientation::Horizontal, Some(is_dark))
    }

    pub(crate) fn resolve_vertical_for_polarity(chrome: ChipChrome, is_dark: bool) -> Self {
        Self::resolve_for(chrome, ChipCardOrientation::Vertical, Some(is_dark))
    }

    fn resolve_for(
        chrome: ChipChrome,
        orientation: ChipCardOrientation,
        polarity: Option<bool>,
    ) -> Self {
        // One locked snapshot for every role this style needs (fill/hover/pressed/
        // stroke/radius/surface) instead of one lock per lookup.
        let (themed, surface) = design::theme::read(|reader| {
            // Skip custom fills/styles authored for the opposite polarity so a
            // dark theme pack never paints dark cards on a Light preview surface.
            if polarity
                .is_some_and(|is_dark| reader.is_initialized() && !reader.matches_polarity(is_dark))
            {
                return (None, design::theme::SurfaceStyle::default());
            }
            let themed = if reader.has_customization() {
                let card = ThemedChipCard {
                    fill: reader
                        .custom(&["DockWidgetSurface", "WidgetCard"])
                        .and_then(|value| design::theme::token_rgba(&value)),
                    hover: reader
                        .custom(&["WidgetCardHover", "SurfaceHover"])
                        .and_then(|value| design::theme::token_rgba(&value)),
                    pressed: reader
                        .custom(&["WidgetCardPressed", "SurfacePressed"])
                        .and_then(|value| design::theme::token_rgba(&value)),
                    stroke: reader
                        .custom_visible(&["WidgetCardStroke"])
                        .and_then(|value| design::theme::token_rgba(&value)),
                    radius: reader
                        .custom(&["DockWidgetRadius"])
                        .and_then(|value| match value {
                            design::tokens::TokenValue::CornerRadius(corner) => {
                                Some(corner.representative() as f32)
                            }
                            design::tokens::TokenValue::Double(value) if value.is_finite() => {
                                Some(value.round() as f32)
                            }
                            _ => None,
                        })
                        .filter(|value| value.is_finite() && *value >= 0.0)
                        .map(|value| value.min(64.0)),
                };
                let any = card.fill.is_some()
                    || card.hover.is_some()
                    || card.pressed.is_some()
                    || card.stroke.is_some()
                    || card.radius.is_some();
                any.then_some(card)
            } else {
                None
            };
            (themed, reader.style(design::theme::SurfaceKind::Widget))
        });
        Self {
            chrome,
            orientation,
            themed,
            surface,
        }
    }

    pub(crate) fn radius(&self, height: f32) -> f32 {
        use opentaskbar_core::settings::SurfaceBackground;

        if self.orientation == ChipCardOrientation::Vertical {
            return self
                .themed
                .and_then(|theme| theme.radius)
                .unwrap_or(9.0)
                .min(height * 0.5);
        }

        if matches!(
            self.surface.background,
            SurfaceBackground::Solid | SurfaceBackground::TrueBlack
        ) {
            island_geo::CHIP_RADIUS_DIPS
        } else if let Some(theme) = self.themed {
            theme
                .radius
                .unwrap_or(island_geo::CHIP_RADIUS_DIPS)
                .min(height * 0.5)
        } else {
            island_geo::CHIP_RADIUS_DIPS
        }
    }
}

pub(crate) fn live_chip_radius(chrome: ChipChrome, vertical: bool, height: f32) -> f32 {
    if vertical {
        return ChipCardStyle::resolve_vertical(chrome).radius(height);
    }
    match chrome {
        ChipChrome::Bare | ChipChrome::FrostedPill => height * 0.5,
        ChipChrome::Glass => GLASS_CHIP_RADIUS_DIPS.min(height * 0.5),
        ChipChrome::Card => preview_chip_radius(height),
    }
}

pub fn preview_chip_radius(height: f32) -> f32 {
    ChipCardStyle::resolve(ChipChrome::Card).radius(height)
}

/// First visible colour carried by a theme-pack / editor override token. The stock
/// `base` and `windows` layers are ignored so Windows Default keeps its own recipe.
/// Alias groups resolve layer-first and skip transparent candidates: an editor
/// override of a later alias beats a pack value of an earlier one, and an
/// explicitly transparent winner does not block the next alias.
///
/// This is the ink/border policy ([`design::theme::visible_rgba`]): alpha 0
/// cannot render as text or a stroke, so it counts as unset there.
pub fn custom_token_rgba(keys: &[&str]) -> Option<design::tokens::Rgba> {
    design::theme::resolve_custom_token_alias_visible(keys)
        .and_then(|value| design::theme::token_rgba(&value))
}

/// Uniform corner radius (DIP) carried by a theme-pack / editor override token.
///
/// Direct2D rounded rectangles (chip cards, pill fills, icon bubbles) carry one
/// radius only, so an asymmetric `CornerRadius` collapses to its documented
/// representative (top-left). Consumers with per-corner geometry -
/// DirectComposition rectangle clips - must use [`custom_token_corner_radius`]
/// instead of treating this as fully supported. Alias precedence matches
/// [`custom_token_rgba`].
pub fn custom_token_radius(keys: &[&str]) -> Option<f32> {
    custom_token_corner_radius(keys)
        .map(|corner| corner.representative() as f32)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(|value| value.min(64.0))
}

/// Full per-corner radius carried by a theme-pack / editor override token.
///
/// Only geometry with independent corners (DirectComposition rectangle clips)
/// can draw this; Direct2D rounded rectangles must use [`custom_token_radius`].
pub fn custom_token_corner_radius(keys: &[&str]) -> Option<design::tokens::CornerRadius> {
    match design::theme::resolve_custom_token_alias(keys)? {
        design::tokens::TokenValue::CornerRadius(corner) => Some(corner),
        design::tokens::TokenValue::Double(value) if value.is_finite() && value >= 0.0 => {
            Some(design::tokens::CornerRadius::uniform(value.round() as i32))
        }
        _ => None,
    }
}

/// Gradient stops for the Start button Windows logo when a theme pack or editor
/// override defines `WindowsLogoBrush`; `None` keeps the stock sky-to-azure logo.
///
/// Only the stops are consumed: the logo paints them through its own fixed
/// linear diagonal geometry, so a radial brush is linearized and the authored
/// gradient endpoints/angle are not applied.
pub fn themed_windows_logo_stops() -> Option<Vec<D2D1_GRADIENT_STOP>> {
    if !design::theme::has_active_theme_customization() {
        return None;
    }
    let stop = |color: design::tokens::Rgba, position: f32| D2D1_GRADIENT_STOP {
        position,
        color: color_rgba(color.r, color.g, color.b, f32::from(color.a) / 255.0),
    };
    let stops: Vec<D2D1_GRADIENT_STOP> =
        match design::theme::resolve_custom_token("WindowsLogoBrush")? {
            design::tokens::TokenValue::Solid(color) | design::tokens::TokenValue::Color(color) => {
                vec![stop(color, 0.0), stop(color, 1.0)]
            }
            design::tokens::TokenValue::Gradient(gradient) => gradient
                .stops
                .iter()
                .map(|s| stop(s.color, s.position.clamp(0.0, 1.0) as f32))
                .collect(),
            design::tokens::TokenValue::RadialGradient(gradient) => gradient
                .stops
                .iter()
                .map(|s| stop(s.color, s.position.clamp(0.0, 1.0) as f32))
                .collect(),
            _ => return None,
        };
    (!stops.is_empty() && stops.iter().any(|s| s.color.a > 0.0)).then_some(stops)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellGlyph {
    Start,
    Search,
    TaskView,
    NotificationCenter,
    TrayChevron,
    RecycleBinEmpty,
    RecycleBinFull,
}

#[derive(Default)]
pub struct NodeState {
    pub(crate) matrix: Cell<Option<[f32; 7]>>,
    pub(crate) alpha: Cell<Option<f32>>,
    pub(crate) content: Cell<Option<usize>>,
    pub(crate) clip: Cell<Option<usize>>,
    /// Unsnapped rectangle of the previous frame, for [`Self::holds_rect`].
    pub(crate) rect: Cell<Option<[f32; 4]>>,
}

impl NodeState {
    /// Records the rectangle this frame wants and returns whether the previous
    /// frame wanted the same one, so a node knows it stands still even while
    /// others animate.
    pub(crate) fn holds_rect(&self, rect: [f32; 4]) -> bool {
        self.rect.replace(Some(rect)) == Some(rect)
    }
}
pub struct ClipState {
    pub(crate) dirty: Weak<Cell<bool>>,
    pub(crate) bounds: [Option<f32>; 4],
    pub(crate) radii: [Option<f32>; 8],
}
fn report_visual_error(category: &'static str, error: &windows::core::Error) {
    log_graphics_error(category, error);
    recovery::report(recovery::classify(error.code()));
}

pub fn update_clip_value(
    state: &mut Option<&mut ClipState>,
    slot: impl Fn(&mut ClipState) -> &mut Option<f32>,
    value: f32,
    submit: impl FnOnce(f32) -> Result<()>,
) {
    if !value.is_finite() {
        return;
    }
    if let Some(s) = state.as_deref_mut() {
        if *slot(s) != Some(value) {
            match submit(value) {
                Ok(()) => {
                    *slot(s) = Some(value);
                    if let Some(dirty) = s.dirty.upgrade() {
                        dirty.set(true);
                    }
                }
                Err(error) => report_visual_error("VisualNode::ClipProperty failed", &error),
            }
        }
    } else if let Err(error) = submit(value) {
        report_visual_error("VisualNode::ClipProperty failed", &error);
    }
}

#[derive(Clone)]
pub struct VisualNode {
    pub visual: IDCompositionVisual,
    pub transform: IDCompositionMatrixTransform,
    pub(crate) dirty: Rc<Cell<bool>>,
    pub(crate) state: Rc<NodeState>,
    pub(crate) opacity: Option<IDCompositionVisual3>,
}

/// `[M11, M12, M21, M22, M31, M32]` of a scale, then a translation, then a turn
/// of `angle_degrees` about `center` (row vectors, as Direct2D uses them).
pub fn rotated_matrix(
    sx: f32,
    sy: f32,
    tx: f32,
    ty: f32,
    angle_degrees: f32,
    center: (f32, f32),
) -> [f32; 6] {
    if angle_degrees == 0.0 {
        return [sx, 0.0, 0.0, sy, tx, ty];
    }
    let (sin, cos) = angle_degrees.to_radians().sin_cos();
    let (dx, dy) = (tx - center.0, ty - center.1);
    [
        sx * cos,
        sx * sin,
        -sy * sin,
        sy * cos,
        center.0 + dx * cos - dy * sin,
        center.1 + dx * sin + dy * cos,
    ]
}

impl VisualNode {
    pub fn set_transform(&self, sx: f32, sy: f32, tx: f32, ty: f32) {
        self.set_rotated_transform(sx, sy, tx, ty, 0.0, (0.0, 0.0));
    }

    /// Scales and positions the surface, then turns it `angle_degrees` about
    /// `center` (parent pixels).
    pub fn set_rotated_transform(
        &self,
        sx: f32,
        sy: f32,
        tx: f32,
        ty: f32,
        angle_degrees: f32,
        center: (f32, f32),
    ) {
        if ![sx, sy, tx, ty, angle_degrees, center.0, center.1]
            .iter()
            .all(|n| n.is_finite())
        {
            return;
        }
        let (sx, sy) = (sx.max(0.0), sy.max(0.0));
        // An upright node does not depend on the centre.
        let upright = angle_degrees.rem_euclid(360.0) == 0.0;
        let (angle, center) = if upright {
            (0.0, (0.0, 0.0))
        } else {
            (angle_degrees, center)
        };
        let key = [sx, sy, tx, ty, angle, center.0, center.1];
        if self.state.matrix.get() == Some(key) {
            record(Counter::PropertyDeduplicated);
            return;
        }
        let [m11, m12, m21, m22, m31, m32] = rotated_matrix(sx, sy, tx, ty, angle, center);
        let mat = Matrix3x2 {
            M11: m11,
            M12: m12,
            M21: m21,
            M22: m22,
            M31: m31,
            M32: m32,
        };
        // SAFETY: `self.transform` is a live COM object owned by the UI thread.
        unsafe {
            match self.transform.SetMatrix(&mat) {
                Ok(()) => {
                    self.state.matrix.set(Some(key));
                    self.dirty.set(true);
                    record(Counter::PropertyUpdated);
                }
                Err(error) => report_visual_error("VisualNode::SetMatrix failed", &error),
            }
        }
    }

    /// Positions a surface using scale and pixel translation and updates its opacity.
    pub fn set_rect_and_opacity(&self, sx: f32, sy: f32, tx: f32, ty: f32, opacity: f32) {
        self.set_transform(sx, sy, tx, ty);
        self.set_opacity(opacity);
    }
    pub fn hide(&self) {
        self.set_transform(0.0, 0.0, -10000.0, -10000.0);
    }

    pub fn set_content(&self, surface: Option<&IDCompositionSurface>) {
        if let Err(error) = self.try_set_content(surface) {
            report_visual_error("VisualNode::SetContent failed", &error);
        }
    }
    pub fn try_set_content(&self, surface: Option<&IDCompositionSurface>) -> Result<()> {
        // SAFETY: `self.visual` is a live COM object owned by the UI thread.
        unsafe {
            let key = surface.map_or(0, |s| s.as_raw() as usize);
            if self.state.content.get() == Some(key) {
                record(Counter::PropertyDeduplicated);
                return Ok(());
            }
            match surface {
                Some(s) => self.visual.SetContent(s),
                None => self.visual.SetContent(None),
            }?;
            self.state.content.set(Some(key));
            self.dirty.set(true);
            record(Counter::PropertyUpdated);
            Ok(())
        }
    }

    pub fn set_opacity(&self, opacity: f32) {
        if !opacity.is_finite() {
            return;
        }
        let opacity = opacity.clamp(0.0, 1.0);
        if self.state.alpha.get() == Some(opacity) {
            record(Counter::PropertyDeduplicated);
            return;
        }
        if let Some(visual) = &self.opacity {
            // SAFETY: The visual belongs to the UI thread and opacity is normalized by the caller.
            unsafe {
                match visual.SetOpacity2(opacity) {
                    Ok(()) => {
                        self.state.alpha.set(Some(opacity));
                        self.dirty.set(true);
                        record(Counter::PropertyUpdated);
                    }
                    Err(error) => report_visual_error("VisualNode::SetOpacity2 failed", &error),
                }
            }
        }
    }

    pub fn set_clip(&self, clip: &IDCompositionRectangleClip) {
        unsafe {
            let key = clip.as_raw() as usize;
            if self.state.clip.get() == Some(key) {
                record(Counter::PropertyDeduplicated);
                return;
            }
            match self.visual.SetClip(clip) {
                Ok(()) => {
                    self.state.clip.set(Some(key));
                    self.dirty.set(true);
                    record(Counter::PropertyUpdated);
                }
                Err(error) => report_visual_error("VisualNode::SetClip failed", &error),
            }
        }
    }

    pub fn remove_all_children(&self) {
        unsafe {
            match self.visual.RemoveAllVisuals() {
                Ok(()) => self.dirty.set(true),
                Err(error) => report_visual_error("VisualNode::RemoveAllVisuals failed", &error),
            }
        }
    }

    pub fn add_child(&self, child: &VisualNode) {
        unsafe {
            match self.visual.AddVisual(&child.visual, false, None) {
                Ok(()) => self.dirty.set(true),
                Err(error) => report_visual_error("VisualNode::AddVisual failed", &error),
            }
        }
    }
}

pub struct PillNodes {
    pub left: VisualNode,
    pub center: VisualNode,
    pub right: VisualNode,
    pub cap_w_px: f32,
    /// Pixel height of the current pieces; a repaint reuses the surfaces while
    /// the size still matches.
    pub(crate) height_px: u32,
    /// Surfaces behind the three pieces (left, center, right), kept so a theme
    /// repaint can redraw in place instead of allocating new GPU textures.
    pub(crate) surfaces: [IDCompositionSurface; 3],
}

impl PillNodes {
    pub(crate) fn position(&self, x: f32, y: f32, width: f32) {
        let cap = self.cap_w_px.min((width - 1.0).max(0.0) * 0.5);
        let scale = cap / self.cap_w_px;
        self.left.set_transform(scale, 1.0, x, y);
        self.center
            .set_transform((width - 2.0 * cap).max(1.0), 1.0, x + cap, y);
        self.right.set_transform(scale, 1.0, x + width - cap, y);
    }

    pub(crate) fn position_vertical(&self, x: f32, y: f32, width: f32, height: f32) {
        let cap = self.cap_w_px.min((height - 1.0).max(0.0) * 0.5);
        let cap_scale = cap / self.cap_w_px;
        let center_height = (height - cap * 2.0).max(1.0);
        let center_of = |top: f32, main_height: f32| (x + width * 0.5, top + main_height * 0.5);
        let place_rotated_cap = |node: &VisualNode, top: f32| {
            let center = center_of(top, cap);
            node.set_rotated_transform(
                cap_scale,
                1.0,
                center.0 - self.cap_w_px * 0.5,
                center.1 - width * 0.5,
                90.0,
                center,
            );
        };
        place_rotated_cap(&self.left, y);
        place_rotated_cap(&self.right, y + height - cap);

        let center = center_of(y + cap, center_height);
        self.center.set_rotated_transform(
            center_height,
            1.0,
            center.0 - 0.5 * center_height,
            center.1 - width * 0.5,
            90.0,
            center,
        );
    }

    pub(crate) fn hide(&self) {
        self.left.hide();
        self.center.hide();
        self.right.hide();
    }
}

/// Cached DirectWrite chip text widths keyed by `(size_sixteenth_pt, bold, mono, height_px)` then text.
pub(crate) type ChipTextWidthCache =
    TextCache<(u16, bool, bool, u16), TextCache<String, f32, 256>, 32>;

/// Layouts cached for one text format. The format is kept alive so its address
/// stays a unique cache key for as long as any of its layouts are cached.
pub(crate) struct FormatLayouts {
    pub(crate) _format: IDWriteTextFormat,
    pub(crate) layouts: TextCache<String, IDWriteTextLayout, 8>,
}

/// Cached DirectWrite layouts keyed by format address, then text.
///
/// Chip surfaces repaint on every animation tick (the charging battery runs at
/// 15 Hz) while their labels rarely change; reusing the shaped layout removes a
/// full shaping pass per unchanged line. Every user re-applies max width/height
/// before measuring or drawing, so one layout serves both and survives repaints.
pub(crate) type ChipTextLayoutCache = TextCache<usize, FormatLayouts, 32>;

/// Chip text-format cache key: `(size_sixteenth_pt, bold, mono, align, locale)`.
/// The step is fine enough that a squeezed chip never borrows a slightly larger
/// format and loses the end of a text that was measured to fit.
/// The locale is part of the key so switching language never reuses a format
/// created with another language's reading direction or font shaping.
pub(crate) type TextFormatKey = (u16, bool, bool, u8, &'static str);

thread_local! {
    // Immutable DirectWrite text formats shared by every engine on this thread.
    // `IDWriteTextFormat` is documented as possibly not thread-safe and COM
    // objects are apartment-bound, so cross-thread sharing would need
    // marshalling; every dock, island, flyout and Alt-Tab engine lives on the UI
    // thread and shares these instead of creating a copy per engine.
    pub(crate) static TEXT_FORMATS: RefCell<TextCache<TextFormatKey, IDWriteTextFormat, 128>> =
        RefCell::default();
    // Fluent icon glyph formats keyed by `font_size.to_bits()`; same thread affinity.
    pub(crate) static GLYPH_FORMATS: RefCell<TextCache<u32, IDWriteTextFormat, 128>> =
        RefCell::default();
}

/// Process-wide chip text widths. Pure metrics keyed by format properties and
/// text, so every engine (and monitor) shares one measured result.
static CHIP_TEXT_WIDTHS: std::sync::LazyLock<std::sync::Mutex<ChipTextWidthCache>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(TextCache::default()));

pub(crate) fn with_text_formats<R>(
    f: impl FnOnce(&mut TextCache<TextFormatKey, IDWriteTextFormat, 128>) -> R,
) -> R {
    TEXT_FORMATS.with_borrow_mut(f)
}

pub(crate) fn with_glyph_formats<R>(
    f: impl FnOnce(&mut TextCache<u32, IDWriteTextFormat, 128>) -> R,
) -> R {
    GLYPH_FORMATS.with_borrow_mut(f)
}

pub(crate) fn with_chip_text_widths<R>(f: impl FnOnce(&mut ChipTextWidthCache) -> R) -> Option<R> {
    CHIP_TEXT_WIDTHS.lock().ok().map(|mut cache| f(&mut cache))
}

/// Drops every shared text format and measured width, e.g. after a font or
/// language change. Per-engine layout caches are cleared by their engine.
pub(crate) fn clear_shared_text_caches() {
    with_glyph_formats(TextCache::clear);
    with_text_formats(TextCache::clear);
    let _ = with_chip_text_widths(TextCache::clear);
}

/// Bound on GPU bitmaps retained for widget icon artwork.
const WIDGET_ICON_BITMAP_CACHE_ENTRIES: usize = 64;
const WIDGET_ICON_BITMAP_CACHE_BYTES: usize = 8 * 1024 * 1024;

/// Decoded buffer the bitmap was uploaded from. The cache keeps an owned
/// clone so neither the buffer address nor its pixels can be recycled while
/// the entry exists.
struct IconBitmapSource {
    _decoded: Option<Arc<(u32, u32, Vec<u8>)>>,
    _slice: Option<Arc<[u8]>>,
}

impl IconBitmapSource {
    fn decoded(icon: &Arc<(u32, u32, Vec<u8>)>) -> Self {
        Self {
            _decoded: Some(Arc::clone(icon)),
            _slice: None,
        }
    }

    fn slice(pixels: &Arc<[u8]>) -> Self {
        Self {
            _decoded: None,
            _slice: Some(Arc::clone(pixels)),
        }
    }
}

struct WidgetIconBitmapEntry {
    stamp: u64,
    _source: IconBitmapSource,
    bytes: usize,
    bitmap: ID2D1Bitmap,
}

/// Uploaded widget-icon bitmaps keyed by the shared decoded buffer.
///
/// A repaint of an unchanged asset icon (media covers, theme icon chips) used
/// to create a fresh `ID2D1Bitmap` and re-upload its pixels every time. The
/// entry keeps the decoded buffer and the render target that created the
/// bitmap, so an address can never be reused by different pixels or a
/// different target: any target change clears the cache.
#[derive(Default)]
pub(crate) struct WidgetIconBitmapCache {
    target: Option<ID2D1RenderTarget>,
    entries: HashMap<(usize, u32, u32), WidgetIconBitmapEntry>,
    bytes: usize,
    clock: u64,
}

impl WidgetIconBitmapCache {
    /// Returns `icon` uploaded on `dc`, reusing the previous upload when the
    /// same buffer is drawn again on the same target.
    pub(crate) fn bitmap(
        &mut self,
        dc: &ID2D1RenderTarget,
        icon: &Arc<(u32, u32, Vec<u8>)>,
    ) -> Option<ID2D1Bitmap> {
        let (width, height, pixels) = &**icon;
        let source = IconBitmapSource::decoded(icon);
        self.upload(
            dc,
            Arc::as_ptr(icon) as usize,
            *width,
            *height,
            pixels,
            source,
        )
    }

    /// Like [`Self::bitmap`] for a BGRA buffer whose pixels live in a shared
    /// `Arc<[u8]>` (flyout process icons).
    pub(crate) fn bitmap_slice(
        &mut self,
        dc: &ID2D1RenderTarget,
        pixels: &Arc<[u8]>,
        width: u32,
        height: u32,
    ) -> Option<ID2D1Bitmap> {
        let source = IconBitmapSource::slice(pixels);
        self.upload(dc, pixels.as_ptr() as usize, width, height, pixels, source)
    }

    fn upload(
        &mut self,
        dc: &ID2D1RenderTarget,
        identity: usize,
        width: u32,
        height: u32,
        pixels: &[u8],
        source: IconBitmapSource,
    ) -> Option<ID2D1Bitmap> {
        if self
            .target
            .as_ref()
            .is_none_or(|target| target.as_raw() != dc.as_raw())
        {
            self.entries.clear();
            self.bytes = 0;
            self.target = Some(dc.clone());
        }
        let key = (identity, width, height);
        self.clock = self.clock.wrapping_add(1);
        if let Some(entry) = self.entries.get_mut(&key) {
            entry.stamp = self.clock;
            return Some(entry.bitmap.clone());
        }
        let props = windows::Win32::Graphics::Direct2D::D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let pitch = bgra_upload_pitch(width, height, pixels.len())?;
        // SAFETY: `pitch` validates the buffer length for these dimensions and
        // `dc` is live for the duration of the caller's paint.
        let bitmap = unsafe {
            dc.CreateBitmap(
                D2D_SIZE_U { width, height },
                Some(pixels.as_ptr().cast()),
                pitch,
                &raw const props,
            )
        }
        .ok()?;
        let bytes = pixels.len();
        if bytes <= WIDGET_ICON_BITMAP_CACHE_BYTES {
            while self.entries.len() >= WIDGET_ICON_BITMAP_CACHE_ENTRIES
                || self.bytes.saturating_add(bytes) > WIDGET_ICON_BITMAP_CACHE_BYTES
            {
                let Some(oldest) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.stamp)
                    .map(|(key, _)| *key)
                else {
                    break;
                };
                if let Some(removed) = self.entries.remove(&oldest) {
                    self.bytes = self.bytes.saturating_sub(removed.bytes);
                }
            }
            self.bytes = self.bytes.saturating_add(bytes);
            self.entries.insert(
                key,
                WidgetIconBitmapEntry {
                    stamp: self.clock,
                    _source: source,
                    bytes,
                    bitmap: bitmap.clone(),
                },
            );
        }
        Some(bitmap)
    }
}

pub struct DcompEngine {
    pub(crate) dirty: Rc<Cell<bool>>,
    pub(crate) root_alpha: Cell<Option<f32>>,
    pub(crate) root_x: Cell<Option<f32>>,
    pub(crate) root_y: Cell<Option<f32>>,
    pub(crate) _d3d_device: ID3D11Device,
    pub(crate) d2d_factory: ID2D1Factory1,
    pub(crate) _d2d_device: ID2D1Device,
    pub(crate) dwrite_factory: IDWriteFactory,
    pub(crate) tooltip_format: RefCell<IDWriteTextFormat>,
    pub(crate) fallback_format: RefCell<IDWriteTextFormat>,
    /// Cached DirectWrite layouts keyed by format identity then text. Cleared with the
    /// formats so a font/size/locale change can never reuse a stale layout.
    pub(crate) chip_text_layouts: RefCell<ChipTextLayoutCache>,
    /// Shaped tooltip layouts shared by height measurement and surface drawing.
    pub(crate) tooltip_layouts: RefCell<TextCache<String, IDWriteTextLayout, 8>>,
    /// Cached OpenType `tnum` (tabular lining figures) typography, immutable for factory lifetime.
    pub(crate) tnum_typo: windows::Win32::Graphics::DirectWrite::IDWriteTypography,
    /// Uploaded widget-icon bitmaps shared across chip repaints.
    pub(crate) widget_icon_bitmaps: RefCell<WidgetIconBitmapCache>,
    /// Cached round-cap/round-join stroke style, immutable for D2D factory lifetime.
    pub(crate) round_stroke: ID2D1StrokeStyle,
    pub(crate) dcomp_device: IDCompositionDevice,
    /// Shared graphics generation this engine was created from. A mismatch
    /// with `design::spatial_glass::graphics_generation()` means every GPU
    /// object here belongs to a replaced device.
    pub(crate) generation: u64,
    pub(crate) _target: Option<IDCompositionTarget>,
    pub root: IDCompositionVisual,
}

impl Drop for DcompEngine {
    fn drop(&mut self) {
        let owner = Rc::downgrade(&self.dirty);
        let _ = CLIPS.try_with(|clips| {
            clips
                .borrow_mut()
                .retain(|_, state| !state.dirty.ptr_eq(&owner))
        });
    }
}

pub fn color_rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    design::d2d::d2d_color_channels(r, g, b, a)
}

#[inline]
pub fn rrect(l: f32, t: f32, r: f32, b: f32, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect(l, t, r, b),
        radiusX: rad,
        radiusY: rad,
    }
}

pub fn hairline_bounds_dips(center: f32, dpi: f32) -> (f32, f32) {
    let left_px = (center * dpi - 0.5).round();
    (left_px / dpi, (left_px + 1.0) / dpi)
}

pub fn battery_fill_fraction(percent: u32) -> f32 {
    percent.min(100) as f32 / 100.0
}

/// Non-overlapping horizontal layout for one `AiDual` row: `(lbl_r, bar_l, bar_w, reset_rect)`.
/// Never produces negative widths or right-edge overflow even on narrow chips.
#[cfg(test)]
pub fn ai_dual_row_geometry(width_dips: f32) -> (f32, f32, f32, Option<(f32, f32)>) {
    ai_dual_row_geometry_with_label(width_dips, 21.0)
}

/// Same as [`ai_dual_row_geometry`], but reserves room for the measured short
/// label so localized `5 Std.` / `5 godz.` / `5時間` labels are not clipped.
pub fn ai_dual_row_geometry_with_label(
    width_dips: f32,
    label_w_dips: f32,
) -> (f32, f32, f32, Option<(f32, f32)>) {
    let rx = 38.0_f32;
    let right_edge = (width_dips - 7.0).max(rx + 4.0);
    let avail = (right_edge - rx).max(4.0);
    let lbl_w = label_w_dips.max(21.0).min(avail * 0.45);
    let bar_l = rx + lbl_w + 3.0;
    let rem = (right_edge - bar_l).max(0.0);
    let want_reset = (avail * 0.42).clamp(26.0, 56.0);
    if rem >= 28.0 {
        let reset_w = want_reset.min((rem - 16.0).max(0.0));
        let bar_w = (rem - reset_w - 5.0).clamp(10.0, 44.0).min(rem);
        let reset_l = bar_l + bar_w + 5.0;
        let reset = (right_edge - reset_l >= 14.0).then_some((reset_l, right_edge));
        (rx + lbl_w, bar_l, bar_w, reset)
    } else {
        (rx + lbl_w, bar_l, rem.clamp(0.0, 44.0), None)
    }
}

/// Non-overlapping horizontal layout for `AiCopilot`: `(content_r, bar_w, reset_rect)`.
/// Keeps the quota value + progress bar on the left/middle and the provider reset time on the right.
pub fn ai_copilot_geometry(width_dips: f32) -> (f32, f32, Option<(f32, f32)>) {
    let tx = 39.0_f32;
    let right_edge = (width_dips - 8.0).max(tx + 4.0);
    let avail = (right_edge - tx).max(4.0);
    if avail >= 66.0 {
        let reset_w = (avail * 0.44)
            .clamp(32.0, 54.0)
            .min((avail - 34.0).max(0.0));
        let gap = 6.0_f32;
        let content_r = (right_edge - reset_w - gap).max(tx + 28.0);
        let bar_w = (content_r - tx).clamp(24.0, 46.0);
        let reset_l = content_r + gap;
        let reset = (right_edge - reset_l >= 18.0).then_some((reset_l, right_edge));
        (content_r, bar_w, reset)
    } else {
        (right_edge, avail.clamp(16.0, 44.0), None)
    }
}

/// Non-overlapping column geometry for 3-column `AiOpenCode` chips: `(col_w, lbl_frac, pct_start_frac)`.
pub fn ai_opencode_column_width(width_dips: f32) -> f32 {
    let (start_x, col_gap) = (39.0_f32, 7.0_f32);
    ((width_dips - start_x - 8.0 - col_gap * 2.0) / 3.0).max(1.0)
}

#[cfg(test)]
pub fn chip_selection_colors(pal: &design::Palette, is_dark: bool) -> (D2D1_COLOR_F, D2D1_COLOR_F) {
    let fill_a = if is_dark { 0.26 } else { 0.22 };
    let stroke_a = if is_dark { 0.52 } else { 0.48 };
    (
        color_rgba(
            pal.selected_fill.0,
            pal.selected_fill.1,
            pal.selected_fill.2,
            fill_a,
        ),
        color_rgba(
            pal.selected_stroke.0,
            pal.selected_stroke.1,
            pal.selected_stroke.2,
            stroke_a,
        ),
    )
}

/// Sentinel badge count representing an uncounted unread dot (e.g. `• Discord` / `• Slack`).
pub const NOTIFICATION_BADGE_DOT_SENTINEL: u32 = u32::MAX;

/// Computes notification badge surface dimensions (in DIPs) and optional display label.
/// Returns `(10.0, 10.0, None)` for the unread-dot sentinel, or a height-18 capsule pill
/// (`18`, `22`, or `26` DIP wide) for numbered counts (`1..=99+`).
pub fn notification_badge_layout(count: u32) -> (f32, f32, Option<std::borrow::Cow<'static, str>>) {
    if count == NOTIFICATION_BADGE_DOT_SENTINEL {
        return (10.0, 10.0, None);
    }
    let label: std::borrow::Cow<'static, str> = if count > 99 {
        std::borrow::Cow::Borrowed("99+")
    } else {
        std::borrow::Cow::Owned(count.to_string())
    };
    let width_dips = match label.len() {
        0 | 1 => 18.0,
        2 => 22.0,
        _ => 26.0,
    };
    (width_dips, 18.0, Some(label))
}

pub(crate) fn group_overflow_badge_layout(extra_count: usize) -> (f32, f32, String) {
    let label = if extra_count > 99 {
        "+99+".to_owned()
    } else {
        format!("+{extra_count}")
    };
    let width = if extra_count > 9 { 35.0 } else { 30.0 };
    (width, 20.0, label)
}

pub unsafe fn set_dpi_transform(dc: &ID2D1RenderTarget, dpi: f32) -> Matrix3x2 {
    let mut prev = Matrix3x2::identity();
    unsafe {
        dc.GetTransform(&mut prev);
        dc.SetTransform(&Matrix3x2 {
            M11: dpi,
            M12: 0.0,
            M21: 0.0,
            M22: dpi,
            M31: prev.M31,
            M32: prev.M32,
        });
    }
    prev
}

pub unsafe fn linear_grad_brush(
    dc: &ID2D1RenderTarget,
    start: (f32, f32),
    end: (f32, f32),
    stops: &[(f32, D2D1_COLOR_F)],
) -> Result<ID2D1LinearGradientBrush> {
    let raw: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|&(position, color)| D2D1_GRADIENT_STOP { position, color })
        .collect();
    unsafe {
        // The base overload's gamma-2.2/clamp defaults are the legacy
        // equivalent of the extended sRGB/premultiplied stop collection. A
        // DIB-backed DC target only exposes this overload.
        let coll = dc.CreateGradientStopCollection(&raw, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        dc.CreateLinearGradientBrush(
            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    X: start.0,
                    Y: start.1,
                },
                endPoint: Vector2 { X: end.0, Y: end.1 },
            },
            None,
            &coll,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_bar(
    dc: &ID2D1RenderTarget,
    l: f32,
    t: f32,
    w: f32,
    h: f32,
    rad: f32,
    ratio: f32,
    min_fill: f32,
    track: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    fill_rgb: Rgb,
    fill_alpha: f32,
) -> Result<()> {
    unsafe {
        draw_bar_with_policy(
            dc,
            l,
            t,
            w,
            h,
            rad,
            ratio,
            min_fill,
            track,
            fill_rgb,
            fill_alpha,
            opentaskbar_ui::direction::SliderDirectionPolicy::LocaleInline,
        )
    }
}

/// Always-LTR bar painter for universal timelines (media playback seek/progress).
#[allow(clippy::too_many_arguments)]
pub unsafe fn draw_bar_ltr(
    dc: &ID2D1RenderTarget,
    l: f32,
    t: f32,
    w: f32,
    h: f32,
    rad: f32,
    ratio: f32,
    min_fill: f32,
    track: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    fill_rgb: Rgb,
    fill_alpha: f32,
) -> Result<()> {
    unsafe {
        draw_bar_with_policy(
            dc,
            l,
            t,
            w,
            h,
            rad,
            ratio,
            min_fill,
            track,
            fill_rgb,
            fill_alpha,
            opentaskbar_ui::direction::SliderDirectionPolicy::AlwaysLtr,
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_bar_with_policy(
    dc: &ID2D1RenderTarget,
    l: f32,
    t: f32,
    w: f32,
    h: f32,
    rad: f32,
    ratio: f32,
    min_fill: f32,
    track: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    fill_rgb: Rgb,
    fill_alpha: f32,
    policy: opentaskbar_ui::direction::SliderDirectionPolicy,
) -> Result<()> {
    unsafe {
        dc.FillRoundedRectangle(&rrect(l, t, l + w, t + h, rad), track);
        let fw = (w * ratio.clamp(0.0, 1.0)).min(w);
        if fw >= min_fill {
            let fb = dc.CreateSolidColorBrush(
                &color_rgba(fill_rgb.0, fill_rgb.1, fill_rgb.2, fill_alpha),
                None,
            )?;
            let (fl, fr) = if policy.should_mirror() {
                (l + w - fw, l + w)
            } else {
                (l, l + fw)
            };
            dc.FillRoundedRectangle(&rrect(fl, t, fr, t + h, rad), &fb);
        }
    }
    Ok(())
}

#[cfg(test)]
mod model_recovery_tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;

    #[test]
    fn update_clip_value_reports_device_loss_to_recovery() {
        let _ = recovery::take_fault();
        let mut clip_state = ClipState {
            dirty: Weak::new(),
            bounds: [None; 4],
            radii: [None; 8],
        };
        let mut slot_ref = Some(&mut clip_state);
        update_clip_value(
            &mut slot_ref,
            |state| &mut state.bounds[0],
            12.0,
            |_| {
                Err(windows::core::Error::from_hresult(
                    DXGI_ERROR_DEVICE_REMOVED,
                ))
            },
        );
        assert_eq!(recovery::take_fault(), recovery::Fault::DeviceLost);
        assert_eq!(clip_state.bounds[0], None);

        let mut none_ref: Option<&mut ClipState> = None;
        update_clip_value(
            &mut none_ref,
            |state| &mut state.bounds[0],
            12.0,
            |_| {
                Err(windows::core::Error::from_hresult(
                    DXGI_ERROR_DEVICE_REMOVED,
                ))
            },
        );
        assert_eq!(recovery::take_fault(), recovery::Fault::DeviceLost);
    }
}
