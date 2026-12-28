//! reference parity for `Services/Settings/ThemeManager.cs`.
//!
//! Owns four independently styled surfaces (dock / menu / widget / settings). Override layers
//! are applied in order **base palette < Windows accent < theme pack < editor overrides**, so an
//! explicitly selected pack wins for the keys it defines and a manual editor value wins over the
//! pack. Alias groups (several token keys naming one role) resolve **layer first, alias second**:
//! every key of a higher layer is considered before any key of a lower layer. Rebuilding a
//! surface emits `ThemeChanged`.
//!
//! # Snapshot and transition model
//!
//! [`ThemeManager`] keeps one authoritative target snapshot and at most one
//! transition from the snapshot that was on screen when a change started. A transition is
//! pure derived state: eased progress is a function of time, evaluated lazily by readers, so
//! there is no worker thread, timer or idle render loop. [`sync_from_settings`] commits every
//! layer (base, Windows, pack, overrides) and style in one lock with one generation bump, one
//! material rebuild and one notification (THEME-30); [`sync_from_settings_animated`] additionally
//! eases colour-source changes over [`crate::tokens::MotionTokens::THEME_MS`] (VIS-05). Reduced
//! motion (app toggle, Focus Mode, OS preference) applies changes instantly, and a new change
//! retargets from the interpolated value currently presented, never from the previous end state.
//!
//! Surface adoption: the dock consumes the animated snapshot for its pill/chrome
//! materials (`dock::visual::rebuild_theme_surfaces`, driven by the VSync loop), and the
//! Settings PlainUI bridge fades its semantic colours on GPUI animation frames. Menu,
//! flyout, Dynamic Island and widget-chip consumers read the same interpolated values
//! lazily (`resolve*`, `materials`, `get_surface`, `theme_surface_tint*`) but are not yet
//! driven by a frame loop, so they only animate when they repaint for another reason;
//! adopting them is a follow-up stage. Driving the dock rebuilds all theme-dependent
//! surfaces once per presented frame: bounded to the transition window and only on theme
//! changes, but that cost is a stage-1 trade-off and has not been measured.
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::unwrap_used)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};

use opentaskbar_core::settings::{AppTheme, DockSettings, SurfaceBackground};
use serde_json::Value;

use super::radius::{NineKeys, RadiusManager};
use super::tokens::{
    CornerRadius, Gradient, InteractionTokens, Rgba, TokenKind, TokenMap, TokenValue,
    editor_token_kind, resolve_motion_policy,
};
use super::widget_pack::parse_brush;
use super::windows_palette;
use super::{Palette, palette};

/// The four themed surfaces of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SurfaceKind {
    Dock,
    Menu,
    Widget,
    Settings,
}

impl SurfaceKind {
    pub const ALL: [Self; 4] = [Self::Dock, Self::Menu, Self::Widget, Self::Settings];
}

/// A themed surface role with its own token ladder.
///
/// Roles keep tokens authored for one surface from shadowing another surface:
/// each role lists only its own aliases, and alias groups resolve layer first
/// (editor overrides > theme pack > Windows > stock palette), alias second.
/// The general `surface` palette entry is the documented fallback for
/// consumers that do not have a role yet.
///
/// Only [`Self::Popup`], [`Self::Menu`] and [`Self::Widget`] have live
/// consumers today (general palette, menu/flyout chrome, widget material).
/// The remaining roles are resolved by the renderer stages that migrate to
/// them; [`Self::Dock`] and [`Self::WidgetIsland`] are reserved for the native
/// dock/island surfaces, [`Self::SettingsControl`] and
/// [`Self::SettingsPopover`] for the Settings bridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceRole {
    /// Dock pill.
    Dock,
    /// Menu / context-menu popup.
    Menu,
    /// Popup or flyout panel.
    Popup,
    /// Widget chip card.
    Widget,
    /// Dynamic Island capsule.
    WidgetIsland,
    /// Settings control fill.
    SettingsControl,
    /// Settings popover / dropdown panel.
    SettingsPopover,
}

impl SurfaceRole {
    /// Fill candidates, most specific first.
    pub const fn surface_keys(self) -> &'static [&'static str] {
        match self {
            Self::Dock => &["DockMaterial"],
            Self::Menu => &["MenuMaterial", "SurfacePopup"],
            Self::Popup => &["SurfacePopup", "MenuMaterial"],
            Self::Widget => &["DockWidgetSurface", "WidgetCard"],
            Self::WidgetIsland => &["WidgetIsland"],
            Self::SettingsControl => &["SettingsControl"],
            Self::SettingsPopover => &["SurfacePopup", "MenuMaterial", "SettingsControl"],
        }
    }

    /// Border candidates, most specific first.
    pub const fn border_keys(self) -> &'static [&'static str] {
        match self {
            Self::Dock => &["DockBorderMaterial"],
            Self::Menu => &["MenuStroke", "StrokeSubtle"],
            Self::Popup => &["StrokeSubtle"],
            Self::Widget => &["WidgetCardStroke", "StrokeSubtle"],
            Self::WidgetIsland => &["WidgetIslandStroke"],
            Self::SettingsControl => &["StrokeSubtle"],
            Self::SettingsPopover => &["MenuStroke", "StrokeSubtle"],
        }
    }
}

/// Style of one surface: background mode, opacity and optional user border override.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceStyle {
    pub background: SurfaceBackground,
    pub opacity: f64,
    pub border_thickness: f64,
    /// `#RRGGBB` / `#AARRGGBB` user override; `None` keeps the themed stroke.
    pub border_color: Option<Rgba>,
}

impl SurfaceStyle {
    pub const fn new(
        background: SurfaceBackground,
        opacity: f64,
        border_thickness: f64,
        border_color: Option<Rgba>,
    ) -> Self {
        Self {
            background,
            opacity,
            border_thickness,
            border_color,
        }
    }
}

impl Default for SurfaceStyle {
    fn default() -> Self {
        Self::new(SurfaceBackground::Glass, 0.9, 1.0, None)
    }
}

/// Materials generated for one surface after all layers are applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceMaterials {
    pub fill: TokenValue,
    /// Snapshot of every registered editor token after all layers are applied.
    ///
    /// Shared by every surface of one snapshot: the map is identical for all
    /// four kinds, so cloning the `Arc` is O(1) instead of duplicating 48
    /// owned token entries per surface.
    pub tokens: Arc<TokenMap>,
    /// Concentric radii derived from the live dock radius and pack references.
    pub radii: Arc<BTreeMap<String, CornerRadius>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeChangedEvent {
    pub theme: AppTheme,
    pub effective: AppTheme,
    /// `None` means a full rebuild (palette / overrides / apply).
    pub surface: Option<SurfaceKind>,
    pub generation: u64,
}

/// Immutable resolved theme state at one point in time: the four override
/// layers, per-surface styles and the materials/radii derived from them.
///
/// A `ThemeSnapshot` is the unit of coherence for consumers: it is built
/// completely before it becomes visible, and a transition interpolates
/// between two of them without ever exposing a half-applied layer stack.
#[derive(Clone, Debug, PartialEq)]
struct ThemeSnapshot {
    current: AppTheme,
    effective: AppTheme,
    initialized: bool,
    styles: BTreeMap<SurfaceKind, SurfaceStyle>,
    base: TokenMap,
    windows: TokenMap,
    pack: TokenMap,
    /// Theme-editor tokens saved by the user. Highest layer so the real palette
    /// (and not just a preview swatch) reflects the editor's values.
    overrides: TokenMap,
    generated: BTreeMap<SurfaceKind, Arc<SurfaceMaterials>>,
    generation: u64,
    legacy_opacity: f64,
    settings_opacity: f64,
    /// Explicit per-surface opacity values. These win over the legacy global
    /// `surface_opacity` fallback on every `apply`, so live previews survive a reload.
    opacity_overrides: BTreeMap<SurfaceKind, f64>,
    /// Radius hierarchy derived from the resolved `DockRadius` token + pack references.
    radii: RadiusManager,
}

impl Default for ThemeSnapshot {
    fn default() -> Self {
        let effective = windows_palette::effective_is_dark(AppTheme::System);
        let mut styles = BTreeMap::new();
        for kind in SurfaceKind::ALL {
            styles.insert(kind, SurfaceStyle::default());
        }
        let mut state = Self {
            current: AppTheme::System,
            effective: if effective {
                AppTheme::Dark
            } else {
                AppTheme::Light
            },
            initialized: false,
            styles,
            base: default_palette(effective),
            windows: TokenMap::new(),
            pack: TokenMap::new(),
            overrides: TokenMap::new(),
            generated: BTreeMap::new(),
            generation: 0,
            legacy_opacity: 0.9,
            settings_opacity: 0.95,
            opacity_overrides: BTreeMap::new(),
            radii: RadiusManager::new(),
        };
        state.rebuild_all();
        state
    }
}

impl ThemeSnapshot {
    fn layers(&self) -> [&TokenMap; 4] {
        [&self.base, &self.windows, &self.pack, &self.overrides]
    }

    fn resolve(&self, key: &str) -> Option<&TokenValue> {
        stack_resolve(&self.layers(), key)
    }

    /// Highest authored value for `key` (editor overrides > theme pack >
    /// Windows palette), excluding the stock base palette so a default cannot
    /// shadow an explicit role token.
    fn authored(&self, key: &str) -> Option<&TokenValue> {
        self.overrides
            .get(key)
            .or_else(|| self.pack.get(key))
            .or_else(|| self.windows.get(key))
    }

    /// Resolves an alias group over `layers` (ordered lowest to highest
    /// priority) with the shared layer-first policy.
    fn resolve_alias_in(&self, layers: &[&TokenMap], keys: &[&str]) -> Option<TokenValue> {
        stack_resolve_alias(layers, keys)
    }

    /// Visible variant of [`Self::resolve_alias_in`].
    fn resolve_alias_visible_in(&self, layers: &[&TokenMap], keys: &[&str]) -> Option<TokenValue> {
        stack_resolve_alias_visible(layers, keys)
    }

    /// Whether `key` is dock chrome hidden by the effective `DockBackgroundMode`.
    fn dock_chrome_suppressed(&self, key: &str) -> bool {
        stack_dock_chrome_suppressed(&self.layers(), key)
    }

    fn brush(&self, key: &str) -> TokenValue {
        // Suppression belongs to render/material paths only; `resolve` keeps
        // the authored value for the theme editor.
        if self.dock_chrome_suppressed(key) {
            return transparent();
        }
        self.resolve(key)
            .cloned()
            .unwrap_or(TokenValue::Solid(Rgba::from_rgb(24, 28, 36)))
    }

    fn material_source(&self, key: &str) -> TokenValue {
        // Material keys can be overridden by packs via widgets/pack.json or by the
        // theme editor; the editor is the highest layer and wins for its keys.
        if self.dock_chrome_suppressed(key) {
            return transparent();
        }
        self.overrides
            .get(key)
            .or_else(|| self.pack.get(key))
            .or_else(|| self.windows.get(key))
            .or_else(|| self.base.get(key))
            .cloned()
            .unwrap_or_else(|| self.brush(key))
    }

