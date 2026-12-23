# OpenTaskbar Design System

The shared design contract for OpenTaskbar's GPUI surfaces (Settings, Theme Studio,
context menus, window preview, group editor, tray management, Island shell, HUD and
profile/confirmation modals) and for the native DirectComposition surfaces they
mirror.

This document records the system that already exists in code; it is not a proposal
for a new visual language. When this document and the code disagree, the code is the
bug unless the change is deliberate and recorded here.

## 1. Principles

- **OpenTaskbar's own language, not a platform copy.** Native Windows ergonomics,
  restrained neutral surfaces, one accent, crisp hairlines and compact controls.
- **Content first.** No decorative icon boxes, nested cards, repeated section
  headers, ornamental badges or gradients that carry no meaning.
- **One primary action per surface.** Secondary actions stay secondary or move to
  a contextual menu. A destructive action is never styled like a primary one.
- **State is explicit.** Enabled, hovered, pressed, focused, selected, disabled and
  loading are distinct; disabled also removes hover, focus and click handling.
- **Theme tokens, never literals.** Every colour comes from `UiTheme`, the active
  palette or a resolved theme token so packs and the editor can retint a surface.
  Known exceptions are data/identity colours (weather art, graph series) and
  recorded debt; they are not a licence for new literals.
- **Nothing is designed at one DPI or one locale.** All metrics are logical DIPs;
  layouts must survive 100-200% scaling, long translations and CJK text.

Anti-patterns (rejected in review): gradient text, glass on glass, a card inside a
card, a header repeated in every card, an icon in a rounded tinted square unless it
is a real navigational affordance, a badge that repeats its own title, and colour
used as decoration instead of meaning.

## 2. Sources of truth

| Concern | Code |
| --- | --- |
| Primitive palette (`Palette`, `DARK`/`LIGHT`) | `crates/opentaskbar-design/src/lib.rs` |
| Typed token values, semantic type/motion/interaction scales, shared easing (`ease_in_out`, `ease_in_out_f32`, `cubic_ease_out`) | `crates/opentaskbar-design/src/tokens.rs` |
| Core closed-form spring motion engine (`MotionChannel`, `MotionPreset`, `Curve`) | `crates/opentaskbar-ui/src/motion.rs` |
| Shared FPS / refresh-rate capping (`target_fps_for_hz`, consumed by Dock and Dynamic Island) | `crates/opentaskbar-app/src/dock/metrics.rs` |
| Dynamic Island single view mode (`IslandViewMode`, `derive_view_mode`) | `crates/opentaskbar-app/src/dock/dynamic_island/model.rs` |
| Dynamic Island UIA/MSAA bridge (pooled child `BUTTON`s driven by `view_mode()`, plus bounded native edit and trackbar controls) | `crates/opentaskbar-app/src/dock/dynamic_island/accessible.rs` |
| Localization catalogs (25 build-time compiled OTL4 catalogs in `catalogs.bin`, typed `Key` enum) | `crates/opentaskbar-core/src/i18n.rs` |
| Windows accent/neutral palette layer | `crates/opentaskbar-design/src/windows_palette.rs` |
| Theme layers, snapshot, surface roles, transition engine | `crates/opentaskbar-design/src/theme.rs` |
| Theme pack discovery, install, import/export | `crates/opentaskbar-design/src/theme_packs.rs` |
| Dock radius derivation and reference radii | `crates/opentaskbar-design/src/radius.rs` |
| Dock corner-style policy (`Capsule`/`Squircle`/`Subtle`/`Theme`) | `crates/opentaskbar-design/src/shell_style.rs` |
| Widget pack token conversion | `crates/opentaskbar-design/src/widget_pack.rs` |
| Font family, user font scale, DPI-aware text sizes | `crates/opentaskbar-design/src/fonts.rs` |
| Icon family and glyph catalog | `crates/opentaskbar-design/src/icons.rs` |
| Clear Crystal material engine | `crates/opentaskbar-design/src/spatial_glass.rs` |
| Settings theme roles (`UiTheme`) | `crates/opentaskbar-settings/src/components.rs` |
| Settings spacing/control metrics | `crates/opentaskbar-settings/src/components.rs` |
| PlainUI bridge | `crates/opentaskbar-settings/src/plainui_theme.rs` |
| Window chrome, layout breakpoints | `crates/opentaskbar-settings/src/model/helpers.rs` |
| Dock size profiles | `crates/opentaskbar-core/src/settings/model.rs` and `crates/opentaskbar-ui/src/layout.rs` |
| Group editor palette | `crates/opentaskbar-settings/src/group_editor/layout.rs` |
| Theme packs | `resources/themes/*` (all colour/radius tokens live in `widgets/pack.json`; `theme.json` is metadata) |
| Brush model | `crates/opentaskbar-design/src/brush.rs` |
| Dock render snapshot (initial setup and live rebuild) | `crates/opentaskbar-app/src/dock/visual.rs` |

