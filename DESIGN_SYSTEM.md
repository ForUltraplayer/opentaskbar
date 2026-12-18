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
- **Nothing is designed at one DPI or one locale.** All metrics are logical DIPs;
  layouts must survive 100-200% scaling, long translations and CJK text.

Anti-patterns (rejected in review): gradient text, glass on glass, a card inside a
card, a header repeated in every card, an icon in a rounded tinted square unless it
is a real navigational affordance, a badge that repeats its own title, and colour
used as decoration instead of meaning.

## 2. Sources of truth

| Concern | Code |
| --- | --- |
| Semantic type roles, motion tokens | `crates/opentaskbar-design/src/tokens.rs` |
| Font family, user font scale | `crates/opentaskbar-design/src/fonts.rs` |
| Concentric radii | `crates/opentaskbar-design/src/radius.rs` |
| Settings theme roles (`UiTheme`) | `crates/opentaskbar-settings/src/components.rs` |
| Settings spacing/control metrics | `crates/opentaskbar-settings/src/components.rs` |
| PlainUI bridge | `crates/opentaskbar-settings/src/plainui_theme.rs` |
| Window chrome, layout breakpoints | `crates/opentaskbar-settings/src/model/helpers.rs` |
| Theme packs | `resources/themes/*` |
| Brush model | `crates/opentaskbar-design/src/brush.rs` |
| Dock render snapshot (initial setup and live rebuild) | `crates/opentaskbar-app/src/dock/visual.rs` |

## 3. Typography

Type is described by semantic role, never by a bare pixel size. The roles and their
base metrics (DIP at the 13 px reference scale) live in `TypeRole::spec()`:

| Role | Size | Line | Weight | Use |
| --- | --- | --- | --- | --- |
| `PageTitle` | 24 | 32 | 600 | Page heading |
| `SectionTitle` | 18 | 26 | 600 | Major section heading |
| `Body` | 14 | 20 | 400 | Long-form body text |
| `Control` | 13 | 18 | 500 | Buttons, dropdown triggers, segmented items, slider readouts |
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
- Weights are limited to 400 (body), 500 (control), 600 (titles). Do not invent
  intermediate weights.
- Settings values use the 13 px reference scale; `fonts::scaled_size(base)` is for
  the few authored sizes that have no role yet and should migrate to a role when
  one matches.
- Never localize by concatenating sentence fragments; use `loc::t_fmt` with named
  placeholders so translators control order and grammar.

## 4. Spacing and layout

Settings uses a small optical spacing scale (`components::spacing`):

| Token | DIP | Use |
| --- | --- | --- |
| `XS` | 2 | Label-to-description |
| `SM` | 4 | Inside a chip, icon-to-text micro gaps |
| `MD` | 6 | Button groups |
| `LG` | 8 | Between related controls, token grid |
| `XL` | 12 | Row-to-control, section gaps |
| `XXL` | 16 | Test-only; prefer `ROW_INSET` |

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
| Card radius | 12 | Settings cards, theme cards, widget cards |
| Modal radius | 14 | Theme Studio and modal dialogs |
| Window corner | 8 (Windows 11) / 0 (Windows 10) | Outer window |

Dock and widget radii come from `RadiusManager`: nine reference radii derived from
the user's dock radius (reference dock 20, inner 19, control 12, popup 12, widget 12,
dock-widget 12, dock-widget action 5, widget field 7, widget quick action 18), with
the dock radius clamped to 0..48. A theme pack may supply its own reference values;
the concentric formula stays authoritative (see `radius.rs`).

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

## 6. Iconography

- Family: Segoe Fluent Icons (`opentaskbar_design::icons::icon_font_family()`).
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

- One DIP is the only hairline: borders, dividers, focus rings and control outlines.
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
6. `popover_bg` - floating menus and dropdowns; the only surfaces that also use a
   shadow.

Elevation is expressed by surface tint and order first, shadow second. `shadow_lg`
is reserved for genuinely floating elements (the save pill); ordinary cards have a
1 DIP border and no shadow.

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
zero opacity is None (`background_for_opacity`).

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

## 13. High contrast

- Text/background pairs target WCAG AA: 4.5:1 for normal text, 3:1 for large text
  and non-text affordances (focus rings, controls, graph lines).
- The focus indicator is never the only signal: focused rows also change border
  and/or fill.
- OLED/TrueBlack and user themes can invert polarity; derive "is dark" from the
  effective ink (`effective_is_dark`), not from the app theme flag.
- Windows forced-colours (High Contrast) is not yet a separate palette: the app
  follows its own theme tokens. Components must therefore keep contrast in the
  chosen theme and must not hardcode colours that would survive a forced palette.
  A dedicated forced-colours pass is tracked as separate work.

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
| Save bar exit | 180 ms | Fade/slide out |
| Search typing | 100 ms | Caret/text settle |
| Search row stagger | 145 ms + 24 ms/index (max 5) | Result reveal |
| Search item enter/leave | 175 / 125 ms | Card move/fade |

Motion is opacity/transform only; never animate layout. `resolve_motion_policy`
combines the in-app toggle, Focus Mode and the OS client-area animation setting;
under reduced motion durations collapse to zero and the final state is rendered
immediately.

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