    /// Fill for one surface role over the full layer stack. The role's first
    /// key is the last-resort fallback when no layer defines the group.
    fn role_material(&self, role: SurfaceRole) -> TokenValue {
        let keys = role.surface_keys();
        self.resolve_alias_in(&self.layers(), keys)
            .unwrap_or_else(|| self.brush(keys[0]))
    }

    /// Every reference editor token, resolved through the real layer stack. This is the
    /// snapshot handed to GPUI/DComp consumers via `ThemeManager::materials`.
    /// Uses [`Self::brush`] so `DockBackgroundMode = None` is reflected here too.
    fn editor_tokens(&self) -> TokenMap {
        #[cfg(test)]
        test_counters::record_derivation();
        super::tokens::EDITOR_TOKENS
            .iter()
            .map(|token| (token.key.to_owned(), self.brush(token.key)))
            .collect()
    }

    /// Replaces the theme-pack layer (used by `apply_pack_tokens_to_palette`).
    ///
    /// `DockBackgroundMode = None` is not written back into this layer: the
    /// suppression is applied during resolution so the authored brushes stay
    /// intact and every layer (pack or manual) follows the same policy.
    fn set_pack(&mut self, values: TokenMap) {
        self.pack = values;
        self.generation = self.generation.wrapping_add(1);
        self.rebuild_all();
    }

    fn rebuild_all(&mut self) {
        // Derived data is global to the snapshot: resolve it once and share it
        // with every surface instead of recomputing per surface.
        let tokens = Arc::new(self.editor_tokens());
        self.radii = RadiusManager::from_tokens(&tokens);
        let radii = Arc::new(self.radii.rebuild());
        for kind in SurfaceKind::ALL {
            let materials = self.build(kind, &tokens, &radii);
            self.store(kind, materials);
        }
    }

    fn rebuild(&mut self, kind: SurfaceKind) {
        let tokens = Arc::new(self.editor_tokens());
        self.radii = RadiusManager::from_tokens(&tokens);
        let radii = Arc::new(self.radii.rebuild());
        let materials = self.build(kind, &tokens, &radii);
        self.store(kind, materials);
    }

    fn store(&mut self, kind: SurfaceKind, m: SurfaceMaterials) {
        self.generated.insert(kind, Arc::new(m));
    }

    fn style(&self, kind: SurfaceKind) -> SurfaceStyle {
        *self.styles.get(&kind).unwrap_or(&SurfaceStyle::default())
    }

    fn build(
        &self,
        kind: SurfaceKind,
        tokens: &Arc<TokenMap>,
        radii: &Arc<std::collections::BTreeMap<String, CornerRadius>>,
    ) -> SurfaceMaterials {
        let style = self.style(kind);
        // Each surface resolves its own fill ladder: the widget material is the
        // widget card, never the menu material.
        let fill_source = match kind {
            SurfaceKind::Dock => self.material_source("DockMaterial"),
            SurfaceKind::Menu => self.role_material(SurfaceRole::Menu),
            SurfaceKind::Widget => self.role_material(SurfaceRole::Widget),
            SurfaceKind::Settings => self.material_source("SettingsBackground"),
        };
        SurfaceMaterials {
            fill: apply_fill(fill_source, style),
            tokens: Arc::clone(tokens),
            radii: Arc::clone(radii),
        }
    }

    /// Full interpolated snapshot at eased progress `t`, used to retarget a
    /// running transition from the value actually on screen.
    ///
    /// Derived materials and radii interpolate exactly; the layer maps
    /// cross-fade so a later `resolve` keeps moving in the same direction; the
    /// discrete `effective` polarity swaps at the midpoint and the generation
    /// is the target's (it identifies the committed snapshot, not the blend).
    fn interpolate_towards(&self, target: &Self, t: f64) -> Self {
        let t = t.clamp(0.0, 1.0);
        let mut generated = BTreeMap::new();
        let fallback = SurfaceMaterials::default();
        for kind in SurfaceKind::ALL {
            let from = self.generated.get(&kind);
            let to = target.generated.get(&kind);
            generated.insert(
                kind,
                Arc::new(interpolate_materials(
                    from.map_or(&fallback, |m| m.as_ref()),
                    to.map_or(&fallback, |m| m.as_ref()),
                    t,
                )),
            );
        }
        let radii = radius_manager_from_map(&interpolate_radii(
            &self.radii.rebuild(),
            &target.radii.rebuild(),
            t,
        ));
        Self {
            current: target.current,
            effective: if t < 0.5 {
                self.effective
            } else {
                target.effective
            },
            initialized: target.initialized,
            styles: SurfaceKind::ALL
                .into_iter()
                .map(|kind| {
                    (
                        kind,
                        interpolate_style(self.style(kind), target.style(kind), t),
                    )
                })
                .collect(),
            base: interpolate_token_map(&self.base, &target.base, t),
            windows: interpolate_token_map(&self.windows, &target.windows, t),
            pack: interpolate_token_map(&self.pack, &target.pack, t),
            overrides: interpolate_token_map(&self.overrides, &target.overrides, t),
            generated,
            generation: target.generation,
            legacy_opacity: lerp_f64(self.legacy_opacity, target.legacy_opacity, t),
            settings_opacity: lerp_f64(self.settings_opacity, target.settings_opacity, t),
            opacity_overrides: target.opacity_overrides.clone(),
            radii,
        }
    }
}

/// Rebuilds an equivalent [`RadiusManager`] from an interpolated radius map.
///
/// Every derived key is stored as its own reference at the reference dock
/// radius, so `rebuild()` returns exactly the interpolated corners while the
/// existing derived-radius API keeps working.
fn radius_manager_from_map(map: &BTreeMap<String, CornerRadius>) -> RadiusManager {
    let tokens: TokenMap = map
        .iter()
        .map(|(key, radius)| (key.clone(), TokenValue::CornerRadius(*radius)))
        .collect();
    RadiusManager::from_tokens(&tokens)
}

/// Linear interpolation clamped to `0..=1`; non-finite inputs snap to `to`.
fn lerp_f64(from: f64, to: f64, t: f64) -> f64 {
    if !from.is_finite() || !to.is_finite() {
        return to;
    }
    from + (to - from) * t.clamp(0.0, 1.0)
}

/// Interpolates two optional token values: both present -> blend, one side
/// missing -> brushes fade through transparency, discrete values swap at the
/// midpoint.
fn interpolate_optional_token(
    from: Option<&TokenValue>,
    to: Option<&TokenValue>,
    t: f64,
) -> Option<TokenValue> {
    match (from, to) {
        (Some(from), Some(to)) => Some(from.interpolate(to, t)),
        (Some(from), None) => {
            if from.is_brush() {
                Some(fade_token(from, 1.0 - t))
            } else if t < 1.0 {
                Some(from.clone())
            } else {
                None
            }
        }
        (None, Some(to)) => {
            if to.is_brush() {
                Some(fade_token(to, t))
            } else if t > 0.0 {
                Some(to.clone())
            } else {
                None
            }
        }
        (None, None) => None,
    }
}

/// Scales a brush's alpha. [`TokenValue::scaled_alpha`] covers solid and
/// gradient brushes but leaves `TokenValue::Color` untouched, so colour tokens
/// are faded explicitly instead of popping out of a token map.
fn fade_token(value: &TokenValue, scale: f64) -> TokenValue {
    match value {
        TokenValue::Color(color) => TokenValue::Color(color.scaled_alpha(scale)),
        other => other.clone().scaled_alpha(scale),
    }
}

/// Interpolates two token maps over the union of their keys.
fn interpolate_token_map(from: &TokenMap, to: &TokenMap, t: f64) -> TokenMap {
    let mut out = TokenMap::new();
    for key in from.keys().chain(to.keys()) {
        if out.contains_key(key) {
            continue;
        }
        if let Some(value) = interpolate_optional_token(from.get(key), to.get(key), t) {
            out.insert(key.clone(), value);
        }
    }
    out
}

/// Interpolates two radius maps; keys present on only one side swap at the
/// midpoint.
fn interpolate_radii(
    from: &BTreeMap<String, CornerRadius>,
    to: &BTreeMap<String, CornerRadius>,
    t: f64,
) -> BTreeMap<String, CornerRadius> {
    let mut out = BTreeMap::new();
    for key in from.keys().chain(to.keys()) {
        if out.contains_key(key) {
            continue;
        }
        let value = match (from.get(key), to.get(key)) {
            (Some(from), Some(to)) => Some(from.interpolate(*to, t)),
            (Some(from), None) if t < 1.0 => Some(*from),
            (None, Some(to)) if t > 0.0 => Some(*to),
            _ => None,
        };
        if let Some(value) = value {
            out.insert(key.clone(), value);
        }
    }
    out
}

/// Interpolates one surface style: opacity/thickness continuously, discrete
/// background and border-colour choices at the midpoint.
fn interpolate_style(from: SurfaceStyle, to: SurfaceStyle, t: f64) -> SurfaceStyle {
    SurfaceStyle {
        background: if t < 0.5 {
            from.background
        } else {
            to.background
        },
        opacity: lerp_f64(from.opacity, to.opacity, t),
        border_thickness: lerp_f64(from.border_thickness, to.border_thickness, t),
        border_color: match (from.border_color, to.border_color) {
            (Some(from), Some(to)) => Some(from.lerp(to, t)),
            (from, to) => {
                if t < 0.5 {
                    from
                } else {
                    to
                }
            }
        },
    }
}

/// Interpolates every colour-carrying field of a surface material.
fn interpolate_materials(
    from: &SurfaceMaterials,
    to: &SurfaceMaterials,
    t: f64,
) -> SurfaceMaterials {
    SurfaceMaterials {
        fill: from.fill.interpolate(&to.fill, t),
        tokens: Arc::new(interpolate_token_map(&from.tokens, &to.tokens, t)),
        radii: Arc::new(interpolate_radii(&from.radii, &to.radii, t)),
    }
}

fn scaled_alpha(opacity: f64) -> u8 {
    // Non-finite opacity means "no surface" everywhere (glass helper + tokens).
    super::tokens::alpha_from_opacity(opacity)
}

fn transparent() -> TokenValue {
    TokenValue::Solid(Rgba::new(0, 0, 0, 0))
}

/// Clamps an opacity into `0.0..=1.0`; non-finite values mean "no surface".
pub fn clamp_opacity(opacity: f64) -> f64 {
    super::tokens::clamp_opacity(opacity)
}

/// Alpha multiplier used to derive a pressed overlay from an authored hover
/// colour when no pressed token exists.
///
/// This is the single pressed-derivation rule for every renderer: a press is
/// half again as strong as hover (`1.5x`, clamped to full alpha). Surface
/// materials and chip-card overlays both use it, so an authored hover-only
/// theme gets the same press depth everywhere.
pub const PRESSED_HOVER_ALPHA_SCALE: f64 = InteractionTokens::PRESSED_HOVER_ALPHA_SCALE;

/// Derives the pressed overlay from an authored hover colour.
///
/// Renderers with no authored pressed token must call this instead of keeping
/// their own multiplier, so the press state stays one documented policy.
pub fn pressed_from_hover(hover: Rgba) -> Rgba {
    hover.scaled_alpha(PRESSED_HOVER_ALPHA_SCALE)
}

