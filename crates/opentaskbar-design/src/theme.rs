//! reference parity for `Services/Settings/ThemeManager.cs`.
//!
//! Owns four independently styled surfaces (dock / menu / widget / settings). Override layers
//! are applied in order **base palette < Windows accent < theme pack < editor overrides**, so an
//! explicitly selected pack wins for the keys it defines and a manual editor value wins over the
//! pack. Alias groups (several token keys naming one role) resolve **layer first, alias second**:
//! every key of a higher layer is considered before any key of a lower layer. Rebuilding a
//! surface emits `ThemeChanged`.
// Best-effort filesystem/registration cleanup; failures are intentionally ignored.
#![allow(clippy::let_underscore_must_use, clippy::let_underscore_untyped)]
// Legacy paths assume invariants established by the caller; migration tracked separately.
#![allow(clippy::unwrap_used)]
#![allow(clippy::map_unwrap_or, clippy::redundant_closure_for_method_calls)]

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender};

use opentaskbar_core::settings::{AppTheme, DockSettings, SurfaceBackground};
use serde_json::Value;

use super::palette;
use super::radius::RadiusManager;
use super::tokens::{
    CornerRadius, Gradient, Rgba, TokenKind, TokenMap, TokenValue, editor_token_kind,
};
use super::widget_pack::parse_brush;
use super::windows_palette;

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
    pub stroke: TokenValue,
    pub sheen: TokenValue,
    pub border_material: TokenValue,
    pub border_thickness: f64,
    pub shadow_opacity: f64,
    pub sidebar: Option<TokenValue>,
    pub content: Option<TokenValue>,
    pub hover: TokenValue,
    pub pressed: TokenValue,
    /// Snapshot of every registered editor token after all layers are applied.
    pub tokens: TokenMap,
    /// Concentric radii derived from the live dock radius and pack references.
    pub radii: BTreeMap<String, CornerRadius>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeChangedEvent {
    pub theme: AppTheme,
    pub effective: AppTheme,
    /// `None` means a full rebuild (palette / overrides / apply).
    pub surface: Option<SurfaceKind>,
    pub generation: u64,
}

struct ThemeState {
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
    generated: BTreeMap<SurfaceKind, SurfaceMaterials>,
    generation: u64,
    legacy_opacity: f64,
    settings_opacity: f64,
    /// Explicit per-surface opacity values. These win over the legacy global
    /// `surface_opacity` fallback on every `apply`, so live previews survive a reload.
    opacity_overrides: BTreeMap<SurfaceKind, f64>,
    /// Radius hierarchy derived from the resolved `DockRadius` token + pack references.
    radii: RadiusManager,
}

impl Default for ThemeState {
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
        state.refresh_radii();
        state.rebuild_all();
        state
    }
}

impl ThemeState {
    fn layers(&self) -> [&TokenMap; 4] {
        [&self.base, &self.windows, &self.pack, &self.overrides]
    }