### 2.1 Token layers and ownership

The architecture is layered by responsibility, not by a second runtime store:

| Layer | Owner | Examples | Rule |
| --- | --- | --- | --- |
| Primitive | `opentaskbar-design` | `Rgba`, `CornerRadius`, `Thickness`, `Palette`, `DARK`/`LIGHT` | Raw values only; no surface or component meaning. |
| Semantic | `opentaskbar-design` | `TypeRole`, `MotionTokens`, `InteractionTokens`, `ModalScrim`, `SurfaceRole`, `BrushSupport` | Named meaning shared by every renderer. |
| Component | `opentaskbar-design` + component crate | `EDITOR_TOKENS`, `RadiusManager`, Settings control metrics, PlainUI bridge | One owner per component family; renderers adapt, they do not redefine. |
| Surface-specific | Renderer crate | DComp/D2D geometry, GPUI layout, native AppBar metrics | Low-level capability and geometry stay with the renderer. |

Shared metrics used by more than one renderer (for example `SMALL_DOCK_SHELF_DIPS`,
`small_dock_factor` and `widget_fit_scale`) live in `opentaskbar-design` and are
re-exported by the renderers instead of being copied into each crate.

Resolution has exactly one authority: `ThemeManager`/`ThemeSnapshot` in
`opentaskbar-design`, with the layer order `base < Windows < pack < overrides`.
The Settings `UiTheme` and the PlainUI bridge are projections of that snapshot,
not independent token stores.

## 3. Typography

Type is described by semantic role, never by a bare pixel size. The roles and their
base metrics (DIP at the 13 px reference scale) live in `TypeRole::spec()`:

| Role | Size | Line | Weight | Use |
| --- | --- | --- | --- | --- |
| `Display` | 30 | 40 | 600 | PlainUI's largest heading tier |
| `PageTitle` | 24 | 32 | 600 | Page heading |
| `SectionTitle` | 18 | 26 | 600 | Major section heading |
| `Subheading` | 16 | 24 | 600 | PlainUI's supporting heading tier |
| `Body` | 14 | 20 | 400 | Long-form body text |
| `Control` | 13 | 18 | 500 | Buttons, dropdown triggers, segmented items, slider readouts |
| `ControlNumeric` | 11.5 | 16 | 600 | Compact Settings stepper values |
| `Compact` | 12 | 16 | 500 | Dense labels, chips |
| `Caption` | 12 | 16 | 400 | Secondary captions, footer hints |
| `Metadata` | 11 | 16 | 400 | Descriptions, values, timestamps |
| `ChipPrimary` | 13 | 18 | 600 | Dock chip title |
| `ChipSecondary` | 11 | 16 | 400 | Dock chip subtitle |
| `ChipNumeric` | 14 | 18 | 600 | Dock chip numeric readout |
| `SectionHeader` | 13 | 18 | 600 | Settings section header above a card |
| `RowTitle` | 13 | 18 | 600 | One setting row title |
| `StatusText` | 12 | 16 | 500 | Banners, footers, badges |

Rules:

- Read sizes through `fonts::scaled_role_size(role)`; the user font scale
  (9-24 px, stored in `fonts::font_size()`) multiplies every role.
- Line height comes from the same role so scaled text never clips.
- Use `gpui_role_weight` or `dwrite_role_weight` for role weights. Numeric roles
  request tabular figures through the renderer's OpenType support. Fonts without
  that feature retain their normal figures. Normal text uses default tracking.
- UI text uses the selected family and the existing script fallback chain.
  Monospace text uses the surface's existing monospace family and font fallback.
  Icon glyphs use the separate icon catalog and fixed DIP sizes described in
  the iconography section.
- Weights in the semantic table are 400 (body), 500 (control) and 600 (titles).
  Inter-Bold (700) is bundled and used by explicit bold surfaces such as widget
  actions; it is not a new semantic `TypeRole` weight. Do not invent
  intermediate weights.
- Settings values use the 13 px reference scale; `fonts::scaled_size(base)` is for
  the few authored sizes that have no role yet and should migrate to a role when
  one matches.
- Native menu labels and hints and the name prompt read the corresponding
  `Control` and `Metadata` sizes. Dock DComp sizes remain surface-specific to
  preserve the existing appearance; migrate a protected surface only with a
  visual comparison at the same font scale and DPI, and do not add new raw sizes.