/// Representative colour carried by a token value: a solid/colour value
/// itself, or the leading stop of a (possibly themed) gradient.
///
/// # Gradient policy
///
/// Linear and radial gradients have no single RGBA. This helper deliberately
/// returns the **first authored stop** as their representative colour; it does
/// not average stops, interpolate at a position, or blend alpha. That is a
/// documented, lossy fallback for consumers that can only draw one solid colour
/// (DirectComposition/GDI colour tuples). Gradient-capable renderers must
/// consume the full [`TokenValue`] instead of calling this helper (see
/// [`TokenValue::gradient_stops`]), and the theme editor should not discard
/// stops it cannot preview. [`super::tokens::brush_support`] is the per-role
/// policy for which consumers render a full gradient; today only
/// `WindowsLogoBrush` does, while the dock pill/chrome, widget chips,
/// menu/flyout chrome, Settings bridge and palette aliases all take this
/// representative colour.
///
/// # Transparency policy
///
/// An explicitly authored transparent colour (`a == 0`) is returned as-is and
/// is **not** the same as a missing token. Callers decide whether transparency
/// is valid for their role: surface/brush roles honour it, while ink/accent
/// roles use [`visible_rgba`].
pub fn token_rgba(value: &TokenValue) -> Option<Rgba> {
    match value {
        TokenValue::Solid(color) | TokenValue::Color(color) => Some(*color),
        other => other.gradient_stops()?.first().map(|stop| stop.color),
    }
}

/// Direction of a linear-gradient token in the theme angle convention
/// (`0° = bottom→top`, `90° = left→right`), or `None` for solid colours and
/// radial gradients.
///
/// The brush picker displays angles in its own convention
/// (`0° = left→right`, `90° = top→bottom`); convert with
/// [`super::tokens::theme_to_picker_angle`] when loading a token into it and
/// [`super::tokens::picker_to_theme_angle`] when saving.
pub fn token_gradient_angle(value: &TokenValue) -> Option<f64> {
    match value {
        TokenValue::Gradient(gradient) => Some(super::tokens::theme_angle_from_endpoints(
            gradient.start,
            gradient.end,
        )),
        _ => None,
    }
}

/// Colour for roles that cannot render transparency (text, accent, focus):
/// an explicitly transparent token is treated as unset. Surface and decorative
/// brush roles must use [`token_rgba`] directly so an authored transparent
/// value is honoured instead of falling back to a stock colour.
pub fn visible_rgba(value: &TokenValue) -> Option<Rgba> {
    token_rgba(value).filter(|color| color.a > 0)
}

/// True while `value` is still the stock palette value for `key` (i.e. no
/// theme pack or editor override). Dock-specific legacy colours are kept as
/// the visual default until a token actually diverges from this baseline.
pub fn is_default_token(key: &str, is_dark: bool, value: &TokenValue) -> bool {
    // The stock palette is immutable per polarity; rebuilding it per call was
    // a full BTreeMap allocation on the dock's theme-rebuild path.
    static DARK: std::sync::OnceLock<TokenMap> = std::sync::OnceLock::new();
    static LIGHT: std::sync::OnceLock<TokenMap> = std::sync::OnceLock::new();
    let map = if is_dark {
        DARK.get_or_init(|| default_palette(true))
    } else {
        LIGHT.get_or_init(|| default_palette(false))
    };
    map.get(key) == Some(value)
}

/// Decides Glass / Solid / None / TrueBlack from the effective per-surface opacity.
/// An explicit `Solid`, `TrueBlack` or `None` request is honoured; `Glass` becomes
/// `None` at zero opacity and `Solid` at full opacity.
pub fn background_for_opacity(requested: SurfaceBackground, opacity: f64) -> SurfaceBackground {
    match requested {
        SurfaceBackground::None => SurfaceBackground::None,
        SurfaceBackground::Solid => SurfaceBackground::Solid,
        SurfaceBackground::TrueBlack => SurfaceBackground::TrueBlack,
        SurfaceBackground::Glass | SurfaceBackground::Unknown => {
            let opacity = clamp_opacity(opacity);
            if opacity <= 0.0 {
                SurfaceBackground::None
            } else if opacity >= 1.0 {
                SurfaceBackground::Solid
            } else {
                SurfaceBackground::Glass
            }
        }
    }
}

fn apply_fill(source: TokenValue, style: SurfaceStyle) -> TokenValue {
    // Opacity is a general surface setting: every material except `None`
    // honours it (Solid/TrueBlack simply skip the glass host, they do not
    // force an opaque fill). At opacity 1.0 this is exactly the old opaque
    // behaviour.
    match style.background {
        SurfaceBackground::None => transparent(),
        // Black only: no accent tint, no themed source colour.
        SurfaceBackground::TrueBlack => {
            TokenValue::Solid(Rgba::new(0, 0, 0, scaled_alpha(style.opacity)))
        }
        SurfaceBackground::Solid => source.with_alpha(scaled_alpha(style.opacity)),
        SurfaceBackground::Glass | SurfaceBackground::Unknown => {
            source.with_alpha(scaled_alpha(style.opacity))
        }
    }
}

pub(crate) fn default_palette(dark: bool) -> TokenMap {
    let p = palette(dark);
    let mut map = TokenMap::new();
    let put = |map: &mut TokenMap, key: &str, color: Rgba| {
        map.insert(key.to_owned(), TokenValue::Solid(color));
    };
    put(&mut map, "AccentBrush", Rgba::from(p.accent));
    put(&mut map, "AccentText", Rgba::from(p.text_primary));
    put(&mut map, "TextPrimary", Rgba::from(p.text_primary));
    put(&mut map, "TextSecondary", Rgba::from(p.text_secondary));
    put(&mut map, "StrokeFocus", Rgba::from(p.accent));
    put(&mut map, "MenuStroke", Rgba::from(p.border_rgb));
    put(&mut map, "DockBorderMaterial", Rgba::from(p.border_rgb));
    put(&mut map, "DockHighlight", Rgba::from(p.specular_top));
    put(&mut map, "SettingsBackground", Rgba::from(p.canvas));
    put(&mut map, "SettingsSidebarOverlay", Rgba::from(p.sidebar));
    put(
        &mut map,
        "WidgetCardHover",
        Rgba::from(p.hover).with_alpha(InteractionTokens::hover_overlay_alpha(dark)),
    );
    put(
        &mut map,
        "WidgetCardPressed",
        Rgba::from(p.hover).with_alpha(InteractionTokens::pressed_overlay_alpha(dark)),
    );
    put(&mut map, "SurfaceHover", transparent_color());
    map.insert(
        "DockMaterial".to_owned(),
        TokenValue::Gradient(Gradient::vertical(
            Rgba::from(p.dock_pill),
            Rgba::from(p.canvas),
        )),
    );
    map.insert(
        "MenuMaterial".to_owned(),
        TokenValue::Gradient(Gradient::vertical(
            Rgba::from(p.surface),
            Rgba::from(p.elevated),
        )),
    );
    add_reference_editor_defaults(&mut map, dark, p);
    map
}

/// Seeds every reference editor token from `Design/Palettes/{Dark,Light}.xaml` and
/// `Design/Theme.xaml` so `ThemeManager::resolve()` always has a typed value,
/// even before a pack or the theme editor overrides it.
fn add_reference_editor_defaults(map: &mut TokenMap, dark: bool, p: Palette) {
    let solid = |map: &mut TokenMap, key: &str, hex: &str| {
        if let Some(color) = Rgba::from_hex(hex) {
            map.entry(key.to_owned())
                .or_insert(TokenValue::Solid(color));
        }
    };
    let radius = |map: &mut TokenMap, key: &str, value: i32| {
        map.entry(key.to_owned())
            .or_insert(TokenValue::CornerRadius(CornerRadius::uniform(value)));
    };
    let color = |d: &'static str, l: &'static str| -> &'static str { if dark { d } else { l } };

    // Keys already seeded by `default_palette` (text/accent/focus/hover/menu
    // stroke) keep the `palette()` values so the stock dock look is unchanged;
    // `entry().or_insert` below only fills genuinely missing reference keys.
    // Re-seeding an already present key here would be dead code and hide which
    // layer is authoritative.
    solid(map, "StrokeSubtle", color("#FF3A4352", "#FFE5E5E5"));
    solid(map, "SurfaceSelected", color("#14FFFFFF", "#0D000000"));
    solid(map, "SurfacePressed", color("#22FFFFFF", "#16000000"));
    map.entry("DockBackgroundMode".into())
        .or_insert(TokenValue::Mode("Glass".into()));
    // Radius references have one authority: `NineKeys::REFERENCES`. The
    // theme layer only projects them into typed token values; the concentric
    // formula and pack overrides stay in `RadiusManager`.
    for (key, value) in NineKeys::REFERENCES {
        radius(map, key, value);
    }

    solid(map, "WidgetCard", "#00000000");
    solid(map, "WidgetCardStroke", "#00000000");
    // Exact palette duplicates stay derived: one authored RGB value.
    map.entry("WidgetAccent".into())
        .or_insert(TokenValue::Solid(Rgba::from(p.widget_accent)));
    solid(map, "DockWidgetSurface", color("#38252B34", "#AFFFFFFF"));
    solid(map, "MenuDivider", color("#FF323A48", "#FFE8E8E8"));
    solid(map, "SurfacePopup", color("#F7252B37", "#F7FFFFFF"));
    solid(map, "SettingsControl", color("#FF252B37", "#FFFFFFFF"));
    solid(map, "SettingsControlHover", color("#14FFFFFF", "#0D000000"));
    map.entry("WidgetWarning".into())
        .or_insert(TokenValue::Solid(Rgba::from(p.warning)));

    let logo = if dark {
        ["#FF38BDF8", "#FF0284C7", "#FF0369A1"]
    } else {
        ["#FF0EA5E9", "#FF0284C7", "#FF0369A1"]
    };
    map.entry("WindowsLogoBrush".into()).or_insert_with(|| {
        TokenValue::Gradient(super::tokens::Gradient {
            stops: vec![
                super::tokens::GradientStop {
                    color: Rgba::from_hex(logo[0]).unwrap(),
                    position: 0.0,
                },
                super::tokens::GradientStop {
                    color: Rgba::from_hex(logo[1]).unwrap(),
                    position: 0.55,
                },
                super::tokens::GradientStop {
                    color: Rgba::from_hex(logo[2]).unwrap(),
                    position: 1.0,
                },
            ],
            start: (0.0, 0.0),
            end: (1.0, 1.0),
        })
    });
    add_editor_remainder_defaults(map, dark, p);
}

