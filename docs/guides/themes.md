# Themes

A theme changes OpenTaskbar's colors, fonts and widget looks. The app ships with the Windows default appearance plus twelve color themes: Ayu Mirage, Catppuccin Mocha, Dracula, Everforest, Gruvbox Material, Kanagawa, Nord, One Dark, Prism, Rosé Pine, Solarized and Tokyo Night. Windows and app icons always stay as they are — themes do not replace them. On first launch the Rust app installs the bundled themes from the repository's `resources/themes/` folder into `%LOCALAPPDATA%\OpenTaskbar\Themes`.

## Choose a theme

Open **Settings → Themes → Theme pack**. **Open folder** takes you to the themes folder. There is no Reload button in the current UI: after editing a theme's files, reopen the Themes page or restart the app so the pack is read again.

Themes live in `%LOCALAPPDATA%\OpenTaskbar\Themes\`. Each theme is a folder:

```
my-theme\
├── theme.json          ← the theme's name and author
└── widgets\            ← optional color and size changes
    ├── pack.json       ← optional widget design tokens
    └── icons\          ← optional custom-widget icon overrides
        └── pack.json   ← `widget:<slug>` and `pathData` entries
```

The optional `widgets` folder is picked up automatically. A starter example — including `widgets\icons\pack.json` — is in [theme-template](theme-template); the shipped packs are in [themes](../../resources/themes).

## Change widget looks

A `pack.json` in the theme's `widgets` folder changes colors, gradients and corner radii. Only list what you want to change; everything else stays as it is.

```jsonc
{
  "tokens": {                       // both themes
    "WidgetAccent": "#FF1FC2F0",
    "WidgetRadius": 16
  },
  "dark":  { "DockMaterial": { "stops": ["#FF0E2233", "#FF050E17"] } },
  "light": { "DockMaterial": { "stops": ["#FFEAF7FD", "#FFCFE6F3"] } }
}
```

`tokens` applies to both themes; `dark` and `light` override it. Values follow the type of the thing they replace:

| Token type | Value | Examples |
| :--- | :--- | :--- |
| Brush | `#AARRGGBB` or `{ "stops": [colors], "direction": "vertical\|horizontal\|diagonal" }` | `WidgetAccent`, `DockMaterial`, `TextPrimary` |
| Radius | A number, `"x,y"` or `"left,top,right,bottom"` | `WidgetRadius`, `DockRadius`, `PopupRadius` |
| Mode | `"Glass"`, `"Solid"` or `"None"` | `DockBackgroundMode` |

Colors and gradients change right away. Your own choices in **Settings → Themes** (glass, solid, true black or none, and how see-through it is) always win over the theme. Theme Studio is always available in Settings, which can also list, import and export themes. A `.otbackup` archive contains settings, pinned apps and the installed theme files; restore treats bundled packs as ordinary theme data.

## Custom widget icons

Custom widgets install their own optional `icon.png`, but a theme can override it. Add `widget:<slug>` keys to `widgets\icons\pack.json`, where `<slug>` is the widget's id without the `custom:` prefix, or an inline `M…` path under `pathData`:

```jsonc
{
  "icons": { "widget:usd-try": "icons/usd.png" },
  "pathData": { "widget:groups": "M3 3 L21 3 L21 21 L3 21 Z" }
}
```

A per-widget override set from **Settings → Widgets → the card's Icons button** (`CustomWidgetIcons` in `settings.json`) wins over the theme; otherwise the theme mapping, the widget's own `icon.png` and finally the default glyph are used. Paths are confined to the pack directory. See [custom-widgets.md](custom-widgets.md) for the full resolution order.

## Sharing themes

Only include pictures you're allowed to share — logos may be trademarks. Theme files are data only: JSON design tokens and images. No scripts or executables are loaded from a theme pack, no credentials are stored in theme JSON, and archive entries that traverse outside the staging folder or use reserved Windows names are rejected on import. Attribution and license notes for the third-party color palettes used by the bundled themes are in [resources/themes/LICENSES.md](../../resources/themes/LICENSES.md).

<details>
<summary><strong>Technical details</strong></summary>

Comments and trailing commas are allowed in `pack.json`.

Widget values follow the type of the thing they replace: colors are `#AARRGGBB` or a gradient with `stops` and `direction`; radii are numbers, `"x,y"` or `"left,top,right,bottom"`; `DockBackgroundMode` takes `"Glass"`, `"Solid"` or `"None"`. The Rust resolver applies a **256-token merged limit** (the shared `tokens` block plus the active `dark` or `light` block): tokens outside the registered editor set, wrongly typed values, and packs whose merged token count exceeds the limit are skipped or rejected at import instead of silently applying nothing. There is no preset gallery in the current Theme Studio: it edits the eight core colour tokens, advanced pack data, and import/export.

The Rust app reads these folders and files directly, so themes work in the single Rust build; the theme editor is always available in Settings.

</details>