- Never localize by concatenating sentence fragments; use typed `loc::Key`
  entries with named placeholders (`t(key.args(args))` or the compatibility
  wrapper `loc::t_fmt`) so translators control order and grammar.
- Direction comes from the locale, never from a language check: use
  `i18n::{Direction, direction, direction_for}` and the logical-edge helpers in
  `opentaskbar_ui::direction`. Physical desktop positions (dock edge, monitor
  layout, window and pointer coordinates) are never mirrored. Only semantic
  horizontal glyphs (back/forward, chevrons) mirror in RTL.

## 4. Spacing and layout

Settings uses a small optical spacing scale (`components::spacing`):

| Token | DIP | Use |
| --- | --- | --- |
| `XS` | 2 | Label-to-description |
| `SM` | 4 | Inside a chip, icon-to-text micro gaps |
| `MD` | 6 | Button groups |
| `LG` | 8 | Between related controls, token grid |
| `XL` | 12 | Row-to-control, section gaps |
| `XXL` | 16 | Test-only scale step; production 16 DIP rows use `ROW_INSET` |

Fixed layout facts:

- Settings window: 1040 x 740 DIP design size, responsive 72% x 80% of the work area
  clamped between 1040 x 740 and the maximum, never resizable.
- Sidebar: 244 DIP; icon rail: 56 DIP.
- Breakpoints: >= 900 full sidebar, 720-899 icon rail, < 720 compact rail.
- Titlebar: 36 DIP. Row inset: 16 DIP. Right-hand control rail: 164 DIP.
- Descriptions wrap at 420 DIP instead of stretching across a wide row.
- Every flex row that can overflow uses `min_w_0()` on the shrinking child; the
  control rail uses `flex_shrink_0()`.

## 5. Radius

Radii are concentric: a child inset by `d` inside a container of radius `r` uses
`r - d` (never a larger radius than its parent).

Settings constants:

| Token | DIP | Use |
| --- | --- | --- |
| `CONTROL_RADIUS` | 8 | Inputs, buttons, dropdown triggers |
| `CONTROL_INNER_RADIUS` | 5 | Items inside a segmented track or stepper |
| `POPOVER_RADIUS` | 10 | Dropdown and popover menus |
| `CARD_RADIUS` | 12 | Settings cards, theme cards, widget cards |
| `DIALOG_RADIUS` | 14 | Theme Studio and modal dialogs |
| Window corner | 8 (Windows 11) / 0 (Windows 10) | Outer window |

The PlainUI large and extra-large radius tokens use the same `RADIUS_LG` and
`RADIUS_XL` scale as the Settings surface roles. Group Editor controls and
tiles retain their own 10 DIP geometry, including the matching focus rings.

Dock and widget radii come from `RadiusManager`: nine reference radii derived from
the user's dock radius (reference dock 20, inner 19, control 12, popup 12, widget 12,
dock-widget 12, dock-widget action 5, widget field 7, widget quick action 18), with
the dock radius clamped to 0..48. The reference table has one authority,
`NineKeys::REFERENCES`; `theme.rs` projects those values into typed tokens instead
of repeating the numbers. A theme pack may supply its own reference values; the
concentric formula stays authoritative (see `radius.rs`).

The three radius languages are deliberately separate: window chrome (8 on
Windows 11, 0 on Windows 10), Settings surface/component radii (the table above),
and dock/widget radii (`RadiusManager`). They serve different geometry and are
not collapsed into one scale.

Explicit user choices win over theme radius data: `Capsule` / `Squircle` /
`Subtle` corner styles and an explicit `dock_corner_radius` bypass the theme-pack
`DockRadius` (the `Theme` style without an explicit radius is the only path that
reads it).

### Radius capability

A `CornerRadius` token carries four independent corners, and the theme layer
keeps them: `ThemeManager::radii()` returns the full `CornerRadius`, and
`DockSheenRadius` is deliberately asymmetric (top corners only).

What can draw them is not uniform:

| Consumer | Capability |
| --- | --- |
| DirectComposition rectangle clips | All four corners (X and Y each) |
| Direct2D rounded rectangles: dock pill fill, widget chip cards, icon bubbles, indicator dots | One radius only |
| `RadiusManager` concentric derivation | One uniform value per reference key; asymmetry is preserved only for `DockSheenRadius` |

A uniform consumer uses `CornerRadius::representative()` (top-left, the
historical dock value) and must not claim an asymmetric token is fully drawn.
The theme format and editor may accept `"x,y"` or four-value radius syntax
because the data is preserved for corner-capable geometry; this is a data
capability, not a promise that every renderer draws it.