/// Defaults for the advanced keys exposed in the reference editor's "Advanced" tab.
fn add_editor_remainder_defaults(map: &mut TokenMap, dark: bool, p: Palette) {
    let solid = |map: &mut TokenMap, key: &str, hex: &str| {
        if let Some(color) = Rgba::from_hex(hex) {
            map.entry(key.to_owned())
                .or_insert(TokenValue::Solid(color));
        }
    };
    let color = |d: &'static str, l: &'static str| -> &'static str { if dark { d } else { l } };

    solid(map, "IndicatorBrush", color("#90E2E8F0", "#601E293B"));
    solid(
        map,
        "IndicatorForegroundBrush",
        color("#FFFFFFFF", "#E00F172A"),
    );
    solid(map, "SurfaceDanger", "#FFC43846");
    map.entry("WidgetBlue".into())
        .or_insert(TokenValue::Solid(Rgba::from(p.widget_blue)));
    solid(map, "WidgetIsland", color("#08FFFFFF", "#0A000000"));
    solid(map, "WidgetIslandStroke", color("#10FFFFFF", "#12000000"));
    solid(map, "WidgetSelectedFill", color("#335B92FF", "#262474E9"));
    map.entry("WidgetSelectedForeground".into())
        .or_insert(TokenValue::Solid(Rgba::from(p.selected_fg)));
    solid(map, "WidgetSelectedStroke", color("#7891B8FF", "#702C74E9"));
    map.entry("DockSheenRadius".into())
        .or_insert(TokenValue::CornerRadius(CornerRadius {
            top_left: RadiusManager::SHEEN_REFERENCE,
            top_right: RadiusManager::SHEEN_REFERENCE,
            bottom_right: 0,
            bottom_left: 0,
        }));
}

fn transparent_color() -> Rgba {
    Rgba::new(255, 255, 255, 0)
}

/// The one authoritative theme state: the target snapshot plus the optional
/// running transition that presents interpolated views of it.
#[derive(Default)]
struct ThemeState {
    target: ThemeSnapshot,
    transition: Option<ThemeTransition>,
}

impl std::ops::Deref for ThemeState {
    type Target = ThemeSnapshot;

    fn deref(&self) -> &ThemeSnapshot {
        &self.target
    }
}

impl std::ops::DerefMut for ThemeState {
    fn deref_mut(&mut self) -> &mut ThemeSnapshot {
        &mut self.target
    }
}

/// A theme change being eased from the snapshot that was on screen when it
/// started to the current target.
struct ThemeTransition {
    from: ThemeSnapshot,
    started: std::time::Instant,
    duration: std::time::Duration,
}

impl ThemeState {
    /// Eased progress of the running transition in `0..=1`, or `None` when no
    /// transition exists.
    ///
    /// Pure: reaching 1.0 does **not** discard the transition, so every
    /// consumer can still observe the final value. The record is replaced on
    /// the next commit (`start_transition`) or by an explicit abort
    /// (`finish_theme_transition`). Reads take the target fast path once
    /// progress is 1.0, so a settled manager pays no interpolation.
    fn transition_progress(&self, now: std::time::Instant) -> Option<f64> {
        let transition = self.transition.as_ref()?;
        let elapsed = now.saturating_duration_since(transition.started);
        let raw = if transition.duration.is_zero() {
            1.0
        } else {
            elapsed.as_secs_f64() / transition.duration.as_secs_f64()
        };
        Some(super::tokens::ease_in_out(raw.clamp(0.0, 1.0)))
    }

    /// Resolves one presented value: the interpolated view while a transition
    /// runs, the target value otherwise.
    fn presented<R>(
        &self,
        now: std::time::Instant,
        read: impl FnOnce(&ThemeSnapshot, &ThemeSnapshot, Option<f64>) -> R,
    ) -> R {
        match (self.transition_progress(now), self.transition.as_ref()) {
            (Some(t), Some(transition)) if t < 1.0 => read(&transition.from, &self.target, Some(t)),
            _ => read(&self.target, &self.target, None),
        }
    }

    /// Materializes the currently presented snapshot (used to retarget a
    /// running transition from what is actually on screen).
    fn presented_snapshot(&self, now: std::time::Instant) -> ThemeSnapshot {
        self.presented(now, |from, to, t| match t {
            Some(t) => from.interpolate_towards(to, t),
            None => to.clone(),
        })
    }

    /// Replaces the transition with one from `from` to the current target.
    fn start_transition(
        &mut self,
        from: Option<ThemeSnapshot>,
        now: std::time::Instant,
        duration: std::time::Duration,
    ) {
        self.transition = from
            .filter(|from| *from != self.target)
            .map(|from| ThemeTransition {
                from,
                started: now,
                duration,
            });
    }
}

fn lock() -> std::sync::MutexGuard<'static, ThemeState> {
    #[cfg(test)]
    test_counters::record_lock();
    static STATE: std::sync::LazyLock<Mutex<ThemeState>> =
        std::sync::LazyLock::new(|| Mutex::new(ThemeState::default()));
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Test-only call counters used to prove the optimization workstreams.
///
/// Thread-local so parallel tests cannot pollute each other. Compiled only for
/// tests: nothing here exists in a release build.
#[cfg(test)]
pub(crate) mod test_counters {
    use std::cell::Cell;

    thread_local! {
        static LOCKS: Cell<usize> = const { Cell::new(0) };
        static DERIVATIONS: Cell<usize> = const { Cell::new(0) };
        static MATERIAL_CLONES: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn reset() {
        LOCKS.with(|c| c.set(0));
        DERIVATIONS.with(|c| c.set(0));
        MATERIAL_CLONES.with(|c| c.set(0));
    }

    pub(crate) fn record_lock() {
        LOCKS.with(|c| c.set(c.get() + 1));
    }

    pub(crate) fn record_derivation() {
        DERIVATIONS.with(|c| c.set(c.get() + 1));
    }

    pub(crate) fn record_material_clone() {
        MATERIAL_CLONES.with(|c| c.set(c.get() + 1));
    }

    pub(crate) fn locks() -> usize {
        LOCKS.with(Cell::get)
    }

    pub(crate) fn derivations() -> usize {
        DERIVATIONS.with(Cell::get)
    }

    pub(crate) fn material_clones() -> usize {
        MATERIAL_CLONES.with(Cell::get)
    }
}

/// Highest-priority value for `key` across ordered token layers
/// (lowest priority first).
pub fn stack_resolve<'a>(layers: &[&'a TokenMap], key: &str) -> Option<&'a TokenValue> {
    layers.iter().rev().find_map(|layer| layer.get(key))
}

/// Dock chrome keys hidden when `DockBackgroundMode = None`.
const DOCK_CHROME_KEYS: [&str; 2] = ["DockBorderMaterial", "DockHighlight"];

/// Whether `key` is dock chrome hidden by the effective background mode.
pub fn stack_dock_chrome_suppressed(layers: &[&TokenMap], key: &str) -> bool {
    DOCK_CHROME_KEYS.contains(&key)
        && matches!(
            stack_resolve(layers, "DockBackgroundMode"),
            Some(TokenValue::Mode(mode)) if mode == "None"
        )
}

/// Layer-first alias resolution: all keys of a higher layer are considered
/// before any key of a lower layer, so a manual override of the second alias
/// beats a pack value of the first. Suppressed groups resolve as transparent.
pub fn stack_resolve_alias(layers: &[&TokenMap], keys: &[&str]) -> Option<TokenValue> {
    stack_resolve_alias_impl(layers, keys, false)
}

/// Like [`stack_resolve_alias`] but skips explicitly transparent values, for
/// ink roles that cannot render alpha 0.
pub fn stack_resolve_alias_visible(layers: &[&TokenMap], keys: &[&str]) -> Option<TokenValue> {
    stack_resolve_alias_impl(layers, keys, true)
}

fn stack_resolve_alias_impl(
    layers: &[&TokenMap],
    keys: &[&str],
    visible: bool,
) -> Option<TokenValue> {
    let mut suppressed = false;
    for layer in layers.iter().rev() {
        for key in keys {
            let Some(value) = layer.get(*key) else {
                continue;
            };
            if stack_dock_chrome_suppressed(layers, key) {
                suppressed = true;
                continue;
            }
            if visible && token_rgba(value).is_some_and(|color| color.a == 0) {
                continue;
            }
            return Some(value.clone());
        }
    }
    suppressed.then(transparent)
}

/// Read-only projection of the theme at one instant.
///
/// Holds the lock for the duration of one [`read`] closure, so a consumer that
/// needs many roles (a palette, a chip style) resolves them from one coherent
/// snapshot instead of re-locking per token. Values interpolate exactly like
/// the per-call accessors while a transition runs.
pub struct ThemeReader<'a> {
    from: &'a ThemeSnapshot,
    to: &'a ThemeSnapshot,
    t: Option<f64>,
}

impl ThemeReader<'_> {
    fn blend(
        from: Option<TokenValue>,
        to: Option<TokenValue>,
        t: Option<f64>,
    ) -> Option<TokenValue> {
        match (from, to, t) {
            (Some(from), Some(to), Some(t)) => Some(from.interpolate(&to, t)),
            (from, to, Some(t)) => {
                if t < 0.5 {
                    from
                } else {
                    to
                }
            }
            (_, to, None) => to,
        }
    }

    /// Whether either presented endpoint carries pack/editor customization.
    pub fn has_customization(&self) -> bool {
        fn active(state: &ThemeSnapshot) -> bool {
            !state.pack.is_empty() || !state.overrides.is_empty()
        }
        match self.t {
            Some(_) => active(self.from) || active(self.to),
            None => active(self.to),
        }
    }

    /// Whether the active snapshot was explicitly synchronized from settings.
    pub fn is_initialized(&self) -> bool {
        self.to.initialized
    }

    /// Whether the target snapshot polarity matches `is_dark`.
    pub fn matches_polarity(&self, is_dark: bool) -> bool {
        let wanted = if is_dark {
            AppTheme::Dark
        } else {
            AppTheme::Light
        };
        self.to.effective == wanted
    }

    /// Authored value for an alias group from the pack/override layers.
    pub fn custom(&self, keys: &[&str]) -> Option<TokenValue> {
        Self::blend(
            self.from
                .resolve_alias_in(&[&self.from.pack, &self.from.overrides], keys),
            self.to
                .resolve_alias_in(&[&self.to.pack, &self.to.overrides], keys),
            self.t,
        )
    }

    /// Like [`Self::custom`] but skips explicitly transparent candidates.
    pub fn custom_visible(&self, keys: &[&str]) -> Option<TokenValue> {
        Self::blend(
            self.from
                .resolve_alias_visible_in(&[&self.from.pack, &self.from.overrides], keys),
            self.to
                .resolve_alias_visible_in(&[&self.to.pack, &self.to.overrides], keys),
            self.t,
        )
    }

    /// Value from the Windows personalization layer only.
    pub fn windows(&self, key: &str) -> Option<TokenValue> {
        Self::blend(
            self.from.windows.get(key).cloned(),
            self.to.windows.get(key).cloned(),
            self.t,
        )
    }

    /// Full layered token lookup.
    pub fn token(&self, key: &str) -> Option<TokenValue> {
        Self::blend(
            self.from.resolve(key).cloned(),
            self.to.resolve(key).cloned(),
            self.t,
        )
    }

    /// Per-surface style (background, opacity, border) at this instant.
    pub fn style(&self, kind: SurfaceKind) -> SurfaceStyle {
        match self.t {
            Some(t) => interpolate_style(self.from.style(kind), self.to.style(kind), t),
            None => self.to.style(kind),
        }
    }

    /// Surface-role fill over the full layer stack.
    pub fn surface_material(&self, role: SurfaceRole) -> TokenValue {
        let keys = role.surface_keys();
        Self::blend(
            self.from.resolve_alias_in(&self.from.layers(), keys),
            self.to.resolve_alias_in(&self.to.layers(), keys),
            self.t,
        )
        .unwrap_or_else(|| self.to.brush(keys[0]))
    }
}