    fn resolve(&self, key: &str) -> Option<&TokenValue> {
        self.layers()
            .into_iter()
            .rev()
            .find_map(|layer| layer.get(key))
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
    /// priority). Layer precedence wins over alias order: all keys of a
    /// higher layer are considered before any key of a lower layer, so a
    /// manual override of the second alias beats a pack value of the first.
    /// A suppressed dock-chrome key falls through to the next alias; a group
    /// whose every candidate is suppressed resolves as transparent.
    fn resolve_alias_in(&self, layers: &[&TokenMap], keys: &[&str]) -> Option<TokenValue> {
        let mut suppressed = false;
        for layer in layers.iter().rev() {
            for key in keys {
                let Some(value) = layer.get(*key) else {
                    continue;
                };
                // `DockBackgroundMode = None` removes dock chrome whichever
                // layer authored the border/highlight; see `dock_chrome_suppressed`.
                if self.dock_chrome_suppressed(key) {
                    suppressed = true;
                    continue;
                }
                return Some(value.clone());
            }
        }
        suppressed.then(transparent)
    }

    /// Like [`Self::resolve_alias_in`] but an explicitly transparent candidate is
    /// treated as unset and the next alias is considered. Used by ink/accent/border
    /// roles, where alpha 0 cannot render; a fully suppressed group still resolves
    /// transparent so `DockBackgroundMode = None` never reverts to a stock colour.
    fn resolve_alias_visible_in(&self, layers: &[&TokenMap], keys: &[&str]) -> Option<TokenValue> {
        let mut suppressed = false;
        for layer in layers.iter().rev() {
            for key in keys {
                let Some(value) = layer.get(*key) else {
                    continue;
                };
                if self.dock_chrome_suppressed(key) {
                    suppressed = true;
                    continue;
                }
                if token_rgba(value).is_some_and(|color| color.a == 0) {
                    continue;
                }
                return Some(value.clone());
            }
        }
        suppressed.then(transparent)
    }

    /// Dock chrome keys that `DockBackgroundMode = None` removes.
    const DOCK_CHROME_KEYS: [&'static str; 2] = ["DockBorderMaterial", "DockHighlight"];

    /// Whether `key` is dock chrome hidden by the effective `DockBackgroundMode`.
    ///
    /// The policy is applied while resolving instead of mutating the pack map,
    /// so a manual `DockBackgroundMode` override follows exactly the same rule
    /// as a pack value and switching the mode back restores the authored brush.
    fn dock_chrome_suppressed(&self, key: &str) -> bool {
        Self::DOCK_CHROME_KEYS.contains(&key)
            && matches!(
                self.resolve("DockBackgroundMode"),
                Some(TokenValue::Mode(mode)) if mode.as_str() == "None"
            )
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

    /// Border for one surface role over the full layer stack.
    fn role_border(&self, role: SurfaceRole) -> TokenValue {
        let keys = role.border_keys();
        self.resolve_alias_in(&self.layers(), keys)
            .unwrap_or_else(|| self.brush(keys[0]))
    }

    /// Every reference editor token, resolved through the real layer stack. This is the
    /// snapshot handed to GPUI/DComp consumers via `ThemeManager::materials`.
    /// Uses [`Self::brush`] so `DockBackgroundMode = None` is reflected here too.
    fn editor_tokens(&self) -> TokenMap {
        super::tokens::EDITOR_TOKENS
            .iter()
            .map(|token| (token.key.to_owned(), self.brush(token.key)))
            .collect()
    }

    fn refresh_radii(&mut self) {
        self.radii = RadiusManager::from_tokens(&self.editor_tokens());
    }

    /// Replaces the theme-pack layer (used by `apply_pack_tokens_to_palette`).
    ///
    /// `DockBackgroundMode = None` is not written back into this layer: the
    /// suppression is applied during resolution so the authored brushes stay
    /// intact and every layer (pack or manual) follows the same policy.
    fn set_pack(&mut self, values: TokenMap) {
        self.pack = values;
        self.refresh_radii();
        self.generation = self.generation.wrapping_add(1);
        self.rebuild_all();
    }

    fn rebuild_all(&mut self) {
        for kind in SurfaceKind::ALL {
            let materials = self.build(kind);
            self.store(kind, materials);
        }
    }

    fn rebuild(&mut self, kind: SurfaceKind) {
        let materials = self.build(kind);
        self.store(kind, materials);
    }

    fn store(&mut self, kind: SurfaceKind, m: SurfaceMaterials) {
        self.generated.insert(kind, m);
    }

    fn style(&self, kind: SurfaceKind) -> SurfaceStyle {
        *self.styles.get(&kind).unwrap_or(&SurfaceStyle::default())
    }

    fn build(&self, kind: SurfaceKind) -> SurfaceMaterials {
        let style = self.style(kind);
        // Glass/Solid/None is derived from the effective per-surface opacity so the
        // material layer and the backdrop engine always agree on the same choice.
        let background = background_for_opacity(style.background, style.opacity);
        // Each surface resolves its own fill/stroke ladder: the widget
        // material is the widget card, never the menu material.
        let fill_source = match kind {
            SurfaceKind::Dock => self.material_source("DockMaterial"),
            SurfaceKind::Menu => self.role_material(SurfaceRole::Menu),
            SurfaceKind::Widget => self.role_material(SurfaceRole::Widget),
            SurfaceKind::Settings => self.material_source("SettingsBackground"),
        };
        let stroke_source = match kind {
            SurfaceKind::Dock => self.brush("DockBorderMaterial"),
            SurfaceKind::Menu => self.role_border(SurfaceRole::Menu),
            SurfaceKind::Widget => self.role_border(SurfaceRole::Widget),
            SurfaceKind::Settings => self.brush("MenuStroke"),
        };
        let sheen_source = self.brush("DockHighlight");
        let fill = apply_fill(fill_source, style);
        let stroke = apply_stroke(stroke_source, style);
        let sheen = apply_stroke(sheen_source, style);
        let thickness = if style.border_thickness.is_finite() {
            style.border_thickness.clamp(0.0, 12.0)
        } else {
            1.0
        };
        let border_material = if matches!(
            background,
            SurfaceBackground::None | SurfaceBackground::TrueBlack
        ) {
            transparent()
        } else if let Some(color) = style.border_color {
            TokenValue::Solid(color)
        } else {
            stroke.clone()
        };

        let mut sidebar = None;
        let mut content = None;
        if kind == SurfaceKind::Settings {
            let source = self.brush("SettingsSidebarOverlay");
            sidebar = Some(match background {
                SurfaceBackground::None | SurfaceBackground::TrueBlack => transparent(),
                SurfaceBackground::Solid => source.with_alpha(scaled_alpha(style.opacity)),
                SurfaceBackground::Glass | SurfaceBackground::Unknown => {
                    source.with_alpha(scaled_alpha(style.opacity))
                }
            });
            content = Some(match background {
                SurfaceBackground::Solid => self
                    .brush("SettingsBackground")
                    .with_alpha(scaled_alpha(style.opacity)),
                // TrueBlack must never pick up the themed (accent-tinted) content brush.
                SurfaceBackground::TrueBlack => {
                    TokenValue::Solid(Rgba::new(0, 0, 0, scaled_alpha(style.opacity)))
                }
                // SettingsFrame already paints behind the window: avoid double stacking.
                _ => transparent(),
            });
        }

        // Interaction aliases follow the same layer-first rule: a
        // manual `SurfaceHover`/`SurfacePressed` override must not be skipped
        // just because a pack defines the more specific key.
        let authored_hover = self.resolve_alias_in(
            &[&self.pack, &self.overrides],
            &["WidgetCardHover", "SurfaceHover"],
        );
        let hover_source = authored_hover
            .clone()
            .or_else(|| self.resolve_alias_in(&[&self.windows], &["WidgetCardHover"]))
            .unwrap_or_else(|| self.brush("WidgetCardHover"));
        let pressed_source = self
            .resolve_alias_in(
                &[&self.pack, &self.overrides],
                &["WidgetCardPressed", "SurfacePressed"],
            )
            // No authored pressed brush: derive it from the authored hover so a
            // hover-only theme keeps a visible press state.
            .or_else(|| authored_hover.map(|hover| hover.scaled_alpha(1.5)))
            .or_else(|| self.resolve_alias_in(&[&self.windows], &["WidgetCardPressed"]))
            .unwrap_or_else(|| self.brush("WidgetCardPressed"));
        let scale = if matches!(
            background,
            SurfaceBackground::None | SurfaceBackground::TrueBlack
        ) {
            1.0
        } else {
            style.opacity
        };

        SurfaceMaterials {
            fill,
            stroke,
            sheen,
            border_material,
            border_thickness: thickness,
            shadow_opacity: if matches!(
                background,
                SurfaceBackground::None | SurfaceBackground::TrueBlack
            ) {
                0.0
            } else {
                0.45
            },
            sidebar,
            content,
            hover: hover_source.scaled_alpha(scale),
            pressed: pressed_source.scaled_alpha(scale),
            tokens: self.editor_tokens(),
            radii: self.radii.rebuild(),
        }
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
/// policy for which consumers render a full gradient.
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
    default_palette(is_dark).get(key) == Some(value)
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

fn apply_stroke(source: TokenValue, style: SurfaceStyle) -> TokenValue {
    if matches!(
        style.background,
        SurfaceBackground::None | SurfaceBackground::TrueBlack
    ) {
        transparent()
    } else {
        source
    }
}

fn default_palette(dark: bool) -> TokenMap {
    let p = palette(dark);
    let mut map = TokenMap::new();
    let put = |map: &mut TokenMap, key: &str, color: Rgba| {
        map.insert(key.to_owned(), TokenValue::Solid(color));
    };
    put(
        &mut map,
        "AccentBrush",
        Rgba::from_rgb(p.accent.0, p.accent.1, p.accent.2),
    );
    put(
        &mut map,
        "AccentText",
        Rgba::from_rgb(p.text_primary.0, p.text_primary.1, p.text_primary.2),
    );
    put(
        &mut map,
        "TextPrimary",
        Rgba::from_rgb(p.text_primary.0, p.text_primary.1, p.text_primary.2),
    );
    put(
        &mut map,
        "TextSecondary",
        Rgba::from_rgb(p.text_secondary.0, p.text_secondary.1, p.text_secondary.2),
    );
    put(
        &mut map,
        "StrokeFocus",
        Rgba::from_rgb(p.accent.0, p.accent.1, p.accent.2),
    );
    put(
        &mut map,
        "MenuStroke",
        Rgba::from_rgb(p.border_rgb.0, p.border_rgb.1, p.border_rgb.2),
    );
    put(
        &mut map,
        "DockBorderMaterial",
        Rgba::from_rgb(p.border_rgb.0, p.border_rgb.1, p.border_rgb.2),
    );
    put(
        &mut map,
        "DockHighlight",
        Rgba::from_rgb(p.specular_top.0, p.specular_top.1, p.specular_top.2),
    );
    put(
        &mut map,
        "SettingsBackground",
        Rgba::from_rgb(p.canvas.0, p.canvas.1, p.canvas.2),
    );
    put(
        &mut map,
        "SettingsSidebarOverlay",
        Rgba::from_rgb(p.sidebar.0, p.sidebar.1, p.sidebar.2),
    );
    put(
        &mut map,
        "WidgetCardHover",
        Rgba::from_rgb(p.hover.0, p.hover.1, p.hover.2).with_alpha(if dark { 0x22 } else { 0x18 }),
    );
    put(
        &mut map,
        "WidgetCardPressed",
        Rgba::from_rgb(p.hover.0, p.hover.1, p.hover.2).with_alpha(if dark { 0x38 } else { 0x2A }),
    );
    put(&mut map, "SurfaceHover", transparent_color());
    let dock = Rgba::from_rgb(p.dock_pill.0, p.dock_pill.1, p.dock_pill.2);
    map.insert(
        "DockMaterial".to_owned(),
        TokenValue::Gradient(Gradient::vertical(
            dock,
            Rgba::from_rgb(p.canvas.0, p.canvas.1, p.canvas.2),
        )),
    );
    map.insert(
        "MenuMaterial".to_owned(),
        TokenValue::Gradient(Gradient::vertical(
            Rgba::from_rgb(p.surface.0, p.surface.1, p.surface.2),
            Rgba::from_rgb(p.elevated.0, p.elevated.1, p.elevated.2),
        )),
    );
    add_reference_editor_defaults(&mut map, dark);
    map
}

/// Seeds every reference editor token from `Design/Palettes/{Dark,Light}.xaml` and
/// `Design/Theme.xaml` so `ThemeManager::resolve()` always has a typed value,
/// even before a pack or the theme editor overrides it.
fn add_reference_editor_defaults(map: &mut TokenMap, dark: bool) {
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
    radius(map, "DockRadius", 20);
    radius(map, "DockInnerRadius", 19);
    radius(map, "ControlRadius", 12);
    radius(map, "PopupRadius", 12);
    radius(map, "WidgetRadius", 12);
    radius(map, "DockWidgetRadius", 12);
    radius(map, "DockWidgetActionRadius", 5);
    radius(map, "WidgetFieldRadius", 7);
    radius(map, "WidgetQuickActionRadius", 18);

    solid(map, "WidgetCard", "#00000000");
    solid(map, "WidgetCardStroke", "#00000000");
    solid(map, "WidgetAccent", color("#FF2DD4BF", "#FF0D9488"));
    solid(map, "DockWidgetSurface", color("#38252B34", "#AFFFFFFF"));
    solid(map, "MenuDivider", color("#FF323A48", "#FFE8E8E8"));
    solid(map, "SurfacePopup", color("#F7252B37", "#F7FFFFFF"));
    solid(map, "SettingsControl", color("#FF252B37", "#FFFFFFFF"));
    solid(map, "SettingsControlHover", color("#14FFFFFF", "#0D000000"));
    solid(map, "WidgetWarning", color("#FFFBBF24", "#FFD97706"));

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
    add_editor_remainder_defaults(map, dark);
}

/// Defaults for the advanced keys exposed in the reference editor's "Advanced" tab.
fn add_editor_remainder_defaults(map: &mut TokenMap, dark: bool) {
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
    solid(map, "WidgetBlue", color("#FFA2C0FF", "#FF1D66D7"));
    solid(map, "WidgetIsland", color("#08FFFFFF", "#0A000000"));
    solid(map, "WidgetIslandStroke", color("#10FFFFFF", "#12000000"));
    solid(map, "WidgetSelectedFill", color("#335B92FF", "#262474E9"));
    solid(
        map,
        "WidgetSelectedForeground",
        color("#FFA2C0FF", "#FF1D66D7"),
    );
    solid(map, "WidgetSelectedStroke", color("#7891B8FF", "#702C74E9"));
    map.entry("DockSheenRadius".into())
        .or_insert(TokenValue::CornerRadius(CornerRadius {
            top_left: 19,
            top_right: 19,
            bottom_right: 0,
            bottom_left: 0,
        }));
}

fn transparent_color() -> Rgba {
    Rgba::new(255, 255, 255, 0)
}

fn lock() -> std::sync::MutexGuard<'static, ThemeState> {
    static STATE: std::sync::LazyLock<Mutex<ThemeState>> =
        std::sync::LazyLock::new(|| Mutex::new(ThemeState::default()));
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn subscribers() -> &'static Mutex<Vec<Sender<ThemeChangedEvent>>> {
    static SUBSCRIBERS: Mutex<Vec<Sender<ThemeChangedEvent>>> = Mutex::new(Vec::new());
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
    subs.retain(|tx| tx.send(event.clone()).is_ok());
}

/// Theme manager with four independent surface styles and layered overrides.
pub struct ThemeManager;

impl ThemeManager {
    /// Subscribes to rebuilt-theme notifications; dropped receivers are pruned automatically.
    pub fn subscribe() -> Receiver<ThemeChangedEvent> {
        let (tx, rx) = mpsc::channel();
        subscribers()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(tx);
        rx
    }

    pub fn effective_theme() -> AppTheme {
        lock().effective
    }

    pub fn generation() -> u64 {
        lock().generation
    }

    /// Applies a theme and (optionally) all four surface styles from settings.
    /// `SystemUsesLightTheme` is authoritative when `theme == System`.
    pub fn apply(theme: AppTheme, settings: Option<&DockSettings>) {
        {
            let mut state = lock();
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
            state.refresh_radii();
            state.rebuild_all();
        }
        Self::notify_all();
    }

    /// Applies Windows-derived tokens. Theme pack overrides still win.
    pub fn set_windows_palette(palette: &windows_palette::WindowsPalette) {
        {
            let mut state = lock();
            state.windows = palette.tokens().clone();
            state.generation = state.generation.wrapping_add(1);
            state.rebuild_all();
        }
        Self::notify_all();
    }

    pub fn get_surface(kind: SurfaceKind) -> SurfaceStyle {
        lock().style(kind)
    }

    /// Effective opacity of a single surface (cross-module API).
    pub fn opacity(kind: SurfaceKind) -> f64 {
        lock().style(kind).opacity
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
        let style = lock().style(kind);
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
        lock().resolve(key).cloned()
    }

    /// Layered alias lookup: editor overrides > theme pack > Windows > base,
    /// then alias order inside one layer.
    pub fn resolve_alias(keys: &[&str]) -> Option<TokenValue> {
        let state = lock();
        let layers = state.layers();
        state.resolve_alias_in(&layers, keys)
    }

    /// Like [`Self::resolve_alias`] but skips explicitly transparent candidates
    /// so a transparent winner cannot block a later alias.
    pub fn resolve_alias_visible(keys: &[&str]) -> Option<TokenValue> {
        let state = lock();
        let layers = state.layers();
        state.resolve_alias_visible_in(&layers, keys)
    }

    /// Materials produced for a surface by the latest rebuild.
    pub fn materials(kind: SurfaceKind) -> SurfaceMaterials {
        lock().generated.get(&kind).cloned().unwrap_or_default()
    }

    /// Concentric radius value for a reference radius key (`DockRadius`, `PopupRadius`, …).
    pub fn radius(key: &str) -> Option<i32> {
        lock().radii.value(key)
    }

    /// Full radius hierarchy including the top-corner-only `DockSheenRadius`.
    pub fn radii() -> BTreeMap<String, CornerRadius> {
        lock().radii.rebuild()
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
        state.overrides = values;
        state.refresh_radii();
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
        state.set_pack(tokens.clone());
    }
    ThemeManager::notify_all();
}

/// Returns `true` whenever `ThemeManager` currently has non-empty theme-pack
/// tokens or manual editor token overrides loaded.
pub fn has_active_theme_customization() -> bool {
    let state = lock();
    !state.pack.is_empty() || !state.overrides.is_empty()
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
pub fn theme_surface_tint_rgba(
    surface_token: &str,
    rim_token: &str,
) -> (Option<Rgba>, Option<Rgba>) {
    let rgba_of = |state: &ThemeState, key: &str| -> Option<Rgba> {
        if state.dock_chrome_suppressed(key) {
            return None;
        }
        token_rgba(state.authored(key)?)
    };
    let state = lock();
    if state.pack.is_empty() && state.overrides.is_empty() {
        return (None, None);
    }
    let surface = rgba_of(&state, surface_token);
    let rim = rgba_of(&state, rim_token);
    drop(state);
    (surface, rim)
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
pub fn theme_surface_tint(
    surface_token: &str,
    rim_token: &str,
) -> (Option<crate::Rgb>, Option<crate::Rgb>) {
    let rgb_of = |state: &ThemeState, key: &str| -> Option<crate::Rgb> {
        // Dock chrome suppressed by `DockBackgroundMode = None` means "no
        // tint", not "fall back to a stock colour".
        if state.dock_chrome_suppressed(key) {
            return None;
        }
        let rgba = token_rgba(state.authored(key)?)?;
        (rgba.a > 0).then_some((rgba.r, rgba.g, rgba.b))
    };
    let state = lock();
    if state.pack.is_empty() && state.overrides.is_empty() {
        return (None, None);
    }
    let surface_rgb = rgb_of(&state, surface_token);
    let rim_rgb = if state.authored(rim_token).is_some() {
        // An authored rim (even a transparent one) is authoritative.
        rgb_of(&state, rim_token)
    } else if surface_rgb.is_some() {
        Some(rgb_of(&state, RIM_FALLBACK_TOKEN).unwrap_or_else(|| {
            let is_dark = matches!(state.effective, AppTheme::Dark);
            palette(is_dark).border_rgb
        }))
    } else {
        None
    };
    drop(state);
    (surface_rgb, rim_rgb)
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
    let state = lock();
    state.resolve_alias_in(&[&state.pack, &state.overrides], keys)
}

/// Like [`resolve_custom_token_alias`] but skips explicitly transparent
/// candidates, for roles that cannot render alpha 0. A fully suppressed dock
/// chrome group still resolves transparent.
pub fn resolve_custom_token_alias_visible(keys: &[&str]) -> Option<TokenValue> {
    let state = lock();
    state.resolve_alias_visible_in(&[&state.pack, &state.overrides], keys)
}

/// Custom-layer fill for one surface role.
pub fn resolve_custom_surface(role: SurfaceRole) -> Option<TokenValue> {
    resolve_custom_token_alias(role.surface_keys())
}

/// Resolves a token strictly from the `windows` palette layer.
pub(crate) fn resolve_windows_token(key: &str) -> Option<TokenValue> {
    let state = lock();
    state.windows.get(key).cloned()
}

/// Authoritatively synchronizes `ThemeManager`, the Windows accent palette
/// layer, the active theme pack's widget tokens, and saved manual token
/// overrides from `settings`.
pub fn sync_from_settings(settings: &DockSettings) {
    ThemeManager::apply(settings.theme, Some(settings));
    let effective = ThemeManager::effective_theme();
    ThemeManager::set_windows_palette(&windows_palette::read_for(effective == AppTheme::Dark));
    let id = settings.theme_pack.trim();
    if !id.is_empty() && crate::theme_packs::is_safe_id(id) {
        let dir = opentaskbar_core::paths::theme_root().join(id);
        if !dir.is_dir() && crate::theme_packs::is_built_in_theme(id) {
            let _ = crate::theme_packs::install_bundled();
        }
        if let Ok(pack) = crate::theme_packs::ThemePack::load(&dir) {
            let pack_tokens = crate::theme_packs::widgets_override(&pack, effective);
            apply_pack_tokens_to_palette(pack_tokens);
        } else {
            apply_pack_tokens_to_palette(TokenMap::new());
        }
    } else {
        apply_pack_tokens_to_palette(TokenMap::new());
    }

    let overrides = settings
        .extra
        .get("ThemeTokens")
        .and_then(Value::as_object)
        .map(token_overrides_from_json)
        .unwrap_or_default();
    apply_token_overrides(overrides);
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
            out.insert(key.clone(), token);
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

impl ThemeState {
    #[cfg(test)]
    fn build_with_style(&self, kind: SurfaceKind, style: SurfaceStyle) -> SurfaceMaterials {
        let mut clone = ThemeState {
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
        clone.build(kind)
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