Current consumption (recorded, not a target): only `DockRadius` and
`DockWidgetRadius` reach a renderer today. `DockSheenRadius` is authored by every
bundled pack but has no production consumer; it is data-only until a
corner-capable sheen visual is implemented. The bundled packs' radius block
equals the stock reference defaults, and a pack's `DockRadius` still overrides
the size-profile radius when the `Theme` corner style is active - this is the
current, preserved behaviour.

## 6. Iconography

- Family: Segoe Fluent Icons (`opentaskbar_design::icons::icon_font_family()`).
  On Windows 10, where that family is not installed, the same semantic icons
  switch to the Segoe MDL2 Assets fallback table (`mdl2_glyph`); `glyph_for_icon`
  selects the matching table. Group Editor uses `AppIcon` for group, search,
  sort, confirmation, close and delete actions.
- Sizes in DIP: 12 for tool buttons, close buttons and inline affordances; 16 for
  setting-row glyphs (inside a 28 DIP slot); 20 for widget-card glyphs (inside a
  26 DIP slot). 10-11 is reserved for dense chip metadata, 13-15 for dock preview
  tiles. Do not add a new size without a measured need.
- Icons are optically centred, `flex_shrink_0`, and coloured by a semantic role
  (`text_secondary`, `accent`, `destructive`), never by a literal hex.
- An icon alone is not a label: icon-only buttons carry an `accessible_label`.
- Glyphs do not scale with the user font scale; they are fixed DIP sizes aligned to
  the text baseline/centre of their row.

## 7. Stroke and separators

- One DIP is the default hairline for borders, dividers and control outlines.
  Emphasized focus/selection rings may be 2 DIP where the control style asks for
  them; the width is an explicit style choice, not a second hairline scale.
- `theme.border` is the general border role. `DockBorderMaterial` deliberately does
  not repaint Settings chrome (`general_border_rgb`).
- `theme.separator` is for internal dividers (card rows, list separators) and is
  drawn as a 1 DIP line inset by the row inset.
- Focus uses `theme.focus_indicator` (derived from `StrokeFocus`/`WidgetSelectedStroke`
  when a theme customizes it, otherwise the neutral focus tone). It is a separate
  field from `line_strong` so a control border change cannot silently weaken
  accessibility.
- Exactly one outer border is drawn: when the Clear Crystal glass host paints its
  optical rim, GPUI skips its own (`settings_root_draws_border`).

## 8. Elevation and surfaces

Surface order, from back to front:

1. `canvas_bg` - window canvas.
2. `sidebar_bg` - navigation rail.
3. `surface` - cards and dialogs.
4. `surface_muted` - inputs, preview stages, inset wells.
5. `surface_hover` - hover fill on interactive surfaces.
6. `popover_bg` - floating menus and dropdowns.

Elevation is expressed by surface tint and order first, shadow second. Ordinary
cards use a 1 DIP border. Floating Settings surfaces may use GPUI's `shadow_lg`.
The Group Editor preview and dialog, and the theme brush popover, use the logical
geometry in `ElevationTokens` through the shared GPUI shadow adapter. Their colours
come from the active surface palette. Native glass retains its compositor-specific
shadow geometry.

### Modal layers

A modal keeps three roles separate; they are never the same token:

| Role | Rule |
| --- | --- |
| Scrim | `modal_scrim(t, layer)`: the dimming layer between the page and the dialog. Isolates only - never used as the dialog fill or as a text background. |
| Background material | The dialog's own fill may stay translucent in Glass mode, but the composite of material over scrim must reach at least 0.75 alpha. If it does not, raise the material's alpha - never the scrim's - so the card keeps its hue and the glass look. A modal is never fully transparent, even when the menu/surface token is `None`. |
| Control ink | Text, icons, carets and focus rings stay opaque. They are never alpha-scaled with the background material or the scrim. |

Per-layer scrim alphas come from `tokens::ModalScrim`: Theme Studio `0xc0`,
widget and email editors `0x99`, Brush Picker `0x78` (it can open on top of the
Theme Studio). Each layer's value is fixed, but stacked layers still composite -
a picker over the studio dims more than either alone. The scrim takes the active
canvas hue (a neutral black when the glass canvas is transparent); the dialog
material follows its own surface role.

## 9. Glass and materials

Background modes are `Solid`, `Glass`, `None` and `TrueBlack` (OLED). A glass value
is normalized by opacity at the boundary: Glass at full opacity is Solid, Glass at
zero opacity is None (`background_for_opacity`). Theme packs can author only
`Glass`, `Solid` and `None` for the dock background token (`widget_pack` mode
tokens); `TrueBlack` is an OLED display mode applied by the app, not a pack value.