/// Runs `f` against one coherent theme projection under a single lock.
///
/// No GPU work, disk I/O or callbacks may run inside `f`: it holds the global
/// theme mutex. Keep it to pure lookups.
pub fn read<R>(f: impl FnOnce(&ThemeReader<'_>) -> R) -> R {
    let now = std::time::Instant::now();
    let state = lock();
    match (state.transition_progress(now), state.transition.as_ref()) {
        (Some(t), Some(transition)) if t < 1.0 => f(&ThemeReader {
            from: &transition.from,
            to: &state.target,
            t: Some(t),
        }),
        _ => f(&ThemeReader {
            from: &state.target,
            to: &state.target,
            t: None,
        }),
    }
}

/// One subscriber's coalescing mailbox: only the latest event is kept and a
/// single wake token announces it, so a slow consumer cannot grow memory.
struct Subscriber {
    latest: Arc<Mutex<Option<ThemeChangedEvent>>>,
    wake: SyncSender<()>,
}

/// Receiving end of [`ThemeManager::subscribe`]. Events coalesce: after a slow
/// consumer wakes up it sees the latest state, not every intermediate one.
pub struct ThemeEvents {
    latest: Arc<Mutex<Option<ThemeChangedEvent>>>,
    wake: Receiver<()>,
}

impl ThemeEvents {
    fn take_latest(&self) -> Option<ThemeChangedEvent> {
        self.latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }

    /// The latest pending event, if any.
    pub fn try_recv(&self) -> Option<ThemeChangedEvent> {
        while self.wake.try_recv().is_ok() {}
        self.take_latest()
    }

    /// Blocks until an event is pending and returns the latest one; `None`
    /// once every sender is gone.
    pub fn recv(&self) -> Option<ThemeChangedEvent> {
        loop {
            self.wake.recv().ok()?;
            if let Some(event) = self.take_latest() {
                return Some(event);
            }
        }
    }
}

fn subscribers() -> &'static Mutex<Vec<Subscriber>> {
    static SUBSCRIBERS: Mutex<Vec<Subscriber>> = Mutex::new(Vec::new());
    &SUBSCRIBERS
}

fn notify(state: &ThemeState, surface: Option<SurfaceKind>) {
    let event = ThemeChangedEvent {
        theme: state.current,
        effective: state.effective,
        surface,
        generation: state.generation,
    };
    let mut subs = subscribers().lock().unwrap_or_else(|p| p.into_inner());
    subs.retain(|sub| {
        *sub.latest
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(event.clone());
        // A full wake channel already has a token pending, which covers this
        // event too; only a dropped receiver prunes the subscriber.
        !matches!(sub.wake.try_send(()), Err(TrySendError::Disconnected(())))
    });
}

/// Coherent answers to the theme questions consumers ask within one frame.
///
/// Reading them together takes the global theme lock once instead of once per
/// query; each field equals what [`ThemeManager::generation`],
/// [`ThemeManager::theme_transition_active`] and
/// [`ThemeManager::theme_transition_exists`] would return individually.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThemeStatus {
    /// Generation of the last applied theme change.
    pub generation: u64,
    /// A transition is running (its eased progress is still below 1.0).
    pub transition_active: bool,
    /// A transition record exists, running or already expired.
    pub transition_exists: bool,
}

/// Theme manager with four independent surface styles and layered overrides.
pub struct ThemeManager;

impl ThemeManager {
    /// Subscribes to rebuilt-theme notifications; dropped receivers are pruned automatically.
    /// Each subscriber keeps only the latest pending event.
    pub fn subscribe() -> ThemeEvents {
        let latest = Arc::new(Mutex::new(None));
        let (wake, receiver) = mpsc::sync_channel(1);
        subscribers()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(Subscriber {
                latest: Arc::clone(&latest),
                wake,
            });
        ThemeEvents {
            latest,
            wake: receiver,
        }
    }

    pub fn effective_theme() -> AppTheme {
        let now = std::time::Instant::now();
        lock().presented(now, |from, to, t| match t {
            // Polarity is an identity, not a colour: swap at the midpoint of
            // the cross-fade so consumers that key a whole palette off it do
            // not flip at the first frame.
            Some(t) if t < 0.5 => from.effective,
            _ => to.effective,
        })
    }

    pub fn generation() -> u64 {
        lock().generation
    }

    /// Whether a theme transition is still running (pure time check; the
    /// expired record is kept until the next commit so consumers can read the
    /// final value).
    pub fn theme_transition_active() -> bool {
        let now = std::time::Instant::now();
        lock()
            .transition_progress(now)
            .is_some_and(|progress| progress < 1.0)
    }

    /// Whether a transition record exists, running or already expired.
    /// Consumers use it to decide whether the presented snapshot still needs
    /// a final repaint.
    pub fn theme_transition_exists() -> bool {
        lock().transition.is_some()
    }

    /// Generation and transition state read together under one lock.
    ///
    /// Per-frame consumers need several of these facts at once; one snapshot
    /// keeps them coherent and replaces a lock per query.
    pub fn status() -> ThemeStatus {
        let now = std::time::Instant::now();
        let state = lock();
        ThemeStatus {
            generation: state.generation,
            transition_active: state
                .transition_progress(now)
                .is_some_and(|progress| progress < 1.0),
            transition_exists: state.transition.is_some(),
        }
    }

    /// Aborts a running transition immediately, leaving the target snapshot
    /// applied. Callers must repaint afterwards; used when motion is disabled
    /// and no frames can present the interpolation.
    pub fn finish_theme_transition() {
        lock().transition = None;
    }

    /// Applies a theme and (optionally) all four surface styles from settings.
    /// `SystemUsesLightTheme` is authoritative when `theme == System`.
    pub fn apply(theme: AppTheme, settings: Option<&DockSettings>) {
        {
            let mut state = lock();
            // Explicit applies are immediate; only the dock's live reload
            // animates (see `sync_from_settings_animated`).
            state.transition = None;
            let dark = windows_palette::effective_is_dark(theme);
            state.current = theme;
            state.effective = if dark {
                AppTheme::Dark
            } else {
                AppTheme::Light
            };
            state.base = default_palette(dark);
            state.styles.clear();
            let overrides = state.opacity_overrides.clone();
            for kind in SurfaceKind::ALL {
                let style = settings
                    .map(|s| style_from_settings(s, kind, &overrides))
                    .unwrap_or_else(|| {
                        let mut style = SurfaceStyle::default();
                        if let Some(opacity) = overrides.get(&kind) {
                            style.opacity = *opacity;
                        }
                        style
                    });
                state.styles.insert(kind, style);
            }
            state.legacy_opacity = state.style(SurfaceKind::Dock).opacity;
            state.settings_opacity = state.style(SurfaceKind::Settings).opacity;
            state.initialized = true;
            state.generation = state.generation.wrapping_add(1);
            state.rebuild_all();
        }
        Self::notify_all();
    }

    /// Applies Windows-derived tokens. Theme pack overrides still win.
    pub fn set_windows_palette(palette: &windows_palette::WindowsPalette) {
        {
            let mut state = lock();
            state.transition = None;
            state.windows = palette.tokens().clone();
            state.generation = state.generation.wrapping_add(1);
            state.rebuild_all();
        }
        Self::notify_all();
    }

    pub fn get_surface(kind: SurfaceKind) -> SurfaceStyle {
        let now = std::time::Instant::now();
        lock().presented(now, |from, to, t| match t {
            Some(t) => interpolate_style(from.style(kind), to.style(kind), t),
            None => to.style(kind),
        })
    }

    /// Effective opacity of a single surface (cross-module API).
    pub fn opacity(kind: SurfaceKind) -> f64 {
        let now = std::time::Instant::now();
        lock().presented(now, |from, to, t| match t {
            Some(t) => lerp_f64(from.style(kind).opacity, to.style(kind).opacity, t),
            None => to.style(kind).opacity,
        })
    }