- **Solid**: opaque canvas/sidebar with the configured opacity applied to the
  window surfaces; text and controls stay opaque.
- **None**: no blur, but still an opaque flat canvas - "no glass" never means a
  see-through settings dialog.
- **TrueBlack**: black canvas/sidebar; unthemed surfaces keep fixed neutral
  text/border tokens, themed surfaces keep their own tokens.
- **Glass**: transparent canvas over `SpatialGlassHost`. Themed glass paints
  translucent palette tints (dark: sidebar 0x40, surface 0x66, muted 0x80, hover
  0xa0, popover 0xf2, line 0xcc; light: 0x50/0x80/0x90/0xb0/0xf5/0xdd). Unthemed
  glass uses the neutral tint set in `UiTheme::for_settings_background`.
- Glass is a material, not a decoration: never nest a glass card inside another
  glass surface. Blur, saturation, edge glow, noise and readability are user
  settings; components must not hardcode them.

## 10. Semantic colour roles

`UiTheme` is the Settings-facing palette. It is derived from the active palette
(`opentaskbar_design::active_palette`) and resolved theme tokens, so a theme pack or
manual override retints everything.

| Role | Meaning |
| --- | --- |
| `canvas_bg`, `sidebar_bg` | Window shell |
| `surface`, `surface_muted`, `surface_hover` | Card, inset, hover |
| `popover_bg` | Floating menu |
| `border`, `separator`, `border_width` | Hairlines |
| `line_strong`, `focus_indicator`, `focus_visible` | Focus/selection affordance |
| `text_primary`, `text_secondary` | Ink hierarchy |
| `accent`, `accent_hover`, `accent_pressed`, `accent_soft`, `accent_fg` | Brand/interactive |
| `switch_off`, `switch_on`, `switch_thumb` | Toggle |
| `destructive`, `destructive_soft`, `destructive_hover`, `destructive_fg`, `destructive_hover_solid` | Danger |
| `warning`, `warning_soft`, `warning_hover`, `warning_fg` | Caution |
| `success`, `success_fg` | Success |
| `scrollbar_thumb` | Scroll affordance |

Colour rules:

- Text on a coloured fill is chosen with `best_foreground(..., 4.5)`; do not assume
  white-on-accent.
- Hover/pressed variants of the accent move away from the foreground luminance so
  contrast stays >= 4.5:1.
- The focus line must reach 3:1 against both `surface` and `elevated`, otherwise a
  neutral fallback focus tone is used.
- Success, warning and danger keep their own hue. They are never collapsed into
  the accent. Graph series and weather colours are data, not status.
- Accent is one flow: `AccentBrush` is edited in Theme Studio; there is no second
  standalone accent picker writing a different token set.

### Brush capability

Theme data stores complete brushes (solid, linear and radial gradients) for every
role. What a renderer draws is a separate, explicit policy
(`tokens::brush_support`):

| Consumer | Support |
| --- | --- |
| Dock Windows logo (`WindowsLogoBrush`, Direct2D gradient brush) | Every stop; logo geometry fixed (linear diagonal), so a radial brush is linearized and authored endpoints/angle are not applied |
| Dock pill/chrome, widget chips, menu/flyout/popup chrome, Settings `UiTheme`/PlainUI bridge, palette aliases | Representative colour: the first authored stop (`theme::token_rgba`) |
| Theme editor previews | Every stored stop colour as a gradient swatch (the picker also keeps the linear angle); radial geometry is not kept |

The representative colour is a documented, lossy fallback - not an average, a
midpoint sample or an alpha blend. Stops are never discarded when a role is
edited or saved: a role that only paints one colour still keeps the authored
gradient for a later gradient-capable consumer.

## 11. Interaction states