    /// Sets the opacity of one surface only. The value is recorded as a per-kind
    /// override so a later `apply(settings)` cannot reset it from the global fallback.
    #[cfg(test)]
    pub fn set_opacity(kind: SurfaceKind, opacity: f64) -> Result<(), &'static str> {
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err("opacity out of range");
        }
        {
            let mut state = lock();
            if !state.initialized {
                return Err("theme not initialized");
            }
            state.transition = None;
            state.opacity_overrides.insert(kind, opacity);
            let current = state.style(kind);
            state.styles.insert(
                kind,
                SurfaceStyle::new(
                    current.background,
                    opacity,
                    current.border_thickness,
                    current.border_color,
                ),
            );
            if kind == SurfaceKind::Dock {
                state.legacy_opacity = opacity;
            }
            if kind == SurfaceKind::Settings {
                state.settings_opacity = opacity;
            }
            state.generation = state.generation.wrapping_add(1);
            state.rebuild(kind);
        }
        Self::notify(Some(kind));
        Ok(())
    }

    /// Glass / Solid / None for one surface, derived from its own opacity.
    pub fn effective_background(kind: SurfaceKind) -> SurfaceBackground {
        let style = Self::get_surface(kind);
        background_for_opacity(style.background, style.opacity)
    }

    #[cfg(test)]
    /// Drops explicit per-surface overrides; the next `apply(settings)` restores
    /// the settings/global values.
    pub fn clear_opacity_overrides() {
        {
            let mut state = lock();
            state.opacity_overrides.clear();
        }
        Self::notify_all();
    }

    /// Live preview of one surface. Invalid opacity / uninitialized theme is rejected.
    pub fn set_surface(
        kind: SurfaceKind,
        background: SurfaceBackground,
        opacity: f64,
    ) -> Result<(), &'static str> {
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err("opacity out of range");
        }
        {
            let mut state = lock();
            if !state.initialized {
                return Err("theme not initialized");
            }
            state.transition = None;
            let current = state.style(kind);
            state.styles.insert(
                kind,
                SurfaceStyle::new(
                    background,
                    opacity,
                    current.border_thickness,
                    current.border_color,
                ),
            );
            if kind == SurfaceKind::Dock {
                state.legacy_opacity = opacity;
            }
            state.generation = state.generation.wrapping_add(1);
            state.rebuild(kind);
        }
        Self::notify(Some(kind));
        Ok(())
    }

    #[cfg(test)]
    /// Live preview of a surface border (thickness 0..12).
    pub fn set_border(
        kind: SurfaceKind,
        thickness: f64,
        color: Option<Rgba>,
    ) -> Result<(), &'static str> {
        if !thickness.is_finite() || !(0.0..=12.0).contains(&thickness) {
            return Err("thickness out of range");
        }
        {
            let mut state = lock();
            if !state.initialized {
                return Err("theme not initialized");
            }
            state.transition = None;
            let current = state.style(kind);
            state.styles.insert(
                kind,
                SurfaceStyle::new(current.background, current.opacity, thickness, color),
            );
            state.generation = state.generation.wrapping_add(1);
            state.rebuild(kind);
        }
        Self::notify(Some(kind));
        Ok(())
    }

    /// Legacy single-opacity API: updates dock and menu together.
    #[cfg(test)]
    pub fn set_surface_opacity(opacity: f64) -> Result<(), &'static str> {
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err("opacity out of range");
        }
        {
            let mut state = lock();
            if !state.initialized {
                return Err("theme not initialized");
            }
            state.transition = None;
            state.legacy_opacity = opacity;
            for kind in [SurfaceKind::Dock, SurfaceKind::Menu] {
                let style = state.style(kind);
                state.styles.insert(
                    kind,
                    SurfaceStyle::new(
                        style.background,
                        opacity,
                        style.border_thickness,
                        style.border_color,
                    ),
                );
                state.rebuild(kind);
            }
            state.generation = state.generation.wrapping_add(1);
        }
        Self::notify_all();
        Ok(())
    }

    /// Settings window opacity (clamped to 0.6..1 in `SetSettingsOpacity`).
    pub fn set_settings_opacity(opacity: f64) -> Result<(), &'static str> {
        if !opacity.is_finite() || !(0.6..=1.0).contains(&opacity) {
            return Err("settings opacity out of range");
        }
        {
            let mut state = lock();
            if !state.initialized {
                return Err("theme not initialized");
            }
            state.transition = None;
            state.settings_opacity = opacity;
            let style = state.style(SurfaceKind::Settings);
            state.styles.insert(
                SurfaceKind::Settings,
                SurfaceStyle::new(
                    style.background,
                    opacity,
                    style.border_thickness,
                    style.border_color,
                ),
            );
            state.generation = state.generation.wrapping_add(1);
            state.rebuild(SurfaceKind::Settings);
        }
        Self::notify(Some(SurfaceKind::Settings));
        Ok(())
    }

    /// Layered token lookup (editor overrides > theme pack > Windows > base palette).
    ///
    /// Returns the authored value. `DockBackgroundMode = None` suppression is a
    /// render/material policy applied by [`ThemeManager::materials`],
    /// [`resolve_custom_token`] and [`theme_surface_tint`], not here, so the theme
    /// editor keeps showing what was authored.
    pub fn resolve(key: &str) -> Option<TokenValue> {
        let now = std::time::Instant::now();
        lock().presented(now, |from, to, t| match t {
            Some(t) => match (from.resolve(key), to.resolve(key)) {
                (Some(from), Some(to)) => Some(from.interpolate(to, t)),
                (from, to) => {
                    if t < 0.5 {
                        from.cloned()
                    } else {
                        to.cloned()
                    }
                }
            },
            None => to.resolve(key).cloned(),
        })
    }

    /// Layered alias lookup: editor overrides > theme pack > Windows > base,
    /// then alias order inside one layer.
    pub fn resolve_alias(keys: &[&str]) -> Option<TokenValue> {
        Self::resolve_alias_presented(keys, ThemeSnapshot::resolve_alias_in)
    }

    /// Like [`Self::resolve_alias`] but skips explicitly transparent candidates
    /// so a transparent winner cannot block a later alias.
    pub fn resolve_alias_visible(keys: &[&str]) -> Option<TokenValue> {
        Self::resolve_alias_presented(keys, ThemeSnapshot::resolve_alias_visible_in)
    }

    fn resolve_alias_presented(
        keys: &[&str],
        resolve: impl Fn(&ThemeSnapshot, &[&TokenMap], &[&str]) -> Option<TokenValue>,
    ) -> Option<TokenValue> {
        let now = std::time::Instant::now();
        lock().presented(now, |from, to, t| {
            let from_layers = from.layers();
            let to_layers = to.layers();
            let from_value = resolve(from, &from_layers, keys);
            let to_value = resolve(to, &to_layers, keys);
            match (from_value, to_value, t) {
                (Some(from), Some(to), Some(t)) => Some(from.interpolate(&to, t)),
                (from, to, Some(t)) => {
                    if t < 0.5 {
                        from
                    } else {
                        to
                    }
                }
                (_, to, None) => to,
            }
        })
    }

    /// Materials produced for a surface by the latest rebuild.
    pub fn materials(kind: SurfaceKind) -> Arc<SurfaceMaterials> {
        let now = std::time::Instant::now();
        lock().presented(now, |from, to, t| {
            let from = from.generated.get(&kind);
            let to = to.generated.get(&kind);
            match t {
                Some(t) => {
                    #[cfg(test)]
                    test_counters::record_material_clone();
                    let fallback = SurfaceMaterials::default();
                    Arc::new(interpolate_materials(
                        from.map_or(&fallback, |m| m.as_ref()),
                        to.map_or(&fallback, |m| m.as_ref()),
                        t,
                    ))
                }
                None => to.cloned().unwrap_or_default(),
            }
        })
    }

    /// Concentric radius value for a reference radius key (`DockRadius`, `PopupRadius`, …).
    ///
    /// This is the uniform representative (top-left corner) consumed by
    /// Direct2D rounded rectangles. Corner-capable consumers must use
    /// [`Self::radii`] so an asymmetric token is not silently flattened.
    pub fn radius(key: &str) -> Option<i32> {
        let now = std::time::Instant::now();
        lock().presented(now, |from, to, t| match t {
            Some(t) => match (from.radii.value(key), to.radii.value(key)) {
                (Some(from), Some(to)) => {
                    Some((f64::from(from) + (f64::from(to) - f64::from(from)) * t).round() as i32)
                }
                (from, to) => {
                    if t < 0.5 {
                        from
                    } else {
                        to
                    }
                }
            },
            None => to.radii.value(key),
        })
    }

    /// Full radius hierarchy including the top-corner-only `DockSheenRadius`.
    ///
    /// Every corner is preserved for corner-capable geometry (DirectComposition
    /// rectangle clips). Uniform-radius renderers (Direct2D rounded rectangles)
    /// take [`Self::radius`] instead; see DESIGN_SYSTEM.md §5 for the capability
    /// matrix.
    pub fn radii() -> BTreeMap<String, CornerRadius> {
        let now = std::time::Instant::now();
        lock().presented(now, |from, to, t| match t {
            Some(t) => interpolate_radii(&from.radii.rebuild(), &to.radii.rebuild(), t),
            None => to.radii.rebuild(),
        })
    }

    fn notify_all() {
        let state = lock();
        if state.initialized {
            drop(state);
            Self::notify(None);
        }
    }

    fn notify(surface: Option<SurfaceKind>) {
        let state = lock();
        notify(&state, surface);
    }
}

/// Module-level alias of [`ThemeManager::set_opacity`] for cross-WS callers.
#[cfg(test)]
pub fn set_opacity(kind: SurfaceKind, opacity: f64) -> Result<(), &'static str> {
    ThemeManager::set_opacity(kind, opacity)
}

/// Module-level alias of [`ThemeManager::opacity`] for cross-WS callers.
pub fn opacity(kind: SurfaceKind) -> f64 {
    ThemeManager::opacity(kind)
}

/// Applies the theme editor's saved tokens to the **real** palette.
///
/// Editor tokens live above the theme-pack layer, so every surface rebuilt from
/// `ThemeManager` (dock / menu / widget / settings) observes them. An empty map
/// clears the editor layer and restores the previous palette + pack values.
pub fn apply_token_overrides(values: TokenMap) {
    {
        let mut state = lock();
        state.transition = None;
        state.overrides = values;
        state.generation = state.generation.wrapping_add(1);
        state.rebuild_all();
    }
    ThemeManager::notify_all();
}

/// Production bridge for the settings UI / theme packs: pushes resolved reference tokens
/// into the **real** palette (not a preview swatch) and rebuilds every surface.
/// Accepts an owned map or a borrow of one.
pub fn apply_pack_tokens_to_palette(tokens: impl Borrow<TokenMap>) {
    let tokens = tokens.borrow();
    {
        let mut state = lock();
        state.transition = None;
        state.set_pack(tokens.clone());
    }
    ThemeManager::notify_all();
}

/// Whether `palette` differs from the Windows layer currently resolved.
///
/// Personalization broadcasts arrive for many reasons; this lets a caller skip
/// a full theme reload unless the accent/neutral ramp actually changed, even
/// when the light/dark polarity did not.
pub fn windows_palette_differs(palette: &windows_palette::WindowsPalette) -> bool {
    lock().windows != *palette.tokens()
}

/// Returns `true` whenever `ThemeManager` currently has non-empty theme-pack
/// tokens or manual editor token overrides loaded (either endpoint while a
/// transition is fading customization in or out).
pub fn has_active_theme_customization() -> bool {
    fn active(state: &ThemeSnapshot) -> bool {
        !state.pack.is_empty() || !state.overrides.is_empty()
    }
    let now = std::time::Instant::now();
    lock().presented(now, |from, to, t| match t {
        Some(_) => active(from) || active(to),
        None => active(to),
    })
}

/// Neutral border token tried after a role-specific glass rim.
const RIM_FALLBACK_TOKEN: &str = "StrokeSubtle";

/// Authored RGBA of a surface/rim pair, preserving alpha and applying no fallback.
///
/// Use this when the caller composes layers itself (for example the Dynamic
/// Island compositing its translucent overlay over the dock surface):
/// [`theme_surface_tint`] would otherwise fill a missing rim with the general
/// ladder before the caller can compose. An authored transparent value is
/// returned as-is; a missing or suppressed one is `None`.
///
/// While a theme transition runs both endpoints are resolved and cross-faded:
/// colours blend when both sides have a tint, otherwise alpha fades the one
/// that exists.
pub fn theme_surface_tint_rgba(
    surface_token: &str,
    rim_token: &str,
) -> (Option<Rgba>, Option<Rgba>) {
    fn resolve(
        state: &ThemeSnapshot,
        surface_token: &str,
        rim_token: &str,
    ) -> (Option<Rgba>, Option<Rgba>) {
        let rgba_of = |state: &ThemeSnapshot, key: &str| -> Option<Rgba> {
            if state.dock_chrome_suppressed(key) {
                return None;
            }
            token_rgba(state.authored(key)?)
        };
        if state.pack.is_empty() && state.overrides.is_empty() {
            return (None, None);
        }
        (rgba_of(state, surface_token), rgba_of(state, rim_token))
    }
    let now = std::time::Instant::now();
    lock().presented(now, |from, to, t| {
        let from = resolve(from, surface_token, rim_token);
        let to = resolve(to, surface_token, rim_token);
        match t {
            Some(t) => (
                interpolate_optional_rgba(from.0, to.0, t),
                interpolate_optional_rgba(from.1, to.1, t),
            ),
            None => to,
        }
    })
}

/// Fades an optional colour: present on both sides -> blend, one side only ->
/// scale its alpha in (target) or out (source).
fn interpolate_optional_rgba(from: Option<Rgba>, to: Option<Rgba>, t: f64) -> Option<Rgba> {
    match (from, to) {
        (Some(from), Some(to)) => Some(from.lerp(to, t)),
        (Some(from), None) => {
            Some(from.with_alpha((f64::from(from.a) * (1.0 - t)).round().clamp(0.0, 255.0) as u8))
        }
        (None, Some(to)) => {
            Some(to.with_alpha((f64::from(to.a) * t).round().clamp(0.0, 255.0) as u8))
        }
        (None, None) => None,
    }
}

/// Resolves `(surface_tint_rgb, rim_rgb)` for Clear Crystal `SpatialGlass` when
/// a theme pack or manual token override is active. Returns `(None, None)` when
/// using the stock Windows Default chrome so Clear Crystal stays neutral.
///
/// Only authored layers participate (editor overrides > theme pack > Windows
/// palette): a stock base value must not shadow a role-specific token such as
/// `WidgetIsland`, and an explicitly transparent value yields `None` instead of
/// falling through to a lower layer.
///
/// A resolved surface tint always gets a rim: the role-specific `rim_token`
/// first, then [`RIM_FALLBACK_TOKEN`], then the stock palette border for the
/// effective polarity. An authored but transparent rim stays `None` on purpose.
///
/// While a theme transition runs both endpoints are resolved: RGB blends when
/// both sides have a tint, and the pair swaps at the midpoint otherwise (RGB
/// has no alpha to fade).
pub fn theme_surface_tint(
    surface_token: &str,
    rim_token: &str,
) -> (Option<crate::Rgb>, Option<crate::Rgb>) {
    fn resolve(
        state: &ThemeSnapshot,
        surface_token: &str,
        rim_token: &str,
    ) -> (Option<crate::Rgb>, Option<crate::Rgb>) {
        let rgb_of = |state: &ThemeSnapshot, key: &str| -> Option<crate::Rgb> {
            // Dock chrome suppressed by `DockBackgroundMode = None` means "no
            // tint", not "fall back to a stock colour".
            if state.dock_chrome_suppressed(key) {
                return None;
            }
            let rgba = token_rgba(state.authored(key)?)?;
            (rgba.a > 0).then_some((rgba.r, rgba.g, rgba.b))
        };
        if state.pack.is_empty() && state.overrides.is_empty() {
            return (None, None);
        }
        let surface_rgb = rgb_of(state, surface_token);
        let rim_rgb = if state.authored(rim_token).is_some() {
            // An authored rim (even a transparent one) is authoritative.
            rgb_of(state, rim_token)
        } else if surface_rgb.is_some() {
            Some(rgb_of(state, RIM_FALLBACK_TOKEN).unwrap_or_else(|| {
                let is_dark = matches!(state.effective, AppTheme::Dark);
                palette(is_dark).border_rgb
            }))
        } else {
            None
        };
        (surface_rgb, rim_rgb)
    }
    fn blend(from: Option<crate::Rgb>, to: Option<crate::Rgb>, t: f64) -> Option<crate::Rgb> {
        match (from, to) {
            (Some(from), Some(to)) => {
                let channel = |a: u8, b: u8| {
                    (f64::from(a) + (f64::from(b) - f64::from(a)) * t)
                        .round()
                        .clamp(0.0, 255.0) as u8
                };
                Some((
                    channel(from.0, to.0),
                    channel(from.1, to.1),
                    channel(from.2, to.2),
                ))
            }
            (from, to) => {
                if t < 0.5 {
                    from
                } else {
                    to
                }
            }
        }
    }
    let now = std::time::Instant::now();
    lock().presented(now, |from, to, t| {
        let from = resolve(from, surface_token, rim_token);
        let to = resolve(to, surface_token, rim_token);
        match t {
            Some(t) => (blend(from.0, to.0, t), blend(from.1, to.1, t)),
            None => to,
        }
    })
}

/// Resolves a token strictly from custom layers (`overrides` > `pack`),
/// bypassing the stock `base` and `windows` layers.
///
/// Explicitly transparent tokens are returned as authored; dock chrome hidden
/// by `DockBackgroundMode = None` resolves as transparent.
pub fn resolve_custom_token(key: &str) -> Option<TokenValue> {
    resolve_custom_token_alias(&[key])
}

/// Layer-first alias lookup restricted to the custom layers
/// (`overrides` > `pack`). The stock `base` and Windows layers are excluded so
/// a default value cannot shadow an explicitly authored role token, and a
/// higher layer always wins before alias order is considered.
pub fn resolve_custom_token_alias(keys: &[&str]) -> Option<TokenValue> {
    let now = std::time::Instant::now();
    lock().presented(now, |from, to, t| {
        let from_value = from.resolve_alias_in(&[&from.pack, &from.overrides], keys);
        let to_value = to.resolve_alias_in(&[&to.pack, &to.overrides], keys);
        match (from_value, to_value, t) {
            (Some(from), Some(to), Some(t)) => Some(from.interpolate(&to, t)),
            (from, to, Some(t)) => {
                if t < 0.5 {
                    from
                } else {
                    to
                }
            }
            (_, to, None) => to,
        }
    })
}

/// Like [`resolve_custom_token_alias`] but skips explicitly transparent
/// candidates, for roles that cannot render alpha 0. A fully suppressed dock
/// chrome group still resolves transparent.
pub fn resolve_custom_token_alias_visible(keys: &[&str]) -> Option<TokenValue> {
    let now = std::time::Instant::now();
    lock().presented(now, |from, to, t| {
        let from_value = from.resolve_alias_visible_in(&[&from.pack, &from.overrides], keys);
        let to_value = to.resolve_alias_visible_in(&[&to.pack, &to.overrides], keys);
        match (from_value, to_value, t) {
            (Some(from), Some(to), Some(t)) => Some(from.interpolate(&to, t)),
            (from, to, Some(t)) => {
                if t < 0.5 {
                    from
                } else {
                    to
                }
            }
            (_, to, None) => to,
        }
    })
}

/// Custom-layer fill for one surface role.
pub fn resolve_custom_surface(role: SurfaceRole) -> Option<TokenValue> {
    resolve_custom_token_alias(role.surface_keys())
}

/// Authoritatively synchronizes `ThemeManager`, the Windows accent palette
/// layer, the active theme pack's widget tokens, and saved manual token
/// overrides from `settings`.
///
/// One atomic commit: every layer and surface style is resolved first, then
/// swapped into the theme state under a single lock with one generation bump,
/// one material rebuild and one notification. Consumers can never observe a
/// snapshot mixing the previous pack with the new base palette (THEME-30).
pub fn sync_from_settings(settings: &DockSettings) {
    sync_snapshot(settings, false);
}

/// Isolated preview variant of [`sync_from_settings`]: uses an explicit theme
/// polarity, empty Windows accent palette (no HKCU registry read), empty theme
/// pack overrides (no `%LOCALAPPDATA%\Themes` I/O), and no animated transition.
pub fn sync_from_settings_isolated(settings: &DockSettings, is_dark: bool) {
    let windows = windows_palette::WindowsPalette::default();
    let effective = if is_dark {
        AppTheme::Dark
    } else {
        AppTheme::Light
    };
    let pack = TokenMap::new();
    let overrides = TokenMap::new();
    commit_snapshot(
        settings, is_dark, effective, &windows, pack, overrides, false,
    );
}

/// Like [`sync_from_settings`] but eases a colour-source change from the
/// value currently on screen to the new snapshot (VIS-05).
///
/// Used by live consumers (the dock reload path); startup and the Settings
/// process keep the immediate variant. Reduced motion (app toggle, Focus Mode
/// or the OS preference) still applies instantly.
pub fn sync_from_settings_animated(settings: &DockSettings) {
    sync_snapshot(settings, true);
}

fn sync_snapshot(settings: &DockSettings, animate: bool) {
    // Resolve everything outside the theme lock: registry reads and theme-pack
    // I/O must not run inside the one critical section.
    let dark = windows_palette::effective_is_dark(settings.theme);
    let windows = windows_palette::read_for(dark);
    let effective = if dark {
        AppTheme::Dark
    } else {
        AppTheme::Light
    };
    let pack = active_pack_tokens(settings, effective);
    let overrides = settings
        .extra
        .get("ThemeTokens")
        .and_then(Value::as_object)
        .map(token_overrides_from_json)
        .unwrap_or_default();
    commit_snapshot(
        settings, dark, effective, &windows, pack, overrides, animate,
    );
}

fn commit_snapshot(
    settings: &DockSettings,
    dark: bool,
    effective: AppTheme,
    windows: &windows_palette::WindowsPalette,
    pack: TokenMap,
    overrides: TokenMap,
    animate: bool,
) {
    // Reduced motion (app toggle, Focus Mode or the OS preference) applies the
    // new snapshot instantly; the OS preference is only consulted when a
    // transition was actually requested.
    let animate = animate
        && resolve_motion_policy(
            settings.animations_enabled,
            settings.focus_mode,
            os_client_area_animations(),
        )
        .allows_motion();

    let now = std::time::Instant::now();
    {
        let mut state = lock();
        // The very first sync has nothing meaningful to animate from: the
        // default snapshot is a placeholder, not what the user saw.
        let animate = animate && state.initialized;
        // Only a change of colour sources animates. Opacity/border/background
        // edits (settings sliders) keep their immediate live-preview feel.
        let source_changed = state.current != settings.theme
            || state.effective != effective
            || state.windows != *windows.tokens()
            || state.pack != pack
            || state.overrides != overrides;
        // Retarget from the interpolated value currently on screen, never from
        // the previous transition's end state.
        let from = (animate && source_changed).then(|| state.presented_snapshot(now));

        state.current = settings.theme;
        state.effective = effective;
        state.base = default_palette(dark);
        let opacity_overrides = state.opacity_overrides.clone();
        state.styles = SurfaceKind::ALL
            .into_iter()
            .map(|kind| {
                (
                    kind,
                    style_from_settings(settings, kind, &opacity_overrides),
                )
            })
            .collect();
        state.legacy_opacity = state.style(SurfaceKind::Dock).opacity;
        state.settings_opacity = state.style(SurfaceKind::Settings).opacity;
        state.windows = windows.tokens().clone();
        state.pack = pack;
        state.overrides = overrides;
        state.initialized = true;
        state.generation = state.generation.wrapping_add(1);
        state.rebuild_all();
        // Only touch the transition when this commit has a reason to: a
        // second dock handling the same reload (`source_changed == false`)
        // must not clear the fade the first dock just started. Reduced motion
        // (`!animate`) still aborts any running transition.
        if source_changed || !animate {
            state.start_transition(
                from,
                now,
                std::time::Duration::from_millis(u64::from(super::tokens::MotionTokens::THEME_MS)),
            );
        }
        // One notification for the whole committed snapshot, sent while the
        // lock still guarantees it is the state consumers will read.
        notify(&state, None);
        drop(state);
    }
}

/// File identity for the theme-pack cache: the exact file contents.
///
/// `mtime + length` was not sufficient: an atomic replace with the same length
/// inside the filesystem timestamp granularity was served stale (reproduced by
/// a test). Comparing the bytes detects deletion, rename, atomic replace and
/// rapid updates exactly. The files are small (a few KiB), so the read is cheap;
/// the expensive JSON parse and token resolution stay cached.
#[derive(Clone, PartialEq, Eq)]
struct FileStamp {
    bytes: Option<Vec<u8>>,
}

fn file_stamp(path: &std::path::Path) -> FileStamp {
    use std::io::Read;
    let max_bytes = crate::theme_packs::MAX_MANIFEST_BYTES;
    let bytes = std::fs::File::open(path).ok().and_then(|file| {
        let mut buf = Vec::new();
        file.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
        (buf.len() as u64 <= max_bytes).then_some(buf)
    });
    FileStamp { bytes }
}