| State | Treatment |
| --- | --- |
| Default | Surface fill, 1 DIP border, semantic ink |
| Hover | `surface_hover` fill (or the variant's hover colour); no layout shift |
| Pressed | Same fill as hover with opacity `0.84` (`BUTTON_ACTIVE_OPACITY`) |
| Selected | Accent-soft fill and/or accent border; selected text uses `accent_fg` |
| Focus | 1 DIP `focus_indicator` ring; visible only under keyboard modality for `FocusVisible` controls, always for text inputs |
| Disabled | Opacity `0.45` (`DISABLED_OPACITY`), no hover, no focus, no click |
| Loading | Keep the control's geometry; never swap it for a differently sized spinner |

Disabled is a state, not a colour variant: use `button_with_state(..., enabled)` so
event handlers are removed as well as the styling. Pressed/hover transitions use
`MotionTokens::HOVER_MS`; layout must not animate.

## 12. Keyboard and accessibility

- Every interactive control is reachable by Tab and has a stable element id.
- Focus rings follow `FocusPolicy`: `FocusVisible` for buttons/segmented/dropdown
  items, `Always` for text inputs and editable fields. Input modality is tracked
  per window by `FocusModalityObserver`; pointer clicks suppress the ring without
  losing the tab stop.
- Enter and Space activate the focused button; Escape closes the top-most layer
  (dropdown, then brush picker, then studio/modal).
- Arrow keys move within a segmented control, dropdown list or slider; Home/End
  jump to the first/last item. Dropdowns clamp or wrap according to the shared
  `StepMode` policy.
- Text fields keep caret, selection, IME, clipboard and UTF-16 handling in the
  shared `TextInput`/`EntityInputHandler` path; do not reimplement them.
- Icon-only controls and colour swatches carry an `accessible_label`; rows name
  their control through `a11y::name_scope`.
- Modals trap focus, return focus to their opener on close, and do not allow
  click-through to the surface behind them.

Coverage note (2026-12): the GPUI Settings window follows these rules, and
native MSAA/UIA bridges cover the Dock, Show Desktop, menus, Dynamic Island
header, and key widget flyouts (`tray` including `AppRow`, `screen_time_panel`,
`power_mode_panel`, `wireless_battery_panel`, `stack:*`, `AppTileGrid`,
`EditableTitle`). Remaining native surfaces outside the accessible tree are
window previews, the Alt+Tab switcher, Dock edit mode, Dynamic Island expanded
detail/HUD content, and other widget flyouts. This is a recorded gap, not an
accepted design.
The Island exposes header and overlay controls and the actions of generic and
media detail cards through child buttons. Each detail action receives a token
for its page and action lifetime. Removing the action retires the token so a
queued invocation cannot activate a replacement. Keyboard traversal announces
the focused action through the same bridge. System sliders and the seekable
media timeline use native trackbars.
Clock calendar days are exposed as named native controls using the same cell
geometry as pointer hit testing. Tab traverses the days, arrow keys follow the
layout direction, and Home/End select the first or last day. Calendar headers,
painted cells, pointer targets and accessible bounds share the same RTL column
mapping. Keyboard focus has its own visible outline, including on selected days.
Changing the month
retires the old day tokens. The notes drawer exposes close, edit-focus, save and
delete actions. Delete tokens identify the underlying note, so replacing a note
cannot redirect a queued action. The note input exposes a native edit control
with a localized label and a value pattern. Its value is synchronized with the
painted draft, with the same character limit as keyboard entry. A Windows UI
Automation test verifies the control type, name and value change. Screen-reader
editing and focus still require live verification. The clock gear and weather
refresh action also use the native action bridge. Task, keyboard, screenshot,
email and file shelf actions use this bridge as well. Physical screen-reader
verification remains open.
The Alt+Tab switcher exposes the selected caption as a native button. Its
accessible bounds follow the painted caption, and changing the selection retires
the previous invocation token. UI Automation verifies the name, button role and
invocation. Screen-reader announcements, the remaining switcher controls and
native accessibility on widget flyouts, HUD content, window previews and Dock
edit mode still require verification and coverage.
Windows screen-reader behavior requires a live test.

## 13. High contrast

- Text/background pairs target WCAG AA: 4.5:1 for normal text, 3:1 for large text
  and non-text affordances (focus rings, controls, graph lines).
- The focus indicator is never the only signal: focused rows also change border
  and/or fill.
- OLED/TrueBlack and user themes can invert polarity; derive "is dark" from the
  effective ink (`effective_is_dark`), not from the app theme flag.
- Windows forced-colours (High Contrast) is queried via
  `win32_helpers::forced_window_colors()` on Settings (`components.rs`), the
  Group Editor (`group_editor/layout.rs`), native flyouts/chips
  (`chip_spec.rs`, `dcomp/chips/paint.rs`, `dcomp/live_card.rs`), and the
  native flyout atmosphere surface. Other native surfaces (window previews,
  Alt+Tab, menus, prompts) still need a dedicated forced-colours pass; keep
  contrast in the chosen theme and do not hardcode colours that would survive a
  forced palette.
- Settings and Group Editor project the Windows text and window colours when
  `forced_window_colors` reports High Contrast. Group Editor removes its decorative
  gradients and shadows in this mode and retains selection indicators. Settings
  keeps the system background behind hover labels and uses the inverse pair for
  solid warning surfaces. Native flyout atmosphere also queries the system pair.
  The Island capsule uses an opaque system background and inverse colours for
  hovered controls. Frameless widget chips use the same system foreground for
  their primary and secondary text and glyphs. Standard detail cards use the
  system foreground for text and inverse colours for active actions. Inset
  outlines distinguish hover and press when only two system colours are available.
  Clock calendar selection uses inverse colours, while today and hovered days
  use outlines. Prayer detail text and progress also use the system foreground.
  Media transport uses inverse system colours for active controls and outlines
  the seek thumb against the progress track.
  The capsule's glass host is released while forced colours are active and
  restored from the saved settings when they end. Other native surfaces and live Windows
  contrast themes still require verification.

## 14. DPI and scaling

- All sizes are logical DIPs. GPUI applies the window scale factor; Win32 calls
  that need physical pixels go through `win32::dpi_scale`. Current settings call
  sites: pointer coordinates in `render.rs`, and the Clear Crystal glass host
  converting the logical viewport and corner radius to physical pixels
  (`model/fields.rs` on each glass sync, `model/state.rs` on attach).
- The design reference is 100% DPI with a 13 px base font. Font scaling is a user
  setting (9-24) applied by `fonts::scaled_size`; control heights grow through
  `fonts::control_min_height` so scaled text never clips.
- Icons, hairlines and radii are authored in DIPs and scale with the window, not
  with the font setting.
- Hit targets stay >= 24 DIP even when the visual is smaller (compact icon
  buttons); never shrink a target to match a glyph.
- Multi-monitor and per-monitor DPI changes must not cache pixel values across a
  window move.

## 15. Motion

| Token | Duration | Use |
| --- | --- | --- |
| `MotionTokens::HOVER_MS` | 120 ms | Hover/pressed colour transitions |
| `MotionTokens::DIALOG_MS` | 220 ms | Dialog and save-bar enter |
| `MotionTokens::THEME_MS` | 250 ms | Theme transition and themed surface cross-fade |
| Save bar exit | 180 ms | Fade/slide out |
| Search typing | 100 ms | Caret/text settle |
| Search row stagger | 145 ms + 24 ms/index (max 5) | Result reveal |
| Search item enter/leave | 175 / 125 ms | Card move/fade |

The save-bar, search and card durations are surface-local values, not semantic tokens.

Motion is opacity/transform only; never animate layout. `resolve_motion_policy`
combines the in-app toggle, Focus Mode and the OS client-area animation setting;
under reduced motion durations collapse to zero and the final state is rendered
immediately.

`MotionTokens` is the semantic tween scale. The spring presets in
`opentaskbar-ui::motion` (Snappy, Fluid, Gentle, TactilePress, DragFollow, Lift)
are a separate physical model with their own tuning; they are not merged into
these duration tokens.

## 16. Component checklist

Before shipping a settings surface:

- [ ] Roles used for type, spacing, radius and colour; no unexplained literals.
- [ ] One primary action; secondary actions are secondary; destructive actions are
      clearly marked.
- [ ] No nested cards, decorative icon wells, repeated headers or badges.
- [ ] Hover/pressed/focus/disabled/selected states are all present and distinct.
- [ ] Keyboard: Tab, Enter/Space, Escape, arrows, Home/End.
- [ ] Accessible label on every icon-only control; row labels scope controls.
- [ ] Long translation, CJK and 200% font scale checked (ellipsis, min widths).
- [ ] Light, dark, OLED, glass, themed and high-contrast-token variants checked.
- [ ] Reduced motion renders the final state.
- [ ] No hardcoded English; all strings through the locale catalog.
- [ ] Widget and widget-flyout layouts untouched unless the task is a widget fix.

## 17. Decisions recorded by UX-01

- The standalone accent swatch row on the Themes page is removed; Theme Studio's
  accent field is the single accent editing flow.
- The theme undo button and the floating save bar's undo-only visibility are
  removed; the normal Save/Cancel bar and the Theme Studio draft/restore session
  remain.
- Theme Studio shows the eight core colour tokens, keeps advanced pack data and
  import/export, and has one primary save action: update when an existing custom
  theme was opened for editing, save-as-new when the studio was opened to create
  or copy. The advanced token inspector and the technical contrast readout are
  removed.

## 18. Island details and maximized presentation

`IslandDetailLayout` owns the geometry used for painting and pointer hit testing.
The generic detail card places its summary above full-width rows when the
available height fits the rows and action bar. Dense cards use two columns on
wide surfaces. Specialized media, clock, weather and developer layouts use the
available host height, including the maximized state. Artwork retains its size
limit. The existing Island host owns expansion, dismissal and the spring state.
Maximized system statistics, wireless and storage cards use additional space
for rows and tiles up to their bounded presentation sizes.
Measured empty, quote and GitHub activity cards expand their panel with the
maximized host. Empty messages remain between the header and actions, quote
viewports expose additional rows, and GitHub item hit targets use the same
column geometry as painting. The expanded card's measured height remains the
host's sizing input throughout the transition.
The maximized clock keeps its calendar grid at most 168 DIPs high and centres
the heading, weekday labels and grid in the available space. Painting, hit testing
and accessibility use the same calendar geometry.

Expanded Island headers expose a maximize/restore button when the header has
room for it. Its painted bounds, pointer target and native accessibility child
share the header layout. Tab and Shift+Tab include the button in detail
traversal, and Ctrl+M remains available. The action uses the existing
maximization spring and respects the reduced-motion setting. Narrow headers
retain the keyboard shortcut.

The generic, media, system, Keep Awake, email, task, file shelf, keyboard and
screenshot action accessibility bridge uses the displayed action's localized
label and the same action model as pointer and keyboard dispatch. Changing the
page or action retires its accessibility token. Task completion and the active
keyboard layout are exposed as checked states. File shelf copy and remove actions
use the saved reference ID, including after list reordering. System Quick Settings
toggles expose their checked state. A queued detail invocation is accepted only
when its page and action still match the visible control.
System sliders follow the action buttons in keyboard traversal. Arrow keys adjust their
values, and Home and End select the minimum and maximum. Horizontal keys follow
the layout direction. Visible system sliders are mirrored as native trackbars
with preceding localized labels. Windows UI Automation exposes a normalized
range from 0 to 100, including for the opacity slider whose application range
is 20 to 100 percent. Model updates synchronize the trackbar without forwarding
another change. Accessible changes are applied only while the token still
identifies a visible slider. A Windows UI Automation test verifies the name,
range and value change. Screen-reader behavior still requires live verification.
The media timeline participates in keyboard traversal when its current timeline
is ready and seeking is supported. Changing the session, source, title or artist
retires its token so a queued change cannot seek a replacement track.

Weather detail mirrors the hero, forecast, refresh target and metric pills with
the UI reading direction. The forecast day and icon follow that direction while
the low and high labels stay on the corresponding sides of the numeric scale.
The painter and hit testing consume the same layout snapshot.
Quick Settings keeps each toggle and its picker adjacent in either reading
direction. The action order stays stable while the tile bounds, glyphs and
labels follow the logical start edge.

Settings search highlights both inline and stacked rows. The Group Editor reduces
its grid column count when the available width cannot fit the minimum tile width
at the selected text scale. Tile height reserves two name lines and one group
label using the shared typography roles. Keyboard navigation and page movement
use the same column count and scaled row height. The repository policy checks
Group Editor text sizes for direct numeric values.
When the dialog chrome and minimum grid exceed the available height, the
dialog content scrolls. Tab navigation brings the focused section into view,
while the delete confirmation remains over the visible dialog.

The Direct2D comparison test uses the production detail painter. Run
`cargo test --locked -p opentaskbar-app export_island_detail_candidates --quiet -- --ignored`
to export the two layout candidates in light and dark modes to the main
repository's ignored `.reports/design-system-master/` directory. The exported
images use a solid capsule fill and exclude desktop glass composition.

## 19. Extension and verification

- Resolve theme colours through the active snapshot and use the Settings
  `UiTheme` or the PlainUI bridge for Settings controls. Group Editor uses the
  same accent foreground contrast policy and projects Windows contrast colours
  when available.
- Choose an existing typography role before adding a size. Keep renderer-only
  geometry local when it expresses a real surface constraint. Use one layout
  snapshot for painting, hit testing and accessible bounds.
- Preserve Dock and widget flyout appearance, theme pack data and user settings.
  `DockSheenRadius` remains in the radius hierarchy for pack compatibility.
  It currently has no direct Dock painting consumer. Connecting it can change
  the protected appearance and needs a visual review.
- Use the existing Dock golden render test and flyout offscreen tests when
  changing shared code. The Dock test checks exact reference hashes where they
  match and compares dominant colours across machines when rasterization differs.
  A colour check alone cannot establish pixel-identical geometry.
- Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --locked --workspace`, `cargo xtask gate locale` and
  `cargo xtask gate policy` for integrated changes. Verify live Windows input,
  screen readers, contrast themes and mixed-DPI displays separately. Measure
  idle resources and frame pacing before claiming performance changes.
- The policy gate checks direct hexadecimal `rgb` and `rgba` literals in Settings
  components and Group Editor code. Theme editing and palette construction remain
  outside that check. It also flags Settings structs that reuse the names of
  existing PlainUI controls. Application-specific controls can use names that
  describe their purpose. Review their behavior against PlainUI before adding a
  new component family, since the name check cannot identify every duplicate.