struct PackCacheEntry {
    id: String,
    variant: AppTheme,
    manifest: FileStamp,
    widgets: FileStamp,
    tokens: TokenMap,
}

/// One-entry cache for the active pack: bounded by construction and keyed by
/// everything that changes its resolved tokens.
static PACK_CACHE: Mutex<Option<PackCacheEntry>> = Mutex::new(None);

/// Last reported pack error, so a broken pack logs once instead of per sync.
static LAST_PACK_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn report_pack_error(message: String) {
    let should_log = {
        let mut last = LAST_PACK_ERROR
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.as_deref() == Some(message.as_str()) {
            false
        } else {
            *last = Some(message.clone());
            true
        }
    };
    if should_log {
        opentaskbar_core::log::warn(message);
    }
}

/// Resolved widget tokens for one pack, reusing the last parse when the id,
/// variant and both file stamps are unchanged. The caller owns `root` so this
/// stays testable without the real user profile.
fn pack_tokens_cached(root: &std::path::Path, id: &str, effective: AppTheme) -> TokenMap {
    let dir = root.join(id);
    let manifest = file_stamp(&dir.join(crate::theme_packs::MANIFEST_FILE_NAME));
    let widgets = file_stamp(
        &dir.join(crate::theme_packs::WIDGET_FOLDER)
            .join("pack.json"),
    );
    if let Ok(cache) = PACK_CACHE.lock()
        && let Some(entry) = cache.as_ref()
        && entry.id == id
        && entry.variant == effective
        && entry.manifest == manifest
        && entry.widgets == widgets
    {
        return entry.tokens.clone();
    }
    let tokens = match crate::theme_packs::ThemePack::load(&dir) {
        Ok(pack) => {
            if !pack.problems.is_empty() {
                report_pack_error(format!(
                    "Theme '{id}' loaded with problems: {}",
                    pack.problems.join("; ")
                ));
            }
            crate::theme_packs::widgets_override(&pack, effective)
        }
        Err(error) => {
            if manifest.bytes.is_some() || widgets.bytes.is_some() {
                report_pack_error(format!("Theme '{id}' could not be loaded: {error}"));
            }
            TokenMap::new()
        }
    };
    if let Ok(mut cache) = PACK_CACHE.lock() {
        *cache = Some(PackCacheEntry {
            id: id.to_owned(),
            variant: effective,
            manifest,
            widgets,
            tokens: tokens.clone(),
        });
    }
    tokens
}

/// Widget tokens of the active theme pack, or an empty map when no pack (or an
/// invalid/missing one) is selected. Installs bundled packs on demand.
fn active_pack_tokens(settings: &DockSettings, effective: AppTheme) -> TokenMap {
    let id = settings.theme_pack.trim();
    if id.is_empty() || !crate::theme_packs::is_safe_id(id) {
        return TokenMap::new();
    }
    let root = opentaskbar_core::paths::theme_root();
    if crate::theme_packs::is_built_in_theme(id)
        && let Err(error) = crate::theme_packs::install_bundled()
    {
        report_pack_error(format!("Bundled themes could not be installed: {error}"));
    }
    pack_tokens_cached(&root, id, effective)
}

/// OS `SPI_GETCLIENTAREAANIMATION` preference, read directly here so the design
/// crate keeps its existing Win32 dependency surface (mirrors
/// `opentaskbar_platform::win32_helpers::client_area_animations_enabled`).
#[cfg(windows)]
fn os_client_area_animations() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut enabled: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL to the supplied pointer.
    unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut enabled).cast(), 0);
    }
    enabled != 0
}

#[cfg(not(windows))]
fn os_client_area_animations() -> bool {
    true
}

/// Convenience: parses the JSON object persisted under `extra["ThemeTokens"]`.
///
/// Strings are hex colours (`#RRGGBB` / `#AARRGGBB`), numbers are doubles, and
/// objects of the form `{"stops":["#..",…],"angle":90}` become gradients.
pub fn token_overrides_from_json(map: &serde_json::Map<String, Value>) -> TokenMap {
    let mut out = TokenMap::new();
    for (key, value) in map {
        // Unknown keys are ignored (never smuggled into the live palette with a
        // guessed type), matching `WidgetPack.Resolve`'s "Unknown token" rule.
        let Some(kind) = editor_token_kind(key) else {
            continue;
        };
        let token = match (kind, value) {
            (TokenKind::Double, Value::Number(number)) => number.as_f64().map(TokenValue::Double),
            (TokenKind::Double, Value::String(text)) => {
                text.trim().parse::<f64>().ok().map(TokenValue::Double)
            }
            (TokenKind::FontFamily, Value::String(text)) if !text.trim().is_empty() => {
                Some(TokenValue::FontFamily(text.trim().to_owned()))
            }
            (TokenKind::Mode, Value::String(text))
                if matches!(text.as_str(), "Glass" | "Solid" | "None") =>
            {
                Some(TokenValue::Mode(text.clone()))
            }
            (TokenKind::CornerRadius, Value::String(text)) => {
                super::tokens::CornerRadius::parse(text).map(TokenValue::CornerRadius)
            }
            (TokenKind::CornerRadius, Value::Number(number)) => number
                .as_f64()
                .and_then(|v| (v.is_finite() && (0.0..=2048.0).contains(&v)).then_some(v as i32))
                .map(|v| TokenValue::CornerRadius(CornerRadius::uniform(v))),
            (TokenKind::Thickness, Value::String(text)) => {
                super::tokens::Thickness::parse(text).map(TokenValue::Thickness)
            }
            (TokenKind::Color, Value::String(text)) => Rgba::from_hex(text).map(TokenValue::Color),
            (TokenKind::Brush, Value::Object(_)) => parse_brush(value),
            (TokenKind::Brush, Value::String(text)) => Rgba::from_hex(text)
                .map(TokenValue::Solid)
                .or_else(|| parse_brush(value)),
            _ => None,
        };
        if let Some(token) = token {
            // Canonical spelling wins; non-canonical variants only fill gaps.
            let canonical = super::tokens::canonical_editor_key(key).unwrap_or(key);
            match out.entry(canonical.to_owned()) {
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if key == canonical {
                        entry.insert(token);
                    }
                }
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(token);
                }
            }
        }
    }
    out
}

fn style_from_settings(
    settings: &DockSettings,
    kind: SurfaceKind,
    overrides: &BTreeMap<SurfaceKind, f64>,
) -> SurfaceStyle {
    let background = |name: &str, typed: SurfaceBackground| -> SurfaceBackground {
        match settings.extra.get(name).and_then(|v| v.as_str()) {
            Some("Solid") => SurfaceBackground::Solid,
            Some("None") => SurfaceBackground::None,
            Some("Glass") => SurfaceBackground::Glass,
            Some("TrueBlack") => SurfaceBackground::TrueBlack,
            _ => typed,
        }
    };
    // Typed fields are the single authority. An `extra` copy is only read when
    // the typed value is unusable (non-finite), which the load path migrates
    // away; the per-surface fallback (legacy global) comes last.
    let number = |name: &str, typed: f64, fallback: f64| -> f64 {
        if typed.is_finite() {
            typed
        } else {
            settings
                .extra
                .get(name)
                .and_then(|v| v.as_f64())
                .filter(|value| value.is_finite())
                .unwrap_or(fallback)
        }
    };
    // Legacy global opacity stays as the fallback for surfaces without their own
    // value; explicit per-surface overrides (set_opacity) win over everything.
    // The settings load path migrates the legacy key into per-surface values
    // and drops it, so the extra read only serves programmatic callers; the
    // default matches the retired typed field's default (0.9).
    let global = settings
        .extra
        .get("SurfaceOpacity")
        .and_then(|value| value.as_f64())
        .unwrap_or(0.9);
    let color = |typed: Option<&str>, name: &str| -> Option<Rgba> {
        typed.and_then(Rgba::from_hex).or_else(|| {
            settings
                .extra
                .get(name)
                .and_then(|v| v.as_str())
                .and_then(Rgba::from_hex)
        })
    };
    let mut style = match kind {
        SurfaceKind::Dock => SurfaceStyle::new(
            settings.dock_background,
            settings.dock_opacity,
            settings.dock_border_thickness,
            color(settings.dock_border_color.as_deref(), "DockBorderColor"),
        ),
        SurfaceKind::Menu => SurfaceStyle::new(
            background("MenuBackground", settings.menu_background),
            number("MenuOpacity", settings.menu_opacity, global),
            number("MenuBorderThickness", settings.menu_border_thickness, 1.0),
            color(settings.menu_border_color.as_deref(), "MenuBorderColor"),
        ),
        SurfaceKind::Widget => SurfaceStyle::new(
            background("WidgetBackground", settings.widget_background),
            number("WidgetOpacity", settings.widget_opacity, global),
            number(
                "WidgetBorderThickness",
                settings.widget_border_thickness,
                1.0,
            ),
            color(settings.widget_border_color.as_deref(), "WidgetBorderColor"),
        ),
        SurfaceKind::Settings => SurfaceStyle::new(
            background("SettingsBackground", settings.settings_background),
            number(
                "SettingsOpacity",
                settings.settings_opacity,
                global.clamp(0.6, 1.0),
            ),
            number(
                "SettingsBorderThickness",
                settings.settings_border_thickness,
                1.0,
            ),
            color(
                settings.settings_border_color.as_deref(),
                "SettingsBorderColor",
            ),
        ),
    };
    if let Some(opacity) = overrides.get(&kind) {
        style.opacity = *opacity;
    }
    style
}

impl ThemeSnapshot {
    #[cfg(test)]
    fn build_with_style(&self, kind: SurfaceKind, style: SurfaceStyle) -> SurfaceMaterials {
        let mut clone = ThemeSnapshot {
            current: self.current,
            effective: self.effective,
            initialized: self.initialized,
            styles: self.styles.clone(),
            base: self.base.clone(),
            windows: self.windows.clone(),
            pack: self.pack.clone(),
            overrides: self.overrides.clone(),
            generated: self.generated.clone(),
            generation: self.generation,
            legacy_opacity: self.legacy_opacity,
            settings_opacity: self.settings_opacity,
            opacity_overrides: self.opacity_overrides.clone(),
            radii: self.radii.clone(),
        };
        clone.styles.insert(kind, style);
        let tokens = Arc::new(clone.editor_tokens());
        clone.radii = RadiusManager::from_tokens(&tokens);
        let radii = Arc::new(clone.radii.rebuild());
        clone.build(kind, &tokens, &radii)
    }
}

/// One process-wide lock for every test that touches shared theme state: the global
/// `ThemeManager`, bundled theme resources, and the sidecar/registry tests that
/// install or read those resources. Tests must take [`theme_test_guard`] before
/// mutating or observing any of it.
#[cfg(any(test, feature = "testing"))]
static TEST_LOCK: Mutex<()> = Mutex::new(());

/// Serializes tests that share the live palette, bundled theme files or sidecar state.
/// Poisoning is recovered from: a failing test must not deadlock every later test.
#[cfg(any(test, feature = "testing"))]
pub fn theme_test_guard() -> std::sync::MutexGuard<'static, ()> {
    TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests;
